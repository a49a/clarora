//! E2E coverage for timeline annotations: CRUD, re-anchor tolerance, flashcard
//! conversion, Markdown export, ZIP backup restore/remap and audio cleanup.
use super::*;
use anyhow::{Result, ensure};
use clarora_gpui::{
    annotations::{self, Anchor, Annotation, KIND},
    backup,
    data::{self, Library, text},
    language::TargetLang,
    subtitles::Cue,
    ui_language::UiLang,
};
use serde_json::json;
use std::{collections::HashMap, fs, path::Path};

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

    Ok(())
}
