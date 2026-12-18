use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    annotations::{self, AUDIO, Anchor, Annotation, CARD},
    clip_marks,
    data::{Card, Library, now, text},
};
use rusqlite::params;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

const KINDS: [&str; 5] = ["word", "sentence", "ai", "clip", "video"];

fn seed(lib: &Library) -> Result<()> {
    for index in 0..24 {
        lib.put(
            "words",
            json!({"word":format!("word-{index:02}"),"meaning":"word meaning"}),
        )?;
    }
    for index in 0..4 {
        let id = format!("card-{index:02}");
        lib.put(
            "sentence_cards",
            json!({"id":id,"text":format!("Sentence {index}"),"translation":"句子"}),
        )?;
        lib.put(
            "ai_cards",
            json!({"id":id,"question":format!("Question {index}"),"answer":"回答"}),
        )?;
        lib.put("clip_cards", json!({"id":id,"en_text":format!("Clip {index}"),"zh_text":"片段","audio_uri":"fixture.wav","start_ms":0,"end_ms":1000}))?;
        lib.put("video_clips", json!({"id":id,"en_text":format!("Video {index}"),"zh_text":"视频","video_uri":"fixture.mp4"}))?;
    }
    Ok(())
}

fn keys(cards: &[Card]) -> Vec<String> {
    cards
        .iter()
        .map(|card| format!("{}:{}", card.kind, card.id))
        .collect()
}

fn introduced(lib: &Library) -> Result<usize> {
    Ok(lib.db()?.query_row(
        "SELECT COUNT(*) FROM review_schedule WHERE reps>0 AND date(created_at,'localtime','-4 hours')=date('now','localtime','-4 hours')",
        [],
        |row| row.get(0),
    )?)
}

