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
}

const MERGE: &str = "audio_merge";
#[derive(Serialize, Deserialize)]
struct Relationship {
    target: String,
    sources: Vec<String>,
}
#[derive(Clone, Default)]
pub struct Catalog {
    next: BTreeMap<String, String>,
    targets: BTreeMap<String, usize>,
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
                if all_have_subtitles {
                    let decoded = hound::WavReader::open(&normalized)?;
                    let duration = decoded.duration() as f64 / decoded.spec().sample_rate as f64;
                    ensure!(
                        duration.is_finite() && duration > 0.,
                        "无法读取合并音频的真实解码时长"
                    );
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
                    offset += duration;
                }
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
