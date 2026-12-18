//! Flashcard audio playback modes and the blind-then-reveal phase machine.
//!
//! These helpers are pure so probes and the UI agree on persisted values and
//! on when the English front may be shown.
//!
//! Learning order (English → Chinese, Chinese → English, blind listening) and
//! playback (once, loop, custom passes) are presented as two menu groups. The
//! legacy flat values (`once`, `loop`, `zh_first`, `blind:N:M`) stay readable
//! and writable so existing settings survive upgrades.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlashcardPlayMode {
    /// Play the current card's saved range once (English → Chinese).
    #[default]
    Once,
    /// Repeat the current card's saved range until paused or left.
    Loop,
    /// Chinese prompt first (active recall), then reveal the English front and
    /// auto-play the card's media once on flip.
    ChineseFirst,
    /// Play `blind` passes with the text hidden, then `reveal` passes with the
    /// English front shown automatically.
    BlindThenReveal { blind: u32, reveal: u32 },
    /// Chinese prompt first; after flipping, keep replaying the clip.
    ChineseFirstLoop,
    /// Chinese prompt first; after flipping, auto-play the clip `passes` times.
    ChineseFirstPasses(u32),
    /// English → Chinese with a bounded custom pass count.
    Passes(u32),
}

/// Maximum custom pass count accepted from persisted settings or the menu.
pub const MAX_CUSTOM_PASSES: u32 = 99;

impl FlashcardPlayMode {
    /// The six legacy flat menu choices, kept in display order for older
    /// diagnostics. The UI now uses the grouped learning/playback menu.
    pub const ALL: [Self; 6] = [
        Self::Once,
        Self::Loop,
        Self::ChineseFirst,
        Self::BlindThenReveal {
            blind: 2,
            reveal: 2,
        },
        Self::BlindThenReveal {
            blind: 3,
            reveal: 3,
        },
        Self::BlindThenReveal {
            blind: 2,
            reveal: 1,
        },
    ];

    /// Parse the persisted setting. Unknown or invalid values fall back to Once.
    pub fn parse(value: &str) -> Self {
        let value = value.trim().to_ascii_lowercase();
        match value.as_str() {
            "loop" => Self::Loop,
            "once" => Self::Once,
            "zh_first" => Self::ChineseFirst,
            "zh_first:loop" => Self::ChineseFirstLoop,
            other => {
                if let Some(rest) = other.strip_prefix("zh_first:passes:") {
                    if let Some(passes) = valid_passes(rest.parse().ok()) {
                        return if passes <= 1 {
                            Self::ChineseFirst
                        } else {
                            Self::ChineseFirstPasses(passes)
                        };
                    }
                    return Self::Once;
                }
                if let Some(rest) = other.strip_prefix("passes:") {
                    if let Some(passes) = valid_passes(rest.parse().ok()) {
                        return if passes <= 1 {
                            Self::Once
                        } else {
                            Self::Passes(passes)
                        };
                    }
                    return Self::Once;
                }
                other
                    .strip_prefix("blind:")
                    .and_then(|rest| rest.split_once(':'))
                    .and_then(|(blind, reveal)| {
                        Some((blind.parse::<u32>().ok()?, reveal.parse::<u32>().ok()?))
                    })
                    .filter(|(blind, reveal)| valid_blind_split(*blind, *reveal))
                    .map(|(blind, reveal)| Self::BlindThenReveal { blind, reveal })
                    .unwrap_or(Self::Once)
            }
        }
    }

    /// Persist legacy-compatible values plus the new composed values.
    pub fn serialize(self) -> String {
        match self {
            Self::Once => "once".into(),
            Self::Loop => "loop".into(),
            Self::ChineseFirst => "zh_first".into(),
            Self::BlindThenReveal { blind, reveal } => {
                if valid_blind_split(blind, reveal) {
                    format!("blind:{blind}:{reveal}")
                } else {
                    "once".into()
                }
            }
            Self::ChineseFirstLoop => "zh_first:loop".into(),
            Self::ChineseFirstPasses(passes) => {
                let passes = passes.clamp(1, MAX_CUSTOM_PASSES);
                if passes <= 1 {
                    "zh_first".into()
                } else {
                    format!("zh_first:passes:{passes}")
                }
            }
            Self::Passes(passes) => {
                if passes <= 1 {
                    "once".into()
                } else {
                    format!("passes:{}", passes.min(MAX_CUSTOM_PASSES))
                }
            }
        }
    }

