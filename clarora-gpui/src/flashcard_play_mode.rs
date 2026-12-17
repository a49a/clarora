//! Flashcard audio playback modes and the blind-then-reveal phase machine.
//!
//! These helpers are pure so probes and the UI agree on persisted values and
//! on when the English front may be shown.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlashcardPlayMode {
    /// Play the current card's saved range once.
    #[default]
    Once,
    /// Repeat the current card's saved range until paused or left.
    Loop,
    /// Play `blind` passes with the text hidden, then `reveal` passes with the
    /// English front shown automatically.
    BlindThenReveal { blind: u32, reveal: u32 },
    /// Chinese prompt first (active recall), then reveal the English front and
    /// auto-play the card's media once on flip.
    ChineseFirst,
}

impl FlashcardPlayMode {
    /// The six compact menu choices, in display order.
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
            other => other
                .strip_prefix("blind:")
                .and_then(|rest| rest.split_once(':'))
                .and_then(|(blind, reveal)| Some((blind.parse().ok()?, reveal.parse().ok()?)))
                .filter(|(blind, reveal)| *blind > 0 && *reveal > 0 && *blind + *reveal <= 99)
                .map(|(blind, reveal)| Self::BlindThenReveal { blind, reveal })
                .unwrap_or(Self::Once),
        }
    }

    /// Persist one of the stable `"once"` / `"loop"` / `"zh_first"` / `"blind:N:M"` values.
    pub fn serialize(self) -> String {
        match self {
            Self::Once => "once".into(),
            Self::Loop => "loop".into(),
            Self::ChineseFirst => "zh_first".into(),
            Self::BlindThenReveal { blind, reveal } => format!("blind:{blind}:{reveal}"),
        }
    }

    /// Total passes for bounded modes; `Loop` never finishes on its own.
    pub fn total_passes(self) -> Option<u32> {
        match self {
            Self::Once | Self::ChineseFirst => Some(1),
            Self::Loop => None,
            Self::BlindThenReveal { blind, reveal } => Some(blind + reveal),
        }
    }

    pub fn blind_passes(self) -> u32 {
        match self {
            Self::BlindThenReveal { blind, .. } => blind,
            Self::Once | Self::Loop | Self::ChineseFirst => 0,
        }
    }

    /// Whether the card needs an installed bounded/infinite repeat.
    pub fn repeats(self) -> bool {
        !matches!(self, Self::Once | Self::ChineseFirst)
    }

    pub fn is_chinese_first(self) -> bool {
        matches!(self, Self::ChineseFirst)
    }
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
        let pass = pass.max(1);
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
