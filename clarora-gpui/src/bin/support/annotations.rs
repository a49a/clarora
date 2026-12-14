//! E2E coverage for timeline annotations: CRUD, re-anchor tolerance, flashcard
//! conversion, Markdown export, ZIP backup restore/remap and audio cleanup.
use super::*;
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    annotations::{self, Anchor, Annotation, CardAnnotationTarget, KIND},
    backup,
    clip_marks::{Origin, Source},
    data::{self, Library, text},
    language::TargetLang,
    subtitles::Cue,
    ui_language::UiLang,
    video_library, video_model, video_progress,
};
use serde_json::json;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

fn cue(start: f64, end: f64, source: &str, translation: &str) -> Cue {
    Cue::with_parts(start, end, source, translation, Some(TargetLang::Zh))
}

fn insert_audio(
    lib: &Library,
    practice: &str,
    group_name: &str,
    id: &str,
    name: &str,
) -> Result<()> {
    let media = lib.root.join("media");
    fs::create_dir_all(&media)?;
    let path = media.join(format!("{id}.mp3"));
    fs::write(&path, format!("ID3-{id}"))?;
    let db = lib.db()?;
    db.execute(
        "INSERT OR IGNORE INTO listening_practices(id, name, created_at) VALUES(?1, ?2, '2026-12-10 00:00:00')",
        rusqlite::params![practice, group_name],
    )?;
    db.execute(
        "INSERT INTO listening_audios(id, practice_id, name, audio_uri, subtitle_uri, created_at)
         VALUES(?1, ?2, ?3, ?4, '', '2026-12-10 00:00:00')",
        rusqlite::params![id, practice, name, path.to_string_lossy()],
    )?;
    Ok(())
}

/// Insert one already-cut audio clip flashcard plus its provenance, without
/// invoking FFmpeg. `origin` points back at the source audio [start, end].
fn insert_audio_clip_card(
    lib: &Library,
    audio_id: &str,
    card_id: &str,
    front: &str,
    start: f64,
    end: f64,
) -> Result<()> {
    let media = lib.root.join("media");
    fs::create_dir_all(&media)?;
    let clip = media.join(format!("{card_id}.mp4"));
    fs::write(&clip, b"clip-fixture")?;
    let db = lib.db()?;
    db.execute(
        "INSERT INTO clip_cards(id, en_text, zh_text, audio_uri, start_ms, end_ms, created_at)
         VALUES(?1, ?2, '', ?3, 0, ?4, '2026-12-10 00:00:00')",
        rusqlite::params![
            card_id,
            front,
            clip.to_string_lossy(),
            ((end - start) * 1000.) as u64
        ],
    )?;
    let origin = Origin {
        source: Source::audio(audio_id),
        start,
        end,
        instance_id: None,
    };
    db.execute(
        "INSERT INTO ai_records(id, kind, payload, created_at) VALUES(?1, 'clip_origin', ?2, ?3)",
        rusqlite::params![
            format!("clip-origin:clip:{card_id}"),
            serde_json::to_string(&origin)?,
            data::now()
        ],
    )?;
    Ok(())
}

/// Create a real video collection entry so the typed graph can resolve a
/// MediaInstance for the annotation target.
fn insert_video(lib: &Library, name: &str) -> Result<(PathBuf, String)> {
    let path = lib.root.join(format!("{name}.mp4"));
    fs::write(&path, b"video-fixture")?;
    lib.set_setting(
        "recent_videos",
        &serde_json::to_string(&vec![path.clone()])?,
    )?;
    lib.set_setting(video_model::MIGRATION_KEY, "")?;
    video_model::ensure_migrated(lib)?;
    let mut collection = video_library::Collection::load(lib)?;
    let video = collection
        .items
        .iter()
        .find(|video| video_progress::same_media_path(&video.path, &path))
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("视频未进入收藏库"))?;
    collection.select(&video.id)?;
    collection.save(lib)?;
    let instance = video_model::instance_for_path(lib, &path)?
        .ok_or_else(|| anyhow::anyhow!("视频未生成 MediaInstance"))?;
    Ok((path, instance))
}

fn insert_video_clip_card(
    lib: &Library,
    path: &Path,
    instance: &str,
    card_id: &str,
    front: &str,
    start: f64,
    end: f64,
) -> Result<()> {
    let media = lib.root.join("media");
    fs::create_dir_all(&media)?;
    let clip = media.join(format!("{card_id}.mp4"));
    fs::write(&clip, b"video-clip-fixture")?;
    let db = lib.db()?;
    db.execute(
        "INSERT INTO video_clips(id, en_text, zh_text, video_uri, created_at)
         VALUES(?1, ?2, '', ?3, '2026-12-10 00:00:00')",
        rusqlite::params![card_id, front, clip.to_string_lossy()],
    )?;
    let source = Source {
        page: "video".into(),
        key: Source::video(path).key,
        instance_id: Some(instance.into()),
    };
    let origin = Origin {
        source,
        start,
        end,
        instance_id: Some(instance.into()),
    };
    db.execute(
        "INSERT INTO ai_records(id, kind, payload, created_at) VALUES(?1, 'clip_origin', ?2, ?3)",
        rusqlite::params![
            format!("clip-origin:video:{card_id}"),
            serde_json::to_string(&origin)?,
            data::now()
        ],
    )?;
    Ok(())
}