    /// Total passes for bounded modes; `Loop` never finishes on its own.
    pub fn total_passes(self) -> Option<u32> {
        match self {
            Self::Once | Self::ChineseFirst => Some(1),
            Self::Loop | Self::ChineseFirstLoop => None,
            Self::BlindThenReveal { blind, reveal } => {
                Some(blind.saturating_add(reveal).clamp(1, MAX_CUSTOM_PASSES))
            }
            Self::ChineseFirstPasses(passes) | Self::Passes(passes) => {
                Some(passes.clamp(1, MAX_CUSTOM_PASSES))
            }
        }
    }

    pub fn blind_passes(self) -> u32 {
        match self {
            Self::BlindThenReveal { blind, .. } => blind,
            _ => 0,
        }
    }

    /// Whether the card needs an installed bounded/infinite repeat.
    pub fn repeats(self) -> bool {
        match self {
            Self::Once | Self::ChineseFirst => false,
            Self::Loop
            | Self::ChineseFirstLoop
            | Self::ChineseFirstPasses(_)
            | Self::Passes(_)
            | Self::BlindThenReveal { .. } => true,
        }
    }

    pub fn is_chinese_first(self) -> bool {
        matches!(
            self,
            Self::ChineseFirst | Self::ChineseFirstLoop | Self::ChineseFirstPasses(_)
        )
    }

    pub fn is_blind(self) -> bool {
        matches!(self, Self::BlindThenReveal { .. })
    }

    pub fn is_loop(self) -> bool {
        matches!(self, Self::Loop | Self::ChineseFirstLoop)
    }

    /// Custom play count when the mode uses an explicit pass count.
    pub fn custom_passes(self) -> Option<u32> {
        match self {
            Self::ChineseFirstPasses(passes) | Self::Passes(passes) => {
                Some(passes.clamp(1, MAX_CUSTOM_PASSES))
            }
            _ => None,
        }
    }

    /// Keep the current learning order while changing playback to once/loop/passes.
    /// Blind listening encodes its own blind/reveal pass split, so playback
    /// choices must never silently drop blind mode.
    pub fn with_playback(self, playback: PlaybackChoice) -> Self {
        if self.is_blind() {
            return self;
        }
        let zh_first = self.is_chinese_first();
        match playback {
            PlaybackChoice::Once => match (zh_first, self) {
                (true, _) => Self::ChineseFirst,
                _ => Self::Once,
            },
            PlaybackChoice::Loop => {
                if zh_first {
                    Self::ChineseFirstLoop
                } else {
                    Self::Loop
                }
            }
            PlaybackChoice::Passes(n) => {
                let n = n.clamp(1, MAX_CUSTOM_PASSES);
                if n <= 1 {
                    if zh_first {
                        Self::ChineseFirst
                    } else {
                        Self::Once
                    }
                } else if zh_first {
                    Self::ChineseFirstPasses(n)
                } else {
                    Self::Passes(n)
                }
            }
        }
    }

    /// Preserve the current playback choice while changing learning order.
    pub fn with_chinese_first(self, zh_first: bool) -> Self {
        let playback = self.playback_choice();
        if zh_first {
            match playback {
                PlaybackChoice::Once => Self::ChineseFirst,
                PlaybackChoice::Loop => Self::ChineseFirstLoop,
                PlaybackChoice::Passes(n) => {
                    if n <= 1 {
                        Self::ChineseFirst
                    } else {
                        Self::ChineseFirstPasses(n)
                    }
                }
            }
        } else {
            match playback {
                PlaybackChoice::Once => Self::Once,
                PlaybackChoice::Loop => Self::Loop,
                PlaybackChoice::Passes(n) => {
                    if n <= 1 {
                        Self::Once
                    } else {
                        Self::Passes(n)
                    }
                }
            }
        }
    }

    pub fn playback_choice(self) -> PlaybackChoice {
        match self {
            Self::Loop | Self::ChineseFirstLoop => PlaybackChoice::Loop,
            Self::ChineseFirstPasses(n) | Self::Passes(n) => {
                PlaybackChoice::Passes(n.clamp(1, MAX_CUSTOM_PASSES))
            }
            Self::Once | Self::ChineseFirst | Self::BlindThenReveal { .. } => PlaybackChoice::Once,
        }
    }

