//! Subtitle sequence coordination; the player owns precise per-sentence counting.
use crate::{
    media::{Playback, Player},
    subtitles::{Cue, is_non_speech_cue},
};
use anyhow::{Context, Result, ensure};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub struct Session {
    pub index: usize,
    /// `None` is an infinite sentence loop; `Some(n)` stops after n plays.
    pub total: Option<u32>,
    pub range: (f64, f64),
    pub request_id: u64,
    completed: bool,
    pad_end: bool,
    padding: f64,
}

/// Human-readable label for finite sentence repetition counts.
pub fn label(total: u32) -> String {
    match total {
        3 => "每句三遍".into(),
        4 => "每句四遍".into(),
        5 => "每句五遍".into(),
        6 => "每句六遍".into(),
        n => format!("每句 {n} 遍"),
    }
}

/// Leading plays whose subtitle is hidden for the blind half of 4/6 repeats.
pub fn blind_plays(total: u32) -> u32 {
    match total {
        4 => 2,
        6 => 3,
        _ => 0,
    }
}

/// How subtitles behave during the leading half of a finite multi-pass
/// sentence repetition (3 / 4 / 5 / 6 passes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RepeatLeadMode {
    /// Show full subtitles on every pass.
    #[default]
    ShowAll,
    /// Hide subtitles for the leading half of each sentence, then reveal.
    BlindFirst,
    /// Show only the translation (e.g. Chinese) for the leading half, then
    /// reveal English + translation.
    ChineseFirst,
}

impl RepeatLeadMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "show_all" | "show" => Some(Self::ShowAll),
            "blind_first" | "blind" => Some(Self::BlindFirst),
            "zh_first" | "chinese_first" => Some(Self::ChineseFirst),
            _ => None,
        }
    }

    pub fn serialize(self) -> &'static str {
        match self {
            Self::ShowAll => "show_all",
            Self::BlindFirst => "blind_first",
            Self::ChineseFirst => "zh_first",
        }
    }

    /// Resolve the active lead mode for a finite pass count. When the user has
    /// not chosen an explicit mode yet, video keeps its historical default
    /// (4/6 passes lead with blind listening; 3/5 show all), while audio
    /// defaults to `ShowAll`.
    pub fn effective(total: u32, configured: Option<Self>, legacy_blind_4_6: bool) -> Self {
        if let Some(mode) = configured {
            return mode;
        }
        if legacy_blind_4_6 && blind_plays(total) > 0 {
            Self::BlindFirst
        } else {
            Self::ShowAll
        }
    }
}

/// Number of leading passes that mask English under `mode` for `total` passes.
/// Returns 0 for single-pass or `ShowAll`.
pub fn lead_plays(total: u32, mode: RepeatLeadMode) -> u32 {
    match mode {
        RepeatLeadMode::ShowAll => 0,
        RepeatLeadMode::BlindFirst | RepeatLeadMode::ChineseFirst => {
            if total <= 1 {
                0
            } else {
                total / 2
            }
        }
    }
}

/// Active display phase for a finite multi-pass sentence repetition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RepeatPhase {
    #[default]
    Normal,
    LeadBlind {
        current: u32,
        lead: u32,
    },
    LeadChinese {
        current: u32,
        lead: u32,
    },
    Reveal {
        current: u32,
        total: u32,
        mode: RepeatLeadMode,
    },
}

impl RepeatPhase {
    pub fn is_blind(self) -> bool {
        matches!(self, Self::LeadBlind { .. })
    }

    pub fn is_chinese_only(self) -> bool {
        matches!(self, Self::LeadChinese { .. })
    }

    pub fn masks_english(self) -> bool {
        matches!(self, Self::LeadBlind { .. } | Self::LeadChinese { .. })
    }
}

