//! Regression E2E suite locking down bugs fixed during iterations:
//! - Cross-cue subtitle annotation placement (second line leading word)
//! - In-memory `video_stars` cache parity with SQLite (single videos + Bilibili series)
//! - Long-video (2,500-cue) active cue lookup and translation detection
//! - Learning Skills persistence, Unicode/boundary matching, and book reload
//! - Multi-node daily DAG study plan invariants
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    annotations::{self, Anchor, Annotation},
    bilibili, clip_marks,
    data::{self, Card, Library},
    flashcard_play_mode::FlashcardPlayMode,
    language::TargetLang,
    learning_skill_extract,
    learning_skills::{Skill, SkillBook},
    study_plan,
    subtitles::{self, Cue},
    video_library::Video,
    video_stars, video_subtitles,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub fn run(output: &Path, results: &mut Vec<Value>) -> Result<()> {
    let root = output.join(format!("regressions-{}", data::id()));
    let lib = Library::open(root.join("lib"))?;
    let mut cases = vec![];

    // 1. Cross-cue annotation placement: phrase ending cue 0 and starting cue 1
    //    must underline BOTH cue 0's tail ("in niche") and cue 1's leading word ("applications").
    {
        let cues = vec![
            Cue::with_parts(
                35.0,
                38.5,
                "Natural stuff survived only in niche",
                "几十年来，天然靛蓝只在小众",
                Some(TargetLang::Zh),
            ),
            Cue::with_parts(
                38.5,
                42.0,
                "applications and local traditions.",
                "用途和地方传统中得以保留。",
                Some(TargetLang::Zh),
            ),
        ];
        let anchor = Anchor {
            start: 35.0,
            end: 42.0,
            quote: "in niche applications".into(),
            cue_text: "Natural stuff survived only in niche applications and local traditions."
                .into(),
        };
        let annotation = Annotation::new("video", "video-cross-cue-1", &anchor, "小众应用场景");
        let placed = annotations::placements(&[annotation], &cues);
        let first_ranges = placed
            .get(&0)
            .context("cross-cue annotation missed first cue")?;
        let second_ranges = placed
            .get(&1)
            .context("cross-cue annotation dropped leading word on second cue")?;
        let first_orig = annotations::cue_original(&cues[0]);
        let second_orig = annotations::cue_original(&cues[1]);
        let first_slice: String = first_orig
            .chars()
            .skip(first_ranges[0].0.start)
            .take(first_ranges[0].0.end - first_ranges[0].0.start)
            .collect();
        let second_slice: String = second_orig
            .chars()
            .skip(second_ranges[0].0.start)
            .take(second_ranges[0].0.end - second_ranges[0].0.start)
            .collect();
        ensure!(
            first_slice == "in niche" && second_slice == "applications",
            "cross-cue placement slices mismatch: first={first_slice:?}, second={second_slice:?}"
        );
        cases.push(json!({
            "case": "cross-cue annotation underlines both cue 0 tail and cue 1 leading word",
            "passed": true,
            "first_slice": first_slice,
            "second_slice": second_slice
        }));
    }

    // 2. video_stars in-memory mirror parity with SQLite (prevents render-loop SQLite storms
    //    while guaranteeing exact agreement for single videos and multi-part Bilibili series).
    {
        let single_path = root.join("long-lecture.mp4");
        fs::write(&single_path, b"fixture-video")?;
        let single = Video {
            id: "v-single".into(),
            path: single_path.clone(),
            title: "Long Lecture".into(),
            group: String::new(),
            series: None,
            origin: None,
            keep_local: true,
        };
        let series = bilibili::Series {
            title: "Course Series".into(),
            base: "https://www.bilibili.com/video/BV1regression".into(),
            parts: vec![
                bilibili::Part {
                    number: 1,
                    title: "Part 1".into(),
                    duration: 1800.0,
                    path: Some(root.join("p1.mp4")),
                },
                bilibili::Part {
                    number: 2,
                    title: "Part 2".into(),
                    duration: 2100.0,
                    path: None,
                },
            ],
            current: Some(0),
            requested: 0,
        };
        let series_video = Video {
            id: "v-series".into(),
            path: root.join("p1.mp4"),
            title: "Course Series".into(),
            group: String::new(),
            series: Some(series.clone()),
            origin: None,
            keep_local: false,
        };
        let single_key = video_stars::video_key(&single);
        let part2_key = video_stars::part_key(&series, 1).context("missing part 2 key")?;

        // Initially unstarred.
        let cached = video_stars::load(&lib);
        ensure!(
            !video_stars::is_starred_in(&cached, &single_key)
                && !video_stars::video_starred_in(&cached, &single)
                && !video_stars::video_starred_in(&cached, &series_video)
                && video_stars::starred_parts_in(&cached, &series) == 0,
            "fresh library unexpectedly had starred videos"
        );

        // Star single video + part 2 of series.
        ensure!(video_stars::toggle(&lib, &single_key)?);
        ensure!(video_stars::toggle(&lib, &part2_key)?);
        let cached = video_stars::load(&lib);
        ensure!(
            video_stars::is_starred_in(&cached, &single_key)
                == video_stars::is_starred(&lib, &single_key)
                && video_stars::video_starred_in(&cached, &single)
                    == video_stars::video_starred(&lib, &single)
                && video_stars::video_starred_in(&cached, &series_video)
                    == video_stars::video_starred(&lib, &series_video)
                && video_stars::starred_parts_in(&cached, &series)
                    == video_stars::starred_parts(&lib, &series)
                && video_stars::starred_parts_in(&cached, &series) == 1,
            "cached video_stars diverged from SQLite after starring"
        );

        // Unstar part 2 and verify parity again.
        ensure!(!video_stars::toggle(&lib, &part2_key)?);
        let cached = video_stars::load(&lib);
        ensure!(
            !video_stars::video_starred_in(&cached, &series_video)
                && video_stars::starred_parts_in(&cached, &series) == 0
                && video_stars::video_starred_in(&cached, &single),
            "cached video_stars diverged from SQLite after unstarring"
        );
        cases.push(json!({
            "case": "video_stars in-memory cache matches SQLite across toggle on single and series",
            "passed": true
        }));
    }

    // 3. Long-video (2,500 cues, ~62 minutes) subtitle lookup & translation detection.
    {
        let mut english_only = Vec::with_capacity(2500);
        for i in 0..2500usize {
            let start = i as f64 * 1.5;
            let end = start + 1.3;
            english_only.push(Cue {
                track: None,
                start,
                end,
                text: format!("Sentence number {i} in a long video lecture."),
            });
        }
        ensure!(
            !subtitles::has_translation(&english_only, TargetLang::Zh)
                && !subtitles::has_translation(&english_only, TargetLang::Es),
            "English-only long transcript falsely reported translation"
        );
        ensure!(
            video_subtitles::active(&english_only, 0.0) == Some(0)
                && video_subtitles::active(&english_only, 1.35).is_none()
                && video_subtitles::active(&english_only, 1234.0 * 1.5 + 0.5) == Some(1234)
                && video_subtitles::active(&english_only, 2499.0 * 1.5 + 0.2) == Some(2499)
                && video_subtitles::active(&english_only, 2500.0 * 1.5).is_none(),
            "long-video active cue lookup returned wrong index"
        );
        let mut with_zh = english_only;
        with_zh[2499] = Cue::with_parts(
            2499.0 * 1.5,
            2499.0 * 1.5 + 1.3,
            "Final sentence.",
            "最后一句。",
            Some(TargetLang::Zh),
        );
        ensure!(
            subtitles::has_translation(&with_zh, TargetLang::Zh)
                && !subtitles::has_translation(&with_zh, TargetLang::Es),
            "translation detection missed trailing Zh cue or misclassified Es"
        );
        cases.push(json!({
            "case": "long-video 2500-cue active lookup and translation detection",
            "passed": true,
            "cue_count": 2500
        }));
    }

    // 4. Learning Skills persistence, Unicode/case/word-boundary matching & reload.
    {
        let skill_root = root.join("skills");
        fs::create_dir_all(&skill_root)?;
        let empty = SkillBook::load(&skill_root)?;
        ensure!(empty.skills().is_empty(), "new skill book should be empty");

        let created = Skill {
            id: String::new(),
            title: "qualifies as".into(),
            summary: "算得上是；符合……资格".into(),
            examples: vec!["That definitely qualifies as an interesting first day.".into()],
            patterns: vec!["qualifies as".into(), "café".into()],
            sources: vec!["regression-fixture".into()],
            enabled: true,
            ..Default::default()
        };
        let book = empty.upsert(&skill_root, &created)?;
        let saved = book
            .skills()
            .first()
            .cloned()
            .context("upserted skill missing from SkillBook")?;
        let book = SkillBook::load(&skill_root)?;
        let hits = book.matches("Oh wow, that definitely QUALIFIES AS a café moment.");
        ensure!(
            hits.len() == 2,
            "expected case-insensitive and accented skill matches, got: {hits:?}"
        );
        let non_boundary = book.matches("prequalifies assign");
        ensure!(
            non_boundary.is_empty(),
            "word boundary violated for learning skill match: {non_boundary:?}"
        );

        let target_examples = (0..learning_skill_extract::MAX_EXAMPLES - 1)
            .map(|index| format!("Existing {index}."))
            .collect::<Vec<_>>();
        let target_patterns = std::iter::once("desk".to_string())
            .chain(std::iter::once("front desk".to_string()))
            .chain(
                (0..learning_skill_extract::MAX_PATTERNS - 3).map(|index| format!("desk {index}")),
            )
            .collect::<Vec<_>>();
        ensure!(
            target_patterns.len() == learning_skill_extract::MAX_PATTERNS - 1,
            "regression fixture pattern count mismatch"
        );
        let target = Skill {
            id: saved.id.clone(),
            title: "desk terms".into(),
            summary: "图".repeat(learning_skill_extract::MAX_SUMMARY_CHARS - 4),
            examples: target_examples.clone(),
            patterns: target_patterns.clone(),
            sources: vec![],
            enabled: true,
            ..Default::default()
        };
        let draft = Skill {
            id: String::new(),
            title: "desk terms".into(),
            summary: "补充。再加一句更长的补充说明。".into(),
            examples: vec!["New one.".into(), "New two.".into(), "New three.".into()],
            patterns: vec!["desk".into(), "new desk".into(), "other desk".into()],
            sources: vec!["new source".into()],
            enabled: true,
            ..Default::default()
        };
        let merged = learning_skill_extract::append(&target, &draft)?;
        let last_example = learning_skill_extract::MAX_EXAMPLES - 1;
        let last_pattern = learning_skill_extract::MAX_PATTERNS - 1;
        ensure!(
            merged.summary.chars().count() <= learning_skill_extract::MAX_SUMMARY_CHARS
                && merged.summary.contains("补充。")
                && !merged.summary.contains("再加一句")
                && merged.examples.len() == learning_skill_extract::MAX_EXAMPLES
                && merged.examples[..last_example] == target_examples[..]
                && merged.examples[last_example] == "New one."
                && merged.patterns.len() == learning_skill_extract::MAX_PATTERNS
                && merged.patterns[..last_pattern] == target_patterns[..]
                && merged.patterns[last_pattern] == "new desk"
                && learning_skill_extract::skill_content_chars(&merged)
                    <= learning_skill_extract::MAX_SKILL_CHARS,
            "append exceeded concise limits: summary={:?} examples={:?} patterns={:?}",
            merged.summary,
            merged.examples,
            merged.patterns
        );
        cases.push(json!({
            "case": "generated Skill append keeps summary, examples and patterns within concise caps",
            "passed": true,
            "summary_chars": merged.summary.chars().count(),
            "examples": merged.examples.len(),
            "patterns": merged.patterns.len(),
        }));

        // 4b. Editable Skill constraints persist, reject overlong text and reset.
        {
            let custom = "优先记录固定搭配与易混点。";
            learning_skill_extract::save_constraints(&lib, custom)?;
            let reopened = Library::open(lib.root.clone())?;
            ensure!(
                learning_skill_extract::load_constraints(&lib) == custom
                    && learning_skill_extract::load_constraints(&reopened) == custom,
                "custom Skill constraints did not persist across reopen"
            );
            ensure!(
                learning_skill_extract::save_constraints(
                    &lib,
                    &"长".repeat(learning_skill_extract::MAX_CONSTRAINTS_CHARS + 1)
                )
                .is_err()
                    && learning_skill_extract::load_constraints(&lib) == custom,
                "overlong Skill constraints were accepted or replaced the saved text"
            );
            learning_skill_extract::save_constraints(&lib, "")?;
            ensure!(
                learning_skill_extract::load_constraints(&lib)
                    == learning_skill_extract::DEFAULT_CONSTRAINTS,
                "empty Skill constraints did not fall back to defaults"
            );
            cases.push(json!({
                "case": "learning Skill generation constraints persist, reject overflow and reset",
                "passed": true
            }));
        }

        let mut disabled = saved.clone();
        disabled.enabled = false;
        let _ = book.upsert(&skill_root, &disabled)?;
        let reloaded = SkillBook::load(&skill_root)?;
        ensure!(
            reloaded
                .matches("That definitely qualifies as a hit.")
                .is_empty(),
            "disabled skill still matched after reload"
        );
        let _ = reloaded.delete(&skill_root, &saved.id)?;
        let after_delete = SkillBook::load(&skill_root)?;
        ensure!(
            after_delete.skills().is_empty(),
            "deleted skill remained in SkillBook"
        );

        // Local ZIP backup & restore must carry learning-skills.md durably for
        // both fresh libraries (Create) and existing libraries (Replace).
        let backup_src = Library::open(root.join(format!("skills-zip-src-{}", data::id())))?;
        let src_book = SkillBook::load(&backup_src.root)?;
        let _ = src_book.upsert(
            &backup_src.root,
            &Skill {
                id: String::new(),
                title: "take ... aback".into(),
                summary: "使大吃一惊".into(),
                examples: vec!["It took him completely aback.".into()],
                patterns: vec!["take ... aback".into()],
                sources: vec!["backup-fixture".into()],
                enabled: true,
                ..Default::default()
            },
        )?;
        let archive_path = root.join(format!("skills-backup-{}.zip", data::id()));
        clarora_gpui::backup::export_local(&backup_src, &archive_path)?;

        let fresh_dst = Library::open(root.join(format!("skills-zip-fresh-{}", data::id())))?;
        clarora_gpui::backup::import_local(&fresh_dst, &archive_path)?;
        let fresh_book = SkillBook::load(&fresh_dst.root)?;
        ensure!(
            fresh_book.skills().len() == 1 && fresh_book.skills()[0].title == "take ... aback",
            "local ZIP restore did not create learning-skills.md: {:?}",
            fresh_book.skills()
        );

        let existing_dst = Library::open(root.join(format!("skills-zip-exist-{}", data::id())))?;
        let _ = SkillBook::load(&existing_dst.root)?.upsert(
            &existing_dst.root,
            &Skill {
                id: String::new(),
                title: "old skill".into(),
                summary: "旧技能".into(),
                examples: vec![],
                patterns: vec!["old skill".into()],
                sources: vec![],
                enabled: true,
                ..Default::default()
            },
        )?;
        clarora_gpui::backup::import_local(&existing_dst, &archive_path)?;
        let merged_book = SkillBook::load(&existing_dst.root)?;
        ensure!(
            merged_book.skills().len() == 2
                && merged_book.skills().iter().any(|s| s.title == "old skill")
                && merged_book
                    .skills()
                    .iter()
                    .any(|s| s.title == "take ... aback"),
            "local ZIP restore must merge learning-skills.md without dropping local skills: {:?}",
            merged_book.skills()
        );
        // Re-importing the same backup must stay idempotent (no duplicate IDs).
        clarora_gpui::backup::import_local(&existing_dst, &archive_path)?;
        let idempotent_book = SkillBook::load(&existing_dst.root)?;
        ensure!(
            idempotent_book.skills().len() == 2,
            "repeated local ZIP restore duplicated skills: {:?}",
            idempotent_book.skills()
        );
        cases.push(json!({
            "case": "learning skills upsert/match/boundary/disable/delete/zip-backup-merge persistence",
            "passed": true
        }));
    }

    // 5. Daily multi-node DAG study plan structural invariants.
    {
        let goal = study_plan::PlanGoal {
            daily_minutes: 180,
            ..study_plan::PlanGoal::default()
        };
        let plan = study_plan::build_offline_plan(&lib, &goal)?;
        plan.validate_dag()?;
        let day1: Vec<_> = plan.chapters[0]
            .stations
            .iter()
            .filter(|s| s.day_index == 1)
            .collect();
        ensure!(
            day1.len() >= 3,
            "3h/day study plan should generate multi-node daily DAG, got {} nodes",
            day1.len()
        );
        let parallel_roots = day1.iter().filter(|s| s.depends_on.is_empty()).count();
        let converged = day1.iter().any(|s| s.depends_on.len() >= 2);
        ensure!(
            parallel_roots >= 2 && converged,
            "day 1 diamond DAG missing parallel roots ({parallel_roots}) or convergence ({converged})"
        );
        cases.push(json!({
            "case": "daily multi-node diamond DAG has parallel roots and convergence",
            "passed": true,
            "day1_nodes": day1.len(),
            "parallel_roots": parallel_roots
        }));
    }

    // -------------------------------------------------------------------------
    // Case 6: Video subtitle cache clearing on RemoveAndDelete
    // -------------------------------------------------------------------------
    {
        let clear_video = lib.root.join("media/clear-subtitles-target.mp4");
        let keep_video = lib.root.join("media/keep-subtitles-target.mp4");
        fs::write(&clear_video, b"clear video fixture")?;
        fs::write(&keep_video, b"keep video fixture")?;
        let mut collection = clarora_gpui::video_library::Collection::load(&lib)?;
        let ids = collection.add(&[clear_video.clone(), keep_video.clone()], None)?;
        collection.save(&lib)?;
        let cancel = clarora_gpui::process::cancel_token();
        let sample_cues = vec![Cue {
            start: 0.0,
            end: 2.0,
            text: "Hello subtitle cache.".into(),
            track: None,
        }];
        let clear_srt = video_subtitles::save(&lib, &clear_video, &sample_cues, &cancel)?;
        let keep_srt = video_subtitles::save(&lib, &keep_video, &sample_cues, &cancel)?;
        ensure!(
            std::path::Path::new(&clear_srt).is_file() && std::path::Path::new(&keep_srt).is_file(),
            "subtitle cache files were not created"
        );
        let clear_plan =
            video_subtitles::ClearPlan::for_paths(&lib, std::slice::from_ref(&clear_video))?;
        fs::remove_file(&clear_video)?;
        collection.remove(&ids[0])?;
        collection.save(&lib)?;
        let cleared = clear_plan.execute(&lib)?;
        let remaining_refs: i64 = lib.db()?.query_row(
            "SELECT COUNT(*) FROM app_settings WHERE value=?",
            rusqlite::params![&clear_srt],
            |row| row.get(0),
        )?;
        let kept_cues = video_subtitles::load(&lib, &keep_video)?;
        ensure!(
            cleared > 0
                && remaining_refs == 0
                && !std::path::Path::new(&clear_srt).exists()
                && std::path::Path::new(&keep_srt).is_file()
                && kept_cues.len() == 1
                && kept_cues[0].text == "Hello subtitle cache.",
            "subtitle cache clear failed: cleared={cleared}, remaining_refs={remaining_refs}, clear_srt_exists={}, keep_srt_exists={}, kept_cues={}",
            std::path::Path::new(&clear_srt).exists(),
            std::path::Path::new(&keep_srt).is_file(),
            kept_cues.len()
        );
        cases.push(json!({
            "case": "video RemoveAndDelete clears target subtitle cache while preserving other videos",
            "cleared_keys": cleared,
            "passed": true
        }));

        // Orphaned subtitle cache left behind after removing a video without clearing subtitles
        // is discovered and cleaned by preview_unreferenced_video / clean_unreferenced_video,
        // while still-referenced video subtitles remain protected.
        let orphan_video = lib.root.join("media/orphan-sub-video.mp4");
        fs::write(&orphan_video, b"orphan subtitle video fixture")?;
        let orphan_ids = collection.add(std::slice::from_ref(&orphan_video), None)?;
        collection.save(&lib)?;
        let orphan_cues = vec![Cue {
            start: 0.0,
            end: 2.0,
            text: "Orphaned subtitle preview text.".into(),
            track: None,
        }];
        let orphan_srt = video_subtitles::save(&lib, &orphan_video, &orphan_cues, &cancel)?;
        fs::remove_file(&orphan_video)?;
        collection.remove(&orphan_ids[0])?;
        collection.save(&lib)?;

        let unreferenced =
            clarora_gpui::local_cache::preview_unreferenced_video(&lib, &[], &cancel)?;
        let orphan_entry = unreferenced
            .iter()
            .find(|entry| {
                entry.kind == clarora_gpui::local_cache::UnreferencedKind::Subtitle
                    && entry.path == std::path::Path::new(&orphan_srt)
            })
            .cloned()
            .context("orphaned video subtitle cache was not discovered")?;
        ensure!(
            orphan_entry
                .name
                .contains("Orphaned subtitle preview text.")
                && !unreferenced
                    .iter()
                    .any(|entry| entry.path == std::path::Path::new(&keep_srt)),
            "unexpected orphan subtitle preview result: name={:?}",
            orphan_entry.name
        );
        let summary = clarora_gpui::local_cache::clean_unreferenced_video(
            &lib,
            std::slice::from_ref(&orphan_entry),
            &[],
            &cancel,
        )?;
        let orphan_refs: i64 = lib.db()?.query_row(
            "SELECT COUNT(*) FROM app_settings WHERE value=?",
            rusqlite::params![&orphan_srt],
            |row| row.get(0),
        )?;
        ensure!(
            summary.files == 1
                && summary.skipped == 0
                && orphan_refs == 0
                && !std::path::Path::new(&orphan_srt).exists()
                && std::path::Path::new(&keep_srt).is_file()
                && video_subtitles::load(&lib, &keep_video)?.len() == 1,
            "orphan subtitle cleanup failed: files={}, skipped={}, orphan_refs={orphan_refs}",
            summary.files,
            summary.skipped
        );
        cases.push(json!({
            "case": "unreferenced cache cleanup discovers and removes orphaned video subtitle caches",
            "preview_name": orphan_entry.name,
            "passed": true
        }));

        // ---------------------------------------------------------------------
        // Case 7: Comprehensive disk cleanup & zero-leak invariants
        // ---------------------------------------------------------------------
        // 7a. Overwriting subtitles for a video cleans up the unreferenced old .srt file.
        let overwritten_srt = video_subtitles::save(&lib, &keep_video, &sample_cues, &cancel)?;
        ensure!(
            overwritten_srt != keep_srt
                && std::path::Path::new(&overwritten_srt).is_file()
                && !std::path::Path::new(&keep_srt).exists(),
            "overwriting video subtitles leaked old .srt: old_exists={}, new_exists={}",
            std::path::Path::new(&keep_srt).exists(),
            std::path::Path::new(&overwritten_srt).is_file()
        );

        // 7b. Legacy 1-level downloads/<32-hex>/ orphan video + sidecar + empty dir cleanup
        let legacy_orphan_dir = lib.root.join("downloads/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let legacy_ref_dir = lib.root.join("downloads/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        fs::create_dir_all(&legacy_orphan_dir)?;
        fs::create_dir_all(&legacy_ref_dir)?;
        let legacy_orphan_mp4 = legacy_orphan_dir.join("orphan-legacy.mp4");
        let legacy_orphan_sidecar = legacy_orphan_dir.join(".clarora-video-source.json");
        let legacy_ref_mp4 = legacy_ref_dir.join("ref-legacy.mp4");
        fs::write(&legacy_orphan_mp4, b"legacy orphan video bytes")?;
        fs::write(&legacy_orphan_sidecar, b"{}")?;
        fs::write(&legacy_ref_mp4, b"legacy referenced video bytes")?;
        collection.add(std::slice::from_ref(&legacy_ref_mp4), None)?;
        collection.save(&lib)?;

        // 7c. Managed orphan media files + protected non-managed / focus-note files
        let orphan_tts = lib
            .root
            .join("media/tts-11111111111111111111111111111111.wav");
        let orphan_asr = lib
            .root
            .join("media/video-asr-22222222222222222222222222222222.mp3");
        let orphan_audio = lib.root.join("media/33333333333333333333333333333333.mp3");
        let orphan_audio_srt = lib
            .root
            .join("media/44444444444444444444444444444444-zh.srt");
        let orphan_clip = lib.root.join("media/55555555555555555555555555555555.mp4");
        let protected_focus_img = lib.root.join("media/focus-note-keep.png");
        let protected_user_file = lib.root.join("media/original.mp4");
        for p in [
            &orphan_tts,
            &orphan_asr,
            &orphan_audio,
            &orphan_audio_srt,
            &orphan_clip,
            &protected_focus_img,
            &protected_user_file,
        ] {
            fs::write(p, b"fixture bytes")?;
        }

        // 7d. Unreferenced recording + migration backup + waveform cache
        let recordings_dir = lib.root.join("recordings");
        fs::create_dir_all(&recordings_dir)?;
        let orphan_recording = recordings_dir.join("66666666666666666666666666666666.wav");
        fs::write(&orphan_recording, b"orphan recording wav")?;
        let orphan_recording_srt = recordings_dir.join("77777777777777777777777777777777.srt");
        fs::write(
            &orphan_recording_srt,
            b"1\n00:00:00,000 --> 00:00:01,000\norphan\n",
        )?;
        let orphan_batch_srt = lib
            .root
            .join("media/audio-batch-88888888888888888888888888888888-en.srt");
        fs::write(
            &orphan_batch_srt,
            b"1\n00:00:00,000 --> 00:00:01,000\norphan\n",
        )?;
        let migration_backup = lib.root.join("clarora.db.video-model-pre-v2");
        fs::write(&migration_backup, b"old migration backup db")?;
        let waveforms_dir = lib.root.join("waveforms");
        fs::create_dir_all(&waveforms_dir)?;
        let orphan_waveform = waveforms_dir.join("sample-waveform.json");
        fs::write(&orphan_waveform, b"{\"peaks\":[1,2,3]}")?;

        let discovered = clarora_gpui::local_cache::preview_unreferenced_video(&lib, &[], &cancel)?;
        let discovered_paths: std::collections::BTreeSet<_> =
            discovered.iter().map(|entry| entry.path.clone()).collect();
        let expected_orphans = [
            &legacy_orphan_mp4,
            &orphan_tts,
            &orphan_asr,
            &orphan_audio,
            &orphan_audio_srt,
            &orphan_clip,
            &orphan_recording,
            &orphan_recording_srt,
            &orphan_batch_srt,
            &migration_backup,
            &orphan_waveform,
        ];
        for expected in expected_orphans {
            ensure!(
                discovered_paths.contains(expected),
                "expected orphan cache was not discovered: {}",
                expected.display()
            );
        }
        for protected_path in [
            &legacy_ref_mp4,
            &protected_focus_img,
            &protected_user_file,
            std::path::Path::new(&overwritten_srt),
        ] {
            ensure!(
                !discovered_paths.contains(protected_path),
                "protected file was falsely listed as unreferenced: {}",
                protected_path.display()
            );
        }
        let to_clean: Vec<_> = discovered
            .into_iter()
            .filter(|entry| expected_orphans.contains(&&entry.path))
            .collect();
        let clean_summary =
            clarora_gpui::local_cache::clean_unreferenced_video(&lib, &to_clean, &[], &cancel)?;
        ensure!(
            clean_summary.files == expected_orphans.len() && clean_summary.skipped == 0,
            "comprehensive disk cleanup mismatch: files={}, skipped={}",
            clean_summary.files,
            clean_summary.skipped
        );
        for expected in expected_orphans {
            ensure!(
                !expected.exists(),
                "orphan cache still exists after cleanup: {}",
                expected.display()
            );
        }
        ensure!(
            !legacy_orphan_dir.exists()
                && legacy_ref_mp4.is_file()
                && protected_focus_img.is_file()
                && protected_user_file.is_file()
                && std::path::Path::new(&overwritten_srt).is_file()
                && lib.root.join("clarora.db").is_file(),
            "post-cleanup invariants failed (legacy dir or protected files)"
        );
        let startup_srt = recordings_dir.join("99999999999999999999999999999999.srt");
        let startup_wav = recordings_dir.join("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.wav");
        let startup_batch = lib
            .root
            .join("media/audio-batch-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-zh.srt");
        let startup_batch_legacy = lib
            .root
            .join("media/audio-batch-cccccccccccccccccccccccccccccccc.srt");
        fs::write(&startup_srt, b"leftover transcript")?;
        fs::write(&startup_wav, b"leftover conversion wav")?;
        fs::write(&startup_batch, b"leftover batch subtitle")?;
        fs::write(&startup_batch_legacy, b"leftover legacy batch subtitle")?;
        let startup_removed = clarora_gpui::local_cache::cleanup_orphan_transcription_temp(&lib)?;
        ensure!(
            startup_removed >= 4
                && !startup_srt.exists()
                && !startup_wav.exists()
                && !startup_batch.exists()
                && !startup_batch_legacy.exists(),
            "startup transcription cleanup left residual audio transcription files: removed={startup_removed}"
        );
        cases.push(json!({
            "case": "comprehensive disk cleanup covers subtitle overwrite, legacy downloads, orphan media, recordings, waveforms, and migration backup",
            "cleaned_files": clean_summary.files,
            "passed": true
        }));
    }

    // -------------------------------------------------------------------------
    // Case 8: Universal web article import (validation + WordPress EPUB)
    // -------------------------------------------------------------------------
    {
        let cancel = clarora_gpui::process::cancel_token();
        for rejected in [
            "http://127.0.0.1/test",
            "http://localhost:8080/a",
            "http://[::1]/test",
            "http://10.0.0.1/a",
            "http://169.254.169.254/latest/meta-data",
            "http://100.64.0.1/a",
            "http://224.0.0.1/a",
            "file:///etc/passwd",
        ] {
            ensure!(
                clarora_gpui::web_doc::validate_web_url(rejected).is_err(),
                "unsafe or unsupported URL was accepted: {rejected}"
            );
        }
        let article_url = "https://dailypapert.com/eight-big-ideas-behind-the-constructionist-learning-lab/?utm_source=chatgpt.com";
        ensure!(
            clarora_gpui::web_doc::validate_web_url(article_url).is_ok(),
            "valid public article URL was rejected: {article_url}"
        );

        let fixture_html = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<title>Building a Constructionist Learning Lab | Daily Papert</title>
<meta property="og:site_name" content="Daily Papert"/>
<meta name="author" content="Seymour Papert"/>
<link rel="canonical" href="https://dailypapert.com/eight-big-ideas-behind-the-constructionist-learning-lab/"/>
</head>
<body>
<nav>NAV_MENU_BOILERPLATE Home About</nav>
<header>HEADER_BOILERPLATE Site header</header>
<article>
<div class="entry-content">
<h1>Building a Constructionist Learning Lab</h1>
<p>The constructionist learning lab is a place where learners build real things with real tools and share their work with the community.</p>
<h2>Eight big ideas</h2>
<p>Every idea in the lab connects making, thinking and reflecting so that projects grow naturally from the interests of the students.</p>
<blockquote>Learning happens best when people build something meaningful that they can discuss with others.</blockquote>
<ul>
<li>Use technology as building material.</li>
<li>Support learning by doing.</li>
</ul>
<aside class="sidebar">SIDEBAR_BOILERPLATE Related links</aside>
<div class="comments">COMMENT_BOILERPLATE Great article</div>
<script>window.__SCRIPT_BOILERPLATE__ = "SCRIPT_BOILERPLATE";</script>
</div>
</article>
<footer>FOOTER_BOILERPLATE copyright</footer>
</body>
</html>"#;
        let epub = clarora_gpui::web_doc::build_epub_from_html(
            &lib,
            fixture_html,
            article_url,
            false,
            &cancel,
        )?;
        ensure!(
            epub.is_file()
                && epub.extension().and_then(|ext| ext.to_str()) == Some("epub")
                && epub.parent() == Some(lib.root.join("pdf").as_path()),
            "web article EPUB was not written into the library pdf directory: {}",
            epub.display()
        );
        let reading = clarora_gpui::ebook::open(&lib, &epub, false, &cancel)?;
        ensure!(
            reading.book.title == "Building a Constructionist Learning Lab",
            "web article title mismatch: {:?}",
            reading.book.title
        );
        ensure!(
            reading.book.author == "Seymour Papert",
            "web article author mismatch: {:?}",
            reading.book.author
        );
        let text = reading
            .book
            .pages
            .iter()
            .map(|page| page.text())
            .collect::<Vec<_>>()
            .join("\n");
        ensure!(
            text.contains(
                "The constructionist learning lab is a place where learners build real things"
            ),
            "web article paragraph missing from EPUB"
        );
        ensure!(
            reading.book.pages.iter().any(|page| {
                page.blocks
                    .iter()
                    .any(|block| block.heading == 2 && block.text == "Eight big ideas")
            }),
            "web article heading missing from EPUB"
        );
        ensure!(
            text.contains("Learning happens best when people build something meaningful"),
            "web article quote missing from EPUB"
        );
        ensure!(
            text.contains("Use technology as building material.")
                && text.contains("Support learning by doing."),
            "web article list items missing from EPUB"
        );
        for boilerplate in [
            "NAV_MENU_BOILERPLATE",
            "HEADER_BOILERPLATE",
            "SIDEBAR_BOILERPLATE",
            "COMMENT_BOILERPLATE",
            "SCRIPT_BOILERPLATE",
            "FOOTER_BOILERPLATE",
        ] {
            ensure!(
                !text.contains(boilerplate),
                "web article boilerplate leaked into EPUB: {boilerplate}"
            );
        }
        cases.push(json!({
            "case": "web_doc validates URLs and imports a WordPress article into EPUB without boilerplate",
            "title": reading.book.title,
            "passed": true
        }));
    }

    // -------------------------------------------------------------------------
    // Case 9: ChineseFirst flashcard play mode pure contract and persistence.
    // -------------------------------------------------------------------------
    {
        ensure!(
            FlashcardPlayMode::parse("zh_first") == FlashcardPlayMode::ChineseFirst
                && FlashcardPlayMode::ChineseFirst.serialize() == "zh_first"
                && FlashcardPlayMode::parse(&FlashcardPlayMode::ChineseFirst.serialize())
                    == FlashcardPlayMode::ChineseFirst,
            "zh_first did not round-trip through parse/serialize"
        );
        ensure!(
            FlashcardPlayMode::ChineseFirst.is_chinese_first()
                && !FlashcardPlayMode::Once.is_chinese_first()
                && !FlashcardPlayMode::Loop.is_chinese_first()
                && !FlashcardPlayMode::BlindThenReveal {
                    blind: 2,
                    reveal: 2
                }
                .is_chinese_first(),
            "is_chinese_first disagreed with the enum variants"
        );
        ensure!(
            FlashcardPlayMode::ALL
                == [
                    FlashcardPlayMode::Once,
                    FlashcardPlayMode::Loop,
                    FlashcardPlayMode::ChineseFirst,
                    FlashcardPlayMode::BlindThenReveal {
                        blind: 2,
                        reveal: 2
                    },
                    FlashcardPlayMode::BlindThenReveal {
                        blind: 3,
                        reveal: 3
                    },
                    FlashcardPlayMode::BlindThenReveal {
                        blind: 2,
                        reveal: 1
                    },
                ],
            "FlashcardPlayMode::ALL order or membership drifted: {:?}",
            FlashcardPlayMode::ALL
        );
        ensure!(
            FlashcardPlayMode::ChineseFirst.total_passes() == Some(1)
                && FlashcardPlayMode::ChineseFirst.blind_passes() == 0
                && !FlashcardPlayMode::ChineseFirst.repeats()
                && FlashcardPlayMode::Loop.repeats()
                && !FlashcardPlayMode::Once.repeats(),
            "ChineseFirst pass/blind/repeat helpers are inconsistent"
        );
        lib.set_setting(
            "flashcard_play_mode_regression",
            &FlashcardPlayMode::ChineseFirst.serialize(),
        )?;
        let persisted = lib.setting("flashcard_play_mode_regression")?;
        ensure!(
            !persisted.trim().is_empty()
                && FlashcardPlayMode::parse(&persisted) == FlashcardPlayMode::ChineseFirst,
            "persisted zh_first setting did not parse back to ChineseFirst"
        );
        cases.push(json!({
            "case": "ChineseFirst flashcard play mode round-trips, is listed in ALL, and has once-only pass semantics",
            "serialized": persisted,
            "passed": true
        }));
    }

    // -------------------------------------------------------------------------
    // Case 10: Audio flashcard click-to-play word timing from provenance/SRT.
    // -------------------------------------------------------------------------
    {
        let clip_lib = Library::open(root.join("audio-card-words"))?;
        fs::create_dir_all(clip_lib.root.join("media"))?;
        let audio_path = clip_lib.root.join("media/source.wav");
        fs::write(&audio_path, b"wav-placeholder")?;
        let srt_path = clip_lib.root.join("media/source.srt");
        fs::write(
            &srt_path,
            "1\n00:00:00,000 --> 00:00:02,000\nAlpha beta gamma.\n\n2\n00:00:02,000 --> 00:00:04,000\nDelta epsilon zeta.\n",
        )?;
        clip_lib.put(
            "listening_practices",
            json!({"id":"p1","name":"Audio card source"}),
        )?;
        clip_lib.put(
            "listening_audios",
            json!({
                "id": "a1",
                "practice_id": "p1",
                "name": "Source",
                "audio_uri": audio_path.to_string_lossy(),
                "subtitle_uri": srt_path.to_string_lossy()
            }),
        )?;
        let clip_path = clip_lib.root.join("media/clipped.mp4");
        fs::write(&clip_path, b"clip-fixture")?;
        let cues = subtitles::parse(&fs::read_to_string(&srt_path)?);
        let (front, back) = subtitles::excerpt(&cues, 0.5, 2.7);
        clip_lib.put(
            "clip_cards",
            json!({
                "id": "c1",
                "en_text": front,
                "zh_text": back,
                "audio_uri": clip_path.to_string_lossy(),
                "start_ms": 0,
                "end_ms": 2200
            }),
        )?;
        let origin = clip_marks::Origin {
            source: clip_marks::Source::audio("a1"),
            start: 0.5,
            end: 2.7,
            instance_id: None,
        };
        clip_lib.put(
            "ai_records",
            json!({
                "id": "clip-origin:clip:c1",
                "kind": "clip_origin",
                "payload": serde_json::to_string(&origin)?,
                "created_at": data::now()
            }),
        )?;
        let card = Card {
            kind: "clip".into(),
            id: "c1".into(),
            front: front.clone(),
            back,
            media: clip_path.to_string_lossy().into(),
            start: 0.,
            end: 2.2,
        };
        let source_words = cues
            .iter()
            .filter(|cue| cue.end > 0.5 && cue.start < 2.7)
            .flat_map(subtitles::words)
            .filter(|word| word.end > 0.5001 && word.start < 2.6999)
            .collect::<Vec<_>>();
        let spans = clip_marks::audio_card_word_spans(&clip_lib, &card, 0.);
        ensure!(
            spans.len() == front.split_whitespace().count()
                && spans.len() == source_words.len()
                && spans.len() >= 4,
            "audio card word spans dropped words: spans={spans:?}, source={}, front={front:?}",
            source_words.len()
        );
        for (span, word) in spans.iter().zip(source_words.iter()) {
            let expected = (word.start - 0.5).clamp(0., 2.199);
            ensure!(
                (span.start - expected).abs() < 0.001
                    && span.start >= 0.
                    && span.end <= 2.2 + 0.001,
                "exported clip word span was not offset/clamped correctly: span={span:?}, expected={expected}, word={:?}@{}..{}",
                word.text,
                word.start,
                word.end
            );
        }
        ensure!(
            spans.last().unwrap().start > spans[0].start + 0.5,
            "audio card word spans did not progress across the clip"
        );

        // Edited text cannot reuse stale source alignment: fall back to the
        // stored clip range with monotonic proportional positions.
        let mut edited = card.clone();
        edited.front = "Edited words for fallback".into();
        let fallback = clip_marks::audio_card_word_spans(&clip_lib, &edited, 0.);
        ensure!(
            fallback.len() == 4
                && fallback[0].start == 0.
                && fallback
                    .windows(2)
                    .all(|pair| pair[0].start < pair[1].start)
                && fallback.last().unwrap().end <= 2.2 + 0.001,
            "edited audio card fallback spans were invalid: {fallback:?}"
        );

        // Discover segment cards reference the source file directly: word
        // times stay absolute within the card range.
        let mut segment = card;
        segment.id = "segment:a1:0.5".into();
        segment.front = front;
        segment.media = audio_path.to_string_lossy().into();
        segment.start = 0.5;
        segment.end = 2.7;
        let segment_spans = clip_marks::audio_card_word_spans(&clip_lib, &segment, 0.);
        ensure!(
            segment_spans.len() == source_words.len()
                && segment_spans
                    .iter()
                    .zip(source_words.iter())
                    .all(|(span, word)| {
                        let expected = word.start.clamp(0.5, 2.699);
                        (span.start - expected).abs() < 0.001
                            && span.start >= 0.5
                            && span.start <= 2.7
                    }),
            "segment audio card spans were not resolved in source media time: {segment_spans:?}"
        );
        cases.push(json!({
            "case": "audio flashcard click-to-play resolves word times from saved clip provenance, discover segments and edited-text fallback",
            "words": spans.len(),
            "passed": true
        }));
    }

    // -------------------------------------------------------------------------
    // Case 11: Flashcard playback mode composition, blind/reveal phase machine
    // and persisted legacy/custom pass values.
    // -------------------------------------------------------------------------
    {
        use clarora_gpui::flashcard_play_mode::{
            FlashcardPhase, FlashcardProgress, PlaybackChoice,
        };
        let persisted_modes = [
            ("once", FlashcardPlayMode::Once),
            ("loop", FlashcardPlayMode::Loop),
            ("zh_first", FlashcardPlayMode::ChineseFirst),
            ("zh_first:loop", FlashcardPlayMode::ChineseFirstLoop),
            (
                "zh_first:passes:4",
                FlashcardPlayMode::ChineseFirstPasses(4),
            ),
            ("passes:3", FlashcardPlayMode::Passes(3)),
            (
                "blind:2:1",
                FlashcardPlayMode::BlindThenReveal {
                    blind: 2,
                    reveal: 1,
                },
            ),
        ];
        for (value, mode) in persisted_modes {
            ensure!(
                FlashcardPlayMode::parse(value) == mode
                    && mode.serialize() == value
                    && FlashcardPlayMode::parse(&mode.serialize()) == mode,
                "play mode did not round-trip: value={value:?}, mode={mode:?}, serialized={:?}",
                mode.serialize()
            );
        }
        ensure!(
            FlashcardPlayMode::parse("zh_first:passes:1") == FlashcardPlayMode::ChineseFirst
                && FlashcardPlayMode::parse("passes:1") == FlashcardPlayMode::Once
                && FlashcardPlayMode::parse("passes:0") == FlashcardPlayMode::Once
                && FlashcardPlayMode::parse("passes:100") == FlashcardPlayMode::Once
                && FlashcardPlayMode::parse("zh_first:passes:abc") == FlashcardPlayMode::Once
                && FlashcardPlayMode::parse("blind:60:60") == FlashcardPlayMode::Once
                && FlashcardPlayMode::Passes(1).serialize() == "once"
                && FlashcardPlayMode::Passes(100).serialize() == "passes:99"
                && FlashcardPlayMode::ChineseFirstPasses(99).serialize() == "zh_first:passes:99",
            "invalid or boundary play mode values were not normalized"
        );
        ensure!(
            FlashcardPlayMode::ChineseFirstLoop.is_chinese_first()
                && FlashcardPlayMode::ChineseFirstLoop.is_loop()
                && FlashcardPlayMode::ChineseFirstLoop.total_passes().is_none()
                && FlashcardPlayMode::ChineseFirstLoop.repeats()
                && FlashcardPlayMode::ChineseFirstPasses(3).is_chinese_first()
                && FlashcardPlayMode::ChineseFirstPasses(3).total_passes() == Some(3)
                && FlashcardPlayMode::ChineseFirstPasses(3).custom_passes() == Some(3)
                && FlashcardPlayMode::ChineseFirstPasses(3).repeats()
                && FlashcardPlayMode::Passes(2).total_passes() == Some(2)
                && FlashcardPlayMode::Passes(2).custom_passes() == Some(2)
                && FlashcardPlayMode::Passes(2).repeats()
                && FlashcardPlayMode::ChineseFirst.custom_passes().is_none()
                && !FlashcardPlayMode::ChineseFirstLoop.is_blind(),
            "composed play mode helper contract drifted"
        );
        ensure!(
            FlashcardPlayMode::ChineseFirstLoop.with_playback(PlaybackChoice::Passes(4))
                == FlashcardPlayMode::ChineseFirstPasses(4)
                && FlashcardPlayMode::ChineseFirstPasses(4).with_playback(PlaybackChoice::Once)
                    == FlashcardPlayMode::ChineseFirst
                && FlashcardPlayMode::Loop.with_chinese_first(true)
                    == FlashcardPlayMode::ChineseFirstLoop
                && FlashcardPlayMode::ChineseFirstLoop.with_chinese_first(false)
                    == FlashcardPlayMode::Loop
                && FlashcardPlayMode::Once.with_playback(PlaybackChoice::Passes(99))
                    == FlashcardPlayMode::Passes(99)
                && FlashcardPlayMode::Once.with_playback(PlaybackChoice::Passes(200))
                    == FlashcardPlayMode::Passes(99)
                && FlashcardPlayMode::Once.with_playback(PlaybackChoice::Passes(1))
                    == FlashcardPlayMode::Once
                && FlashcardPlayMode::BlindThenReveal {
                    blind: 2,
                    reveal: 2,
                }
                .with_playback(PlaybackChoice::Loop)
                    == FlashcardPlayMode::BlindThenReveal {
                        blind: 2,
                        reveal: 2,
                    },
            "learning-order and playback composition lost a mode or blind guard"
        );
        ensure!(
            FlashcardPlayMode::ChineseFirstLoop.learning_label(true) == "中英"
                && FlashcardPlayMode::ChineseFirstLoop.playback_label(true) == "循环"
                && FlashcardPlayMode::ChineseFirstPasses(3).playback_label(true) == "3 遍"
                && FlashcardPlayMode::Passes(4).playback_label(false) == "4 pasadas"
                && FlashcardPlayMode::BlindThenReveal {
                    blind: 2,
                    reveal: 1,
                }
                .learning_label(true)
                    == "盲听 2 + 显字 1",
            "flashcard mode labels lost the composed Chinese-first/blind wording"
        );

        let blind = FlashcardPlayMode::BlindThenReveal {
            blind: 2,
            reveal: 1,
        };
        let mut progress = FlashcardProgress::start();
        ensure!(
            progress.blind_active(blind, true)
                && progress.phase(blind, true)
                    == Some(FlashcardPhase::Blind {
                        current: 1,
                        total: 2
                    })
                && !progress.blind_active(blind, false)
                && progress.phase(blind, false).is_none(),
            "blind listening did not mask only audio cards on its first pass"
        );
        progress.sync_pass(blind, 2);
        ensure!(
            progress.pass() == 2
                && progress.blind_active(blind, true)
                && progress.phase(blind, true)
                    == Some(FlashcardPhase::Blind {
                        current: 2,
                        total: 2
                    }),
            "second blind pass moved out of the blind phase"
        );
        progress.sync_pass(blind, 3);
        ensure!(
            !progress.blind_active(blind, true)
                && progress.phase(blind, true)
                    == Some(FlashcardPhase::Reveal {
                        current: 1,
                        total: 1
                    }),
            "reveal pass remained masked or showed the wrong badge"
        );
        progress.finish(blind);
        ensure!(
            progress.finished() && progress.pass() == 3 && !progress.blind_active(blind, true),
            "finished blind-then-reveal returned to masked text"
        );
        let mut early = FlashcardProgress::start();
        early.reveal_text();
        ensure!(
            early.manual_reveal() && !early.blind_active(blind, true),
            "manual early text reveal did not lift the blind mask"
        );
        let timed = FlashcardPlayMode::Passes(3);
        let mut counted = FlashcardProgress::start();
        counted.sync_pass(timed, 99);
        ensure!(
            counted.pass() == 3,
            "bounded passes were not clamped to the mode total"
        );
        counted.finish(timed);
        ensure!(
            counted.finished() && counted.pass() == 3 && counted.phase(timed, true).is_none(),
            "bounded English-first passes showed a blind/reveal phase or wrong finish"
        );
        ensure!(
            FlashcardProgress::start()
                .phase(FlashcardPlayMode::ChineseFirst, true)
                .is_none()
                && !FlashcardProgress::start().blind_active(FlashcardPlayMode::ChineseFirst, true),
            "ChineseFirst unexpectedly entered blind listening"
        );
        cases.push(json!({
            "case": "flashcard playback modes round-trip, compose learning order/playback without dropping blind mode, and drive blind/reveal phases",
            "passed": true
        }));
    }

    let evidence = root.join("regressions-evidence.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({
            "passed": true,
            "cases": cases
        }))?,
    )?;
    results.push(json!({
        "workflow": "回归防护套件：跨句批注落位 / 星标内存缓存一致性 / 2500句长视频字幕 / Learning Skills / 多节点DAG学习计划 / 视频删除清字幕缓存 / 音频闪卡点词定位播放 / 闪卡播放模式组合与盲听阶段",
        "passed": true,
        "evidence": evidence
    }));
    Ok(())
}