    pub fn learning_label(self, zh: bool) -> String {
        if self.is_blind() {
            match self {
                Self::BlindThenReveal { blind, reveal } => {
                    if zh {
                        format!("盲听 {blind} + 显字 {reveal}")
                    } else {
                        format!("Ciego {blind} + texto {reveal}")
                    }
                }
                _ => unreachable!(),
            }
        } else if self.is_chinese_first() {
            if zh {
                "中英".into()
            } else {
                "ZH → EN".into()
            }
        } else if zh {
            "英中".into()
        } else {
            "EN → ZH".into()
        }
    }

    pub fn playback_label(self, zh: bool) -> String {
        if self.is_blind() {
            return String::new();
        }
        match self.playback_choice() {
            PlaybackChoice::Once => {
                if zh {
                    "单次".into()
                } else {
                    "Una vez".into()
                }
            }
            PlaybackChoice::Loop => {
                if zh {
                    "循环".into()
                } else {
                    "Bucle".into()
                }
            }
            PlaybackChoice::Passes(n) => {
                if zh {
                    format!("{n} 遍")
                } else {
                    format!("{n} pasadas")
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackChoice {
    Once,
    Loop,
    Passes(u32),
}

fn valid_passes(value: Option<u32>) -> Option<u32> {
    value.filter(|n| *n > 0 && *n <= MAX_CUSTOM_PASSES)
}

fn valid_blind_split(blind: u32, reveal: u32) -> bool {
    blind > 0
        && reveal > 0
        && blind
            .checked_add(reveal)
            .is_some_and(|total| total <= MAX_CUSTOM_PASSES)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashcardPhase {
    Blind { current: u32, total: u32 },
    Reveal { current: u32, total: u32 },
}

/// Per-card playback count. A new card, a mode change or a replay starts over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlashcardProgress {
    pass: u32,
    manual_reveal: bool,
    finished: bool,
}

impl Default for FlashcardProgress {
    fn default() -> Self {
        Self::start()
    }
}

impl FlashcardProgress {
    pub fn start() -> Self {
        Self {
            pass: 1,
            manual_reveal: false,
            finished: false,
        }
    }

    /// Start a fresh repeat of the same card while keeping an explicit early
    /// reveal (the blind mask stays lifted if the user already asked for it).
    pub fn restart_passes(&mut self) {
        self.pass = 1;
        self.finished = false;
    }

    pub fn pass(self) -> u32 {
        self.pass
    }

    pub fn manual_reveal(self) -> bool {
        self.manual_reveal
    }

    pub fn finished(self) -> bool {
        self.finished
    }

    /// Lift the blind mask for the rest of this card without flipping the back.
    pub fn reveal_text(&mut self) {
        self.manual_reveal = true;
    }

    /// Track the player's current pass. Never runs backwards.
    pub fn sync_pass(&mut self, mode: FlashcardPlayMode, pass: u32) {
        let pass = self.pass.max(pass.max(1));
        self.pass = mode
            .total_passes()
            .map_or(pass, |total| pass.min(total.max(1)));
    }

    /// The bounded repeat reached its final pass and the player stopped.
    pub fn finish(&mut self, mode: FlashcardPlayMode) {
        if let Some(total) = mode.total_passes() {
            self.pass = total;
        }
        self.finished = true;
    }

    /// Whether the mask hides the front and back text on this card.
    pub fn blind_active(self, mode: FlashcardPlayMode, has_audio: bool) -> bool {
        has_audio
            && !self.manual_reveal
            && self.pass <= mode.blind_passes()
            && !self.finished
            && mode.blind_passes() > 0
    }

    /// Badge shown while blind-listening or while the text is auto-revealed.
    pub fn phase(self, mode: FlashcardPlayMode, has_audio: bool) -> Option<FlashcardPhase> {
        if !has_audio {
            return None;
        }
        let blind = mode.blind_passes();
        let total = mode.total_passes()?;
        if self.pass <= blind && !self.manual_reveal && !self.finished {
            return Some(FlashcardPhase::Blind {
                current: self.pass,
                total: blind,
            });
        }
        let reveal = total.saturating_sub(blind);
        if blind > 0 && self.pass > blind && reveal > 0 {
            return Some(FlashcardPhase::Reveal {
                current: (self.pass - blind).clamp(1, reveal),
                total: reveal,
            });
        }
        None
    }
}

/// Stable identity for one rendered card, independent of list position.
pub fn target_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}
