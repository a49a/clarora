//! Directed regression coverage for the shared matcher and local Skill
//! occurrence scanner using a real SQLite library and subtitle files.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    annotations::{self, Annotation},
    data::{self, Library},
    learning_skill_occurrences::{self, MAX_HITS, OccurrenceKind, OccurrenceTarget},
    learning_skills::{PatternMatcher, Skill, SkillBook},
    process,
    subtitles::Cue,
    video_library, video_subtitles,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(root.join(format!("skill-occurrences-{}", data::id())))?;
    let cancel = process::cancel_token();
    let media_dir = lib.root.join("media");
    fs::create_dir_all(&media_dir)?;
    let audio_path = media_dir.join("skill-occ-audio.wav");
    fs::write(&audio_path, b"fixture-audio")?;
    let subtitle_path = media_dir.join("skill-occ-audio.srt");
    fs::write(
        &subtitle_path,
        "1\n00:00:00,200 --> 00:00:00,600\nOrchid phrase appears here.\n\n\
         2\n00:00:00,800 --> 00:00:01,200\nNo matching words.\n\n\
         3\n00:00:01,400 --> 00:00:01,800\nORCHID PHRASE in caps.\n\n\
         4\n00:00:02,000 --> 00:00:02,400\nA café orchid phrase?\n",
    )?;
    let video_path = media_dir.join("skill-occ-video.mp4");
    fs::write(&video_path, b"fixture-video")?;

    lib.put(
        "listening_practices",
        json!({"id":"p1","name":"Audio Group"}),
    )?;
    lib.put(
        "listening_audios",
        json!({
            "id":"a1",
            "practice_id":"p1",
            "name":"Podcast Ep.12",
            "audio_uri":audio_path.to_string_lossy(),
            "subtitle_uri":subtitle_path.to_string_lossy()
        }),
    )?;

    let mut collection = video_library::Collection::load(&lib)?;
    collection.add(std::slice::from_ref(&video_path), None)?;
    collection.save(&lib)?;
    let video_cues = vec![
        Cue::with_parts(0.1, 0.5, "Orchid phrase on video.", "", None),
        Cue::with_parts(0.6, 0.9, "Nothing to see.", "", None),
        Cue::with_parts(1.0, 1.5, "Another orchid phrase.", "", None),
    ];
    video_subtitles::save(&lib, &video_path, &video_cues, &cancel)?;

    lib.put(
        "clip_cards",
        json!({
            "id":"clip-1",
            "en_text":"Orchid phrase clip card.",
            "zh_text":"片段卡",
            "audio_uri":audio_path.to_string_lossy(),
            "start_ms":800,
            "end_ms":1200
        }),
    )?;
    lib.put(
        "sentence_cards",
        json!({"id":"sentence-1","text":"An orchid phrase sentence card.","translation":"句子卡","notes":""}),
    )?;
    lib.put(
        "ai_cards",
        json!({"id":"ai-1","question":"What does orchid phrase mean?","answer":"测试","context_text":""}),
    )?;
    annotations::save(
        &lib,
        &Annotation {
            id: "ann-quote".into(),
            target_kind: annotations::AUDIO.into(),
            target_id: "a1".into(),
            start: 0.2,
            end: 0.6,
            quote: "orchid phrase".into(),
            cue_text: "Orchid phrase also in cue text.".into(),
            note: "quote annotation".into(),
            created_at: "2026-12-20 00:00:00".into(),
            updated_at: "2026-12-20 00:00:00".into(),
        },
    )?;
    annotations::save(
        &lib,
        &Annotation {
            id: "ann-cue".into(),
            target_kind: annotations::AUDIO.into(),
            target_id: "a1".into(),
            start: 0.8,
            end: 1.2,
            quote: "different words".into(),
            cue_text: "The cue says orchid phrase here.".into(),
            note: "cue annotation".into(),
            created_at: "2026-12-20 00:00:01".into(),
            updated_at: "2026-12-20 00:00:01".into(),
        },
    )?;

    // Shared matcher parity: Unicode folding, case folding and Latin word
    // boundaries stay identical between PatternMatcher and SkillBook.
    let matcher = PatternMatcher::from_patterns(&["orchid phrase".into(), "café".into()]);
    let sample =
        "Preorchid phrase miss orchid phrasebook. ORCHID PHRASE hits, cafe\u{301} and CAFÉ work.";
    let ranges = matcher.find_ranges(sample);
    let upper_start = sample
        .find("ORCHID PHRASE")
        .context("missing uppercase phrase")?;
    let decomposed_start = sample
        .find("cafe\u{301}")
        .context("missing decomposed cafe")?;
    let accented_start = sample.find("CAFÉ").context("missing accented CAFÉ")?;
    let expected_ranges = vec![
        upper_start..upper_start + "ORCHID PHRASE".len(),
        decomposed_start..decomposed_start + "cafe\u{301}".len(),
        accented_start..accented_start + "CAFÉ".len(),
    ];
    ensure!(
        ranges == expected_ranges,
        "shared matcher ranges mismatch: {ranges:?} != {expected_ranges:?}"
    );

    // Overlapping patterns must be sorted and merged into strictly
    // non-overlapping ranges before reaching StyledText highlights.
    let overlap_matcher = PatternMatcher::from_patterns(&[
        "taken aback".into(),
        "aback".into(),
        "take".into(),
        "take aback".into(),
    ]);
    let overlap_text = "I was taken aback; do not take aback the offer.";
    let overlap_ranges = overlap_matcher.find_ranges(overlap_text);
    let taken_start = overlap_text
        .find("taken aback")
        .context("missing taken aback")?;
    let take_aback_start = overlap_text
        .find("take aback")
        .context("missing take aback")?;
    let expected_overlap = vec![
        taken_start..taken_start + "taken aback".len(),
        take_aback_start..take_aback_start + "take aback".len(),
    ];
    ensure!(
        overlap_ranges == expected_overlap,
        "overlapping patterns were not merged: {overlap_ranges:?} != {expected_overlap:?}"
    );
    ensure!(
        overlap_ranges
            .windows(2)
            .all(|pair| pair[0].end < pair[1].start),
        "merged ranges still overlap or touch: {overlap_ranges:?}"
    );
    for range in &overlap_ranges {
        ensure!(
            overlap_text.is_char_boundary(range.start) && overlap_text.is_char_boundary(range.end),
            "merged range is not on a UTF-8 boundary: {range:?}"
        );
    }
    results.push(json!({
        "workflow": "Skill 匹配器：重叠 patterns 合并为严格递增且互不重叠的区间",
        "passed": true,
        "ranges": overlap_ranges.iter().map(|range| json!({"start":range.start,"end":range.end})).collect::<Vec<_>>()
    }));

    // Plan A: lightweight English lemmatization + explicit `...` / `…` bounded-gap
    // matching without allowing arbitrary gaps in ordinary multi-word patterns.
    let lemma_matcher = PatternMatcher::from_patterns(&[
        "take aback".into(),
        "expand".into(),
        "qualifies as".into(),
        "orchid phrase".into(),
    ]);
    let lemma_text = "She was taken aback when they expanded and kept expanding; \
         it qualifies as an orchid phrases win, not reexpand or expand123.";
    let lemma_slices: Vec<&str> = lemma_matcher
        .find_ranges(lemma_text)
        .into_iter()
        .map(|r| &lemma_text[r])
        .collect();
    ensure!(
        lemma_slices
            == vec![
                "taken aback",
                "expanded",
                "expanding",
                "qualifies as",
                "orchid phrases"
            ],
        "lemma matcher slices mismatch: {lemma_slices:?}"
    );
    let qualify_text = "That qualified as progress and may qualify as a breakthrough.";
    let qualify_slices: Vec<&str> = lemma_matcher
        .find_ranges(qualify_text)
        .into_iter()
        .map(|r| &qualify_text[r])
        .collect();
    ensure!(
        qualify_slices == vec!["qualified as", "qualify as"],
        "irregular/regular phrase lemma mismatch: {qualify_slices:?}"
    );

    // Explicit `...` and `…` bounded-gap patterns match 0..=3 intervening words
    // within the same clause and highlight only the matched head/tail segments.
    let gapped_matcher = PatternMatcher::from_patterns(&[
        "take ... aback".into(),
        "turn … down".into(),
        "not only ... but also".into(),
        "...".into(),
    ]);
    let gapped_hit = "It took him completely aback, so she turned the generous offer down.";
    let gapped_slices: Vec<&str> = gapped_matcher
        .find_ranges(gapped_hit)
        .into_iter()
        .map(|r| &gapped_hit[r])
        .collect();
    ensure!(
        gapped_slices == vec!["took", "aback", "turned", "down"],
        "gapped matcher should highlight only head/tail segments: {gapped_slices:?}"
    );
    let zero_gap = "I was completely taken aback.";
    let zero_gap_slices: Vec<&str> = gapped_matcher
        .find_ranges(zero_gap)
        .into_iter()
        .map(|r| &zero_gap[r])
        .collect();
    ensure!(
        zero_gap_slices == vec!["taken", "aback"],
        "zero-gap match mismatch: {zero_gap_slices:?}"
    );
    let frame_hit = "He not only wrote the book but also directed it.";
    let frame_slices: Vec<&str> = gapped_matcher
        .find_ranges(frame_hit)
        .into_iter()
        .map(|r| &frame_hit[r])
        .collect();
    ensure!(
        frame_slices == vec!["not only", "but also"],
        "multi-word frame match mismatch: {frame_slices:?}"
    );
    for blocked in [
        "It took one two three four aback.",
        "Let's take a break, then aback.",
        "Take this. Aback we go.",
        "Take a breath\naback soon.",
    ] {
        let blocked_ranges = gapped_matcher.find_ranges(blocked);
        ensure!(
            blocked_ranges.is_empty(),
            "gapped matcher must reject >3 words or cross-clause text `{blocked}`, got {blocked_ranges:?}"
        );
    }

    // Guard common regular verbs and closed-class words against noisy external
    // tables (`played -> play`, `extended -> extend`, `wanted -> want`,
    // `needed -> need`, and `as` must never match `ave`).
    let regular_matcher = PatternMatcher::from_patterns(&[
        "play".into(),
        "extend".into(),
        "want".into(),
        "need".into(),
        "as".into(),
    ]);
    let regular_text = "They played extended games and wanted what they needed on 5th Ave.";
    let regular_slices: Vec<&str> = regular_matcher
        .find_ranges(regular_text)
        .into_iter()
        .map(|r| &regular_text[r])
        .collect();
    ensure!(
        regular_slices == vec!["played", "extended", "wanted", "needed"],
        "regular inflection guard mismatch: {regular_slices:?}"
    );

    // Ordinary multi-word patterns without `...` must stay contiguous (Plan A).
    let contiguous_matcher = PatternMatcher::from_patterns(&["go on".into()]);
    let contiguous_hit = "The show went on while she goes on talking.";
    let contiguous_slices: Vec<&str> = contiguous_matcher
        .find_ranges(contiguous_hit)
        .into_iter()
        .map(|r| &contiguous_hit[r])
        .collect();
    ensure!(
        contiguous_slices == vec!["went on", "goes on"],
        "contiguous inflected phrase mismatch: {contiguous_slices:?}"
    );
    ensure!(
        contiguous_matcher
            .find_ranges("I will go to work on Monday.")
            .is_empty(),
        "ordinary multi-word pattern without `...` must not match across intervening words"
    );

    results.push(json!({
        "workflow": "Skill 匹配器：英语轻量词形还原与显式 `...` 有界插词匹配",
        "passed": true,
        "lemma_slices": lemma_slices,
        "gapped_slices": gapped_slices,
        "frame_slices": frame_slices,
        "contiguous_slices": contiguous_slices
    }));

    // A paused Skill still scans its saved patterns through the preview path.
    let skill_root = root.join(format!("skill-occurrences-skills-{}", data::id()));
    fs::create_dir_all(&skill_root)?;
    let skill_book = SkillBook::load(&skill_root)?;
    let paused_book = skill_book.upsert(
        &skill_root,
        &Skill {
            id: String::new(),
            title: "Paused orchid".into(),
            summary: "paused preview".into(),
            examples: vec![],
            patterns: vec!["orchid phrase".into()],
            sources: vec![],
            enabled: false,
            ..Default::default()
        },
    )?;
    let paused_skill = paused_book
        .skills()
        .first()
        .cloned()
        .context("paused skill missing after upsert")?;
    let reloaded = SkillBook::load(&skill_root)?;
    ensure!(
        !paused_skill.enabled && reloaded.matches(sample).is_empty(),
        "paused Skill must not highlight materials"
    );
    let mut enabled_skill = paused_skill.clone();
    enabled_skill.enabled = true;
    enabled_skill.patterns = vec!["orchid phrase".into(), "café".into()];
    let enabled_book = reloaded.upsert(&skill_root, &enabled_skill)?;
    let book_ranges = enabled_book
        .matches(sample)
        .into_iter()
        .map(|hit| hit.range)
        .collect::<Vec<_>>();
    ensure!(
        book_ranges == ranges,
        "SkillBook ranges {book_ranges:?} differ from preview ranges {ranges:?}"
    );

    // Real library scan across audio subtitles, video subtitles, cards and annotations.
    let snapshot = learning_skill_occurrences::scan(&lib, &paused_skill.patterns, &cancel)?;
    ensure!(
        snapshot.total_hits == 10 && snapshot.occurrences.len() == 10 && !snapshot.truncated,
        "expected 10 untruncated hits, got total={}, len={}, truncated={}",
        snapshot.total_hits,
        snapshot.occurrences.len(),
        snapshot.truncated
    );
    let by_kind = |kind: OccurrenceKind| {
        snapshot
            .occurrences
            .iter()
            .filter(|occ| occ.kind == kind)
            .collect::<Vec<_>>()
    };
    let audio_hits = by_kind(OccurrenceKind::Audio);
    let video_hits = by_kind(OccurrenceKind::Video);
    let card_hits = by_kind(OccurrenceKind::Card);
    let annotation_hits = by_kind(OccurrenceKind::Annotation);
    ensure!(
        audio_hits.len() == 3
            && video_hits.len() == 2
            && card_hits.len() == 3
            && annotation_hits.len() == 2,
        "per-kind counts mismatch: audio={}, video={}, card={}, annotation={}",
        audio_hits.len(),
        video_hits.len(),
        card_hits.len(),
        annotation_hits.len()
    );
    for occurrence in &snapshot.occurrences {
        ensure!(
            !occurrence.matched_ranges.is_empty(),
            "occurrence without matched ranges: {occurrence:?}"
        );
        for range in &occurrence.matched_ranges {
            ensure!(
                range.start < range.end && range.end <= occurrence.text.len(),
                "range out of bounds: {range:?} len={}",
                occurrence.text.len()
            );
            ensure!(
                occurrence.text.is_char_boundary(range.start)
                    && occurrence.text.is_char_boundary(range.end),
                "range not on char boundary: {range:?}"
            );
            let slice = &occurrence.text[range.clone()];
            ensure!(
                slice.eq_ignore_ascii_case("orchid phrase"),
                "matched range sliced {slice:?}, expected orchid phrase"
            );
        }
    }
    let audio_occ = audio_hits
        .iter()
        .find(|occ| {
            matches!(
                &occ.target,
                OccurrenceTarget::Audio {
                    audio_id,
                    practice_id,
                    start,
                    ..
                } if audio_id == "a1" && practice_id == "p1" && (*start - 1.4).abs() < 0.001
            )
        })
        .context("missing audio occurrence target at 1.4s")?;
    ensure!(
        audio_occ.material_label == "Podcast Ep.12"
            && audio_occ.location_label == "00:01"
            && audio_occ.audition.is_some()
            && audio_occ.media_available,
        "audio occurrence target/label/audition mismatch: {audio_occ:?}"
    );
    let video_occ = video_hits
        .iter()
        .find(|occ| {
            matches!(
                &occ.target,
                OccurrenceTarget::Video { path, start, .. }
                    if path == &video_path && (*start - 1.0).abs() < 0.001
            )
        })
        .context("missing video occurrence target at 1.0s")?;
    ensure!(
        video_occ.audition.is_some() && video_occ.media_available,
        "video occurrence lost audition media: {video_occ:?}"
    );
    let clip_occ = card_hits
        .iter()
        .find(|occ| {
            matches!(
                &occ.target,
                OccurrenceTarget::Card { kind, id } if kind == "clip" && id == "clip-1"
            )
        })
        .context("missing clip card occurrence")?;
    ensure!(
        clip_occ.audition.is_some() && clip_occ.media_available,
        "clip card occurrence missing audition range: {clip_occ:?}"
    );
    ensure!(
        card_hits.iter().any(|occ| matches!(
            &occ.target,
            OccurrenceTarget::Card { kind, id } if kind == "sentence" && id == "sentence-1"
        )) && card_hits.iter().any(|occ| matches!(
            &occ.target,
            OccurrenceTarget::Card { kind, id } if kind == "ai" && id == "ai-1"
        )),
        "sentence or AI card target missing"
    );
    let annotation_ids = annotation_hits
        .iter()
        .filter_map(|occ| match &occ.target {
            OccurrenceTarget::Annotation { id } => Some(id.as_str()),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    ensure!(
        annotation_ids == ["ann-cue", "ann-quote"].into_iter().collect(),
        "annotation targets mismatch: {annotation_ids:?}"
    );
    ensure!(
        annotation_hits.iter().any(|occ| {
            occ.text == "The cue says orchid phrase here."
                && occ
                    .matched_ranges
                    .iter()
                    .all(|range| occ.text[range.clone()].eq_ignore_ascii_case("orchid phrase"))
        }),
        "cue_text annotation occurrence did not carry matching byte ranges"
    );
    results.push(json!({
        "workflow": "Skill 多处命中扫描：真实 SQLite 音频/视频/闪卡/批注精确计数与字节区间",
        "passed": true,
        "total_hits": snapshot.total_hits,
        "kinds": {"audio":audio_hits.len(),"video":video_hits.len(),"card":card_hits.len(),"annotation":annotation_hits.len()}
    }));

    // Overlapping patterns in a real scan must publish merged, non-overlapping
    // ranges for every occurrence row.
    let overlap_snapshot = learning_skill_occurrences::scan(
        &lib,
        &["orchid phrase".into(), "phrase".into()],
        &cancel,
    )?;
    ensure!(
        overlap_snapshot.total_hits == 10
            && overlap_snapshot.occurrences.len() == 10
            && !overlap_snapshot.truncated,
        "overlapping pattern scan count mismatch: total={}, len={}, truncated={}",
        overlap_snapshot.total_hits,
        overlap_snapshot.occurrences.len(),
        overlap_snapshot.truncated
    );
    for occurrence in &overlap_snapshot.occurrences {
        ensure!(
            !occurrence.matched_ranges.is_empty(),
            "overlapping pattern occurrence without ranges: {occurrence:?}"
        );
        ensure!(
            occurrence
                .matched_ranges
                .windows(2)
                .all(|pair| pair[0].end < pair[1].start),
            "overlapping pattern occurrence ranges were not merged: {:?}",
            occurrence.matched_ranges
        );
        for range in &occurrence.matched_ranges {
            ensure!(
                range.start < range.end
                    && range.end <= occurrence.text.len()
                    && occurrence.text.is_char_boundary(range.start)
                    && occurrence.text.is_char_boundary(range.end),
                "overlapping pattern range out of bounds: {range:?} text={:?}",
                occurrence.text
            );
            ensure!(
                occurrence.text[range.clone()].eq_ignore_ascii_case("orchid phrase"),
                "overlapping pattern range sliced {:?}, expected orchid phrase",
                &occurrence.text[range.clone()]
            );
        }
    }
    results.push(json!({
        "workflow": "Skill 多处命中扫描：重叠 patterns 的命中区间合并且互不重叠",
        "passed": true,
        "total_hits": overlap_snapshot.total_hits
    }));

    // Upper bound: retain MAX_HITS rows while continuing to count all hits.
    let trunc_lib = Library::open(root.join(format!("skill-occurrences-trunc-{}", data::id())))?;
    let trunc_media = trunc_lib.root.join("media");
    fs::create_dir_all(&trunc_media)?;
    let trunc_audio = trunc_media.join("trunc.wav");
    fs::write(&trunc_audio, b"fixture-audio")?;
    let trunc_sub = trunc_media.join("trunc.srt");
    let mut body = String::new();
    for index in 0..75usize {
        let start_ms = 100 + index * 120;
        let end_ms = start_ms + 80;
        body.push_str(&format!(
            "{}\n{}\nOrchid phrase line {}.\n\n",
            index + 1,
            srt_timestamp(start_ms, end_ms),
            index
        ));
    }
    fs::write(&trunc_sub, body)?;
    trunc_lib.put("listening_practices", json!({"id":"pt","name":"Trunc"}))?;
    trunc_lib.put(
        "listening_audios",
        json!({
            "id":"at",
            "practice_id":"pt",
            "name":"Truncated audio",
            "audio_uri":trunc_audio.to_string_lossy(),
            "subtitle_uri":trunc_sub.to_string_lossy()
        }),
    )?;
    let truncated = learning_skill_occurrences::scan(&trunc_lib, &paused_skill.patterns, &cancel)?;
    ensure!(
        truncated.total_hits == 75
            && truncated.occurrences.len() == MAX_HITS
            && truncated.truncated,
        "truncation mismatch: total={}, len={}, truncated={}",
        truncated.total_hits,
        truncated.occurrences.len(),
        truncated.truncated
    );
    results.push(json!({
        "workflow": "Skill 多处命中扫描：超过上限保留前 60 处并统计总数",
        "passed": true,
        "total_hits": truncated.total_hits,
        "retained": truncated.occurrences.len()
    }));

    // Cancellation token and controller coalescing/cancel semantics.
    let cancelled = process::cancel_token();
    cancelled.store(true, Ordering::SeqCst);
    ensure!(
        learning_skill_occurrences::scan(&lib, &paused_skill.patterns, &cancelled).is_err(),
        "pre-cancelled token still produced scan results"
    );
    let mut worker = learning_skill_occurrences::Controller::default();
    worker.request(&lib, "old".into(), vec!["orchid phrase".into()]);
    worker.request(&lib, "new".into(), vec!["no-such-pattern-xyz".into()]);
    let started = Instant::now();
    loop {
        if let Some(response) = worker.poll() {
            ensure!(
                response.key == "new"
                    && response
                        .result
                        .as_ref()
                        .is_ok_and(|result| result.total_hits == 0),
                "coalesced worker published stale or wrong result: key={}",
                response.key
            );
            break;
        }
        ensure!(
            started.elapsed() < Duration::from_secs(8),
            "scan worker timeout"
        );
        thread::sleep(Duration::from_millis(10));
    }
    worker.request(&lib, "cancel".into(), vec!["orchid phrase".into()]);
    worker.cancel();
    ensure!(
        !worker.is_loading() && worker.poll().is_none(),
        "cancelled scan worker published results"
    );
    results.push(json!({
        "workflow": "Skill 多处命中扫描：取消令牌与后台控制器未发布过期结果",
        "passed": true
    }));
    Ok(())
}

fn srt_timestamp(start_ms: usize, end_ms: usize) -> String {
    let format = |value: usize| {
        format!(
            "{:02}:{:02}:{:02},{:03}",
            value / 3_600_000,
            (value / 60_000) % 60,
            (value / 1_000) % 60,
            value % 1_000
        )
    };
    format!("{} --> {}", format(start_ms), format(end_ms))
}