/// Compute the subtitle display phase for a finite repetition session.
///
/// When `current_play` is `None` (fresh sentence request whose first player
/// snapshot has not arrived yet), leading modes mask pass `1` immediately so
/// English never flashes for one frame between sentences.
pub fn repeat_phase(
    total: u32,
    current_play: Option<u32>,
    finished: bool,
    mode: RepeatLeadMode,
) -> RepeatPhase {
    let lead = lead_plays(total, mode);
    if lead == 0 || finished {
        return RepeatPhase::Normal;
    }
    let play = current_play.unwrap_or(1).max(1);
    if play <= lead {
        match mode {
            RepeatLeadMode::ShowAll => RepeatPhase::Normal,
            RepeatLeadMode::BlindFirst => RepeatPhase::LeadBlind {
                current: play,
                lead,
            },
            RepeatLeadMode::ChineseFirst => RepeatPhase::LeadChinese {
                current: play,
                lead,
            },
        }
    } else {
        RepeatPhase::Reveal {
            current: play.min(total),
            total,
            mode,
        }
    }
}

/// Text shown in a video caption overlay during a masked leading phase.
/// Returns `None` outside masked phases so normal bilingual captions render.
pub fn lead_caption_hint(cue: Option<&Cue>, phase: RepeatPhase, zh: bool) -> Option<String> {
    match phase {
        RepeatPhase::LeadBlind { current, lead } => Some(if zh {
            format!("盲听 {current}/{lead}")
        } else {
            format!("Escucha sin subtítulos {current}/{lead}")
        }),
        RepeatPhase::LeadChinese { current, lead } => {
            let translation = cue
                .map(crate::blind_listening::translation_hint)
                .unwrap_or_default();
            if !translation.trim().is_empty() {
                Some(translation)
            } else if zh {
                Some(format!("先中后英 {current}/{lead} · 本句暂无中文"))
            } else {
                Some(format!(
                    "Traducción primero {current}/{lead} · Sin traducción"
                ))
            }
        }
        RepeatPhase::Normal | RepeatPhase::Reveal { .. } => None,
    }
}

/// Whether selecting this video loop mode must leave per-sentence repetition.
///
/// Single-track (`1`) and A–B (`2`) looping own the playback range, so they are
/// mutually exclusive with sentence repeat. Turning looping off (`0`) only
/// clears the loop range, and toggling auto-next does not change the range at
/// all, so neither may discard an active sentence-repeat mode.
pub fn loop_mode_clears_sentence(mode: usize) -> bool {
    matches!(mode, 1 | 2)
}

/// Whether a freshly finished download without subtitles should end the
/// current sentence-repeat practice and fall back to normal playback.
///
/// Only a first-time standalone download keeps that historical behaviour. A
/// Bilibili part switch or an automatic next-part/next-video step runs inside a
/// series, where the next file may not have generated subtitles yet; clearing
/// the mode there silently turns "three plays per sentence" into normal
/// playback. Those paths keep the mode and wait for subtitles instead.
pub fn fresh_download_without_subtitles_clears(
    fresh_download: bool,
    in_series: bool,
    has_subtitles: bool,
    sentence_repeat: Option<u32>,
) -> bool {
    fresh_download && !in_series && !has_subtitles && sentence_repeat.is_some()
}

/// Whether enabling "auto next" should immediately continue a video whose last
/// sentence already finished all its repetitions.
///
/// `poll` stops reporting transitions once the session is completed, so without
/// this jump the first later play would hit
/// `clear_finished_video_sentence_repeat()` and discard the mode.
pub fn auto_next_continues_finished_sentence(
    enabled: bool,
    page_is_video: bool,
    sentence_completed: bool,
) -> bool {
    enabled && page_is_video && sentence_completed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Unchanged,
    Advanced,
    Completed,
}

/// A small tail after the subtitle timestamp so final consonants such as the
/// English plural "s" are not cut off. It is clamped before the next cue.
pub const END_PADDING: f64 = 0.35;
const END_GAP: f64 = 0.03;

fn time_range(cue: &Cue, duration: f64) -> Option<(f64, f64)> {
    let end = cue.end.min(duration);
    (duration.is_finite()
        && duration > 0.
        && cue.start.is_finite()
        && cue.end.is_finite()
        && cue.start >= 0.
        && end > cue.start)
        .then_some((cue.start, end))
}

fn range(cue: &Cue, duration: f64) -> Option<(f64, f64)> {
    (!is_non_speech_cue(&cue.text))
        .then(|| time_range(cue, duration))
        .flatten()
}

