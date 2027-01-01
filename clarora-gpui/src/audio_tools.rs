//! Audio merging and the persistent relationship between study versions and originals.
use crate::{
    data::{Library, Row, id, insert, now, text},
    process::{self, Cancel},
    subtitles,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

/// Default threshold for short single-sentence clips eligible for merge suggestions.
pub const SHORT_AUDIO_MAX_SECONDS: f64 = 10.0;

#[derive(Clone, Debug, PartialEq)]
pub struct ShortAudioCandidate {
    pub id: String,
    pub name: String,
    pub duration: f64,
    pub has_subtitle: bool,
    pub is_short: bool,
}

const MERGE: &str = "audio_merge";

/// Exact (or probed) time range of one source audio inside a merged audio file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MergeSegment {
    pub source_id: String,
    pub start: f64,
    pub end: f64,
}

/// One constituent source audio displayed in the merge management panel.
#[derive(Clone, Debug, PartialEq)]
pub struct MergeMemberItem {
    pub id: String,
    pub name: String,
    pub audio_uri: String,
    pub duration: f64,
    pub preview_text: String,
    pub has_subtitle: bool,
    pub merged_start: Option<f64>,
    pub merged_end: Option<f64>,
    pub file_exists: bool,
}

/// User decision for a single source audio inside a merged audio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MergeMemberDecision {
    #[default]
    Keep,
    RemoveFromMerge,
    DeletePermanently,
}

/// Result of recomposing or dissolving a merged audio.
pub enum RecomposeOutcome {
    Rebuilt {
        merged: Merged,
        removed_count: usize,
        deleted_count: usize,
    },
    Dissolved {
        practice_id: String,
        remaining_id: Option<String>,
        removed_count: usize,
        deleted_count: usize,
    },
}

#[derive(Serialize, Deserialize)]
struct Relationship {
    target: String,
    sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    segments: Vec<MergeSegment>,
}
#[derive(Clone, Default)]
pub struct Catalog {
    next: BTreeMap<String, String>,
    targets: BTreeMap<String, usize>,
    sources_by_target: BTreeMap<String, Vec<String>>,
    segments_by_target: BTreeMap<String, Vec<MergeSegment>>,
}
impl Catalog {
    pub fn load(lib: &Library, audios: &[Row]) -> Result<Self> {
        let rows = audios
            .iter()
            .map(|r| (text(r, "id"), r))
            .collect::<BTreeMap<_, _>>();
        let mut catalog = Self::default();
        for record in lib.rows(
            "SELECT payload FROM ai_records WHERE kind='audio_merge' ORDER BY created_at,id",
            &[],
        )? {
            let Ok(relation) = serde_json::from_str::<Relationship>(&text(&record, "payload"))
            else {
                continue;
            };
            if !(2..=500).contains(&relation.sources.len())
                || relation.sources.iter().collect::<BTreeSet<_>>().len() != relation.sources.len()
            {
                continue;
            }
            let Some(target) = rows.get(&relation.target) else {
                continue;
            };
            // A lost merged attachment must never make its preserved originals disappear.
            if !fs::metadata(text(target, "audio_uri")).is_ok_and(|m| m.is_file() && m.len() > 0) {
                continue;
            }
            catalog
                .targets
                .insert(relation.target.clone(), relation.sources.len());
            catalog
                .sources_by_target
                .insert(relation.target.clone(), relation.sources.clone());
            if !relation.segments.is_empty() {
                catalog
                    .segments_by_target
                    .insert(relation.target.clone(), relation.segments.clone());
            }
            for source in relation.sources {
                let Some(row) = rows.get(&source) else {
                    continue;
                };
                if source == relation.target
                    || text(row, "practice_id") != text(target, "practice_id")
                {
                    continue;
                }
                let mut cursor = relation.target.as_str();
                let mut visited = BTreeSet::new();
                while cursor != source && visited.insert(cursor) {
                    let Some(next) = catalog.next.get(cursor) else {
                        break;
                    };
                    cursor = next;
                }
                if cursor != source {
                    catalog.next.insert(source, relation.target.clone());
                }
            }
        }
        Ok(catalog)
    }
    pub fn hidden(&self, id: &str) -> bool {
        self.next.contains_key(id)
    }
    pub fn source_count(&self, id: &str) -> usize {
        self.targets.get(id).copied().unwrap_or(0)
    }
    pub fn sources(&self, id: &str) -> &[String] {
        self.sources_by_target
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    /// Recursively flatten all constituent leaf source audio IDs of `target_id`
    /// in playback order (expanding any nested merged audio into its own sources).
    /// Returns `(leaf_ids, intermediate_merge_ids)` where `intermediate_merge_ids`
    /// excludes `target_id` itself.
    pub fn flatten_sources(&self, target_id: &str) -> (Vec<String>, Vec<String>) {
        let mut leaves = Vec::new();
        let mut intermediates = Vec::new();
        let mut visited = BTreeSet::new();
        visited.insert(target_id.to_string());
        self.collect_leaf_sources(target_id, &mut visited, &mut leaves, &mut intermediates);
        (leaves, intermediates)
    }
    fn collect_leaf_sources(
        &self,
        current: &str,
        visited: &mut BTreeSet<String>,
        leaves: &mut Vec<String>,
        intermediates: &mut Vec<String>,
    ) {
        let Some(children) = self.sources_by_target.get(current) else {
            return;
        };
        for child in children {
            if !visited.insert(child.clone()) {
                continue;
            }
            if self.sources_by_target.contains_key(child) {
                intermediates.push(child.clone());
                self.collect_leaf_sources(child, visited, leaves, intermediates);
            } else {
                leaves.push(child.clone());
            }
        }
    }
    /// Recursively flatten stored segment offsets for `target_id` when every
    /// nested level has segment offsets; returns `None` if any level lacks them.
    pub fn flatten_segments(&self, target_id: &str) -> Option<BTreeMap<String, (f64, f64)>> {
        let mut out = BTreeMap::new();
        let mut visited = BTreeSet::new();
        visited.insert(target_id.to_string());
        if self.collect_leaf_segments(target_id, 0.0, &mut visited, &mut out) {
            Some(out)
        } else {
            None
        }
    }
    fn collect_leaf_segments(
        &self,
        current: &str,
        base_offset: f64,
        visited: &mut BTreeSet<String>,
        out: &mut BTreeMap<String, (f64, f64)>,
    ) -> bool {
        let segs = self.segments(current);
        if segs.is_empty() {
            return false;
        }
        for seg in segs {
            if !visited.insert(seg.source_id.clone()) {
                continue;
            }
            if self.sources_by_target.contains_key(&seg.source_id) {
                if !self.collect_leaf_segments(
                    &seg.source_id,
                    base_offset + seg.start,
                    visited,
                    out,
                ) {
                    return false;
                }
            } else {
                out.insert(
                    seg.source_id.clone(),
                    (base_offset + seg.start, base_offset + seg.end),
                );
            }
        }
        true
    }
    pub fn segments(&self, id: &str) -> &[MergeSegment] {
        self.segments_by_target
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    /// Return the source audio ID covering `time` seconds inside `target_id`.
    pub fn active_source_at(&self, target_id: &str, time: f64) -> Option<&str> {
        let segs = self.segments(target_id);
        if segs.is_empty() || !time.is_finite() || time < 0. {
            return None;
        }
        if let Some(seg) = segs.iter().find(|seg| time >= seg.start && time < seg.end) {
            return Some(seg.source_id.as_str());
        }
        segs.last()
            .filter(|seg| time >= seg.start)
            .map(|seg| seg.source_id.as_str())
    }
    pub fn replacement<'a>(&self, id: &str, audios: &'a [Row]) -> Option<&'a Row> {
        let mut current = id;
        let mut seen = BTreeSet::new();
        while seen.insert(current) {
            let Some(next) = self.next.get(current) else {
                break;
            };
            current = next;
        }
        audios.iter().find(|r| text(r, "id") == current)
    }
    pub fn learning<'a>(&self, audios: &'a [Row], group: &str) -> Vec<&'a Row> {
        let mut rows = audios
            .iter()
            .filter(|r| text(r, "practice_id") == group && !self.hidden(&text(r, "id")))
            .collect::<Vec<_>>();
        // Learning order is independent of database return order and management filters.
        rows.sort_by(|left, right| {
            let left_id = text(left, "id");
            let right_id = text(right, "id");
            (self.source_count(&left_id) == 0)
                .cmp(&(self.source_count(&right_id) == 0))
                .then_with(|| {
                    crate::audio_library::compare_audio_names(
                        &text(left, "name"),
                        &text(right, "name"),
                    )
                })
                .then_with(|| left_id.cmp(&right_id))
        });
        rows
    }
}
/// Backup merge may deduplicate same-name audios/groups to different IDs.
pub fn map_record(row: &mut Row, mapping: &HashMap<(String, String), String>) -> Result<()> {
    if text(row, "kind") != MERGE {
        return Ok(());
    }
    let mut relationship: Relationship = serde_json::from_str(&text(row, "payload"))?;
    for reference in
        std::iter::once(&mut relationship.target).chain(relationship.sources.iter_mut())
    {
        if let Some(mapped) = mapping.get(&("audio".into(), reference.clone())) {
            *reference = mapped.clone();
        }
    }
    for segment in &mut relationship.segments {
        if let Some(mapped) = mapping.get(&("audio".into(), segment.source_id.clone())) {
            segment.source_id = mapped.clone();
        }
    }
    row.insert(
        "payload".into(),
        json!(serde_json::to_string(&relationship)?),
    );
    Ok(())
}