pub fn run(output: &Path, results: &mut Vec<Value>) -> Result<()> {
    let root = output.join(format!("annotations-{}", data::id()));
    let lib = Library::open(root.join("lib"))?;
    insert_audio(&lib, "p-1", "听力", "audio-1", "Lesson 1")?;
    let cues = vec![
        cue(0., 2., "Hello world", "你好世界"),
        cue(2., 4., "Second line here", "第二行"),
    ];

    // 1. Create, list (timeline order), update and delete.
    let hello_anchor = Anchor {
        start: 0.,
        end: 2.,
        quote: "world".into(),
        cue_text: "Hello world".into(),
    };
    let line_anchor = Anchor {
        start: 2.,
        end: 4.,
        quote: "line".into(),
        cue_text: "Second line here".into(),
    };
    let mut hello = Annotation::new(
        annotations::AUDIO,
        "audio-1",
        &hello_anchor,
        "注意 world 的连读",
    );
    let line = Annotation::new(
        annotations::AUDIO,
        "audio-1",
        &line_anchor,
        "line 表示这一行",
    );
    // Save out of order to prove list sorting by timeline.
    annotations::save(&lib, &line)?;
    annotations::save(&lib, &hello)?;
    let loaded = annotations::list(&lib, annotations::AUDIO, "audio-1")?;
    ensure!(loaded.len() == 2, "批注应完整持久化");
    ensure!(
        loaded[0].id == hello.id && loaded[1].id == line.id,
        "批注列表未按时间轴排序"
    );
    ensure!(
        loaded[0].note == "注意 world 的连读" && loaded[0].target_kind == annotations::AUDIO,
        "批注内容或目标类型读取错误"
    );

    hello.note = "world 这里指世界，注意与 word 区分".into();
    hello.updated_at = data::now();
    annotations::save(&lib, &hello)?;
    let updated = annotations::list(&lib, annotations::AUDIO, "audio-1")?;
    ensure!(
        updated[0].note.contains("world 这里指世界"),
        "批注更新未落库"
    );
    ensure!(
        annotations::duplicate(&updated, &hello_anchor).is_some(),
        "同一句同一短语应识别为同一条批注以便平滑编辑"
    );

    let deleted = Annotation::new(
        annotations::AUDIO,
        "audio-1",
        &Anchor {
            start: 2.,
            end: 4.,
            quote: "Second".into(),
            cue_text: "Second line here".into(),
        },
        "待删除批注",
    );
    annotations::save(&lib, &deleted)?;
    ensure!(
        annotations::list(&lib, annotations::AUDIO, "audio-1")?.len() == 3,
        "新增批注数量错误"
    );
    annotations::delete(&lib, &deleted.id)?;
    ensure!(
        annotations::list(&lib, annotations::AUDIO, "audio-1")?.len() == 2,
        "删除批注未生效"
    );
    results.push(json!({"workflow":"批注增删改查与时间轴排序","passed":true}));

    // 2. Anchoring survives a regenerated transcript (time drift + case change)
    // and gracefully falls back when the cue disappears entirely.
    let placements = annotations::placements(&updated, &cues);
    let (range, _) = placements
        .get(&0)
        .and_then(|items| items.first())
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("未能在字幕中定位批注下划线"))?;
    let spans = annotations::word_char_spans("Hello world");
    ensure!(
        spans[1].start < range.end && spans[1].end > range.start,
        "批注下划线应覆盖所选单词"
    );

    let drifted = vec![
        cue(0.4, 2.35, "Hello, World!", "你好，世界！"),
        cue(2.45, 4.5, "Second Line Here", "第二行"),
    ];
    let drifted_map = annotations::placements(&updated, &drifted);
    ensure!(
        drifted_map.contains_key(&0) && drifted_map.contains_key(&1),
        "重转写时间漂移后批注未自动回挂"
    );
    ensure!(
        annotations::cue_index(&hello, &drifted) == Some(0)
            && annotations::cue_index(&line, &drifted) == Some(1),
        "重转写时间漂移后 cue 匹配错误"
    );

    let unrelated = vec![cue(60., 62., "Completely different text", "完全不同的内容")];
    ensure!(
        annotations::cue_index(&hello, &unrelated).is_none()
            && annotations::placements(&updated, &unrelated).is_empty(),
        "无匹配字幕时应安全兜底而不是错挂"
    );
    ensure!(
        annotations::list(&lib, annotations::AUDIO, "audio-1")?.len() == 2,
        "无法回挂的批注也必须保留在笔记列表"
    );
    results.push(json!({"workflow":"重转写时间漂移回挂与无匹配兜底","passed":true}));

    // 3. Markdown export includes the summary, timeline and quotes.
    let markdown = annotations::markdown("整篇总结：关注连读。", &updated, UiLang::Zh);
    for expected in [
        "# 音频笔记",
        "整篇总结：关注连读。",
        "## 时间轴批注",
        "- [00:00]",
        "**world**",
        "注意与 word 区分",
        "- [00:02]",
    ] {
        ensure!(markdown.contains(expected), "Markdown 缺少内容：{expected}");
    }
    let spanish = annotations::markdown("Resumen.", &updated, UiLang::Es);
    ensure!(
        spanish.contains("# Notas de audio") && spanish.contains("## Notas de la línea de tiempo"),
        "西班牙语 Markdown 标题错误"
    );
    ensure!(
        !markdown.contains("Clarora Inc")
            && !markdown.contains(lib.root.to_string_lossy().as_ref()),
        "Markdown 不应泄露无关信息"
    );
    results.push(json!({"workflow":"复制 Markdown 导出总结与时间轴批注","passed":true}));

    // 4. Annotation → sentence card reuses the existing flashcard store.
    let card = annotations::to_flashcard(&lib, &updated[0])?;
    let cards = lib.list("sentence_cards")?;
    ensure!(
        cards.iter().any(|row| text(row, "id") == card
            && text(row, "text") == "Hello world"
            && text(row, "translation").contains("world 这里指世界")),
        "批注转闪卡未写入句子卡"
    );
    results.push(json!({"workflow":"批注转闪卡复用现有句子卡","passed":true}));

    // 5. ZIP export/restore round trip.
    let archive = root.join("annotations-backup.zip");
    backup::export_local(&lib, &archive)?;
    let restored = Library::open(root.join("restored"))?;
    backup::import_local(&restored, &archive)?;
    let restored_annotations = annotations::list(&restored, annotations::AUDIO, "audio-1")?;
    ensure!(
        restored_annotations.len() == 2
            && restored_annotations[0].note == updated[0].note
            && restored_annotations[0].quote == "world"
            && restored_annotations[1].start == 2.,
        "ZIP 恢复后批注内容不完整"
    );
    // Restoring into a library that already owns the same practice/audio keeps
    // the local audio ID; annotations must follow that remap.
    let remap = Library::open(root.join("remap"))?;
    insert_audio(&remap, "local-p", "听力", "local-lesson", "Lesson 1")?;
    backup::import_local(&remap, &archive)?;
    let remapped = annotations::list(&remap, annotations::AUDIO, "local-lesson")?;
    ensure!(
        remapped.len() == 2,
        "音频 ID 重映射后批注没有跟随到本地音频"
    );
    ensure!(
        remap
            .list("listening_audios")?
            .iter()
            .all(|row| text(row, "id") != "audio-1"),
        "恢复时音频 ID 应重映射到已有本地音频"
    );
    results.push(json!({
        "workflow":"ZIP 备份恢复闭环与音频 ID 重映射",
        "passed":true,
        "archive":archive
    }));

    // 6. Deleting audio (single record or whole practice) clears its annotations.
    insert_audio(&lib, "p-2", "泛听", "audio-2", "Lesson 2")?;
    let doomed = Annotation::new(
        annotations::AUDIO,
        "audio-2",
        &Anchor {
            start: 0.,
            end: 1.,
            quote: "Hello".into(),
            cue_text: "Hello there".into(),
        },
        "随音频一起删除",
    );
    annotations::save(&lib, &doomed)?;
    lib.delete_audio_records("p-1", &["audio-1".into()])?;
    ensure!(
        annotations::list(&lib, annotations::AUDIO, "audio-1")?.is_empty(),
        "删除音频后批注未清理"
    );
    let remaining = lib.rows(
        "SELECT id FROM ai_records WHERE kind=?1",
        &[KIND.to_string().into()],
    )?;
    ensure!(
        remaining.len() == 1,
        "删除音频后仍残留其他批注记录：{}",
        remaining.len()
    );
    ensure!(
        lib.delete_practice("p-2")? == 1
            && annotations::list(&lib, annotations::AUDIO, "audio-2")?.is_empty(),
        "删除练习组后批注未清理"
    );
    let remaining = lib.rows(
        "SELECT id FROM ai_records WHERE kind=?1",
        &[KIND.to_string().into()],
    )?;
    ensure!(remaining.is_empty(), "删除练习组后仍残留批注记录");
    results.push(json!({"workflow":"删除音频/练习组清理批注记录","passed":true}));

    // 7. One corrupt JSON row is skipped instead of hiding healthy notes or
    // aborting the whole ZIP restore transaction.
    insert_audio(&lib, "p-3", "泛听", "audio-3", "Lesson 3")?;
    let tolerant = Annotation::new(
        annotations::AUDIO,
        "audio-3",
        &Anchor {
            start: 0.,
            end: 1.,
            quote: "Hello".into(),
            cue_text: "Hello there".into(),
        },
        "损坏记录旁仍可读取",
    );
    annotations::save(&lib, &tolerant)?;
    {
        let db = lib.db()?;
        // Valid JSON, but missing required fields (future schema churn).
        db.execute(
            "INSERT INTO ai_records(id, kind, payload, created_at)
             VALUES('annotation:corrupt', ?1, ?2, '2026-12-10 00:00:00')",
            rusqlite::params![
                KIND,
                json!({
                    "target_kind": annotations::AUDIO,
                    "target_id": "audio-3",
                    "id": "corrupt",
                })
                .to_string()
            ],
        )?;
        // Not even valid JSON: skipping must not abort the restore.
        db.execute(
            "INSERT INTO ai_records(id, kind, payload, created_at)
             VALUES('annotation:broken', ?1, '{not json', '2026-12-10 00:00:00')",
            rusqlite::params![KIND],
        )?;
    }
    let tolerant_list = annotations::list(&lib, annotations::AUDIO, "audio-3")?;
    ensure!(
        tolerant_list.len() == 1 && tolerant_list[0].id == tolerant.id,
        "单条损坏的批注记录不应连坐其他正常批注"
    );
    let mut broken_row = data::Row::new();
    broken_row.insert("id".into(), json!("annotation:broken"));
    broken_row.insert("kind".into(), json!(KIND));
    broken_row.insert("payload".into(), json!("{not json"));
    annotations::map_audio(&mut broken_row, &HashMap::new())?;
    ensure!(
        text(&broken_row, "payload") == "{not json",
        "损坏的批注记录应在重映射时原样跳过"
    );

    let corrupt_archive = root.join("annotations-corrupt-backup.zip");
    backup::export_local(&lib, &corrupt_archive)?;
    let corrupt_restored = Library::open(root.join("corrupt-restored"))?;
    backup::import_local(&corrupt_restored, &corrupt_archive)?;
    ensure!(
        annotations::list(&corrupt_restored, annotations::AUDIO, "audio-3")?.len() == 1,
        "备份中存在损坏批注记录时恢复事务应继续并保留正常批注"
    );
    results.push(json!({"workflow":"损坏批注记录容错读取与恢复","passed":true}));

    // 8. Whole-card notes live in `ai_records` too, so they share backup,
    // restore and cloud sync. A blank note deletes its row instead of leaving
    // an empty record behind.
    let card_note_target = annotations::card_target_id("sentence", "card-1");
    ensure!(
        card_note_target == "sentence:card-1"
            && annotations::load_card_note(&lib, "sentence", "card-1")?.is_empty(),
        "整卡笔记的初始读取应为空"
    );
    annotations::save_card_note(
        &lib,
        "sentence",
        "card-1",
        "助记：take for granted = 认为理所当然",
    )?;
    ensure!(
        annotations::load_card_note(&lib, "sentence", "card-1")?
            == "助记：take for granted = 认为理所当然",
        "整卡笔记保存后读取不一致"
    );
    annotations::save_card_note(
        &lib,
        "sentence",
        "card-1",
        "助记：take for granted = 认为理所当然\n例句：We take clean water for granted.",
    )?;
    ensure!(
        annotations::load_card_note(&lib, "sentence", "card-1")?.contains("clean water"),
        "整卡笔记更新未落库"
    );
    ensure!(
        lib.rows(
            "SELECT id FROM ai_records WHERE kind=?1",
            &[annotations::CARD_NOTE_KIND.to_string().into()]
        )?
        .len()
            == 1,
        "同一张卡只应保留一条整卡笔记"
    );
    annotations::save_card_note(&lib, "sentence", "card-1", "   \n  ")?;
    ensure!(
        annotations::load_card_note(&lib, "sentence", "card-1")?.is_empty()
            && lib
                .rows(
                    "SELECT id FROM ai_records WHERE kind=?1",
                    &[annotations::CARD_NOTE_KIND.to_string().into()]
                )?
                .is_empty(),
        "清空整卡笔记后不应残留空记录"
    );
    annotations::save_card_note(&lib, "sentence", "card-1", "再次记录")?;
    results.push(json!({"workflow":"闪卡整卡笔记保存/更新/清空删除","passed":true}));

    // 9. Phrase annotations reuse `media_annotations` with a `card` target and
    // stay isolated per (kind, id), including the same raw ID under another kind.
    let take_phrase = Annotation::new(
        annotations::CARD,
        &card_note_target,
        &Anchor {
            start: 0.,
            end: 0.,
            quote: "take for granted".into(),
            cue_text: "We take clean water for granted.".into(),
        },
        "把……视为理所当然",
    );
    let clean_phrase = Annotation::new(
        annotations::CARD,
        &card_note_target,
        &Anchor {
            start: 0.,
            end: 0.,
            quote: "clean water".into(),
            cue_text: "We take clean water for granted.".into(),
        },
        "clean water = 干净的水",
    );
    annotations::save(&lib, &take_phrase)?;
    annotations::save(&lib, &clean_phrase)?;
    let card_annotations = annotations::list(&lib, annotations::CARD, &card_note_target)?;
    ensure!(
        card_annotations.len() == 2
            && card_annotations
                .iter()
                .any(|annotation| annotation.quote == "take for granted"),
        "闪卡短语批注未按卡片保存"
    );
    let word_target = annotations::card_target_id("word", "card-1");
    let word_phrase = Annotation::new(
        annotations::CARD,
        &word_target,
        &Anchor {
            start: 0.,
            end: 0.,
            quote: "take".into(),
            cue_text: "take".into(),
        },
        "同一 ID 但不同卡类型应隔离",
    );
    annotations::save(&lib, &word_phrase)?;
    ensure!(
        annotations::list(&lib, annotations::CARD, &card_note_target)?.len() == 2
            && annotations::list(&lib, annotations::CARD, &word_target)?.len() == 1
            && annotations::list(&lib, annotations::CARD, &word_target)?[0].id == word_phrase.id,
        "不同闪卡的批注互相串数据"
    );
    let mut edited_phrase = take_phrase.clone();
    edited_phrase.note = "把……视为理所当然；常用搭配".into();
    edited_phrase.updated_at = data::now();
    annotations::save(&lib, &edited_phrase)?;
    ensure!(
        annotations::list(&lib, annotations::CARD, &card_note_target)?
            .iter()
            .any(|annotation| annotation.note.contains("常用搭配")),
        "闪卡短语批注编辑未落库"
    );
    annotations::delete(&lib, &clean_phrase.id)?;
    ensure!(
        annotations::list(&lib, annotations::CARD, &card_note_target)?.len() == 1,
        "闪卡短语批注删除未生效"
    );
    results.push(json!({"workflow":"闪卡短语批注增删改与按卡隔离","passed":true}));

    // 10. Corrupt rows must not hide healthy notes or abort restore.
    {
        let db = lib.db()?;
        db.execute(
            "INSERT INTO ai_records(id, kind, payload, created_at)
             VALUES(?1, ?2, '{not json', '2026-12-10 00:00:00')",
            rusqlite::params![
                format!(
                    "card-note:{}",
                    annotations::card_target_id("sentence", "corrupt-card")
                ),
                annotations::CARD_NOTE_KIND
            ],
        )?;
        db.execute(
            "INSERT INTO ai_records(id, kind, payload, created_at)
             VALUES('annotation:card-corrupt', ?1, ?2, '2026-12-10 00:00:00')",
            rusqlite::params![
                KIND,
                json!({
                    "target_kind": annotations::CARD,
                    "target_id": card_note_target,
                    "id": "card-corrupt",
                })
                .to_string()
            ],
        )?;
    }
    ensure!(
        annotations::load_card_note(&lib, "sentence", "corrupt-card")?.is_empty(),
        "损坏的整卡笔记不应导致崩溃或脏内容"
    );
    ensure!(
        annotations::list(&lib, annotations::CARD, &card_note_target)?.len() == 1,
        "单条损坏的闪卡批注不应连坐同卡正常批注"
    );
    annotations::save_card_note(&lib, "sentence", "corrupt-card", "覆盖损坏记录")?;
    ensure!(
        annotations::load_card_note(&lib, "sentence", "corrupt-card")? == "覆盖损坏记录",
        "损坏的整卡笔记记录应可被正常保存覆盖"
    );
    results.push(json!({"workflow":"闪卡笔记与批注损坏 JSON 容错","passed":true}));

    // 11. Clipboard Markdown covers front, back, whole-card note and phrases.
    let card_markdown = annotations::export_card_markdown(
        "We take clean water for granted.",
        "我们把干净的水视为理所当然。",
        "助记：take for granted = 认为理所当然",
        &annotations::list(&lib, annotations::CARD, &card_note_target)?,
        UiLang::Zh,
    );
    for expected in [
        "# 闪卡笔记",
        "## 原文",
        "We take clean water for granted.",
        "## 释义",
        "我们把干净的水视为理所当然。",
        "## 整卡笔记",
        "take for granted = 认为理所当然",
        "## 短语批注",
        "**take for granted**",
        "常用搭配",
    ] {
        ensure!(
            card_markdown.contains(expected),
            "闪卡 Markdown 缺少内容：{expected}"
        );
    }
    let spanish_cards = annotations::export_card_markdown(
        "We take clean water for granted.",
        "我们把干净的水视为理所当然。",
        "助记",
        &annotations::list(&lib, annotations::CARD, &card_note_target)?,
        UiLang::Es,
    );
    ensure!(
        spanish_cards.contains("# Notas de la tarjeta")
            && spanish_cards.contains("## Texto original")
            && spanish_cards.contains("## Notas de expresiones"),
        "西班牙语闪卡 Markdown 标题错误"
    );
    results.push(json!({"workflow":"闪卡笔记与批注 Markdown 导出","passed":true}));

    // 12. ZIP backup + restore keeps both card notes and phrase annotations.
    let card_archive = root.join("card-notes-backup.zip");
    backup::export_local(&lib, &card_archive)?;
    let card_restored = Library::open(root.join("card-notes-restored"))?;
    backup::import_local(&card_restored, &card_archive)?;
    ensure!(
        annotations::load_card_note(&card_restored, "sentence", "card-1")? == "再次记录"
            && annotations::load_card_note(&card_restored, "sentence", "corrupt-card")?
                == "覆盖损坏记录",
        "ZIP 恢复后整卡笔记不完整"
    );
    let restored_card_annotations =
        annotations::list(&card_restored, annotations::CARD, &card_note_target)?;
    ensure!(
        restored_card_annotations.len() == 1
            && restored_card_annotations[0].quote == "take for granted"
            && restored_card_annotations[0].note.contains("常用搭配")
            && annotations::list(&card_restored, annotations::CARD, &word_target)?.len() == 1,
        "ZIP 恢复后闪卡短语批注不完整或串卡"
    );
    results.push(json!({
        "workflow":"ZIP 备份恢复保留闪卡整卡笔记与短语批注",
        "passed":true,
        "archive":card_archive
    }));

    // 13. One source audio and its clip card share the same annotations both
    // ways, while notes outside the card's sentence stay on the audio only.
    insert_audio(&lib, "p-link", "听力", "audio-link", "Link 1")?;
    let linked_anchor = Anchor {
        start: 0.,
        end: 2.,
        quote: "world".into(),
        cue_text: "Hello world".into(),
    };
    let source_note = Annotation::new(
        annotations::AUDIO,
        "audio-link",
        &linked_anchor,
        "音频端写入，闪卡可见",
    );
    annotations::save(&lib, &source_note)?;
    let outside_note = Annotation::new(
        annotations::AUDIO,
        "audio-link",
        &Anchor {
            start: 20.,
            end: 21.,
            quote: "later".into(),
            cue_text: "A later sentence".into(),
        },
        "超出闪卡句范围",
    );
    annotations::save(&lib, &outside_note)?;
    insert_audio_clip_card(&lib, "audio-link", "clip-link", "Hello world", 0., 2.)?;

    let (linked_target, linked_annotations) =
        annotations::list_for_card(&lib, "clip", "clip-link")?;
    ensure!(
        linked_target
            == CardAnnotationTarget::LinkedMedia {
                target_kind: annotations::AUDIO.into(),
                target_id: "audio-link".into(),
                start: 0.,
                end: 2.,
            },
        "音频片段闪卡未解析为联动音频"
    );
    ensure!(
        linked_annotations.iter().any(|a| a.id == source_note.id)
            && linked_annotations.iter().all(|a| a.id != outside_note.id),
        "闪卡应只显示源音频中命中本句的批注"
    );

    let card_written = Annotation::new(
        annotations::AUDIO,
        "audio-link",
        &Anchor {
            start: 0.,
            end: 2.,
            quote: "Hello".into(),
            cue_text: "Hello world".into(),
        },
        "闪卡端写入，音频可见",
    );
    annotations::save(&lib, &card_written)?;
    ensure!(
        annotations::list(&lib, annotations::AUDIO, "audio-link")?
            .iter()
            .any(|a| a.id == card_written.id),
        "闪卡写入的批注未出现在源音频"
    );
    let mut card_edited = card_written.clone();
    card_edited.note = "闪卡端编辑后音频同步".into();
    card_edited.updated_at = data::now();
    annotations::save(&lib, &card_edited)?;
    ensure!(
        annotations::list_for_card(&lib, "clip", "clip-link")?
            .1
            .iter()
            .any(|a| a.id == card_written.id && a.note.contains("闪卡端编辑")),
        "闪卡编辑未同步到源音频"
    );
    annotations::delete(&lib, &card_written.id)?;
    ensure!(
        annotations::list(&lib, annotations::AUDIO, "audio-link")?
            .iter()
            .all(|a| a.id != card_written.id)
            && annotations::list_for_card(&lib, "clip", "clip-link")?
                .1
                .iter()
                .all(|a| a.id != card_written.id),
        "闪卡删除后源音频仍残留批注"
    );
    results.push(json!({"workflow":"闪卡与音频双向共享短语批注","passed":true}));

    // 14. Video annotations follow the same contract through MediaInstance IDs.
    let (video_path, instance) = insert_video(&lib, "link-video")?;
    insert_video_clip_card(
        &lib,
        &video_path,
        &instance,
        "video-link",
        "Video line",
        1.,
        3.,
    )?;
    let video_target = annotations::resolve_card_target(&lib, "video", "video-link")?;
    ensure!(
        video_target
            == CardAnnotationTarget::LinkedMedia {
                target_kind: annotations::VIDEO.into(),
                target_id: instance.clone(),
                start: 1.,
                end: 3.,
            },
        "视频片段闪卡未解析为联动视频实例"
    );
    let video_note = Annotation::new(
        annotations::VIDEO,
        &instance,
        &Anchor {
            start: 1.,
            end: 3.,
            quote: "Video".into(),
            cue_text: "Video line".into(),
        },
        "视频端写入，闪卡可见",
    );
    annotations::save(&lib, &video_note)?;
    let outside_video = Annotation::new(
        annotations::VIDEO,
        &instance,
        &Anchor {
            start: 10.,
            end: 12.,
            quote: "Later".into(),
            cue_text: "Later line".into(),
        },
        "视频中另一句",
    );
    annotations::save(&lib, &outside_video)?;
    let (_, card_video_notes) = annotations::list_for_card(&lib, "video", "video-link")?;
    ensure!(
        card_video_notes.iter().any(|a| a.id == video_note.id)
            && card_video_notes.iter().all(|a| a.id != outside_video.id),
        "闪卡未按视频句范围读取视频批注"
    );
    let from_card_video = Annotation::new(
        annotations::VIDEO,
        &instance,
        &Anchor {
            start: 1.,
            end: 3.,
            quote: "line".into(),
            cue_text: "Video line".into(),
        },
        "闪卡端写入，视频可见",
    );
    annotations::save(&lib, &from_card_video)?;
    ensure!(
        annotations::list(&lib, annotations::VIDEO, &instance)?
            .iter()
            .any(|a| a.id == from_card_video.id),
        "闪卡写入的视频批注未出现在视频批注列表"
    );
    results.push(json!({"workflow":"闪卡与视频双向共享短语批注","passed":true}));

    // 15. Deleting the source audio hands in-range notes to surviving cards and
    // still removes notes no live card references.
    insert_audio(&lib, "p-move", "听力", "audio-move", "Move 1")?;
    let kept = Annotation::new(
        annotations::AUDIO,
        "audio-move",
        &Anchor {
            start: 0.5,
            end: 1.5,
            quote: "keep".into(),
            cue_text: "Keep this line".into(),
        },
        "应过户给闪卡",
    );
    let orphan = Annotation::new(
        annotations::AUDIO,
        "audio-move",
        &Anchor {
            start: 30.,
            end: 31.,
            quote: "orphan".into(),
            cue_text: "Orphan line".into(),
        },
        "无闪卡引用，应清理",
    );
    annotations::save(&lib, &kept)?;
    annotations::save(&lib, &orphan)?;
    insert_audio_clip_card(&lib, "audio-move", "clip-move", "Keep this line", 0., 2.)?;
    lib.delete_audio_records("p-move", &["audio-move".into()])?;
    ensure!(
        annotations::list(&lib, annotations::AUDIO, "audio-move")?.is_empty(),
        "删除源音频后媒体批注未清理"
    );
    let handed_over = annotations::list(&lib, annotations::CARD, "clip:clip-move")?;
    ensure!(
        handed_over.len() == 1
            && handed_over[0].id == kept.id
            && handed_over[0].note == "应过户给闪卡",
        "命中闪卡句范围的源音频批注未过户为卡片批注"
    );
    ensure!(
        annotations::list(&lib, annotations::CARD, "clip:clip-move")?
            .iter()
            .all(|a| a.id != orphan.id),
        "无闪卡引用的孤立批注不应被过户"
    );
    ensure!(
        lib.rows(
            "SELECT id FROM ai_records WHERE kind=?1",
            &[KIND.to_string().into()]
        )?
        .iter()
        .all(|row| text(row, "id") != format!("annotation:{}", orphan.id)),
        "孤立批注应在删除源音频后清理"
    );
    let (moved_target, moved_list) = annotations::list_for_card(&lib, "clip", "clip-move")?;
    ensure!(
        moved_target
            == CardAnnotationTarget::CardOnly {
                target_id: "clip:clip-move".into()
            }
            && moved_list.iter().any(|a| a.id == kept.id),
        "源音频移除后闪卡应回退为卡片批注并保留原文批注"
    );
    results.push(json!({"workflow":"删除源音频时批注过户给存活闪卡","passed":true}));

    // 16. Linked card notes aggregate in timeline order for the media panel and
    // Markdown export.
    annotations::save_card_note(&lib, "clip", "clip-link", "闪卡一笔记")?;
    insert_audio_clip_card(&lib, "audio-link", "clip-late", "A later line", 6., 8.)?;
    annotations::save_card_note(&lib, "clip", "clip-late", "闪卡二笔记")?;
    insert_audio_clip_card(&lib, "audio-link", "clip-silent", "No note line", 12., 13.)?;
    let linked_notes = annotations::linked_card_notes(&lib, annotations::AUDIO, "audio-link")?;
    ensure!(
        linked_notes.len() == 2
            && linked_notes[0].card_id == "clip-link"
            && linked_notes[0].start == 0.
            && linked_notes[0].front == "Hello world"
            && linked_notes[0].note == "闪卡一笔记"
            && linked_notes[1].card_id == "clip-late"
            && linked_notes[1].start == 6.,
        "关联闪卡笔记未按时间排序或遗漏/多出空笔记：{linked_notes:?}"
    );
    annotations::save_card_note(&lib, "video", "video-link", "视频卡笔记")?;
    let linked_video_notes = annotations::linked_card_notes(&lib, annotations::VIDEO, &instance)?;
    ensure!(
        linked_video_notes.len() == 1
            && linked_video_notes[0].card_kind == "video"
            && linked_video_notes[0].note == "视频卡笔记",
        "视频关联闪卡笔记汇总错误"
    );
    let audio_markdown = annotations::markdown_with_cards(
        "音频总结",
        &annotations::list(&lib, annotations::AUDIO, "audio-link")?,
        &linked_notes,
        UiLang::Zh,
    );
    ensure!(
        audio_markdown.contains("## 关联闪卡笔记")
            && audio_markdown.contains("闪卡一笔记")
            && audio_markdown.contains("闪卡二笔记"),
        "音频 Markdown 未附带关联闪卡笔记"
    );
    results.push(json!({"workflow":"音视频笔记汇总关联闪卡笔记","passed":true}));

    // 17. A flashcard cut from P2 of a multi-part video reopens P2, never the
    // favorite's current P1 file. The card's source link and annotation target
    // must resolve through the same concrete part.
    let multi_lib = Library::open(output.join(format!("annotations-multipart-{}", data::id())))?;
    let p1 = multi_lib.root.join("multi-p1.mp4");
    let p2 = multi_lib.root.join("multi-p2.mp4");
    fs::write(&p1, b"p1-fixture")?;
    fs::write(&p2, b"p2-fixture")?;
    let series = clarora_gpui::bilibili::Series {
        title: "Multi part".into(),
        base: "https://www.bilibili.com/video/BV1multipart".into(),
        parts: vec![
            clarora_gpui::bilibili::Part {
                number: 1,
                title: "P1".into(),
                duration: 2.,
                path: Some(p1.clone()),
            },
            clarora_gpui::bilibili::Part {
                number: 2,
                title: "P2".into(),
                duration: 2.,
                path: Some(p2.clone()),
            },
        ],
        requested: 0,
        current: Some(0),
    };
    let mut collection = video_library::Collection::default();
    collection.add(&[p1.clone(), p2.clone()], Some(&series))?;
    collection.save(&multi_lib)?;
    multi_lib.set_setting(video_model::MIGRATION_KEY, "")?;
    video_model::ensure_migrated(&multi_lib)?;
    let collection = video_library::Collection::load(&multi_lib)?;
    let p1_instance =
        video_model::instance_for_path(&multi_lib, &p1)?.context("合集 P1 缺少 MediaInstance")?;
    let p2_instance =
        video_model::instance_for_path(&multi_lib, &p2)?.context("合集 P2 缺少 MediaInstance")?;
    ensure!(
        p1_instance != p2_instance,
        "合集分 P 不应共享 MediaInstance"
    );
    insert_video_clip_card(
        &multi_lib,
        &p2,
        &p2_instance,
        "video-p2-part",
        "P2 line",
        1.,
        3.,
    )?;
    ensure!(
        collection.resolve_media_path(&p2).as_deref() == Some(p2.as_path())
            && collection.resolve_media_path(&p1).as_deref() == Some(p1.as_path()),
        "多分P来源未解析到各自的具体分P路径"
    );
    ensure!(
        collection
            .resolve_media_path_for(
                &multi_lib,
                Path::new("/nonexistent/p2.mp4"),
                Some(&p2_instance),
            )
            .as_deref()
            == Some(p2.as_path()),
        "实例回退未解析到 P2 路径"
    );
    let origin = clarora_gpui::clip_marks::origin_for_card(&multi_lib, "video", "video-p2-part")?
        .context("多分P闪卡缺少来源")?;
    let (source_path, source_start) = annotations::resolve_card_video_source(&multi_lib, &origin)?
        .context("多分P闪卡无法解析原文链接")?;
    ensure!(
        source_path == p2 && source_path != p1 && source_start == 1.,
        "闪卡原文链接未定位到 P2：{source_path:?}"
    );
    let target = annotations::resolve_card_target(&multi_lib, "video", "video-p2-part")?;
    ensure!(
        target
            == CardAnnotationTarget::LinkedMedia {
                target_kind: annotations::VIDEO.into(),
                target_id: p2_instance.clone(),
                start: 1.,
                end: 3.,
            },
        "多分P闪卡的批注目标未绑定 P2 实例：{target:?}"
    );
    ensure!(
        video_model::instance_for_path(&multi_lib, &source_path)?.as_deref()
            == Some(p2_instance.as_str()),
        "闪卡原文链接与批注目标未指向同一 P2 实例"
    );
    results.push(json!({"workflow":"多分P视频闪卡跳转定位到具体分P（P2）","passed":true}));

    // 18. Phrase/word binding is shared by audio, video and flashcards: the
    // quote matcher is UTF-8 safe, case-insensitive and never paints stacked
    // spans, while video and card notes read the same stored phrase.
    let mixed = "We are Returning an Item after the Flooring crew left.";
    let make_phrase = |quote: &str| {
        Annotation::new(
            annotations::AUDIO,
            "phrase-probe",
            &Anchor {
                start: 0.,
                end: 0.,
                quote: quote.into(),
                cue_text: mixed.into(),
            },
            "probe",
        )
    };
    let phrases = vec![
        make_phrase("Flooring"),
        make_phrase("returning an item"),
        // Overlaps the previous phrase; it must not stack a second underline.
        make_phrase("item after"),
    ];
    let spans = annotations::quote_byte_spans(mixed, &phrases);
    ensure!(
        spans.len() == 2,
        "多短语批注应去重为两个不重叠区间：{spans:?}"
    );
    ensure!(
        spans[0].0.start < spans[1].0.start
            && spans[0].0.end <= spans[1].0.start
            && &mixed[spans[0].0.clone()] == "Returning an Item"
            && &mixed[spans[1].0.clone()] == "Flooring",
        "大小写不敏感匹配或按起点排序错误：{spans:?}"
    );
    ensure!(
        spans
            .iter()
            .all(|(range, _)| mixed.is_char_boundary(range.start)
                && mixed.is_char_boundary(range.end)
                && mixed.get(range.clone()).is_some()),
        "匹配区间必须落在 UTF-8 字符边界上"
    );
    let zh = "我们需要确认 flooring 与 returning an item 的退换说明。";
    let zh_spans = annotations::quote_byte_spans(
        zh,
        &[make_phrase("FLOORING"), make_phrase("returning an item")],
    );
    ensure!(
        zh_spans.len() == 2
            && &zh[zh_spans[0].0.clone()] == "flooring"
            && &zh[zh_spans[1].0.clone()] == "returning an item"
            && zh_spans.iter().all(
                |(range, _)| zh.is_char_boundary(range.start) && zh.is_char_boundary(range.end)
            ),
        "中文原文中的英文短语匹配或 UTF-8 边界错误：{zh_spans:?}"
    );
    let zh_utf8 = "字幕：木地板 Flooring 需要退换。";
    ensure!(
        annotations::quote_byte_range(zh_utf8, "flooring")
            .is_some_and(|range| zh_utf8.get(range).is_some()),
        "多字节中文文本中的大小写不敏感匹配必须安全"
    );
    results.push(
        json!({"workflow":"短语/单词区间匹配（中英文、大小写、去重叠、UTF-8 安全）","passed":true}),
    );

    // 19. A video annotation stores only the chosen word; the linked card reads
    // that same word, and a card-written phrase hits the video cue text.
    let phrase_sentence = "We are returning an item because the flooring is damaged.";
    insert_video_clip_card(
        &lib,
        &video_path,
        &instance,
        "video-phrase",
        phrase_sentence,
        1.,
        3.,
    )?;
    let flooring_note = Annotation::new(
        annotations::VIDEO,
        &instance,
        &Anchor {
            start: 1.,
            end: 3.,
            quote: "flooring".into(),
            cue_text: phrase_sentence.into(),
        },
        "flooring = 地板材料",
    );
    annotations::save(&lib, &flooring_note)?;
    let (_, card_phrases) = annotations::list_for_card(&lib, "video", "video-phrase")?;
    let stored = card_phrases
        .iter()
        .find(|annotation| annotation.id == flooring_note.id)
        .ok_or_else(|| anyhow::anyhow!("闪卡未读到视频端保存的短语批注"))?;
    ensure!(
        stored.quote == "flooring" && stored.quote != phrase_sentence,
        "视频批注应保存指定单词而非整句：{}",
        stored.quote
    );
    let front_spans = annotations::quote_byte_spans(phrase_sentence, &card_phrases);
    ensure!(
        front_spans.iter().any(|(range, index)| {
            card_phrases.get(*index).is_some_and(|annotation| {
                annotation.id == flooring_note.id
                    && phrase_sentence.get(range.clone()) == Some("flooring")
            })
        }) && front_spans.iter().any(|(range, _)| {
            range.start == phrase_sentence.find("flooring").unwrap_or(usize::MAX)
        }),
        "闪卡原文未精确命中 flooring 的字节区间：{front_spans:?}"
    );

    let card_phrase = Annotation::new(
        annotations::VIDEO,
        &instance,
        &Anchor {
            start: 1.,
            end: 3.,
            quote: "returning an item".into(),
            cue_text: phrase_sentence.into(),
        },
        "returning an item = 退货",
    );
    annotations::save(&lib, &card_phrase)?;
    let video_phrases = annotations::list(&lib, annotations::VIDEO, &instance)?;
    let video_stored = video_phrases
        .iter()
        .find(|annotation| annotation.id == card_phrase.id)
        .ok_or_else(|| anyhow::anyhow!("视频端未读到闪卡写入的短语批注"))?;
    let cue_spans = annotations::quote_byte_spans(phrase_sentence, &video_phrases);
    ensure!(
        video_stored.quote == "returning an item"
            && cue_spans.iter().any(|(range, index)| {
                video_phrases.get(*index).is_some_and(|annotation| {
                    annotation.id == card_phrase.id
                        && phrase_sentence.get(range.clone()) == Some("returning an item")
                })
            }),
        "闪卡短语未精确命中视频字幕原文：{cue_spans:?}"
    );
    results.push(json!({"workflow":"视频端保存单词/闪卡端保存短语双向精确命中","passed":true}));

    Ok(())
}