/// Playback range: the subtitle interval plus a quiet tail, bounded by the
/// next timed cue so one sentence does not swallow the start of the next cue
/// (including trailing sound effects such as bell chimes).
fn playback_range(cues: &[Cue], index: usize, duration: f64, padding: f64) -> Option<(f64, f64)> {
    let cue = cues.get(index)?;
    let (start, cue_end) = range(cue, duration)?;
    let next_start = cues[index + 1..]
        .iter()
        .filter_map(|cue| time_range(cue, duration).map(|(start, _)| start))
        .find(|next| *next > start);
    let mut end = (cue_end + padding.clamp(0.2, 0.65)).min(duration);
    if let Some(next) = next_start {
        end = end.min(next - END_GAP);
    }
    end = end.max(cue_end);
    Some((start, end))
}

/// Playback end of the final meaningful spoken cue.
///
/// A subtitle track may finish with non-speech prompts such as `(bell chimes)`,
/// may already have those prompts filtered out, or may simply end while the
/// media keeps a chime/blank tail. All three cases must follow the final spoken
/// sentence instead of waiting for the media EOF. `None` means there is no
/// timed spoken cue at all (empty, all-prompt or invalid duration), so natural
/// EOF stays in charge.
pub fn spoken_tail_end(cues: &[Cue], duration: f64, padding: f64) -> Option<f64> {
    let last_spoken = cues
        .iter()
        .rposition(|cue| range(cue, duration).is_some())?;
    playback_range(cues, last_spoken, duration, padding).map(|(_, end)| end)
}

/// Whether the current video's learning content has finished. A trailing
/// non-speech prompt or an uncaptioned chime/blank tail must not defer this
/// until the media EOF, while a paused player never auto-advances on its own.
pub fn content_finished(
    cues: &[Cue],
    position: f64,
    duration: f64,
    padding: f64,
    paused: bool,
    eof: bool,
) -> bool {
    eof || (!paused
        && position.is_finite()
        && spoken_tail_end(cues, duration, padding).is_some_and(|end| position >= end))
}

/// Move relative to the current subtitle; in a gap, choose the nearest cue in
/// the requested direction. No fixed time threshold may skip a short sentence.
pub fn adjacent(cues: &[Cue], position: f64, next: bool, duration: f64) -> Option<usize> {
    if !position.is_finite() || position < 0. {
        return None;
    }
    let current = cues.iter().rposition(|cue| {
        range(cue, duration).is_some_and(|(start, end)| position >= start && position < end)
    });
    if let Some(index) = current {
        if next {
            ((index + 1)..cues.len()).find(|&i| range(&cues[i], duration).is_some())
        } else {
            (0..index)
                .rev()
                .find(|&i| range(&cues[i], duration).is_some())
        }
    } else if next {
        cues.iter()
            .position(|cue| range(cue, duration).is_some_and(|(start, _)| start > position))
    } else {
        cues.iter()
            .rposition(|cue| range(cue, duration).is_some_and(|(start, _)| start <= position))
    }
}

pub fn first(cues: &[Cue], duration: f64) -> Option<usize> {
    cues.iter().position(|cue| range(cue, duration).is_some())
}

/// Timeline selection snaps to its cue; a gap chooses the next valid cue,
/// with the final valid cue used beyond the subtitle tail.
pub fn at_or_next(cues: &[Cue], position: f64, duration: f64) -> Option<usize> {
    if !position.is_finite() || position < 0. {
        return None;
    }
    cues.iter()
        .rposition(|cue| {
            range(cue, duration).is_some_and(|(start, end)| position >= start && position < end)
        })
        .or_else(|| adjacent(cues, position, true, duration))
        .or_else(|| adjacent(cues, position, false, duration))
}

impl Session {
    /// Whether the final sentence has finished all its repetitions.
    pub fn is_completed(&self) -> bool {
        self.completed
    }

    pub fn start(
        player: &Player,
        path: &Path,
        cues: &[Cue],
        index: usize,
        total: Option<u32>,
        duration: f64,
    ) -> Result<Self> {
        Self::start_inner(player, path, cues, index, total, duration, false, 0.)
    }