fn deletion(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(root.join("card-deletion"))?;
    fs::create_dir_all(lib.root.join("media"))?;
    let clip_id = "delete-clip";
    let clip_file = lib.root.join("media/delete-clip.mp4");
    fs::write(&clip_file, b"clip fixture")?;
    lib.put(
        "clip_cards",
        json!({"id":clip_id,"en_text":"Delete me","zh_text":"删除我","audio_uri":clip_file.to_string_lossy(),"start_ms":0,"end_ms":2000}),
    )?;
    lib.put(
        "ai_records",
        json!({"id":format!("clip-origin:clip:{clip_id}"),"kind":"clip_origin","payload":json!({"source":{"page":"listening","key":"source-audio"},"start":12.5,"end":15.75}).to_string(),"created_at":now()}),
    )?;
    let origin = clip_marks::origin_for_card(&lib, "clip", clip_id)?.context("片段闪卡缺少溯源")?;
    ensure!(
        origin.source.page == "listening"
            && origin.source.key == "source-audio"
            && (origin.start - 12.5).abs() < 1e-9
            && (origin.end - 15.75).abs() < 1e-9,
        "origin_for_card 返回错误溯源：{origin:?}"
    );
    ensure!(
        clip_marks::origin_for_card(&lib, "word", "no-origin")?.is_none(),
        "非片段卡返回了溯源"
    );
    lib.put(
        "discover_favorites",
        json!({"key":format!("clip:{clip_id}"),"payload":"{}"}),
    )?;
    lib.put(
        "review_schedule",
        json!({"card_kind":"clip","card_id":clip_id,"reps":2,"created_at":now()}),
    )?;
    annotations::save_card_note(&lib, "clip", clip_id, "整卡笔记")?;
    annotations::save(
        &lib,
        &Annotation::new(
            CARD,
            &annotations::card_target_id("clip", clip_id),
            &Anchor {
                start: 0.,
                end: 0.,
                quote: "Delete".into(),
                cue_text: "Delete me".into(),
            },
            "卡片批注",
        ),
    )?;
    annotations::save(
        &lib,
        &Annotation::new(
            AUDIO,
            "source-audio",
            &Anchor {
                start: 1.,
                end: 2.,
                quote: "source".into(),
                cue_text: "source audio".into(),
            },
            "原音频批注",
        ),
    )?;
    let clip = lib
        .cards(false)?
        .into_iter()
        .find(|card| card.kind == "clip" && card.id == clip_id)
        .context("删除测试片段卡不存在")?;

    // A failure in any later step must roll back every earlier delete.
    lib.db()?.execute_batch(
        "CREATE TRIGGER fail_delete_schedule BEFORE DELETE ON review_schedule BEGIN SELECT RAISE(ABORT,'blocked'); END;",
    )?;
    ensure!(
        lib.delete_card(&clip).is_err(),
        "delete_card 失败没有向上返回"
    );
    ensure!(
        lib.cards(false)?
            .iter()
            .any(|card| card.kind == "clip" && card.id == clip_id)
            && clip_file.is_file()
            && !lib.list("discover_favorites")?.is_empty()
            && !lib.list("review_schedule")?.is_empty(),
        "delete_card 失败没有原子回滚"
    );
    lib.db()?
        .execute_batch("DROP TRIGGER fail_delete_schedule;")?;

    lib.delete_card(&clip)?;
    ensure!(
        !lib.cards(false)?
            .iter()
            .any(|card| card.kind == "clip" && card.id == clip_id),
        "delete_card 未删除片段主表记录"
    );
    ensure!(
        lib.list("discover_favorites")?.is_empty(),
        "delete_card 未取消收藏"
    );
    ensure!(
        lib.list("review_schedule")?.is_empty(),
        "delete_card 未删除复习进度"
    );
    ensure!(
        clip_marks::origin_for_card(&lib, "clip", clip_id)?.is_none(),
        "delete_card 未删除片段溯源"
    );
    ensure!(
        annotations::load_card_note(&lib, "clip", clip_id)?.is_empty(),
        "delete_card 未删除整卡笔记"
    );
    ensure!(
        annotations::list(&lib, CARD, &annotations::card_target_id("clip", clip_id))?.is_empty(),
        "delete_card 未删除卡片批注"
    );
    ensure!(
        annotations::list(&lib, AUDIO, "source-audio")?.len() == 1,
        "delete_card 误删原音频批注"
    );
    ensure!(!clip_file.exists(), "delete_card 未清理不再引用的切片文件");

    // The same atomic cleanup works for text-only cards without touching audio notes.
    lib.put("words", json!({"word":"delete-word","meaning":"删除"}))?;
    let word = lib
        .cards(false)?
        .into_iter()
        .find(|card| card.kind == "word" && card.front == "delete-word")
        .context("删除测试词卡不存在")?;
    lib.put(
        "discover_favorites",
        json!({"key":format!("word:{}",word.id),"payload":"{}"}),
    )?;
    lib.put(
        "review_schedule",
        json!({"card_kind":"word","card_id":word.id,"reps":1,"created_at":now()}),
    )?;
    annotations::save_card_note(&lib, "word", &word.id, "词卡笔记")?;
    annotations::save(
        &lib,
        &Annotation::new(
            CARD,
            &annotations::card_target_id("word", &word.id),
            &Anchor {
                start: 0.,
                end: 0.,
                quote: "delete-word".into(),
                cue_text: "delete-word".into(),
            },
            "词卡批注",
        ),
    )?;
    lib.delete_card(&word)?;
    ensure!(
        !lib.cards(false)?
            .iter()
            .any(|card| card.kind == "word" && card.id == word.id)
            && lib.list("discover_favorites")?.is_empty()
            && lib.list("review_schedule")?.is_empty()
            && annotations::load_card_note(&lib, "word", &word.id)?.is_empty()
            && annotations::list(&lib, CARD, &annotations::card_target_id("word", &word.id))?
                .is_empty(),
        "delete_card 对词卡未清理主表/收藏/进度/笔记/卡片批注"
    );
    ensure!(
        annotations::list(&lib, AUDIO, "source-audio")?.len() == 1,
        "删除词卡误删原音频批注"
    );
    results.push(json!({
        "workflow":"真实 SQLite 删卡：origin_for_card 溯源 → 原子删除片段/词卡主表、收藏、片段标记、复习进度、整卡笔记与卡片批注，保留原音频批注并清理无引用切片",
        "passed":true,
        "database":lib.root.join("clarora.db")
    }));
    Ok(())
}

