//! Audio sense-group storage, validation and bounded five-to-fifteen second planning.
use crate::{data::Library, process::Cancel, subtitles::Cue};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const SCHEMA_VERSION: u32 = 1;
pub const ALGORITHM_VERSION: u32 = 1;
pub const PROMPT_VERSION: u32 = 1;
pub const SEGMENT_MIN_MS: u64 = 5_000;
pub const SEGMENT_MAX_MS: u64 = 15_000;
pub const TARGET_SEGMENT_MS: i64 = 9_000;
pub const MAX_DURATION_MS: u64 = 60 * 60 * 1000;
pub const MAX_SEGMENTS: usize = 720;
pub const MAX_PAYLOAD_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_WAV_BYTES: usize = 3 * 1024 * 1024;
pub const MAX_REQUEST_BYTES: usize = 5 * 1024 * 1024;
pub const WINDOW_CORE_MS: u64 = 60_000;
pub const WINDOW_CONTEXT_MS: u64 = 10_000;
pub const MAX_REQUESTS: u32 = 180;
pub const MAX_WALL_MS: u64 = 45 * 60 * 1000;
const REGION_BUFFER_MS: u64 = 250;
const MIN_SKIP_GAP_MS: u64 = 15_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    NativeAudio,
    TimedCues,
}
impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NativeAudio => "native_audio",
            Self::TimedCues => "timed_cues",
        }
    }
    pub fn from_db(value: &str) -> Option<Self> {
        match value {
            "native_audio" => Some(Self::NativeAudio),
            "timed_cues" => Some(Self::TimedCues),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    Anchored,
    Estimated,
    Approximate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakStrength {
    None,
    Strong,
    Weak,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub alignment: Alignment,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkippedRange {
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SenseGroupSetV1 {
    pub segments: Vec<Segment>,
    pub skipped: Vec<SkippedRange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    Stop,
    Loop,
    Advance,
}
impl Policy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Loop => "loop",
            Self::Advance => "advance",
        }
    }
    pub fn from_db(value: &str) -> Option<Self> {
        match value {
            "stop" => Some(Self::Stop),
            "loop" => Some(Self::Loop),
            "advance" => Some(Self::Advance),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedSet {
    pub audio_id: String,
    pub revision: String,
    pub schema_version: u32,
    pub algorithm_version: u32,
    pub prompt_version: u32,
    pub media_sha256: String,
    pub duration_ms: u64,
    pub original_cue_sha256: Option<String>,
    pub source: Source,
    pub provider_label: String,
    pub model: String,
    pub created_at_ms: i64,
    pub payload: SenseGroupSetV1,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum SetLoad {
    None,
    Ready(SavedSet),
    Incompatible,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub audio_id: String,
    pub revision: String,
    pub segment_index: usize,
    pub position_ms: u64,
    pub policy: Policy,
    pub updated_at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobMarker {
    pub audio_id: String,
    pub job_token: String,
    pub state: JobState,
    pub started_at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub len: u64,
    pub mtime_ns: i128,
}

#[derive(Clone, Debug)]
pub struct CommitSpec {
    pub audio_id: String,
    pub job_token: String,
    pub source: Source,
    pub media_sha256: String,
    pub duration_ms: u64,
    pub original_cue_sha256: Option<String>,
    pub provider_label: String,
    pub model: String,
    pub payload: SenseGroupSetV1,
    pub media_path: PathBuf,
    pub media_stamp: FileStamp,
    pub subtitle_path: Option<PathBuf>,
    pub subtitle_stamp: Option<FileStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimedCue {
    pub id: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeUnit {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub break_after: BreakStrength,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    TooShort,
    TooLong,
    NoSpeech,
    NoSourceCues,
    NoBreaks,
    NoAlignment,
    InvalidDuration,
}
impl PlanError {
    pub fn message(self) -> &'static str {
        match self {
            Self::TooShort => "音频不到 5 秒，可继续整篇播放。",
            Self::TooLong => "音频超过 60 分钟，请选择较短的音频。",
            Self::NoSpeech => "未找到可用于分段的语音。",
            Self::NoSourceCues => "需要带时间戳的原文字幕。",
            Self::NoBreaks => "未获得可对齐的分段结果。",
            Self::NoAlignment => "无法读取音频或对齐原始时间轴。",
            Self::InvalidDuration => "无法读取音频或对齐原始时间轴。",
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn file_stamp(path: &Path) -> Result<FileStamp> {
    let meta = fs::metadata(path).with_context(|| format!("无法读取文件：{}", path.display()))?;
    ensure!(meta.is_file(), "不是可读取的文件：{}", path.display());
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    Ok(FileStamp {
        len: meta.len(),
        mtime_ns,
    })
}

pub fn sha256_file(path: &Path) -> Result<(String, FileStamp)> {
    let stamp = file_stamp(path)?;
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok((hex::encode(hasher.finalize()), stamp))
}

pub fn sha256_text(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

/// Normalize text for hashing so translation-only edits never invalidate a set.
fn normalize_ws(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Conservative cross-window matching key: compatibility-width folding,
/// Unicode lowercase, whitespace and common punctuation removal.
pub fn folded_text(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        let ch = if ('\u{FF01}'..='\u{FF5E}').contains(&ch) {
            char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
        } else {
            ch
        };
        for lower in ch.to_lowercase() {
            if lower.is_whitespace()
                || matches!(
                    lower,
                    '.' | ','
                        | '!'
                        | '?'
                        | ';'
                        | ':'
                        | '-'
                        | '_'
                        | '"'
                        | '\''
                        | '`'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '，'
                        | '。'
                        | '！'
                        | '？'
                        | '；'
                        | '：'
                        | '、'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '（'
                        | '）'
                        | '《'
                        | '》'
                )
            {
                continue;
            }
            out.push(lower);
        }
    }
    out
}

fn contains_cjk(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af))
}

/// Conservative original-language extraction. Reliable track metadata wins;
/// unmarked pure Chinese material remains usable; only likely translation
/// lines are stripped from a bilingual cue.
pub fn original_cue_text(cue: &Cue) -> String {
    if let Some(track) = cue.track {
        return normalize_ws(
            &cue.text
                .lines()
                .take(track.source_lines)
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    let lines = cue
        .text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return String::new();
    }
    let without_cjk: Vec<&str> = lines.iter().copied().filter(|l| !contains_cjk(l)).collect();
    if without_cjk.is_empty() || without_cjk.len() == lines.len() {
        normalize_ws(&lines.join(" "))
    } else if without_cjk.iter().all(|l| l.len() >= 2) {
        // Bilingual unmarked cue: non-Chinese line(s) are the likely source.
        normalize_ws(&without_cjk.join(" "))
    } else {
        normalize_ws(&lines.join(" "))
    }
}

pub fn cues_sha256(cues: &[Cue]) -> String {
    let mut items: Vec<(u64, u64, String)> = cues
        .iter()
        .filter_map(|cue| {
            let original = original_cue_text(cue);
            if original.is_empty()
                || !cue.start.is_finite()
                || !cue.end.is_finite()
                || cue.start < 0.
                || cue.end <= cue.start
            {
                return None;
            }
            Some((
                (cue.start * 1000.).round() as u64,
                (cue.end * 1000.).round() as u64,
                original,
            ))
        })
        .collect();
    items.sort();
    let value = serde_json::to_string(&items).unwrap_or_default();
    sha256_text(&value)
}

pub fn prepare_timed_cues(cues: &[Cue], duration_ms: u64) -> Vec<TimedCue> {
    let mut prepared = Vec::new();
    for (index, cue) in cues.iter().enumerate() {
        let original = original_cue_text(cue);
        if original.is_empty() || crate::subtitles::is_non_speech_cue(&original) {
            continue;
        }
        if !cue.start.is_finite() || !cue.end.is_finite() || cue.start < 0. || cue.end <= cue.start
        {
            continue;
        }
        let start_ms = (cue.start * 1000.).round().max(0.) as u64;
        let end_ms = (cue.end * 1000.).round().max(0.) as u64;
        let end_ms = end_ms.min(duration_ms);
        if end_ms <= start_ms || start_ms >= duration_ms {
            continue;
        }
        prepared.push(TimedCue {
            id: index as u32,
            start_ms,
            end_ms,
            text: original,
        });
    }
    prepared.sort_by_key(|c| (c.start_ms, c.end_ms, c.id));
    prepared
}

pub fn validate_payload(payload: &SenseGroupSetV1, duration_ms: u64) -> Result<()> {
    ensure!(duration_ms > 0, "音频时长无效");
    ensure!(!payload.segments.is_empty(), "意群结果为空");
    ensure!(payload.segments.len() <= MAX_SEGMENTS, "意群数量超出上限");
    // Intervals must partition [0, duration_ms] exactly with skipped ranges.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Segment(usize),
        Skipped,
    }
    let mut events: Vec<(u64, u64, Kind)> =
        Vec::with_capacity(payload.segments.len() + payload.skipped.len());
    for (i, seg) in payload.segments.iter().enumerate() {
        ensure!(seg.end_ms > seg.start_ms, "段结束时间无效");
        ensure!(seg.end_ms <= duration_ms, "段超出音频时长");
        let len = seg.end_ms - seg.start_ms;
        ensure!(
            (SEGMENT_MIN_MS..=SEGMENT_MAX_MS).contains(&len),
            "段时长不在 5–15 秒范围"
        );
        ensure!(seg.text.chars().count() <= 20_000, "段文本过长");
        events.push((seg.start_ms, seg.end_ms, Kind::Segment(i)));
    }
    for item in &payload.skipped {
        ensure!(item.end_ms > item.start_ms, "跳过区间无效");
        ensure!(item.end_ms <= duration_ms, "跳过区间超出音频时长");
        events.push((item.start_ms, item.end_ms, Kind::Skipped));
    }
    events.sort_by_key(|(start, _, _)| *start);
    let mut cursor = 0u64;
    for (start, end, kind) in events {
        ensure!(start == cursor, "意群结果存在空隙或重叠");
        ensure!(end > start, "意群区间无效");
        cursor = end;
        let _ = kind;
    }
    ensure!(cursor == duration_ms, "意群结果未覆盖完整音频");
    ensure!(
        payload
            .segments
            .iter()
            .any(|seg| !seg.text.trim().is_empty()),
        "意群结果缺少原文"
    );
    let json = serde_json::to_vec(payload)?;
    ensure!(json.len() <= MAX_PAYLOAD_BYTES, "意群结果超出存储上限");
    Ok(())
}

pub fn relocate_progress(payload: &SenseGroupSetV1, old_position_ms: u64) -> (usize, u64) {
    if let Some((index, seg)) = payload
        .segments
        .iter()
        .enumerate()
        .find(|(_, seg)| old_position_ms >= seg.start_ms && old_position_ms < seg.end_ms)
    {
        let pos = old_position_ms.clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
        return (index, pos);
    }
    if let Some((index, seg)) = payload
        .segments
        .iter()
        .enumerate()
        .find(|(_, seg)| old_position_ms < seg.start_ms)
    {
        return (index, seg.start_ms);
    }
    if let Some((index, seg)) = payload.segments.iter().enumerate().next_back() {
        let pos = old_position_ms.clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
        return (index, pos);
    }
    (0, 0)
}

pub fn probe_duration_ms(path: &Path, cancel: &Cancel) -> Result<u64> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let probe = crate::process::tool("ffprobe")?;
    let args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-show_entries".to_string(),
        "format=duration".to_string(),
        "-of".to_string(),
        "default=noprint_wrappers=1:nokey=1".to_string(),
        path.to_string_lossy().into_owned(),
    ];
    let out = crate::process::run(&probe, &args, cancel, Duration::from_secs(20))?;
    let seconds: f64 = out.trim().parse().context("无法读取音频时长")?;
    ensure!(seconds.is_finite() && seconds > 0., "无法读取音频时长");
    Ok((seconds * 1000.).round() as u64)
}

pub struct ExtractedWav {
    pub bytes: Vec<u8>,
    pub sample_ms: u64,
}

fn wav_info(bytes: &[u8]) -> Result<(u16, u16, u32, u16, usize)> {
    ensure!(bytes.len() >= 44, "音频窗口缺少 WAV 数据");
    ensure!(
        &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
        "音频窗口不是 WAV"
    );
    let mut cursor = 12usize;
    let mut format = None;
    let mut data_len = None;
    while cursor + 8 <= bytes.len() {
        let id = &bytes[cursor..cursor + 4];
        let size = u32::from_le_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap()) as usize;
        let body = cursor + 8;
        if id == b"fmt " {
            ensure!(size >= 16 && body + size <= bytes.len(), "WAV 格式块无效");
            let audio_format = u16::from_le_bytes(bytes[body..body + 2].try_into().unwrap());
            let channels = u16::from_le_bytes(bytes[body + 2..body + 4].try_into().unwrap());
            let rate = u32::from_le_bytes(bytes[body + 4..body + 8].try_into().unwrap());
            let bits = u16::from_le_bytes(bytes[body + 14..body + 16].try_into().unwrap());
            format = Some((audio_format, channels, rate, bits));
        } else if id == b"data" {
            let available = bytes.len().saturating_sub(body);
            if size == 0 || size == u32::MAX as usize {
                // Streaming WAV output from FFmpeg pipes cannot backfill the
                // RIFF data length; trust the bounded pipe capture instead.
                data_len = Some(available);
            } else {
                ensure!(body + size <= bytes.len(), "WAV 音频数据不完整");
                data_len = Some(size);
            }
            break;
        }
        cursor = body + size + (size & 1);
    }
    let (audio_format, channels, rate, bits) = format.context("WAV 缺少格式块")?;
    let data_len = data_len.context("WAV 缺少音频数据")?;
    Ok((audio_format, channels, rate, bits, data_len))
}

/// Decode one bounded window through FFmpeg and verify the actual sample count.
pub fn extract_wav_window(
    path: &Path,
    start_ms: u64,
    end_ms: u64,
    cancel: &Cancel,
) -> Result<ExtractedWav> {
    ensure!(end_ms > start_ms, "音频窗口时间无效");
    let requested_ms = end_ms - start_ms;
    ensure!(
        requested_ms <= WINDOW_CORE_MS + WINDOW_CONTEXT_MS * 2,
        "音频窗口过长"
    );
    ensure!(!cancel.load(Ordering::SeqCst), "已取消");
    let ffmpeg = crate::process::tool("ffmpeg")?;
    let args = vec![
        "-v".into(),
        "error".into(),
        "-nostdin".into(),
        "-ss".into(),
        format!("{:.3}", start_ms as f64 / 1000.),
        "-i".into(),
        path.to_string_lossy().into_owned(),
        "-t".into(),
        format!("{:.3}", requested_ms as f64 / 1000.),
        "-vn".into(),
        "-ac".into(),
        "1".into(),
        "-ar".into(),
        "16000".into(),
        "-acodec".into(),
        "pcm_s16le".into(),
        "-f".into(),
        "wav".into(),
        "pipe:1".into(),
    ];
    let bytes = crate::process::run_bytes(&ffmpeg, &args, cancel, Duration::from_secs(60))
        .context("FFmpeg 读取音频失败")?;
    ensure!(bytes.len() <= MAX_WAV_BYTES, "音频窗口超出请求上限");
    let (fmt, channels, rate, bits, data_len) = wav_info(&bytes)?;
    ensure!(
        fmt == 1 && channels == 1 && rate == 16_000 && bits == 16,
        "音频窗口不是 16 kHz 单声道 PCM"
    );
    let sample_ms = (data_len as u64 * 1000) / 32_000;
    ensure!(
        (sample_ms as i128 - requested_ms as i128).abs() <= 250,
        "音频解码时长与时间轴不一致"
    );
    Ok(ExtractedWav { bytes, sample_ms })
}

// ---------------------------------------------------------------------------
// SQLite persistence
// ---------------------------------------------------------------------------

pub fn recover_interrupted_jobs_conn(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE audio_sense_group_jobs SET state='interrupted' WHERE state='running'",
        [],
    )?;
    Ok(())
}

pub fn load_set(lib: &Library, audio_id: &str) -> Result<SetLoad> {
    if audio_id.is_empty() {
        return Ok(SetLoad::None);
    }
    let db = lib.db()?;
    let row = db
        .query_row(
            "SELECT revision,schema_version,algorithm_version,prompt_version,media_sha256,duration_ms,original_cue_sha256,source,provider_label,model,created_at_ms,payload_json
             FROM audio_sense_group_sets WHERE audio_id=?",
            [audio_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, String>(11)?,
                ))
            },
        )
        .optional()?;
    let Some((
        revision,
        schema_version,
        algorithm_version,
        prompt_version,
        media_sha256,
        duration_ms,
        original_cue_sha256,
        source,
        provider_label,
        model,
        created_at_ms,
        payload_json,
    )) = row
    else {
        return Ok(SetLoad::None);
    };
    if schema_version != SCHEMA_VERSION as i64 {
        return Ok(SetLoad::Incompatible);
    }
    if payload_json.len() > MAX_PAYLOAD_BYTES || duration_ms <= 0 {
        return Ok(SetLoad::Incompatible);
    }
    let payload: SenseGroupSetV1 = match serde_json::from_str(&payload_json) {
        Ok(payload) => payload,
        Err(_) => return Ok(SetLoad::Incompatible),
    };
    if validate_payload(&payload, duration_ms as u64).is_err() {
        return Ok(SetLoad::Incompatible);
    }
    let Some(source) = Source::from_db(&source) else {
        return Ok(SetLoad::Incompatible);
    };
    Ok(SetLoad::Ready(SavedSet {
        audio_id: audio_id.to_string(),
        revision,
        schema_version: schema_version as u32,
        algorithm_version: algorithm_version as u32,
        prompt_version: prompt_version as u32,
        media_sha256,
        duration_ms: duration_ms as u64,
        original_cue_sha256,
        source,
        provider_label,
        model,
        created_at_ms,
        payload,
    }))
}

pub fn load_progress(lib: &Library, audio_id: &str, revision: &str) -> Result<Option<Progress>> {
    let db = lib.db()?;
    let row = db
        .query_row(
            "SELECT audio_id,revision,segment_index,position_ms,policy,updated_at_ms
             FROM audio_sense_group_progress WHERE audio_id=? AND revision=?",
            params![audio_id, revision],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((audio_id, revision, segment_index, position_ms, policy, updated_at_ms)) = row else {
        return Ok(None);
    };
    let Some(policy) = Policy::from_db(&policy) else {
        return Ok(None);
    };
    if segment_index < 0 || position_ms < 0 {
        return Ok(None);
    }
    Ok(Some(Progress {
        audio_id,
        revision,
        segment_index: segment_index as usize,
        position_ms: position_ms as u64,
        policy,
        updated_at_ms,
    }))
}

pub fn save_progress(
    lib: &Library,
    audio_id: &str,
    revision: &str,
    segment_index: usize,
    position_ms: u64,
    policy: Policy,
) -> Result<bool> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some((payload_json, duration_ms)) = tx
        .query_row(
            "SELECT payload_json,duration_ms FROM audio_sense_group_sets WHERE audio_id=? AND revision=?",
            params![audio_id, revision],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?
    else {
        return Ok(false);
    };
    let payload: SenseGroupSetV1 = match serde_json::from_str(&payload_json) {
        Ok(payload) => payload,
        Err(_) => return Ok(false),
    };
    if validate_payload(&payload, duration_ms.max(0) as u64).is_err() {
        return Ok(false);
    }
    let Some(seg) = payload.segments.get(segment_index) else {
        return Ok(false);
    };
    let position_ms = position_ms.clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
    tx.execute(
        "INSERT INTO audio_sense_group_progress(audio_id,revision,segment_index,position_ms,policy,updated_at_ms)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(audio_id) DO UPDATE SET revision=excluded.revision,segment_index=excluded.segment_index,position_ms=excluded.position_ms,policy=excluded.policy,updated_at_ms=excluded.updated_at_ms",
        params![
            audio_id,
            revision,
            segment_index as i64,
            position_ms as i64,
            policy.as_str(),
            now_ms()
        ],
    )?;
    tx.commit()?;
    Ok(true)
}

pub fn create_job(lib: &Library, audio_id: &str, token: &str) -> Result<()> {
    ensure!(
        !audio_id.is_empty() && !token.is_empty(),
        "意群任务参数无效"
    );
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM listening_audios WHERE id=?",
            [audio_id],
            |row| row.get(0),
        )
        .optional()?;
    ensure!(exists.is_some(), "音频已不存在");
    tx.execute(
        "INSERT INTO audio_sense_group_jobs(audio_id,job_token,state,started_at_ms)
         VALUES(?1,?2,'running',?3)
         ON CONFLICT(audio_id) DO UPDATE SET job_token=excluded.job_token,state='running',started_at_ms=excluded.started_at_ms",
        params![audio_id, token, now_ms()],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn delete_job(lib: &Library, audio_id: &str, token: &str) -> Result<()> {
    let db = lib.db()?;
    db.execute(
        "DELETE FROM audio_sense_group_jobs WHERE audio_id=? AND job_token=?",
        params![audio_id, token],
    )?;
    Ok(())
}

pub fn mark_job_interrupted(lib: &Library, audio_id: &str, token: &str) -> Result<()> {
    let db = lib.db()?;
    db.execute(
        "UPDATE audio_sense_group_jobs SET state='interrupted' WHERE audio_id=? AND job_token=? AND state='running'",
        params![audio_id, token],
    )?;
    Ok(())
}

pub fn load_job(lib: &Library, audio_id: &str) -> Result<Option<JobMarker>> {
    if audio_id.is_empty() {
        return Ok(None);
    }
    let db = lib.db()?;
    let row = db
        .query_row(
            "SELECT audio_id,job_token,state,started_at_ms FROM audio_sense_group_jobs WHERE audio_id=?",
            [audio_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((audio_id, job_token, state, started_at_ms)) = row else {
        return Ok(None);
    };
    let state = match state.as_str() {
        "running" => JobState::Running,
        "interrupted" => JobState::Interrupted,
        _ => return Ok(None),
    };
    Ok(Some(JobMarker {
        audio_id,
        job_token,
        state,
        started_at_ms,
    }))
}

pub fn delete_set(lib: &Library, audio_id: &str) -> Result<()> {
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM audio_sense_group_progress WHERE audio_id=?",
        [audio_id],
    )?;
    tx.execute(
        "DELETE FROM audio_sense_group_sets WHERE audio_id=?",
        [audio_id],
    )?;
    tx.execute(
        "DELETE FROM audio_sense_group_jobs WHERE audio_id=? AND state!='running'",
        [audio_id],
    )?;
    tx.commit()?;
    Ok(())
}

fn canonical_equivalent(left: &Path, right: &Path) -> Result<bool> {
    if left == right {
        return Ok(true);
    }
    let (l, r) = (fs::canonicalize(left), fs::canonicalize(right));
    Ok(matches!((l, r), (Ok(l), Ok(r)) if l == r))
}

pub fn commit_set(lib: &Library, spec: &CommitSpec) -> Result<SavedSet> {
    validate_payload(&spec.payload, spec.duration_ms)?;
    let payload_json = serde_json::to_string(&spec.payload)?;
    ensure!(
        payload_json.len() <= MAX_PAYLOAD_BYTES,
        "意群结果超出存储上限"
    );
    ensure!(
        spec.media_sha256.len() == 64 && spec.media_sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "媒体摘要无效"
    );
    let mut db = lib.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let job: Option<(String, String)> = tx
        .query_row(
            "SELECT job_token,state FROM audio_sense_group_jobs WHERE audio_id=?",
            [&spec.audio_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((token, state)) = job else {
        anyhow::bail!("意群任务已失效，请重新生成");
    };
    ensure!(
        token == spec.job_token && state == "running",
        "意群任务已失效，请重新生成"
    );
    let audio: Option<(String, String)> = tx
        .query_row(
            "SELECT audio_uri,subtitle_uri FROM listening_audios WHERE id=?",
            [&spec.audio_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((audio_uri, subtitle_uri)) = audio else {
        anyhow::bail!("音频已删除");
    };
    let current_media = PathBuf::from(&audio_uri);
    ensure!(
        !audio_uri.is_empty() && canonical_equivalent(&spec.media_path, &current_media)?,
        "音频文件已变更，请重新生成"
    );
    let stamp = file_stamp(&current_media).context("音频文件已变更，请重新生成")?;
    ensure!(stamp == spec.media_stamp, "音频文件已变更，请重新生成");
    if spec.source == Source::TimedCues || spec.original_cue_sha256.is_some() {
        ensure!(!subtitle_uri.is_empty(), "原文字幕已变更，请重新生成");
        let expected_path = spec
            .subtitle_path
            .as_ref()
            .context("原文字幕已变更，请重新生成")?;
        ensure!(
            canonical_equivalent(expected_path, Path::new(&subtitle_uri))?,
            "原文字幕已变更，请重新生成"
        );
        // Validate the original-language digest rather than the raw file
        // stamp: translation-only edits change the SRT bytes but must remain
        // usable with the already-bound original cues.
        let body = fs::read_to_string(&subtitle_uri).context("原文字幕已变更，请重新生成")?;
        let cues: Vec<Cue> = crate::subtitles::parse_saved(&body, &subtitle_uri);
        let sha = cues_sha256(&cues);
        ensure!(
            spec.original_cue_sha256.as_deref() == Some(sha.as_str()),
            "原文字幕已变更，请重新生成"
        );
    }

    let revision = crate::data::id();
    let created_at_ms = now_ms();
    let old = tx
        .query_row(
            "SELECT position_ms,policy FROM audio_sense_group_progress WHERE audio_id=?",
            [&spec.audio_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let (index, position_ms, policy) = if let Some((old_pos, old_policy)) = old {
        let (index, pos) = relocate_progress(&spec.payload, old_pos.max(0) as u64);
        (
            index,
            pos,
            Policy::from_db(&old_policy).unwrap_or(Policy::Stop),
        )
    } else {
        let first = &spec.payload.segments[0];
        (0usize, first.start_ms, Policy::Stop)
    };
    tx.execute(
        "INSERT INTO audio_sense_group_sets(audio_id,revision,schema_version,algorithm_version,prompt_version,media_sha256,duration_ms,original_cue_sha256,source,provider_label,model,created_at_ms,payload_json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
         ON CONFLICT(audio_id) DO UPDATE SET
            revision=excluded.revision,
            schema_version=excluded.schema_version,
            algorithm_version=excluded.algorithm_version,
            prompt_version=excluded.prompt_version,
            media_sha256=excluded.media_sha256,
            duration_ms=excluded.duration_ms,
            original_cue_sha256=excluded.original_cue_sha256,
            source=excluded.source,
            provider_label=excluded.provider_label,
            model=excluded.model,
            created_at_ms=excluded.created_at_ms,
            payload_json=excluded.payload_json",
        params![
            spec.audio_id,
            revision,
            SCHEMA_VERSION as i64,
            ALGORITHM_VERSION as i64,
            PROMPT_VERSION as i64,
            spec.media_sha256,
            spec.duration_ms as i64,
            spec.original_cue_sha256,
            spec.source.as_str(),
            spec.provider_label,
            spec.model,
            created_at_ms,
            payload_json,
        ],
    )?;
    tx.execute(
        "INSERT INTO audio_sense_group_progress(audio_id,revision,segment_index,position_ms,policy,updated_at_ms)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(audio_id) DO UPDATE SET revision=excluded.revision,segment_index=excluded.segment_index,position_ms=excluded.position_ms,policy=excluded.policy,updated_at_ms=excluded.updated_at_ms",
        params![
            spec.audio_id,
            revision,
            index as i64,
            position_ms as i64,
            policy.as_str(),
            created_at_ms
        ],
    )?;
    tx.execute(
        "DELETE FROM audio_sense_group_jobs WHERE audio_id=? AND job_token=?",
        params![spec.audio_id, spec.job_token],
    )?;
    tx.commit()?;
    Ok(SavedSet {
        audio_id: spec.audio_id.clone(),
        revision,
        schema_version: SCHEMA_VERSION,
        algorithm_version: ALGORITHM_VERSION,
        prompt_version: PROMPT_VERSION,
        media_sha256: spec.media_sha256.clone(),
        duration_ms: spec.duration_ms,
        original_cue_sha256: spec.original_cue_sha256.clone(),
        source: spec.source,
        provider_label: spec.provider_label.clone(),
        model: spec.model.clone(),
        created_at_ms,
        payload: spec.payload.clone(),
    })
}

// ---------------------------------------------------------------------------
// Planning: regions, candidates, dynamic program and text attribution
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Region {
    start: u64,
    end: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundaryKind {
    Edge,
    CueEnd,
    GapMid,
    ModelStrong,
    ModelWeak,
    Fallback,
}

#[derive(Clone, Debug)]
struct Candidate {
    ms: u64,
    penalty: i64,
    kind: BoundaryKind,
    fallback: bool,
    rank: u8,
}

fn merge_intervals(points: &mut Vec<(u64, u64)>, duration_ms: u64) {
    for (start, end) in points.iter_mut() {
        *start = (*start).min(duration_ms);
        *end = (*end).min(duration_ms);
    }
    points.retain(|(s, e)| e > s);
    points.sort_by_key(|(s, e)| (*s, *e));
}

fn merge_into_linear_intervals(intervals: &[(u64, u64)], split_gap: u64) -> Vec<(u64, u64)> {
    let mut out: Vec<(u64, u64)> = Vec::new();
    for &(start, end) in intervals {
        if let Some(last) = out.last_mut()
            && start.saturating_sub(last.1) < split_gap
        {
            last.1 = last.1.max(end);
        } else {
            out.push((start, end));
        }
    }
    out
}

fn build_regions(intervals: &[(u64, u64)], duration_ms: u64) -> Result<Vec<Region>, PlanError> {
    if duration_ms < SEGMENT_MIN_MS {
        return Err(PlanError::TooShort);
    }
    if duration_ms > MAX_DURATION_MS {
        return Err(PlanError::TooLong);
    }
    let mut valid: Vec<(u64, u64)> = intervals
        .iter()
        .copied()
        .filter(|(s, e)| e > s && *s < duration_ms)
        .map(|(s, e)| (s, e.min(duration_ms)))
        .collect();
    merge_intervals(&mut valid, duration_ms);
    if valid.is_empty() {
        return Err(PlanError::NoSpeech);
    }
    let merged = merge_into_linear_intervals(&valid, MIN_SKIP_GAP_MS);
    let mut regions: Vec<Region> = merged
        .into_iter()
        .map(|(s, e)| Region {
            start: s.saturating_sub(REGION_BUFFER_MS),
            end: (e + REGION_BUFFER_MS).min(duration_ms),
        })
        .collect();
    // Keep regions ordered without overlap.
    for i in 1..regions.len() {
        if regions[i].start < regions[i - 1].end {
            regions[i].start = regions[i - 1].end;
        }
    }
    while let Some(i) = regions
        .iter()
        .position(|region| region.end.saturating_sub(region.start) < SEGMENT_MIN_MS)
    {
        let deficit = SEGMENT_MIN_MS - (regions[i].end - regions[i].start);
        let prev_end = if i > 0 { regions[i - 1].end } else { 0 };
        let next_start = if i + 1 < regions.len() {
            regions[i + 1].start
        } else {
            duration_ms
        };
        let left_avail = regions[i].start.saturating_sub(prev_end);
        let right_avail = next_start.saturating_sub(regions[i].end);
        if left_avail >= deficit || right_avail >= deficit {
            if right_avail >= deficit && (left_avail < deficit || right_avail >= left_avail) {
                regions[i].end += deficit;
            } else {
                regions[i].start -= deficit;
            }
            continue;
        }
        if left_avail + right_avail >= deficit {
            let (left_take, right_take);
            if right_avail >= left_avail {
                let take_r = right_avail.min(deficit);
                let take_l = left_avail.min(deficit - take_r);
                left_take = take_l;
                right_take = take_r;
            } else {
                let take_l = left_avail.min(deficit);
                let take_r = right_avail.min(deficit - take_l);
                left_take = take_l;
                right_take = take_r;
            }
            regions[i].start -= left_take;
            regions[i].end += right_take;
            continue;
        }
        if regions.len() == 1 {
            return Err(PlanError::TooShort);
        }
        let merged = if i == 0 {
            let next = regions.remove(1);
            regions[0].end = regions[0].end.max(next.end);
            regions[0].start = regions[0].start.min(next.start);
            true
        } else if i + 1 == regions.len() {
            let prev = regions.remove(i);
            regions[i - 1].end = regions[i - 1].end.max(prev.end);
            regions[i - 1].start = regions[i - 1].start.min(prev.start);
            true
        } else {
            let left_gap = regions[i].start - regions[i - 1].end;
            let right_gap = regions[i + 1].start - regions[i].end;
            if right_gap <= left_gap {
                let next = regions.remove(i + 1);
                regions[i].end = regions[i].end.max(next.end);
                true
            } else {
                let prev = regions.remove(i - 1);
                regions[i - 1].start = regions[i - 1].start.min(prev.start);
                regions[i - 1].end = regions[i - 1].end.max(prev.end);
                true
            }
        };
        if !merged {
            return Err(PlanError::NoSpeech);
        }
        regions.sort_by_key(|r| r.start);
    }
    Ok(regions)
}

fn skipped_for_regions(regions: &[Region], duration_ms: u64) -> Vec<SkippedRange> {
    let mut skipped = Vec::new();
    let mut cursor = 0u64;
    for region in regions {
        if region.start > cursor {
            skipped.push(SkippedRange {
                start_ms: cursor,
                end_ms: region.start,
            });
        }
        cursor = region.end;
    }
    if cursor < duration_ms {
        skipped.push(SkippedRange {
            start_ms: cursor,
            end_ms: duration_ms,
        });
    }
    skipped
}

fn candidate_rank(kind: BoundaryKind) -> u8 {
    match kind {
        BoundaryKind::Edge => 0,
        BoundaryKind::ModelStrong => 1,
        BoundaryKind::ModelWeak => 2,
        BoundaryKind::CueEnd => 3,
        BoundaryKind::GapMid => 4,
        BoundaryKind::Fallback => 5,
    }
}

fn insert_candidate(list: &mut Vec<Candidate>, candidate: Candidate) {
    if let Some(existing) = list.iter_mut().find(|c| c.ms == candidate.ms) {
        if (candidate.rank, candidate.penalty) < (existing.rank, existing.penalty) {
            *existing = candidate;
        }
    } else {
        list.push(candidate);
    }
}

fn cluster_candidates(candidates: &[Candidate], start: u64, end: u64) -> Vec<Candidate> {
    let mut interior: Vec<Candidate> = candidates
        .iter()
        .filter(|c| c.ms > start && c.ms < end)
        .cloned()
        .collect();
    interior.sort_by_key(|c| c.ms);
    let mut clustered: Vec<Candidate> = Vec::new();
    let mut i = 0;
    while i < interior.len() {
        let base = &interior[i];
        let mut best = base.clone();
        let mut j = i + 1;
        while j < interior.len() && interior[j].ms <= base.ms.saturating_add(100) {
            if (interior[j].rank, interior[j].penalty) < (best.rank, best.penalty) {
                best = interior[j].clone();
            }
            j += 1;
        }
        clustered.push(best);
        i = j;
    }
    let mut all = Vec::with_capacity(clustered.len() + 2);
    all.push(Candidate {
        ms: start,
        penalty: 0,
        kind: BoundaryKind::Edge,
        fallback: false,
        rank: 0,
    });
    all.extend(clustered);
    all.push(Candidate {
        ms: end,
        penalty: 0,
        kind: BoundaryKind::Edge,
        fallback: false,
        rank: 0,
    });
    all
}

fn add_fallback_candidates(candidates: &mut Vec<Candidate>, region: Region, speech: &[(u64, u64)]) {
    let inside_speech = |ms: u64| speech.iter().any(|(s, e)| ms > *s && ms < *e);
    let mut extras: Vec<Candidate> = Vec::new();
    let penalty_for = |ms: u64| {
        if inside_speech(ms) { 40 } else { 20 }
    };
    let mut grid = region.start + 100;
    while grid < region.end {
        extras.push(Candidate {
            ms: grid,
            penalty: penalty_for(grid),
            kind: BoundaryKind::Fallback,
            fallback: true,
            rank: 5,
        });
        grid += 100;
    }
    let span = region.end - region.start;
    let n = span.div_ceil(SEGMENT_MAX_MS).max(2);
    for k in 1..n {
        let raw = region.start as f64 + (k as f64) * (span as f64) / (n as f64);
        let ms = raw.round() as u64;
        if ms > region.start && ms < region.end {
            extras.push(Candidate {
                ms,
                penalty: penalty_for(ms),
                kind: BoundaryKind::Fallback,
                fallback: true,
                rank: 5,
            });
        }
    }
    for candidate in extras {
        if candidates.iter().any(|c| c.ms == candidate.ms) {
            continue;
        }
        if candidate.fallback
            && candidates
                .iter()
                .any(|c| !c.fallback && c.ms.abs_diff(candidate.ms) < 20)
        {
            continue;
        }
        candidates.push(candidate);
    }
    candidates.sort_by_key(|c| c.ms);
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PathScore {
    cost: i64,
    cuts_in_speech: u32,
    segments: u32,
    boundaries: Vec<u64>,
}

fn solve_region(candidates: &[Candidate], speech: &[(u64, u64)]) -> Option<Vec<Candidate>> {
    let n = candidates.len();
    if n < 2 {
        return None;
    }
    let mut dp: Vec<Option<PathScore>> = vec![None; n];
    dp[0] = Some(PathScore {
        cost: 0,
        cuts_in_speech: 0,
        segments: 0,
        boundaries: vec![],
    });
    let mut parents: Vec<Option<usize>> = vec![None; n];
    let inside_speech = |ms: u64| speech.iter().any(|(s, e)| ms > *s && ms < *e);
    for j in 1..n {
        let end_ms = candidates[j].ms;
        let end_penalty = candidates[j].penalty;
        for i in 0..j {
            let Some(prev) = dp[i].as_ref() else {
                continue;
            };
            let start_ms = candidates[i].ms;
            if end_ms <= start_ms {
                continue;
            }
            let dur = end_ms - start_ms;
            if !(SEGMENT_MIN_MS..=SEGMENT_MAX_MS).contains(&dur) {
                continue;
            }
            // Endpoint penalty applies to internal chosen ends, not region edge.
            let endpoint_penalty = if j == n - 1 { 0 } else { end_penalty };
            let edge_cost = (dur as i64 - TARGET_SEGMENT_MS).abs() + endpoint_penalty * 1000;
            let cut = if j < n - 1 && inside_speech(end_ms) {
                1
            } else {
                0
            };
            let mut boundaries = prev.boundaries.clone();
            if j < n - 1 {
                boundaries.push(end_ms);
            }
            let score = PathScore {
                cost: prev.cost + edge_cost,
                cuts_in_speech: prev.cuts_in_speech + cut,
                segments: prev.segments + 1,
                boundaries,
            };
            let better = match &dp[j] {
                None => true,
                Some(existing) => score < *existing,
            };
            if better {
                dp[j] = Some(score);
                parents[j] = Some(i);
            }
        }
    }
    dp[n - 1].as_ref()?;
    let mut indices = vec![n - 1];
    let mut cur = n - 1;
    while let Some(parent) = parents[cur] {
        indices.push(parent);
        cur = parent;
        if cur == 0 {
            break;
        }
    }
    indices.reverse();
    Some(indices.into_iter().map(|i| candidates[i].clone()).collect())
}

fn is_anchored_boundary(kind: BoundaryKind) -> bool {
    matches!(
        kind,
        BoundaryKind::Edge
            | BoundaryKind::CueEnd
            | BoundaryKind::GapMid
            | BoundaryKind::ModelStrong
            | BoundaryKind::ModelWeak
    )
}

fn attribute_text<T: Clone>(
    segments: &mut [Segment],
    items: &[(u64, u64, T)],
    text_of: impl Fn(&T) -> String,
) -> Vec<usize> {
    // Returns number of text items attributed to each segment and marks
    // segments crossing item boundaries as approximate.
    let mut counts = vec![0usize; segments.len()];
    let mut owners: Vec<Vec<(u64, String)>> = vec![Vec::new(); segments.len()];
    let mut approximate = vec![false; segments.len()];
    for (start, end, item) in items {
        let mut best: Option<(usize, u64)> = None;
        for (i, seg) in segments.iter().enumerate() {
            let overlap = (seg.end_ms.min(*end)).saturating_sub(seg.start_ms.max(*start));
            if overlap > 0 && best.is_none_or(|(_, b)| overlap > b) {
                best = Some((i, overlap));
            }
        }
        if let Some((idx, _)) = best {
            owners[idx].push((*start, text_of(item)));
            counts[idx] += 1;
        }
        for (i, seg) in segments.iter().enumerate() {
            if seg.end_ms > *start && seg.end_ms < *end {
                approximate[i] = true;
                if i + 1 < segments.len() {
                    approximate[i + 1] = true;
                }
            }
        }
    }
    for (i, flag) in approximate.into_iter().enumerate() {
        if flag {
            segments[i].alignment = Alignment::Approximate;
        }
    }
    for (seg, mut texts) in segments.iter_mut().zip(owners) {
        texts.sort_by_key(|(start, _)| *start);
        seg.text = normalize_ws(
            &texts
                .into_iter()
                .map(|(_, text)| text)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    counts
}

fn plan_region(
    region: Region,
    candidates: &[Candidate],
    speech: &[(u64, u64)],
    source: Source,
) -> Result<Vec<(Segment, Vec<Candidate>)>, PlanError> {
    let mut cluster = cluster_candidates(candidates, region.start, region.end);
    let mut chosen = solve_region(&cluster, speech);
    if chosen.is_none() {
        add_fallback_candidates(&mut cluster, region, speech);
        chosen = solve_region(&cluster, speech);
    }
    let Some(bounds) = chosen else {
        return Err(PlanError::NoAlignment);
    };
    if source == Source::NativeAudio {
        let internal: Vec<&Candidate> = bounds
            .iter()
            .skip(1)
            .take(bounds.len().saturating_sub(2))
            .collect();
        if !internal.is_empty() && internal.iter().all(|c| c.fallback) {
            return Err(PlanError::NoAlignment);
        }
    }
    let mut out = Vec::new();
    for pair in bounds.windows(2) {
        let start = pair[0].clone();
        let end = pair[1].clone();
        let alignment = match source {
            Source::TimedCues => {
                if is_anchored_boundary(start.kind) && is_anchored_boundary(end.kind) {
                    Alignment::Anchored
                } else {
                    Alignment::Approximate
                }
            }
            Source::NativeAudio => {
                let cuts_speech = speech
                    .iter()
                    .any(|(s, e)| (start.ms > *s && start.ms < *e) || (end.ms > *s && end.ms < *e));
                if start.fallback
                    || end.fallback
                    || cuts_speech
                    || matches!(start.kind, BoundaryKind::Fallback)
                    || matches!(end.kind, BoundaryKind::Fallback)
                {
                    Alignment::Approximate
                } else {
                    Alignment::Estimated
                }
            }
        };
        out.push((
            Segment {
                start_ms: start.ms,
                end_ms: end.ms,
                text: String::new(),
                alignment,
            },
            vec![start, end],
        ));
    }
    Ok(out)
}

fn finalize_plan(
    regions: &[Region],
    duration_ms: u64,
    mut segments: Vec<Segment>,
    speech: &[(u64, u64)],
    items: &[(u64, u64, String)],
) -> Result<SenseGroupSetV1, PlanError> {
    if segments.is_empty() {
        return Err(PlanError::NoSpeech);
    }
    attribute_text(&mut segments, items, |text| text.clone());
    let skipped = skipped_for_regions(regions, duration_ms);
    let payload = SenseGroupSetV1 { segments, skipped };
    let _ = speech;
    validate_payload(&payload, duration_ms).map_err(|_| PlanError::NoAlignment)?;
    Ok(payload)
}

pub fn plan_timed(
    cues: &[Cue],
    duration_ms: u64,
    model_breaks: &[(u32, BreakStrength)],
) -> Result<SenseGroupSetV1, PlanError> {
    if duration_ms < SEGMENT_MIN_MS {
        return Err(PlanError::TooShort);
    }
    if duration_ms > MAX_DURATION_MS {
        return Err(PlanError::TooLong);
    }
    let prepared = prepare_timed_cues(cues, duration_ms);
    if prepared.is_empty() {
        return Err(PlanError::NoSourceCues);
    }
    let speech: Vec<(u64, u64)> = prepared
        .iter()
        .map(|cue| (cue.start_ms, cue.end_ms))
        .collect();
    let regions = build_regions(&speech, duration_ms)?;
    let mut candidates_all: Vec<Vec<Candidate>> = regions
        .iter()
        .map(|region| {
            let mut list = Vec::new();
            for cue in &prepared {
                if cue.end_ms > region.start && cue.end_ms < region.end {
                    insert_candidate(
                        &mut list,
                        Candidate {
                            ms: cue.end_ms,
                            penalty: 3,
                            kind: BoundaryKind::CueEnd,
                            fallback: false,
                            rank: candidate_rank(BoundaryKind::CueEnd),
                        },
                    );
                }
            }
            for pair in prepared.windows(2) {
                let gap = pair[1].start_ms.saturating_sub(pair[0].end_ms);
                if gap > 0 {
                    let mid = (pair[0].end_ms + pair[1].start_ms) / 2;
                    if mid > region.start && mid < region.end {
                        insert_candidate(
                            &mut list,
                            Candidate {
                                ms: mid,
                                penalty: 3,
                                kind: BoundaryKind::GapMid,
                                fallback: false,
                                rank: candidate_rank(BoundaryKind::GapMid),
                            },
                        );
                    }
                }
            }
            list
        })
        .collect();
    for (cue_id, strength) in model_breaks {
        let Some(cue) = prepared.iter().find(|c| c.id == *cue_id) else {
            return Err(PlanError::NoAlignment);
        };
        let endpoint = cue.end_ms;
        if endpoint < duration_ms
            && let Some((region_idx, region)) = regions
                .iter()
                .enumerate()
                .find(|(_, region)| endpoint > region.start && endpoint < region.end)
        {
            let (kind, penalty) = match strength {
                BreakStrength::Strong => (BoundaryKind::ModelStrong, 0),
                BreakStrength::Weak => (BoundaryKind::ModelWeak, 3),
                BreakStrength::None => continue,
            };
            insert_candidate(
                &mut candidates_all[region_idx],
                Candidate {
                    ms: endpoint,
                    penalty,
                    kind,
                    fallback: false,
                    rank: candidate_rank(kind),
                },
            );
            let _ = region;
        }
    }
    let mut segments = Vec::new();
    for (region, candidates) in regions.iter().zip(candidates_all.iter()) {
        let planned = plan_region(*region, candidates, &speech, Source::TimedCues)?;
        for (seg, _) in planned {
            segments.push(seg);
        }
    }
    // Mark segments adjacent to cue boundaries as anchored; cuts inside cues
    // are detected in text attribution.
    let items: Vec<(u64, u64, String)> = prepared
        .into_iter()
        .map(|c| (c.start_ms, c.end_ms, c.text))
        .collect();
    finalize_plan(&regions, duration_ms, segments, &speech, &items)
}

pub fn plan_native(units: &[NativeUnit], duration_ms: u64) -> Result<SenseGroupSetV1, PlanError> {
    if duration_ms < SEGMENT_MIN_MS {
        return Err(PlanError::TooShort);
    }
    if duration_ms > MAX_DURATION_MS {
        return Err(PlanError::TooLong);
    }
    if units.is_empty() {
        return Err(PlanError::NoSpeech);
    }
    let mut valid: Vec<NativeUnit> = units
        .iter()
        .filter(|u| u.end_ms > u.start_ms && u.start_ms < duration_ms && !u.text.trim().is_empty())
        .cloned()
        .collect();
    for unit in &mut valid {
        unit.end_ms = unit.end_ms.min(duration_ms);
        unit.start_ms = unit.start_ms.min(duration_ms);
        unit.text = normalize_ws(&unit.text);
    }
    valid.retain(|u| u.end_ms > u.start_ms && !u.text.is_empty());
    if valid.is_empty() {
        return Err(PlanError::NoSpeech);
    }
    valid.sort_by_key(|u| (u.start_ms, u.end_ms));
    let speech: Vec<(u64, u64)> = valid.iter().map(|u| (u.start_ms, u.end_ms)).collect();
    let regions = build_regions(&speech, duration_ms)?;
    let mut segments = Vec::new();
    for region in &regions {
        let mut candidates = Vec::new();
        for unit in &valid {
            if unit.end_ms > region.start && unit.end_ms < region.end {
                let (kind, penalty) = match unit.break_after {
                    BreakStrength::Strong => (BoundaryKind::ModelStrong, 1),
                    BreakStrength::Weak => (BoundaryKind::ModelWeak, 3),
                    BreakStrength::None => continue,
                };
                insert_candidate(
                    &mut candidates,
                    Candidate {
                        ms: unit.end_ms,
                        penalty,
                        kind,
                        fallback: false,
                        rank: candidate_rank(kind),
                    },
                );
            }
            if unit.start_ms > region.start && unit.start_ms < region.end {
                insert_candidate(
                    &mut candidates,
                    Candidate {
                        ms: unit.start_ms,
                        penalty: 3,
                        kind: BoundaryKind::CueEnd,
                        fallback: false,
                        rank: candidate_rank(BoundaryKind::CueEnd),
                    },
                );
            }
        }
        let planned = plan_region(*region, &candidates, &speech, Source::NativeAudio)?;
        for (seg, _) in planned {
            segments.push(seg);
        }
    }
    let items: Vec<(u64, u64, String)> = valid
        .into_iter()
        .map(|u| (u.start_ms, u.end_ms, u.text))
        .collect();
    finalize_plan(&regions, duration_ms, segments, &speech, &items)
}

/// Validate a model proposal against the exact window/cues it was asked for.
pub fn validate_audio_proposal(
    units: &[(i64, i64, String, BreakStrength)],
    window_duration_ms: u64,
) -> Result<Vec<(u64, u64, String, BreakStrength)>> {
    ensure!(units.len() <= 2048, "模型返回过多语音单元");
    let mut out: Vec<(u64, u64, String, BreakStrength)> = Vec::new();
    let mut previous_start = -250i64;
    let mut previous_end = -250i64;
    for (start_ref, end_ref, text, strength) in units {
        let start_i = *start_ref;
        let end_i = *end_ref;
        ensure!(start_i >= -250, "语音单元起点越界");
        ensure!(end_i <= window_duration_ms as i64 + 250, "语音单元终点越界");
        ensure!(end_i > start_i, "语音单元时间倒置");
        ensure!(
            start_i >= previous_start && start_i + 250 >= previous_end,
            "语音单元重叠或乱序"
        );
        let normalized = normalize_ws(text);
        ensure!(!normalized.is_empty(), "语音单元文本为空");
        ensure!(normalized.chars().count() <= 4000, "语音单元文本过长");
        let start = start_i.clamp(0, window_duration_ms as i64) as u64;
        let end = end_i.clamp(0, window_duration_ms as i64) as u64;
        if end > start {
            out.push((start, end, normalized, *strength));
            previous_start = start_i;
            previous_end = end_i;
        }
    }
    Ok(out)
}

/// Merge raw audio units from all windows into absolute timeline units, resolving
/// seam duplicates by normalized text and overlap while keeping stronger breaks.
pub fn merge_native_units(
    raw: &[(u64, u64, String, BreakStrength, u64)],
) -> Result<Vec<NativeUnit>> {
    // raw tuple: absolute start, absolute end, text, break, edge_distance (higher = safer)
    let mut items: Vec<(u64, u64, String, BreakStrength, u64)> = raw.to_vec();
    items.sort_by_key(|(start, end, _, _, _)| (*start, *end));
    let mut merged: Vec<(u64, u64, String, BreakStrength, u64)> = Vec::new();
    for item in items {
        let norm = normalize_ws(&item.2);
        if norm.is_empty() {
            continue;
        }
        let folded = folded_text(&norm);
        let mut duplicate = None;
        for (i, existing) in merged.iter().enumerate() {
            let overlap = existing
                .1
                .min(item.1)
                .saturating_sub(existing.0.max(item.0));
            if overlap > 0 && folded_text(&existing.2) == folded {
                duplicate = Some(i);
                break;
            }
        }
        if let Some(i) = duplicate {
            let existing = &mut merged[i];
            let strength = if strength_rank(item.3) > strength_rank(existing.3) {
                item.3
            } else {
                existing.3
            };
            if item.4 > existing.4 {
                existing.0 = item.0;
                existing.1 = item.1;
                existing.2 = norm;
                existing.4 = item.4;
            }
            existing.3 = strength;
        } else {
            // Any substantial overlap with different text is a seam contradiction.
            for existing in &merged {
                let overlap = existing
                    .1
                    .min(item.1)
                    .saturating_sub(existing.0.max(item.0));
                if overlap > 250 && folded_text(&existing.2) != folded {
                    anyhow::bail!("音频窗口接缝的文字或时间互相矛盾");
                }
            }
            merged.push((item.0, item.1, norm, item.3, item.4));
        }
    }
    merged.sort_by_key(|(start, end, _, _, _)| (*start, *end));
    let mut out = Vec::new();
    for (start, end, text, strength, _) in merged {
        if end > start {
            out.push(NativeUnit {
                start_ms: start,
                end_ms: end,
                text,
                break_after: strength,
            });
        }
    }
    Ok(out)
}

fn strength_rank(strength: BreakStrength) -> u8 {
    match strength {
        BreakStrength::None => 0,
        BreakStrength::Weak => 1,
        BreakStrength::Strong => 2,
    }
}

pub fn payload_to_value(payload: &SenseGroupSetV1) -> Value {
    serde_json::to_value(payload).unwrap_or(Value::Null)
}

/// Lightweight helper used by diagnostics/tests to inspect a stored value.
pub fn parse_payload_json(body: &str) -> Result<SenseGroupSetV1> {
    Ok(serde_json::from_str(body)?)
}

pub fn describe_payload(payload: &SenseGroupSetV1) -> Value {
    json!({
        "segments": payload.segments.iter().map(|s| json!({
            "start_ms": s.start_ms,
            "end_ms": s.end_ms,
            "text": s.text,
            "alignment": s.alignment,
        })).collect::<Vec<_>>(),
        "skipped": payload.skipped.iter().map(|s| json!({
            "start_ms": s.start_ms,
            "end_ms": s.end_ms,
        })).collect::<Vec<_>>(),
    })
}