pub struct Merged {
    pub row: Row,
    pub sources: usize,
    pub subtitles_complete: bool,
}
struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn check(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::SeqCst), "已取消合并");
    Ok(())
}
fn stamp(path: &str) -> Result<(u64, SystemTime)> {
    let m = fs::metadata(path).context("原音频文件缺失或不可读")?;
    ensure!(m.is_file() && m.len() > 0, "原音频为空或不是文件");
    Ok((m.len(), m.modified()?))
}
fn subtitle_bytes(path: &str) -> Result<Option<Vec<u8>>> {
    if path.is_empty() {
        return Ok(None);
    }
    match fs::metadata(path) {
        Ok(m) => {
            ensure!(
                m.is_file() && m.len() <= 16 * 1024 * 1024,
                "原字幕不可读或超过16 MiB"
            );
            Ok(Some(fs::read(path)?))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
struct Source {
    row: Row,
    stamp: (u64, SystemTime),
    subtitle: Option<Vec<u8>>,
}
fn validate(db: &rusqlite::Connection, sources: &[Source], practice: &str) -> Result<()> {
    for source in sources {
        let current = db.query_row("SELECT audio_uri,subtitle_uri,name,created_at FROM listening_audios WHERE id=? AND practice_id=?",[text(&source.row,"id"),practice.to_string()],|r| (0..4).map(|i|r.get::<_,String>(i)).collect::<rusqlite::Result<Vec<_>>>()).context("原音频已移动或删除，请重新选择")?;
        for (key, value) in ["audio_uri", "subtitle_uri", "name", "created_at"]
            .into_iter()
            .zip(current)
        {
            ensure!(
                value == text(&source.row, key),
                "原音频或字幕已改变，请重新合并"
            );
        }
        ensure!(
            stamp(&text(&source.row, "audio_uri"))? == source.stamp
                && subtitle_bytes(&text(&source.row, "subtitle_uri"))? == source.subtitle,
            "原音频或字幕文件已改变，请重新合并"
        );
    }
    Ok(())
}
pub fn merge(lib: &Library, rows: &[Row], practice: &str, cancel: &Cancel) -> Result<Merged> {
    check(cancel)?;
    ensure!((2..=500).contains(&rows.len()), "请勾选 2–500 条音频");
    ensure!(
        rows.iter()
            .map(|r| text(r, "id"))
            .collect::<BTreeSet<_>>()
            .len()
            == rows.len(),
        "合并选择中有重复音频"
    );
    ensure!(
        rows.iter().all(|r| text(r, "practice_id") == practice),
        "只能合并同一个组的音频"
    );
    let sources = rows
        .iter()
        .map(|row| {
            Ok(Source {
                row: row.clone(),
                stamp: stamp(&text(row, "audio_uri"))?,
                subtitle: subtitle_bytes(&text(row, "subtitle_uri"))?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    validate(&lib.db()?, &sources, practice)?;
    let key = id();
    let starred = lib
        .audio_star_ids()?
        .iter()
        .any(|id| rows.iter().any(|row| text(row, "id") == *id));
    let media = lib.root.join("media");
    let work = Work(media.join(format!(".merge-{key}")));
    fs::create_dir(&work.0)?;
    let output = media.join(format!("merged-{key}.m4a"));
    let subtitle = output.with_extension("srt");
    let result = (|| -> Result<Merged> {
        let ffmpeg = process::tool("ffmpeg")?;
        let parsed_subtitles: Vec<Vec<subtitles::Cue>> = sources
            .iter()
            .map(|source| {
                source
                    .subtitle
                    .as_ref()
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .map(subtitles::parse)
                    .unwrap_or_default()
            })
            .collect();
        let all_have_subtitles = parsed_subtitles.iter().all(|cues| !cues.is_empty());
        let mut cues = vec![];
        let mut complete = all_have_subtitles;
        let mut segments: Vec<MergeSegment> = Vec::with_capacity(sources.len());

        if !all_have_subtitles && sources.len() <= 64 {
            // Fast path: when merged subtitles are not needed, normalize and
            // concatenate all inputs in a single ffmpeg invocation instead of
            // spawning one ffmpeg process per source file.
            check(cancel)?;
            let mut args = vec!["-nostdin".into(), "-v".into(), "error".into(), "-y".into()];
            for source in &sources {
                args.extend(["-i".into(), text(&source.row, "audio_uri")]);
            }
            let normalize_chain = (0..sources.len())
                .map(|i| {
                    format!(
                        "[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a{i}]"
                    )
                })
                .collect::<Vec<_>>()
                .join(";");
            let concat_inputs = (0..sources.len())
                .map(|i| format!("[a{i}]"))
                .collect::<String>();
            let filter = format!(
                "{normalize_chain};{concat_inputs}concat=n={}:v=0:a=1[out]",
                sources.len()
            );
            args.extend([
                "-filter_complex".into(),
                filter,
                "-map".into(),
                "[out]".into(),
                "-c:a".into(),
                "aac".into(),
                output.to_string_lossy().into_owned(),
            ]);
            process::run(&ffmpeg, &args, cancel, Duration::from_secs(1800))?;
            // Best-effort segment offsets via ffprobe so playback highlighting works.
            let mut offset = 0.;
            let mut all_probed = true;
            for source in &sources {
                match probe_duration(Path::new(&text(&source.row, "audio_uri")), cancel) {
                    Ok(dur) if dur.is_finite() && dur > 0. => {
                        segments.push(MergeSegment {
                            source_id: text(&source.row, "id"),
                            start: offset,
                            end: offset + dur,
                        });
                        offset += dur;
                    }
                    _ => {
                        all_probed = false;
                        break;
                    }
                }
            }
            if !all_probed {
                segments.clear();
            }
        } else {
            // Normalize sources to identical 48kHz stereo PCM WAV in parallel so
            // decoded durations are sample-exact for subtitle shifting and large
            // batches (up to 500 files) stay fast.
            let next_index = AtomicUsize::new(0);
            let first_error: Mutex<Option<anyhow::Error>> = Mutex::new(None);
            let workers = std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(4)
                .clamp(1, 6)
                .min(sources.len());
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        loop {
                            if cancel.load(Ordering::SeqCst)
                                || first_error.lock().is_ok_and(|g| g.is_some())
                            {
                                break;
                            }
                            let i = next_index.fetch_add(1, Ordering::SeqCst);
                            if i >= sources.len() {
                                break;
                            }
                            let normalized = work.0.join(format!("{i}.wav"));
                            let run_res = process::run(
                                &ffmpeg,
                                &[
                                    "-nostdin".into(),
                                    "-v".into(),
                                    "error".into(),
                                    "-y".into(),
                                    "-i".into(),
                                    text(&sources[i].row, "audio_uri"),
                                    "-vn".into(),
                                    "-ac".into(),
                                    "2".into(),
                                    "-ar".into(),
                                    "48000".into(),
                                    "-c:a".into(),
                                    "pcm_s16le".into(),
                                    normalized.to_string_lossy().into_owned(),
                                ],
                                cancel,
                                Duration::from_secs(1800),
                            );
                            if let Err(err) = run_res
                                && let Ok(mut guard) = first_error.lock()
                                && guard.is_none()
                            {
                                *guard = Some(err);
                                break;
                            }
                        }
                    });
                }
            });
            check(cancel)?;
            if let Some(err) = first_error.into_inner().ok().flatten() {
                return Err(err);
            }

            let mut offset = 0.;
            let mut concat_list = String::new();
            for (i, mut segment) in parsed_subtitles.into_iter().enumerate() {
                check(cancel)?;
                let normalized = work.0.join(format!("{i}.wav"));
                let decoded = hound::WavReader::open(&normalized)?;
                let duration = decoded.duration() as f64 / decoded.spec().sample_rate as f64;
                ensure!(
                    duration.is_finite() && duration > 0.,
                    "无法读取合并音频的真实解码时长"
                );
                segments.push(MergeSegment {
                    source_id: text(&sources[i].row, "id"),
                    start: offset,
                    end: offset + duration,
                });
                if all_have_subtitles {
                    segment.retain_mut(|cue| {
                        cue.start = cue.start.clamp(0., duration);
                        cue.end = cue.end.clamp(0., duration);
                        cue.end > cue.start
                    });
                    complete &= !segment.is_empty();
                    for mut cue in segment {
                        cue.start += offset;
                        cue.end += offset;
                        cues.push(cue);
                    }
                }
                offset += duration;
                concat_list.push_str(&format!("file '{i}.wav'\n"));
            }
            let list_path = work.0.join("concat.txt");
            fs::write(&list_path, concat_list)?;
            process::run(
                &ffmpeg,
                &[
                    "-nostdin".into(),
                    "-v".into(),
                    "error".into(),
                    "-y".into(),
                    "-f".into(),
                    "concat".into(),
                    "-safe".into(),
                    "0".into(),
                    "-i".into(),
                    list_path.to_string_lossy().into_owned(),
                    "-c:a".into(),
                    "aac".into(),
                    output.to_string_lossy().into_owned(),
                ],
                cancel,
                Duration::from_secs(1800),
            )?;
        }
        check(cancel)?;
        if complete {
            fs::write(&subtitle, subtitles::srt(&cues))?;
        }
        let row = json!({"id":key,"practice_id":practice,"name":format!("合并 {} 条 · {}",rows.len(),&key[..6]),"audio_uri":output,"subtitle_uri":if complete {subtitle.to_string_lossy().into_owned()}else{String::new()},"created_at":now()});
        let row = row.as_object().context("合并音频记录无效")?.clone();
        let db = lib.db()?;
        db.busy_timeout(Duration::from_millis(50))?;
        let waiting = Instant::now();
        let tx = loop {
            check(cancel)?;
            match rusqlite::Transaction::new_unchecked(
                &db,
                rusqlite::TransactionBehavior::Immediate,
            ) {
                Ok(tx) => break tx,
                Err(e)
                    if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
                        && waiting.elapsed() < Duration::from_secs(10) => {}
                Err(e) => return Err(e.into()),
            }
        };
        validate(&tx, &sources, practice)?;
        check(cancel)?;
        insert(&tx, "listening_audios", &row, false)?;
        if starred {
            insert(
                &tx,
                "audio_stars",
                json!({"audio_id":key,"created_at":now()})
                    .as_object()
                    .context("合并音频星标无效")?,
                false,
            )?;
        }
        let relationship = Relationship {
            target: key.clone(),
            sources: rows.iter().map(|r| text(r, "id")).collect(),
            segments,
        };
        let record = json!({"id":id(),"kind":MERGE,"payload":serde_json::to_string(&relationship)?,"created_at":now()});
        insert(
            &tx,
            "ai_records",
            record.as_object().context("合并来源记录无效")?,
            false,
        )?;
        check(cancel)?;
        tx.commit()?;
        Ok(Merged {
            row,
            sources: rows.len(),
            subtitles_complete: complete,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&output);
        let _ = fs::remove_file(&subtitle);
    }
    result
}

/// Read the media duration of an audio file in seconds using `ffprobe`.
pub fn probe_duration(path: &Path, cancel: &Cancel) -> Result<f64> {
    check(cancel)?;
    ensure!(path.is_file(), "原音频文件缺失或不可读");
    let ffprobe = process::tool("ffprobe")?;
    let stdout = process::run(
        &ffprobe,
        &[
            "-v".into(),
            "error".into(),
            "-show_entries".into(),
            "format=duration".into(),
            "-of".into(),
            "default=noprint_wrappers=1:nokey=1".into(),
            path.to_string_lossy().into_owned(),
        ],
        cancel,
        Duration::from_secs(15),
    )?;
    let duration = stdout
        .lines()
        .find_map(|line| line.trim().parse::<f64>().ok())
        .context("无法解析音频时长")?;
    ensure!(duration.is_finite() && duration > 0., "音频时长无效");
    Ok(duration)
}

/// Filter and naturally sort unmerged short audios in `group` whose duration is
/// within `(0, max_seconds]`. Hidden merge sources and existing merged targets
/// are excluded so merged tracks are never suggested recursively.
pub fn select_short_candidates(
    rows: &[Row],
    merges: &Catalog,
    group: &str,
    durations: &BTreeMap<String, f64>,
    max_seconds: f64,
) -> Vec<ShortAudioCandidate> {
    if !max_seconds.is_finite() || max_seconds <= 0. {
        return Vec::new();
    }
    let mut candidates = rows
        .iter()
        .filter_map(|row| {
            if text(row, "practice_id") != group {
                return None;
            }
            let id = text(row, "id");
            if merges.hidden(&id) || merges.source_count(&id) > 0 {
                return None;
            }
            let duration = *durations.get(&id)?;
            if !duration.is_finite() || duration <= 0. || duration > max_seconds {
                return None;
            }
            let subtitle_uri = text(row, "subtitle_uri");
            let has_subtitle = !subtitle_uri.is_empty() && Path::new(&subtitle_uri).is_file();
            Some(ShortAudioCandidate {
                id,
                name: text(row, "name"),
                duration,
                has_subtitle,
                is_short: true,
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        crate::audio_library::compare_audio_names(&left.name, &right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    candidates
}

/// Probe visible unmerged audios in `group` with bounded concurrency and return
/// all short clips (`<= max_seconds`) sorted in natural name order. Unreadable
/// or broken files are skipped without aborting the group scan.
pub fn scan_short_audios(
    lib: &Library,
    group: &str,
    max_seconds: f64,
    cancel: &Cancel,
) -> Result<Vec<ShortAudioCandidate>> {
    check(cancel)?;
    let rows = lib.list("listening_audios")?;
    let merges = Catalog::load(lib, &rows)?;
    let targets = rows
        .iter()
        .filter_map(|row| {
            if text(row, "practice_id") != group {
                return None;
            }
            let id = text(row, "id");
            if merges.hidden(&id) || merges.source_count(&id) > 0 {
                return None;
            }
            let path = PathBuf::from(text(row, "audio_uri"));
            path.is_file().then_some((id, path))
        })
        .collect::<Vec<_>>();
    if targets.len() < 2 {
        return Ok(Vec::new());
    }
    // Fail fast if ffprobe itself is missing instead of silently skipping every file.
    let _ = process::tool("ffprobe")?;
    let next = AtomicUsize::new(0);
    let durations = Mutex::new(BTreeMap::new());
    let workers = targets.len().min(4);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some((id, path)) = targets.get(index) else {
                        break;
                    };
                    if let Ok(duration) = probe_duration(path, cancel)
                        && let Ok(mut map) = durations.lock()
                    {
                        map.insert(id.clone(), duration);
                    }
                }
            });
        }
    });
    check(cancel)?;
    let durations = durations.into_inner().unwrap_or_default();
    Ok(select_short_candidates(
        &rows,
        &merges,
        group,
        &durations,
        max_seconds,
    ))
}

/// Filter and naturally sort all visible audios in `group` for the merge review
/// panel. Short unmerged clips (`<= max_seconds`) are flagged with `is_short = true`
/// so they are pre-selected by default, while longer or previously merged tracks
/// remain listed unchecked so users can merge short clips into them.
pub fn select_group_merge_candidates(
    rows: &[Row],
    merges: &Catalog,
    group: &str,
    durations: &BTreeMap<String, f64>,
    max_seconds: f64,
) -> Vec<ShortAudioCandidate> {
    let mut candidates = rows
        .iter()
        .filter_map(|row| {
            if text(row, "practice_id") != group {
                return None;
            }
            let id = text(row, "id");
            if merges.hidden(&id) {
                return None;
            }
            let duration = *durations.get(&id)?;
            if !duration.is_finite() || duration <= 0. {
                return None;
            }
            let subtitle_uri = text(row, "subtitle_uri");
            let has_subtitle = !subtitle_uri.is_empty() && Path::new(&subtitle_uri).is_file();
            let is_short = max_seconds.is_finite()
                && max_seconds > 0.
                && duration <= max_seconds
                && merges.source_count(&id) == 0;
            Some(ShortAudioCandidate {
                id,
                name: text(row, "name"),
                duration,
                has_subtitle,
                is_short,
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        crate::audio_library::compare_audio_names(&left.name, &right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    candidates
}

/// Probe all visible audios in `group` with bounded concurrency and return them
/// sorted in natural name order, marking unmerged short clips (`<= max_seconds`)
/// with `is_short = true`.
pub fn scan_group_merge_candidates(
    lib: &Library,
    group: &str,
    max_seconds: f64,
    cancel: &Cancel,
) -> Result<Vec<ShortAudioCandidate>> {
    check(cancel)?;
    let rows = lib.list("listening_audios")?;
    let merges = Catalog::load(lib, &rows)?;
    let targets = rows
        .iter()
        .filter_map(|row| {
            if text(row, "practice_id") != group {
                return None;
            }
            let id = text(row, "id");
            if merges.hidden(&id) {
                return None;
            }
            let path = PathBuf::from(text(row, "audio_uri"));
            path.is_file().then_some((id, path))
        })
        .collect::<Vec<_>>();
    if targets.len() < 2 {
        return Ok(Vec::new());
    }
    let _ = process::tool("ffprobe")?;
    let next = AtomicUsize::new(0);
    let durations = Mutex::new(BTreeMap::new());
    let workers = targets.len().min(4);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some((id, path)) = targets.get(index) else {
                        break;
                    };
                    if let Ok(duration) = probe_duration(path, cancel)
                        && let Ok(mut map) = durations.lock()
                    {
                        map.insert(id.clone(), duration);
                    }
                }
            });
        }
    });
    check(cancel)?;
    let durations = durations.into_inner().unwrap_or_default();
    Ok(select_group_merge_candidates(
        &rows,
        &merges,
        group,
        &durations,
        max_seconds,
    ))
}

fn first_subtitle_preview(subtitle_uri: &str) -> (bool, String) {
    if subtitle_uri.is_empty() {
        return (false, String::new());
    }
    let Ok(bytes) = fs::read(subtitle_uri) else {
        return (false, String::new());
    };
    let Ok(content) = std::str::from_utf8(&bytes) else {
        return (false, String::new());
    };
    let cues = subtitles::parse(content);
    let Some(first) = cues.iter().find(|c| !c.text.trim().is_empty()) else {
        return (false, String::new());
    };
    let raw = first
        .text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let preview = if raw.chars().count() > 72 {
        let head: String = raw.chars().take(70).collect();
        format!("{head}…")
    } else {
        raw
    };
    (true, preview)
}

/// Inspect all constituent source audios of a merged audio (`target_id`) in
/// order, returning duration, first-cue subtitle preview, and segment offsets
/// inside the merged file (falling back to cumulative probed durations for
/// legacy merges created before segment offsets were stored).
pub fn inspect_merge_members(
    lib: &Library,
    target_id: &str,
    practice_id: &str,
    cancel: &Cancel,
) -> Result<Vec<MergeMemberItem>> {
    check(cancel)?;
    let rows = lib.rows("SELECT * FROM listening_audios", &[])?;
    let merges = Catalog::load(lib, &rows)?;
    let (source_ids, _) = merges.flatten_sources(target_id);
    ensure!(!source_ids.is_empty(), "所选音频不是合并音频");
    let by_id: BTreeMap<String, &Row> = rows.iter().map(|r| (text(r, "id"), r)).collect();
    let seg_map: BTreeMap<String, (f64, f64)> =
        merges.flatten_segments(target_id).unwrap_or_default();

    let mut items = Vec::with_capacity(source_ids.len());
    let mut running_offset = 0.0;
    let mut all_durations_known = true;
    for source_id in &source_ids {
        check(cancel)?;
        let Some(row) = by_id
            .get(source_id)
            .copied()
            .filter(|r| text(r, "practice_id") == practice_id)
        else {
            continue;
        };
        let audio_uri = text(row, "audio_uri");
        let subtitle_uri = text(row, "subtitle_uri");
        let file_exists = fs::metadata(&audio_uri).is_ok_and(|m| m.is_file() && m.len() > 0);
        let (has_subtitle, preview_text) = first_subtitle_preview(&subtitle_uri);
        let (duration, merged_start, merged_end) = if let Some(&(s, e)) = seg_map.get(source_id) {
            ((e - s).max(0.), Some(s), Some(e))
        } else if file_exists {
            match probe_duration(Path::new(&audio_uri), cancel) {
                Ok(dur) if dur.is_finite() && dur > 0. => {
                    let s = running_offset;
                    running_offset += dur;
                    (dur, Some(s), Some(running_offset))
                }
                _ => {
                    all_durations_known = false;
                    (0., None, None)
                }
            }
        } else {
            all_durations_known = false;
            (0., None, None)
        };
        items.push(MergeMemberItem {
            id: source_id.clone(),
            name: text(row, "name"),
            audio_uri,
            duration,
            preview_text,
            has_subtitle,
            merged_start,
            merged_end,
            file_exists,
        });
    }
    if seg_map.is_empty() && !all_durations_known {
        for item in &mut items {
            item.merged_start = None;
            item.merged_end = None;
        }
    }
    Ok(items)
}

fn remove_managed_file(lib: &Library, uri: &str) {
    if uri.is_empty() {
        return;
    }
    let path = Path::new(uri);
    let media_dir = lib.root.join("media");
    if let (Ok(canon_media), Ok(canon_file)) =
        (fs::canonicalize(&media_dir), fs::canonicalize(path))
        && canon_file.starts_with(&canon_media)
    {
        let _ = fs::remove_file(&canon_file);
    }
}

fn delete_merge_relationship_record(lib: &Library, target_id: &str) -> Result<()> {
    let records = lib.rows(
        "SELECT id, payload FROM ai_records WHERE kind='audio_merge'",
        &[],
    )?;
    let mut to_delete = Vec::new();
    for rec in records {
        if let Ok(rel) = serde_json::from_str::<Relationship>(&text(&rec, "payload"))
            && rel.target == target_id
        {
            to_delete.push(text(&rec, "id"));
        }
    }
    if to_delete.is_empty() {
        return Ok(());
    }
    let mut db = lib.db()?;
    let tx = db.transaction()?;
    for rec_id in to_delete {
        tx.execute("DELETE FROM ai_records WHERE id=?", [rec_id])?;
    }
    tx.commit()?;
    Ok(())
}

/// Apply per-member cull/delete decisions on a merged audio (`target_id`):
/// - If `keep_ids.len() >= 2`, builds a fresh merged audio first, then removes
///   the old merged record/files and deletes any `delete_ids`.
/// - If `keep_ids.len() <= 1`, dissolves the merge (restoring the remaining
///   kept source if any) and deletes any `delete_ids`.
pub fn recompose_merge(
    lib: &Library,
    target_id: &str,
    practice_id: &str,
    keep_ids: &[String],
    delete_ids: &[String],
    cancel: &Cancel,
) -> Result<RecomposeOutcome> {
    check(cancel)?;
    let rows = lib.rows("SELECT * FROM listening_audios", &[])?;
    let merges = Catalog::load(lib, &rows)?;
    let (source_ids, intermediate_ids) = merges.flatten_sources(target_id);
    ensure!(!source_ids.is_empty(), "所选音频不是合并音频");
    let source_set: BTreeSet<&str> = source_ids.iter().map(String::as_str).collect();
    let keep_set: BTreeSet<&str> = keep_ids.iter().map(String::as_str).collect();
    let delete_set: BTreeSet<&str> = delete_ids.iter().map(String::as_str).collect();
    ensure!(
        keep_set.is_disjoint(&delete_set),
        "同一条音频不能同时保留和删除"
    );
    ensure!(
        keep_ids.iter().all(|id| source_set.contains(id.as_str()))
            && delete_ids.iter().all(|id| source_set.contains(id.as_str())),
        "包含不属于当前合并音频的条目"
    );
    let removed_count = source_ids
        .iter()
        .filter(|id| !keep_set.contains(id.as_str()) && !delete_set.contains(id.as_str()))
        .count();
    let deleted_count = delete_set.len();
    ensure!(
        removed_count > 0 || deleted_count > 0,
        "没有需要移出或删除的音频"
    );

    let by_id: BTreeMap<String, &Row> = rows.iter().map(|r| (text(r, "id"), r)).collect();
    ensure!(by_id.contains_key(target_id), "原合并音频记录已不存在");

    // Collect target_id plus any nested intermediate merged audios to clean up.
    let mut old_merge_ids = Vec::with_capacity(1 + intermediate_ids.len());
    old_merge_ids.push(target_id.to_string());
    old_merge_ids.extend(intermediate_ids);
    let old_merge_uris: Vec<(String, String)> = old_merge_ids
        .iter()
        .filter_map(|id| by_id.get(id).copied())
        .map(|r| (text(r, "audio_uri"), text(r, "subtitle_uri")))
        .collect();

    let delete_uris: Vec<(String, String)> = delete_ids
        .iter()
        .filter_map(|id| by_id.get(id).copied())
        .map(|r| (text(r, "audio_uri"), text(r, "subtitle_uri")))
        .collect();

    let cleanup_old = |lib: &Library| -> Result<()> {
        for old_id in &old_merge_ids {
            delete_merge_relationship_record(lib, old_id)?;
        }
        let existing_old: Vec<String> = old_merge_ids
            .iter()
            .filter(|id| by_id.contains_key(id.as_str()))
            .cloned()
            .collect();
        if !existing_old.is_empty() {
            lib.delete_audio_records(practice_id, &existing_old)?;
        }
        for (audio_uri, subtitle_uri) in &old_merge_uris {
            remove_managed_file(lib, audio_uri);
            remove_managed_file(lib, subtitle_uri);
        }
        if !delete_ids.is_empty() {
            lib.delete_audio_records(practice_id, delete_ids)?;
            for (audio_uri, subtitle_uri) in &delete_uris {
                remove_managed_file(lib, audio_uri);
                remove_managed_file(lib, subtitle_uri);
            }
        }
        Ok(())
    };

    if keep_ids.len() >= 2 {
        let keep_rows: Vec<Row> = keep_ids
            .iter()
            .filter_map(|id| by_id.get(id).copied().cloned())
            .collect();
        ensure!(
            keep_rows.len() == keep_ids.len(),
            "部分保留的原音频已不存在，请刷新后重试"
        );
        // Build the new flat merged audio first so cancellation/failure leaves the old merge intact.
        let merged = merge(lib, &keep_rows, practice_id, cancel)?;
        cleanup_old(lib)?;
        Ok(RecomposeOutcome::Rebuilt {
            merged,
            removed_count,
            deleted_count,
        })
    } else {
        cleanup_old(lib)?;
        Ok(RecomposeOutcome::Dissolved {
            practice_id: practice_id.to_string(),
            remaining_id: keep_ids.first().cloned(),
            removed_count,
            deleted_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_library::ShortMergeSuggestion;

    fn audio_row(id: &str, group: &str, name: &str) -> Row {
        use serde_json::Value;
        let mut map = Row::new();
        map.insert("id".into(), Value::String(id.into()));
        map.insert("practice_id".into(), Value::String(group.into()));
        map.insert("name".into(), Value::String(name.into()));
        map.insert("audio_uri".into(), Value::String(String::new()));
        map.insert("subtitle_uri".into(), Value::String(String::new()));
        map
    }

    #[test]
    fn group_merge_lists_long_audios_unchecked_and_preselects_short_clips() {
        let rows = vec![
            audio_row("a10", "g1", "TOEFL26_S10"),
            audio_row("a1", "g1", "TOEFL26_S1"),
            audio_row("a2", "g1", "TOEFL26_S2"),
            audio_row("merged", "g1", "TOEFL26_Merged"),
            audio_row("hidden", "g1", "TOEFL26_S0"),
            audio_row("other", "g2", "OtherGroup_S1"),
        ];
        let mut merges = Catalog::default();
        merges.next.insert("hidden".into(), "merged".into());
        merges.targets.insert("merged".into(), 1);
        let durations = BTreeMap::from([
            ("a1".into(), 14.5),
            ("a2".into(), 3.2),
            ("a10".into(), 4.1),
            ("merged".into(), 8.0),
            ("hidden".into(), 2.0),
            ("other".into(), 3.0),
        ]);
        let items = select_group_merge_candidates(
            &rows,
            &merges,
            "g1",
            &durations,
            SHORT_AUDIO_MAX_SECONDS,
        );
        let names: Vec<_> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["TOEFL26_Merged", "TOEFL26_S1", "TOEFL26_S2", "TOEFL26_S10"]
        );
        let mut suggestion = ShortMergeSuggestion::new("g1".into(), items);
        assert_eq!(suggestion.short_count(), 2);
        assert_eq!(suggestion.selected_count(), 2);
        assert!(suggestion.selected.contains("a2"));
        assert!(suggestion.selected.contains("a10"));
        assert!(!suggestion.selected.contains("a1"));
        assert!(!suggestion.selected.contains("merged"));
        // User can manually check the long audio S1 to merge short clips onto it.
        suggestion.selected.insert("a1".into());
        assert_eq!(suggestion.selected_count(), 3);
        assert!((suggestion.selected_duration() - 21.8).abs() < 1e-6);
    }

    #[test]
    fn catalog_active_source_at_and_recompose_dissolve_work() {
        let root = std::env::temp_dir().join(format!("clarora-merge-recompose-{}", id()));
        let lib = Library::open(root.clone()).expect("library");
        let group = lib.practice("TestGroup").expect("group");
        let media = root.join("media");
        fs::create_dir_all(&media).expect("media dir");

        let s1_audio = media.join("s1.m4a");
        let s2_audio = media.join("s2.m4a");
        let s1_srt = media.join("s1.srt");
        let merged_audio = media.join("merged-m1.m4a");
        fs::write(&s1_audio, b"fake-s1").unwrap();
        fs::write(&s2_audio, b"fake-s2").unwrap();
        fs::write(
            &s1_srt,
            "1\n00:00:00,000 --> 00:00:03,000\nHello world from S1.\n",
        )
        .unwrap();
        fs::write(&merged_audio, b"fake-merged").unwrap();

        let db = lib.db().unwrap();
        for (aid, name, uri, srt) in [
            (
                "s1",
                "Clip 1",
                s1_audio.to_str().unwrap(),
                s1_srt.to_str().unwrap(),
            ),
            ("s2", "Clip 2", s2_audio.to_str().unwrap(), ""),
            ("m1", "Merged 2", merged_audio.to_str().unwrap(), ""),
        ] {
            let row = json!({
                "id": aid,
                "practice_id": group,
                "name": name,
                "audio_uri": uri,
                "subtitle_uri": srt,
                "created_at": now(),
            });
            insert(&db, "listening_audios", row.as_object().unwrap(), false).unwrap();
        }
        let rel = Relationship {
            target: "m1".into(),
            sources: vec!["s1".into(), "s2".into()],
            segments: vec![
                MergeSegment {
                    source_id: "s1".into(),
                    start: 0.0,
                    end: 3.4,
                },
                MergeSegment {
                    source_id: "s2".into(),
                    start: 3.4,
                    end: 6.8,
                },
            ],
        };
        let rec = json!({
            "id": id(),
            "kind": MERGE,
            "payload": serde_json::to_string(&rel).unwrap(),
            "created_at": now(),
        });
        insert(&db, "ai_records", rec.as_object().unwrap(), false).unwrap();
        drop(db);

        let rows = lib.rows("SELECT * FROM listening_audios", &[]).unwrap();
        let catalog = Catalog::load(&lib, &rows).unwrap();
        assert_eq!(catalog.active_source_at("m1", 1.2), Some("s1"));
        assert_eq!(catalog.active_source_at("m1", 4.0), Some("s2"));
        assert!(catalog.hidden("s1"));
        assert!(catalog.hidden("s2"));

        let cancel = Cancel::default();
        let members = inspect_merge_members(&lib, "m1", &group, &cancel).unwrap();
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].preview_text, "Hello world from S1.");
        assert!((members[0].duration - 3.4).abs() < 1e-6);

        // Keep s1, permanently delete s2 -> dissolves merge, deletes s2 & old merged file.
        let outcome =
            recompose_merge(&lib, "m1", &group, &["s1".into()], &["s2".into()], &cancel).unwrap();
        match outcome {
            RecomposeOutcome::Dissolved {
                remaining_id,
                removed_count,
                deleted_count,
                ..
            } => {
                assert_eq!(remaining_id.as_deref(), Some("s1"));
                assert_eq!(removed_count, 0);
                assert_eq!(deleted_count, 1);
            }
            _ => panic!("expected Dissolved"),
        }
        assert!(!merged_audio.exists());
        assert!(!s2_audio.exists());
        assert!(s1_audio.exists());
        let rows_after = lib.rows("SELECT * FROM listening_audios", &[]).unwrap();
        let catalog_after = Catalog::load(&lib, &rows_after).unwrap();
        assert!(!catalog_after.hidden("s1"));
        assert_eq!(rows_after.len(), 1);
        assert_eq!(text(&rows_after[0], "id"), "s1");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nested_merge_flattens_to_leaf_clips_and_cleans_intermediate_on_dissolve() {
        let root = std::env::temp_dir().join(format!("clarora-nested-merge-{}", id()));
        let lib = Library::open(root.clone()).expect("library");
        let group = lib.practice("NestedGroup").expect("group");
        let media = root.join("media");
        fs::create_dir_all(&media).expect("media dir");

        let files: Vec<(String, PathBuf)> = ["l21", "s1", "s2", "inner", "outer"]
            .into_iter()
            .map(|name| {
                let p = media.join(format!("{name}.m4a"));
                fs::write(&p, format!("fake-{name}")).unwrap();
                (name.to_string(), p)
            })
            .collect();

        let db = lib.db().unwrap();
        for (aid, path) in &files {
            let row = json!({
                "id": aid,
                "practice_id": group,
                "name": aid,
                "audio_uri": path.to_str().unwrap(),
                "subtitle_uri": "",
                "created_at": now(),
            });
            insert(&db, "listening_audios", row.as_object().unwrap(), false).unwrap();
        }
        let inner_rel = Relationship {
            target: "inner".into(),
            sources: vec!["s1".into(), "s2".into()],
            segments: vec![
                MergeSegment {
                    source_id: "s1".into(),
                    start: 0.0,
                    end: 2.0,
                },
                MergeSegment {
                    source_id: "s2".into(),
                    start: 2.0,
                    end: 5.0,
                },
            ],
        };
        let outer_rel = Relationship {
            target: "outer".into(),
            sources: vec!["l21".into(), "inner".into()],
            segments: vec![
                MergeSegment {
                    source_id: "l21".into(),
                    start: 0.0,
                    end: 3.0,
                },
                MergeSegment {
                    source_id: "inner".into(),
                    start: 3.0,
                    end: 8.0,
                },
            ],
        };
        for rel in [inner_rel, outer_rel] {
            let rec = json!({
                "id": id(),
                "kind": MERGE,
                "payload": serde_json::to_string(&rel).unwrap(),
                "created_at": now(),
            });
            insert(&db, "ai_records", rec.as_object().unwrap(), false).unwrap();
        }
        drop(db);

        let cancel = Cancel::default();
        let members = inspect_merge_members(&lib, "outer", &group, &cancel).unwrap();
        let ids: Vec<_> = members.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["l21", "s1", "s2"]);
        assert_eq!(members[1].merged_start, Some(3.0));
        assert_eq!(members[1].merged_end, Some(5.0));
        assert_eq!(members[2].merged_start, Some(5.0));
        assert_eq!(members[2].merged_end, Some(8.0));

        // Remove l21 and s2, keep only s1 -> cleans up both outer and inner merges.
        let outcome = recompose_merge(&lib, "outer", &group, &["s1".into()], &[], &cancel).unwrap();
        assert!(matches!(
            outcome,
            RecomposeOutcome::Dissolved {
                removed_count: 2,
                deleted_count: 0,
                ..
            }
        ));
        let rows_after = lib.rows("SELECT * FROM listening_audios", &[]).unwrap();
        let remaining_ids: BTreeSet<String> = rows_after.iter().map(|r| text(r, "id")).collect();
        assert_eq!(
            remaining_ids,
            BTreeSet::from(["l21".into(), "s1".into(), "s2".into()])
        );
        let catalog_after = Catalog::load(&lib, &rows_after).unwrap();
        assert!(!catalog_after.hidden("l21"));
        assert!(!catalog_after.hidden("s1"));
        assert!(!catalog_after.hidden("s2"));

        let _ = fs::remove_dir_all(&root);
    }
}