pub fn run(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    let root = parent.root.join("review-queue");
    let lib = Library::open(root.join("mixed"))?;
    seed(&lib)?;
    let mut checks = vec![];

    for limit in [0, 1, 20] {
        lib.set_setting("new_cards_per_day", &limit.to_string())?;
        for kind in KINDS {
            let cards = lib.cards_for_kind(true, kind)?;
            let total = if kind == "word" { 24 } else { 4 };
            ensure!(
                cards.len() == limit.min(total),
                "{kind} 在限额 {limit} 下的数量错误"
            );
            ensure!(
                cards.iter().all(|card| card.kind == kind),
                "队列混入其他类型"
            );
            ensure!(
                lib.cards_for_kind(false, kind)?.len() == total,
                "非计划入口受新卡限额影响"
            );
            checks.push(
                json!({"case":"type_before_quota","limit":limit,"kind":kind,"queue":keys(&cards)}),
            );
        }
    }
    let all = lib.cards(true)?;
    ensure!(
        keys(&all) == keys(&lib.cards_for_kind(true, "all")?),
        "旧入口与 all 不兼容"
    );
    ensure!(all.len() == 20, "全类型没有正确使用 20 个新卡名额");
    for chunk in all.chunks(5) {
        ensure!(
            chunk.iter().map(|card| card.kind.as_str()).eq(KINDS),
            "全类型新卡没有按类型轮流入队"
        );
    }
    ensure!(
        lib.cards_for_kind(true, "invalid").is_err(),
        "错误类型没有拒绝"
    );
    let empty = Library::open(root.join("empty"))?;
    ensure!(empty.cards(true)?.is_empty(), "空库队列非空");
    checks.push(json!({"case":"all_types_round_robin","queue":keys(&all)}));

    let state = Library::open(root.join("schedule-states"))?;
    seed(&state)?;
    let sentence = state.cards_for_kind(false, "sentence")?;
    let db = state.db()?;
    for (index, reps, suspended, due) in [
        (0, 2, 0, "2000-01-01 00:00:00"),
        (1, 2, 0, "2999-01-01 00:00:00"),
        (2, 2, 1, "2000-01-01 00:00:00"),
        (3, 0, 1, "2000-01-01 00:00:00"),
    ] {
        db.execute("INSERT INTO review_schedule(card_kind,card_id,reps,suspended,due_at,created_at) VALUES('sentence',?,?,?,?,datetime('now','-1 day'))", params![sentence[index].id,reps,suspended,due])?;
    }
    // This is the same INSERT/UPDATE path as the app's suspend/resume action.
    let resumed = state.cards_for_kind(false, "video")?[0].clone();
    db.execute(
        "INSERT INTO review_schedule(card_kind,card_id,suspended) VALUES(?,?,1)",
        params![resumed.kind, resumed.id],
    )?;
    db.execute(
        "UPDATE review_schedule SET suspended=0 WHERE card_kind=? AND card_id=?",
        params![resumed.kind, resumed.id],
    )?;
    state.set_setting("new_cards_per_day", "0")?;
    ensure!(
        keys(&state.cards_for_kind(true, "sentence")?) == keys(&sentence[..1]),
        "零额度误挡到期旧卡或纳入未来/暂停卡"
    );
    ensure!(
        state.cards_for_kind(true, "video")?.is_empty(),
        "恢复的未评分卡绕过零额度"
    );
    ensure!(introduced(&state)? == 0, "仅暂停或恢复消耗当日新卡额度");
    state.set_setting("new_cards_per_day", "1")?;
    ensure!(
        state.cards_for_kind(true, "video")?.len() == 1,
        "恢复未评分卡没有参与新卡限额"
    );
    checks.push(json!({"case":"due_future_suspended_and_resumed","sentence_queue":keys(&state.cards_for_kind(true,"sentence")?),"video_queue":keys(&state.cards_for_kind(true,"video")?),"introduced":introduced(&state)?}));
    drop(db);

    let mut quota = Library::open(root.join("shared-quota"))?;
    seed(&quota)?;
    quota.set_setting("new_cards_per_day", "2")?;
    let first = quota.cards_for_kind(false, "sentence")?[0].clone();
    quota.db()?.execute("INSERT INTO review_schedule(card_kind,card_id,suspended,created_at) VALUES(?,?,0,datetime('now','-1 day'))",params![first.kind,first.id])?;
    quota.grade(&first, "good")?;
    ensure!(introduced(&quota)? == 1, "旧暂停调度首次评分未计入今天");
    let created = text(&quota.list("review_schedule")?[0], "created_at");
    for kind in KINDS {
        ensure!(
            quota.cards_for_kind(true, kind)?.len() == 1,
            "首次评分后的跨类型剩余额度不是 1"
        );
    }
    quota = Library::open(quota.root.clone())?;
    quota.grade(&first, "hard")?;
    ensure!(introduced(&quota)? == 1, "重复评分重复计入新卡额度");
    ensure!(
        text(&quota.list("review_schedule")?[0], "created_at") == created,
        "重复评分改变首次评分日期"
    );
    let second = quota
        .cards_for_kind(true, "video")?
        .into_iter()
        .next()
        .context("剩余额度没有视频新卡")?;
    quota.grade(&second, "good")?;
    quota = Library::open(quota.root.clone())?;
    ensure!(introduced(&quota)? == 2, "跨类型首次评分没有共享计数");
    for kind in KINDS {
        ensure!(
            quota.cards_for_kind(true, kind)?.is_empty(),
            "限额用尽后其他类型仍有新卡"
        );
    }
    let count: i64 =
        quota
            .db()?
            .query_row("SELECT SUM(review_count) FROM study_stats", [], |row| {
                row.get(0)
            })?;
    ensure!(count == 3, "重复评分没有正常写入复习统计");
    checks.push(json!({"case":"shared_quota_reopen_and_regrade","introduced":introduced(&quota)?,"review_count":count,"first_created_at":created,"schedules":quota.list("review_schedule")?}));

    let mut rotation = Library::open(root.join("small-quota-rotation"))?;
    seed(&rotation)?;
    rotation.set_setting("new_cards_per_day", "1")?;
    let mut cycle = vec![];
    for _ in 0..5 {
        let next = rotation
            .cards(true)?
            .into_iter()
            .next()
            .context("小限额轮转没有新卡")?;
        let before_read = rotation.setting("review_new_card_next_kind")?;
        ensure!(
            keys(&rotation.cards(true)?) == keys(std::slice::from_ref(&next)),
            "读取队列消耗候选或改变顺序"
        );
        ensure!(
            rotation.setting("review_new_card_next_kind")? == before_read,
            "读取队列推进轮转游标"
        );
        cycle.push(next.kind.clone());
        rotation.grade(&next, "good")?;
        let cursor = rotation.setting("review_new_card_next_kind")?;
        rotation.grade(&next, "hard")?;
        ensure!(
            rotation.setting("review_new_card_next_kind")? == cursor,
            "重复评分推进新卡轮转游标"
        );
        ensure!(
            rotation.cards(true)?.is_empty(),
            "限额 1 在评分后仍返回新卡"
        );
        // Move first-study dates back one day to repeat the next-day quota path deterministically.
        rotation.db()?.execute(
            "UPDATE review_schedule SET created_at=datetime('now','-1 day')",
            [],
        )?;
        rotation = Library::open(rotation.root.clone())?;
    }
    ensure!(
        cycle.iter().map(String::as_str).eq(KINDS),
        "小限额和重开后仍偏向固定表"
    );
    ensure!(
        cycle.iter().collect::<BTreeSet<_>>().len() == 5,
        "五类没有各自获得机会"
    );
    checks.push(json!({"case":"one_new_card_per_day_rotation_reopen","introduced_types":cycle,"next_kind":rotation.setting("review_new_card_next_kind")?}));

    let undo_lib = Library::open(root.join("grade-undo"))?;
    seed(&undo_lib)?;
    let undo_cards = undo_lib.cards_for_kind(false, "sentence")?;
    let preview_card = undo_cards[0].clone();
    let fresh_preview = undo_lib.grade_preview(&preview_card)?;
    ensure!(
        fresh_preview.again == "10 分钟"
            && fresh_preview.hard == "1 天"
            && fresh_preview.good == "4 天"
            && fresh_preview.label("again") == fresh_preview.again
            && fresh_preview.label("hard") == fresh_preview.hard
            && fresh_preview.label("good") == fresh_preview.good,
        "新卡评分间隔预览与调度公式不一致：{fresh_preview:?}"
    );
    let (due, mut undo) = undo_lib.grade_undoable(&preview_card, "good")?;
    ensure!(
        !due.is_empty() && !undo.undone,
        "grade_undoable 未返回有效令牌"
    );
    let graded_preview = undo_lib.grade_preview(&preview_card)?;
    ensure!(
        graded_preview.again == "10 分钟"
            && graded_preview.hard == "4.8 天"
            && graded_preview.good == "10 天",
        "评分后预览未反映新调度：{graded_preview:?}"
    );
    undo_lib.stat("listen_seconds", 42.5)?;
    let day: String = undo_lib.db()?.query_row(
        "SELECT day FROM study_stats WHERE review_count=1",
        [],
        |row| row.get(0),
    )?;
    undo_lib.db()?.execute(
        "INSERT INTO study_stats(day,pomodoro_count) VALUES(?,1) ON CONFLICT(day) DO UPDATE SET pomodoro_count=pomodoro_count+1",
        [&day],
    )?;
    undo_lib.undo_grade(&mut undo)?;
    ensure!(undo.undone, "undo_grade 未标记已撤销");
    ensure!(
        undo_lib.list("review_schedule")?.is_empty(),
        "undo_grade 未移除本次评分创建的调度"
    );
    let stats_after_undo: (i64, f64, i64) = undo_lib.db()?.query_row(
        "SELECT review_count,listen_seconds,pomodoro_count FROM study_stats WHERE day=?",
        [&day],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    ensure!(
        stats_after_undo == (0, 42.5, 1),
        "undo_grade 丢失听力/番茄统计或未精确扣减复习次数：{stats_after_undo:?}"
    );
    ensure!(
        undo_lib.grade_preview(&preview_card)? == fresh_preview,
        "undo_grade 未恢复评分前的间隔预览"
    );
    ensure!(
        undo_lib
            .undo_grade(&mut undo)
            .is_err_and(|error| error.to_string().contains("已撤销")),
        "重复 undo_grade 没有明确拒绝"
    );
    let stats_after_duplicate: (i64, f64, i64) = undo_lib.db()?.query_row(
        "SELECT review_count,listen_seconds,pomodoro_count FROM study_stats WHERE day=?",
        [&day],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    ensure!(
        stats_after_duplicate == stats_after_undo && undo_lib.list("review_schedule")?.is_empty(),
        "重复 undo_grade 修改了统计或调度"
    );
    checks.push(json!({
        "case":"grade_undo_preserves_listen_pomodoro_preview_and_rejects_duplicate",
        "stats_after_undo":{"review_count":stats_after_undo.0,"listen_seconds":stats_after_undo.1,"pomodoro_count":stats_after_undo.2},
        "preview":{"again":graded_preview.again,"hard":graded_preview.hard,"good":graded_preview.good}
    }));

    let conflict_card = undo_cards[1].clone();
    let (_, mut stale) = undo_lib.grade_undoable(&conflict_card, "good")?;
    let (_, mut fresh) = undo_lib.grade_undoable(&conflict_card, "hard")?;
    ensure!(
        !stale.undone
            && undo_lib
                .undo_grade(&mut stale)
                .is_err_and(|error| error.to_string().contains("已被修改")),
        "冲突 undo_grade 没有拒绝旧评分令牌"
    );
    let schedule_after_conflict = undo_lib.list("review_schedule")?;
    let stats_after_conflict: (i64, f64, i64) = undo_lib.db()?.query_row(
        "SELECT review_count,listen_seconds,pomodoro_count FROM study_stats WHERE day=?",
        [&day],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    ensure!(
        !stale.undone
            && schedule_after_conflict.len() == 1
            && schedule_after_conflict[0]["card_id"].as_str() == Some(conflict_card.id.as_str())
            && schedule_after_conflict[0]["reps"].as_i64() == Some(2)
            && stats_after_conflict == (2, 42.5, 1),
        "冲突 undo_grade 覆盖了新评分或统计：schedule={schedule_after_conflict:?}, stats={stats_after_conflict:?}"
    );
    undo_lib.undo_grade(&mut fresh)?;
    ensure!(fresh.undone, "冲突拒绝后有效 undo_grade 未成功");
    let schedule_after_fresh = undo_lib.list("review_schedule")?;
    let stats_after_fresh: (i64, f64, i64) = undo_lib.db()?.query_row(
        "SELECT review_count,listen_seconds,pomodoro_count FROM study_stats WHERE day=?",
        [&day],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    ensure!(
        schedule_after_fresh.len() == 1
            && schedule_after_fresh[0]["card_id"].as_str() == Some(conflict_card.id.as_str())
            && schedule_after_fresh[0]["reps"].as_i64() == Some(1)
            && stats_after_fresh == (1, 42.5, 1),
        "撤销最新评分未恢复上一调度或保留听力/番茄：schedule={schedule_after_fresh:?}, stats={stats_after_fresh:?}"
    );
    checks.push(json!({
        "case":"grade_undo_rejects_conflict_restores_previous_schedule_and_preview",
        "schedule_after_conflict":schedule_after_conflict,
        "schedule_after_fresh_undo":schedule_after_fresh,
        "stats_after_fresh_undo":{"review_count":stats_after_fresh.0,"listen_seconds":stats_after_fresh.1,"pomodoro_count":stats_after_fresh.2}
    }));

    let free = Library::open(root.join("unscheduled"))?;
    seed(&free)?;
    free.set_setting("new_cards_per_day", "0")?;
    let card = free.cards_for_kind(false, "ai")?[0].clone();
    free.grade(&card, "good")?;
    ensure!(
        introduced(&free)? == 1 && free.cards(true)?.is_empty(),
        "非计划学习被限额禁止或计划额度失效"
    );
    checks.push(json!({"case":"unscheduled_study_allowed","introduced":introduced(&free)?}));

    deletion(&root, results)?;

    fs::write(
        root.join("review-queue-evidence.json"),
        serde_json::to_vec_pretty(
            &json!({"checks":checks,"databases":["mixed/clarora.db","schedule-states/clarora.db","shared-quota/clarora.db","small-quota-rotation/clarora.db","grade-undo/clarora.db","unscheduled/clarora.db"]}),
        )?,
    )?;
    results.push(json!({"workflow":"复习队列：真实 SQLite 五类卡片 → 类型先于额度 → 到期/暂停/恢复 → 首次评分共享额度与重开 → 小额度跨类型轮转 → 评分撤销/冲突拒绝/预览", "passed":true,"evidence":"review-queue/review-queue-evidence.json"}));
    Ok(())
}