    /// Video sentence playback uses a short quiet tail so final consonants are
    /// not clipped. Audio keeps the exact subtitle bounds.
    pub fn start_padded(
        player: &Player,
        path: &Path,
        cues: &[Cue],
        index: usize,
        total: Option<u32>,
        duration: f64,
        padding: f64,
    ) -> Result<Self> {
        Self::start_inner(
            player,
            path,
            cues,
            index,
            total,
            duration,
            true,
            padding.clamp(0.2, 0.65),
        )
    }

    #[allow(clippy::too_many_arguments)] // internal constructor: one call site per playback mode
    fn start_inner(
        player: &Player,
        path: &Path,
        cues: &[Cue],
        index: usize,
        total: Option<u32>,
        duration: f64,
        pad_end: bool,
        padding: f64,
    ) -> Result<Self> {
        if cues
            .get(index)
            .is_some_and(|cue| is_non_speech_cue(&cue.text))
        {
            anyhow::bail!("本句为非人声提示，不参与复读");
        }
        let range =
            Self::range_for(cues, index, duration, pad_end, padding).context("本句字幕时间无效")?;
        let request_id = player.repeat_sentence(path, range.0, range.1, total)?;
        Ok(Self {
            index,
            total,
            range,
            request_id,
            completed: false,
            pad_end,
            padding,
        })
    }

    fn range_for(
        cues: &[Cue],
        index: usize,
        duration: f64,
        pad_end: bool,
        padding: f64,
    ) -> Option<(f64, f64)> {
        if pad_end {
            playback_range(cues, index, duration, padding)
        } else {
            cues.get(index).and_then(|cue| range(cue, duration))
        }
    }

    pub fn neighbor(&self, cues: &[Cue], next: bool, duration: f64) -> Option<usize> {
        if next {
            ((self.index + 1)..cues.len()).find(|&i| range(&cues[i], duration).is_some())
        } else {
            (0..self.index.min(cues.len()))
                .rev()
                .find(|&i| range(&cues[i], duration).is_some())
        }
    }

    /// Move inside this request without changing its sentence or play count.
    pub fn seek(
        &self,
        player: &Player,
        path: &Path,
        cues: &[Cue],
        position: f64,
        duration: f64,
    ) -> Result<()> {
        ensure!(
            Self::range_for(cues, self.index, duration, self.pad_end, self.padding).is_some_and(
                |(a, b)| { (a - self.range.0).abs() < 0.001 && (b - self.range.1).abs() < 0.001 }
            ),
            "字幕时间轴已更新，请重新选择重复句"
        );
        player.seek_sentence_repeat(path, self.request_id, position)
    }

    /// Relative to the selected subtitle, even while a new player request is pending.
    pub fn step(
        &mut self,
        player: &Player,
        path: &Path,
        cues: &[Cue],
        next: bool,
        duration: f64,
    ) -> Result<bool> {
        let Some(index) = self.neighbor(cues, next, duration) else {
            return Ok(false);
        };
        *self = Self::start_inner(
            player,
            path,
            cues,
            index,
            self.total,
            duration,
            self.pad_end,
            self.padding,
        )?;
        Ok(true)
    }

    pub fn poll(
        &mut self,
        player: &Player,
        path: &Path,
        cues: &[Cue],
        snapshot: &Playback,
    ) -> Result<Transition> {
        let current = Self::range_for(
            cues,
            self.index,
            snapshot.duration,
            self.pad_end,
            self.padding,
        );
        ensure!(
            current.is_some_and(
                |(a, b)| (a - self.range.0).abs() <= 0.001 && (b - self.range.1).abs() <= 0.001
            ),
            "字幕时间轴已更新，已停止旧句重复"
        );
        let Some(total) = self.total.filter(|_| !self.completed) else {
            return Ok(Transition::Unchanged);
        };
        let finished = crate::video_progress::same_media_path(Path::new(&snapshot.path), path)
            && snapshot.sentence_repeat.as_ref().is_some_and(|r| {
                r.request_id == self.request_id && r.finished && r.total_plays == Some(total)
            });
        if !finished {
            return Ok(Transition::Unchanged);
        }
        if self.step(player, path, cues, true, snapshot.duration)? {
            Ok(Transition::Advanced)
        } else {
            self.completed = true;
            Ok(Transition::Completed)
        }
    }
}
