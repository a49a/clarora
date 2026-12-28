use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    audio_library::{self, State},
    data::{Library, text},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, sync::atomic::Ordering};
pub fn run(lib: &Library, fixture: &Path, results: &mut Vec<Value>) -> Result<()> {
    run_legacy_note_migration(lib, results)?;
    run_legacy_audio_note_migration(lib, results)?;
    run_inline_rename(lib, fixture, results)?;
    run_import_rollback(lib, fixture, results)?;
    run_directory_import(lib, fixture, results)?;
    run_short_audio_merge_suggestion(lib, results)?;
    run_audio_discover_e2e(lib, results)?;
    run_video_discover_e2e(lib, results)?;
    // An isolated real library prevents management operations affecting other E2E workflows.
    let lib = Library::open(lib.root.join("audio-manager"))?;
    let date = chrono::NaiveDate::from_ymd_opt(2026, 10, 23).unwrap();
    let first_name = audio_library::default_practice_name(&lib.list("listening_practices")?, date);
    ensure!(first_name == "2026-10-23", "新建组未建议日期名称");
    let first_group_id = lib.practice(&first_name)?;
    let second_name = audio_library::default_practice_name(&lib.list("listening_practices")?, date);
    ensure!(second_name == "2026-10-23 (2)", "同日新组建议名称未避让");
    let second_group_id = lib.practice(&second_name)?;
    ensure!(first_group_id != second_group_id, "同日新建误用已有组");
    lib.practice(" 2026-10-23 (3) ")?;
    let third = audio_library::default_practice_name(&lib.list("listening_practices")?, date);
    ensure!(third == "2026-10-23 (4)", "同日多组建议名称冲突");
    let count = lib.list("listening_practices")?.len();
    ensure!(
        audio_library::default_practice_name(&lib.list("listening_practices")?, date) == third
            && lib.list("listening_practices")?.len() == count,
        "仅打开或取消新建表单就创建了练习组"
    );
    // The suggestion remains editable; saving must persist the user's chosen name.
    let custom_id = lib.practice("My writing and listening")?;
    let next_day = audio_library::default_practice_name(
        &lib.list("listening_practices")?,
        date.succ_opt().unwrap(),
    );
    ensure!(next_day == "2026-10-24", "新日期沿用旧日期名称");
    let a = lib.practice("Course A")?;
    let b = lib.practice("Course B")?;
    lib.set_practice_note(&a, "Listening goals\nReview lesson 3")?;
    ensure!(
        lib.list("listening_practices")?
            .iter()
            .any(|row| text(row, "id") == a
                && text(row, "note") == "Listening goals\nReview lesson 3"),
        "练习组笔记没有保存"
    );
    ensure!(
        lib.set_practice_note(&a, &"x".repeat(20_001)).is_err(),
        "超长练习组笔记未拒绝"
    );
    lib.import_audio(&a, fixture)?;
    let original = lib.list("listening_audios")?.remove(0);
    let key = text(&original, "id");
    let audio = text(&original, "audio_uri");
    let subtitle = text(&original, "subtitle_uri");
    audio_library::rename(&lib, "listening_audios", &key, "  Lesson Alpha  ")?;
    let mut state = State::default();
    state.sync(&a, &lib.list("listening_audios")?);
    ensure!(
        state
            .visible(&lib.list("listening_audios")?, &a, "ALPHA")
            .len()
            == 1,
        "音频搜索失败"
    );
    state.filter = 2;
    ensure!(
        state
            .visible(&lib.list("listening_audios")?, &a, "")
            .is_empty(),
        "字幕附件筛选失败"
    );
    ensure!(lib.toggle_audio_star(&key)?, "加星标失败");
    state.starred = lib.audio_star_ids()?;
    state.filter = 3;
    ensure!(
        state
            .visible(&lib.list("listening_audios")?, &a, "")
            .iter()
            .any(|r| text(r, "id") == key),
        "星标筛选未包含已加星标音频"
    );
    state.filter = 0;
    lib.stat_audio(&key, 90.)?;
    lib.stat_audio(&key, 30.)?;
    let recorded: f64 = lib.db()?.query_row(
        "SELECT listen_seconds FROM audio_stats WHERE audio_id=?",
        [&key],
        |row| row.get(0),
    )?;
    ensure!((recorded - 120.).abs() < 0.001, "音频累计播放时长未累加");
    ensure!(!state.preview.is_empty(), "所选音频字幕预览丢失");
    audio_library::move_records(&lib, &a, &b, std::slice::from_ref(&key))?;
    ensure!(
        lib.list("listening_audios")?[0]["practice_id"] == b,
        "移动组未保存"
    );
    ensure!(
        Path::new(&audio).is_file() && Path::new(&subtitle).is_file(),
        "移动丢失附件"
    );
    state.sync(&a, &lib.list("listening_audios")?);
    ensure!(state.selected.is_empty(), "空组保留旧详情");
    ensure!(
        audio_library::scoped_ids(
            &lib.list("listening_audios")?,
            &a,
            &BTreeSet::from([key.clone()])
        )
        .is_empty(),
        "跨组勾选未隔离"
    );
    ensure!(
        audio_library::delete_records(&lib, &a, std::slice::from_ref(&key)).is_err(),
        "旧组删除快照可删除其他组音频"
    );
    lib.import_audio(&a, fixture)?;
    let second = lib
        .list("listening_audios")?
        .into_iter()
        .find(|r| text(r, "practice_id") == a)
        .unwrap();
    let second_id = text(&second, "id");
    audio_library::rename(&lib, "listening_audios", &second_id, "Lesson Alpha")?;
    ensure!(
        audio_library::move_records(&lib, &a, &b, std::slice::from_ref(&second_id)).is_err(),
        "目标同名冲突未拒绝"
    );
    ensure!(
        lib.list("listening_audios")?
            .iter()
            .any(|r| text(r, "id") == second_id && text(r, "practice_id") == a),
        "移动失败没有回滚"
    );
    let mut beta = second.clone();
    let beta_id = clarora_gpui::data::id();
    beta.insert("id".into(), json!(beta_id));
    beta.insert("name".into(), json!("Lesson Beta"));
    lib.put("listening_audios", serde_json::to_value(&beta)?)?;
    ensure!(
        audio_library::move_records(&lib, &a, &b, &[beta_id.clone(), second_id.clone()]).is_err(),
        "批量移动同名冲突未失败"
    );
    ensure!(
        lib.list("listening_audios")?
            .iter()
            .filter(|r| text(r, "practice_id") == a)
            .count()
            == 2,
        "批量移动冲突留下部分移动"
    );
    state.filter = 0;
    state.sort = 1;
    state.sync(&a, &lib.list("listening_audios")?);
    let rows = lib.list("listening_audios")?;
    let sorted = state.visible(&rows, &a, "");
    ensure!(
        sorted[0]["name"] == "Lesson Alpha" && sorted[1]["name"] == "Lesson Beta",
        "名称排序无效"
    );
    ensure!(
        audio_library::rename(&lib, "listening_practices", &a, " Course B ").is_err(),
        "组重命名允许重名"
    );
    state.filter = 0;
    state.sort = 1;
    state.sync(&b, &lib.list("listening_audios")?);
    ensure!(
        state.visible(&lib.list("listening_audios")?, &b, "alpha")[0]["id"] == key,
        "排序后音频身份错位"
    );
    ensure!(lib.audio_star_ids()?.contains(&key), "移动组后星标丢失");
    ensure!(
        Library::open(lib.root.clone())?
            .audio_star_ids()?
            .contains(&key),
        "重开后星标丢失"
    );
    ensure!(
        Library::open(lib.root.clone())?.db()?.query_row(
            "SELECT listen_seconds FROM audio_stats WHERE audio_id=?",
            [&key],
            |row| row.get::<_, f64>(0)
        )? >= 120.,
        "重开后音频累计播放时长丢失"
    );
    lib.set_audio_note(&key, "每个音频自己的笔记")?;
    ensure!(
        Library::open(lib.root.clone())?
            .list("listening_audios")?
            .iter()
            .any(|row| text(row, "id") == key && text(row, "note") == "每个音频自己的笔记"),
        "重开后音频笔记丢失"
    );
    audio_library::delete_records(&lib, &b, std::slice::from_ref(&key))?;
    ensure!(
        Path::new(&audio).is_file() && Path::new(&subtitle).is_file(),
        "移除记录误删附件"
    );
    ensure!(lib.audio_star_ids()?.is_empty(), "删除音频后星标未级联清理");
    ensure!(
        lib.list("audio_stats")?.is_empty(),
        "删除音频后累计播放时长未级联清理"
    );
    let reopened = Library::open(lib.root.clone())?;
    ensure!(
        reopened.audio_star_ids()?.is_empty(),
        "重开后星标级联清理丢失"
    );
    let groups = reopened.list("listening_practices")?;
    ensure!(
        [
            (first_group_id.as_str(), first_name.as_str()),
            (second_group_id.as_str(), second_name.as_str()),
            (custom_id.as_str(), "My writing and listening")
        ]
        .iter()
        .all(|(id, name)| groups
            .iter()
            .any(|r| text(r, "id") == *id && text(r, "name") == *name)),
        "日期组或自定义名称重开后丢失"
    );
    ensure!(
        reopened
            .list("listening_practices")?
            .iter()
            .any(|row| text(row, "id") == a
                && text(row, "note") == "Listening goals\nReview lesson 3"),
        "重开后练习组笔记丢失"
    );
    ensure!(
        !reopened
            .list("listening_audios")?
            .iter()
            .any(|r| text(r, "id") == key),
        "删除未持久化"
    );
    fs::write(
        lib.root.join("management-evidence.json"),
        serde_json::to_vec_pretty(
            &json!({"default_practice_names":{"first":first_name,"second":second_name,"next_available":third,"next_day":next_day,"custom_name_persisted":true,"suggestion_does_not_create":true},"rename":true,"search_filter":true,"audio_star":true,"audio_stats":true,"group_scope":true,"practice_note":true,"move_with_subtitles":true,"duplicate_rollback":true,"delete_snapshot_scope":true,"attachments_retained":true,"reopen":true}),
        )?,
    )?;
    results.push(json!({"workflow":"音频管理：真实SQLite/文件 → 搜索筛选/分组选择 → 重命名/移动冲突回滚 → 删除作用域及附件保留 → 重开", "passed":true,"evidence":"audio-manager/management-evidence.json"}));
    Ok(())
}

fn run_legacy_audio_note_migration(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    let root = parent.root.join("legacy-audio-note");
    fs::create_dir_all(&root)?;
    {
        let db = rusqlite::Connection::open(root.join("clarora.db"))?;
        db.execute_batch(
            "CREATE TABLE listening_practices (id TEXT PRIMARY KEY, name TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL DEFAULT (datetime('now')));
             CREATE TABLE listening_audios (id TEXT PRIMARY KEY, practice_id TEXT NOT NULL, name TEXT NOT NULL, audio_uri TEXT NOT NULL, subtitle_uri TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT (datetime('now')));
             INSERT INTO listening_practices(id,name,note) VALUES('group','Group','旧组笔记');
             INSERT INTO listening_audios(id,practice_id,name,audio_uri,subtitle_uri) VALUES('audio','group','Audio','file:media/audio.mp3','');",
        )?;
    }
    let lib = Library::open(root)?;
    ensure!(
        lib.list("listening_audios")?
            .iter()
            .any(|row| text(row, "id") == "audio" && text(row, "note") == "旧组笔记"),
        "旧组笔记未迁移到音频笔记"
    );
    lib.set_audio_note("audio", "音频自己的笔记")?;
    ensure!(
        Library::open(lib.root.clone())?
            .list("listening_audios")?
            .iter()
            .any(|row| text(row, "id") == "audio" && text(row, "note") == "音频自己的笔记"),
        "重开后迁移的音频笔记被覆盖"
    );
    results
        .push(json!({"workflow":"旧库组笔记一次性迁移到音频笔记，后续重开不覆盖","passed":true}));
    Ok(())
}

fn run_legacy_note_migration(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    let root = parent.root.join("legacy-practice-note");
    fs::create_dir_all(&root)?;
    {
        let db = rusqlite::Connection::open(root.join("clarora.db"))?;
        db.execute_batch(
            "CREATE TABLE listening_practices (id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT (datetime('now')));
             INSERT INTO listening_practices(id,name) VALUES('legacy-group','旧练习组');",
        )?;
    }
    let lib = Library::open(root)?;
    ensure!(
        lib.list("listening_practices")?.iter().any(|row| {
            text(row, "id") == "legacy-group"
                && text(row, "name") == "旧练习组"
                && text(row, "note").is_empty()
        }),
        "旧库组名未保留或组笔记默认值错误"
    );
    lib.set_practice_note("legacy-group", "迁移后的组笔记")?;
    ensure!(
        Library::open(lib.root.clone())?
            .list("listening_practices")?
            .iter()
            .any(|row| text(row, "id") == "legacy-group" && text(row, "note") == "迁移后的组笔记"),
        "组笔记迁移后未持久化"
    );
    let trigger: String = lib.db()?.query_row(
        "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='cloud_sync_listening_practices_update'",
        [],
        |row| row.get(0),
    )?;
    ensure!(trigger.contains("'note'"), "云同步触发器未包含组笔记列");
    results.push(json!({"workflow":"旧音频库缺少组笔记列 → 自动迁移保留组名 → 笔记重开/云同步触发器","passed":true,"evidence":"legacy-practice-note"}));
    Ok(())
}

fn run_directory_import(lib: &Library, fixture: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(lib.root.join("audio-directory-import"))?;
    let directory = lib.root.join("Imported Folder");
    fs::create_dir_all(directory.join("nested"))?;
    fs::copy(fixture, directory.join("Lesson One.mp3"))?;
    fs::copy(fixture, directory.join("Lesson Two.mp3"))?;
    fs::copy(fixture, directory.join("nested").join("Nested.mp3"))?;
    fs::write(
        directory.join("Lesson One.srt"),
        "1\n00:00:00,000 --> 00:00:01,000\nHello\n",
    )?;
    fs::write(directory.join("notes.txt"), "not audio")?;
    fs::write(directory.join(".hidden.mp3"), b"hidden")?;

    let imported = lib.import_audio_directory(&directory)?;
    ensure!(
        imported.name == "Imported Folder",
        "文件夹名没有作为练习组名"
    );
    ensure!(
        imported.imported == 2 && imported.errors.is_empty(),
        "目录导入数量或错误不符：{:?}",
        imported.errors
    );
    let practices = lib.list("listening_practices")?;
    ensure!(
        practices
            .iter()
            .any(|row| text(row, "id") == imported.group && text(row, "name") == "Imported Folder"),
        "目录导入没有创建对应练习组"
    );
    let rows = lib.list("listening_audios")?;
    let mut names = rows
        .iter()
        .filter(|row| text(row, "practice_id") == imported.group)
        .map(|row| text(row, "name"))
        .collect::<Vec<_>>();
    names.sort();
    ensure!(
        names == vec!["Lesson One".to_string(), "Lesson Two".to_string()],
        "文件名没有作为音频名或跳过了非音频/子目录文件：{names:?}"
    );
    let first = rows
        .iter()
        .find(|row| text(row, "name") == "Lesson One")
        .context("缺少 Lesson One")?;
    ensure!(
        !text(first, "subtitle_uri").is_empty()
            && Path::new(&text(first, "subtitle_uri")).is_file(),
        "同名字幕文件没有随音频导入"
    );

    let again = lib.import_audio_directory(&directory)?;
    ensure!(
        again.group == imported.group && again.imported == 0 && again.errors.len() == 2,
        "重复导入没有回到原组并报告同名冲突"
    );
    ensure!(
        lib.list("listening_audios")?
            .iter()
            .filter(|row| text(row, "practice_id") == imported.group)
            .count()
            == 2,
        "重复导入产生了重复音频"
    );
    let cancelled = clarora_gpui::process::cancel_token();
    cancelled.store(true, Ordering::SeqCst);
    let skipped = lib.import_audio_directory_cancellable(&directory, "取消的练习组", &cancelled)?;
    ensure!(
        skipped.cancelled && skipped.imported == 0 && skipped.group.is_empty(),
        "取消后的目录导入仍创建组或写入音频"
    );
    ensure!(
        lib.list("listening_audios")?.len() == 2,
        "取消后的目录导入仍写入音频"
    );
    let current_directory = lib.root.join("Current Group Source");
    fs::create_dir_all(&current_directory)?;
    fs::copy(fixture, current_directory.join("Lesson Three.mp3"))?;
    let current = lib.import_audio_directory_target_cancellable(
        &current_directory,
        Some(&imported.group),
        "Imported Folder",
        &clarora_gpui::process::cancel_token(),
    )?;
    ensure!(
        current.group == imported.group
            && current.imported == 1
            && current.errors.is_empty()
            && lib
                .list("listening_audios")?
                .iter()
                .filter(|row| text(row, "practice_id") == imported.group)
                .count()
                == 3,
        "目录导入没有写入当前练习组"
    );
    ensure!(
        lib.import_audio_directory_target_cancellable(
            &current_directory,
            Some("missing-group"),
            "Missing",
            &clarora_gpui::process::cancel_token(),
        )
        .is_err(),
        "不存在的目标练习组未被拒绝"
    );
    let named_directory = lib.root.join("Named Source");
    fs::create_dir_all(&named_directory)?;
    fs::copy(fixture, named_directory.join("Lesson Three.mp3"))?;
    let named = lib.import_audio_directory_named(&named_directory, "自定义练习组")?;
    ensure!(
        named.name == "自定义练习组"
            && named.imported == 1
            && named.errors.is_empty()
            && lib.list("listening_practices")?.iter().any(|row| {
                text(row, "id") == named.group && text(row, "name") == "自定义练习组"
            }),
        "自定义组名没有用于目录导入"
    );
    ensure!(
        lib.list("listening_audios")?
            .iter()
            .any(|row| text(row, "practice_id") == named.group
                && text(row, "name") == "Lesson Three"),
        "自定义组名下缺少导入的音频"
    );
    let named_file = named_directory.join("Lesson Three.mp3");
    ensure!(
        lib.delete_practice(&named.group)? == 1,
        "删除练习组时未移除组内音频记录"
    );
    ensure!(
        !lib.list("listening_practices")?
            .iter()
            .any(|row| text(row, "id") == named.group)
            && !lib
                .list("listening_audios")?
                .iter()
                .any(|row| text(row, "practice_id") == named.group)
            && named_file.is_file(),
        "删除练习组后仍有记录，或删除了原始音频文件"
    );
    let evidence = lib.root.join("audio-directory-import.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({
            "group": imported.name,
            "named_group": named.name,
            "named_imported": named.imported,
            "current_group_imported": true,
            "missing_group_rejected": true,
            "named_group_deleted": true,
            "imported": imported.imported,
            "cancelled": skipped.cancelled,
            "cancelled_imported": skipped.imported,
            "files": names,
            "sidecar_subtitle": true,
            "nested_hidden_and_non_audio_skipped": true,
            "reimport_duplicates_rejected": true,
        }))?,
    )?;
    results.push(json!({"workflow":"音频文件夹导入：默认或自定义组名/导入当前组/文件名为音频名/同名字幕/重复导入/取消不写/删除练习组","passed":true,"evidence":evidence}));
    Ok(())
}

fn run_import_rollback(lib: &Library, fixture: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(lib.root.join("audio-import-rollback"))?;
    let group = lib.practice("带字幕的导入")?;
    let source = lib.root.join("输入.mp4");
    fs::copy(fixture, &source)?;
    fs::write(
        source.with_extension("srt"),
        "1\n00:00:00,000 --> 00:00:01,000\nExample.\n",
    )?;
    lib.db()?.execute_batch(
        "CREATE TRIGGER fail_audio BEFORE INSERT ON listening_audios BEGIN SELECT RAISE(ABORT, 'audio fixture error'); END;",
    )?;
    ensure!(lib.import_audio(&group, &source).is_err(), "写入故障未传达");
    ensure!(
        lib.list("listening_audios")?.is_empty()
            && fs::read_dir(lib.root.join("media"))?.count() == 0,
        "失败的导入遗留音频记录或附件"
    );
    lib.db()?.execute_batch("DROP TRIGGER fail_audio")?;
    lib.import_audio(&group, &source)?;
    let reopened = Library::open(lib.root.clone())?;
    let rows = reopened.list("listening_audios")?;
    ensure!(
        rows.len() == 1
            && text(&rows[0], "practice_id") == group
            && Path::new(&text(&rows[0], "audio_uri")).is_file()
            && Path::new(&text(&rows[0], "subtitle_uri")).is_file(),
        "重试后没有保存音频和字幕"
    );
    let evidence = lib.root.join("import-rollback.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({"failed_insert_kept_no_files":true,"retry_rows":rows}))?,
    )?;
    results.push(json!({"workflow":"音频导入：写入失败清理音频和字幕，再导入并重开","passed":true,"evidence":evidence}));
    Ok(())
}

// Failure cases are specified before the inline editor implementation: cancellation must
// not write, changing selection must not change the target, invalid names must leave the
// draft open, and a changed/moved/deleted group target must never rename another record.
fn run_inline_rename(lib: &Library, fixture: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(lib.root.join("audio-inline-rename"))?;
    let a = lib.practice("Inline A")?;
    let b = lib.practice("Inline B")?;
    lib.import_audio(&a, fixture)?;
    let original = lib.list("listening_audios")?.remove(0);
    let target_id = text(&original, "id");
    audio_library::rename(&lib, "listening_audios", &target_id, "Original A")?;
    let other_id = clarora_gpui::data::id();
    let remote_id = clarora_gpui::data::id();
    for (id, group, name) in [(&other_id, &a, "Other A"), (&remote_id, &b, "Shared B")] {
        let mut row = original.clone();
        row.insert("id".into(), json!(id));
        row.insert("practice_id".into(), json!(group));
        row.insert("name".into(), json!(name));
        lib.put("listening_audios", serde_json::to_value(&row)?)?;
    }
    let stored_name = |id: &str| -> Result<String> {
        let rows = lib.list("listening_audios")?;
        let row = rows.iter().find(|r| text(r, "id") == id).unwrap();
        Ok(text(row, "name"))
    };
    let mut state = State::default();
    ensure!(
        state.begin_rename(&a, &lib.list("listening_audios")?, &target_id)? == "Original A"
            && state.selected == target_id,
        "行内改名未预填原名或选中目标"
    );
    let target = state.renaming.as_ref().unwrap();
    ensure!(
        target.id == target_id && target.group == a,
        "行内改名未绑定记录及组"
    );
    state.cancel_rename();
    ensure!(
        state.renaming.is_none() && stored_name(&target_id)? == "Original A",
        "取消行内改名写入了数据库"
    );

    state.begin_rename(&a, &lib.list("listening_audios")?, &target_id)?;
    state.selected = other_id.clone();
    state.save_rename(&lib, &a, "Shared B")?;
    ensure!(
        state.renaming.is_none()
            && stored_name(&target_id)? == "Shared B"
            && stored_name(&other_id)? == "Other A"
            && stored_name(&remote_id)? == "Shared B",
        "行内改名跟随选择写错ID，或错误拒绝不同组同名"
    );
    state.begin_rename(&a, &lib.list("listening_audios")?, &target_id)?;
    let too_long = "字".repeat(121);
    for invalid in ["", "   ", too_long.as_str(), "  other a  "] {
        ensure!(
            state.save_rename(&lib, &a, invalid).is_err()
                && state.renaming.as_ref().is_some_and(|r| r.id == target_id)
                && stored_name(&target_id)? == "Shared B",
            "空白、超长或同组重名保存未失败并保留编辑"
        );
    }
    state.save_rename(&lib, &a, "  听力练习 🎧 café  ")?;
    ensure!(
        state.renaming.is_none() && stored_name(&target_id)? == "听力练习 🎧 café",
        "Unicode名称或前后空格处理错误"
    );

    state.begin_rename(&a, &lib.list("listening_audios")?, &target_id)?;
    ensure!(
        state.save_rename(&lib, &b, "Wrong group").is_err()
            && state.renaming.is_some()
            && stored_name(&target_id)? == "听力练习 🎧 café",
        "切换组后仍可保存旧组编辑"
    );
    state.sync(&b, &lib.list("listening_audios")?);
    ensure!(state.renaming.is_none(), "切换组未清理行内编辑");

    state.begin_rename(&a, &lib.list("listening_audios")?, &other_id)?;
    audio_library::move_records(&lib, &a, &b, std::slice::from_ref(&other_id))?;
    ensure!(
        state.save_rename(&lib, &a, "Moved by mistake").is_err()
            && state.renaming.is_some()
            && stored_name(&other_id)? == "Other A",
        "后台移动后仍可保存旧组编辑"
    );
    state.sync(&a, &lib.list("listening_audios")?);
    ensure!(state.renaming.is_none(), "后台移动后未清理行内编辑");

    state.begin_rename(&b, &lib.list("listening_audios")?, &remote_id)?;
    audio_library::delete_records(&lib, &b, std::slice::from_ref(&remote_id))?;
    state.sync(&b, &lib.list("listening_audios")?);
    ensure!(state.renaming.is_none(), "目标被删除后未清理行内编辑");
    let reopened = Library::open(lib.root.clone())?;
    ensure!(
        reopened
            .list("listening_audios")?
            .iter()
            .any(|r| text(r, "id") == target_id && text(r, "name") == "听力练习 🎧 café"),
        "行内改名重开后丢失"
    );
    fs::write(
        lib.root.join("inline-rename-evidence.json"),
        serde_json::to_vec_pretty(&json!({
            "cancel_no_write":true,"target_id_independent_of_selection":true,
            "invalid_name_keeps_editing":true,"cross_group_duplicate_allowed":true,
            "changed_group_rejected":true,"moved_target_rejected":true,
            "sync_clears_changed_moved_deleted_targets":true,
            "unicode_trimmed_name":"听力练习 🎧 café","reopen":true
        }))?,
    )?;
    results.push(json!({"workflow":"音频行内改名：真实SQLite → 目标ID及取消 → 名称校验/跨组冲突 → 移动删除失效 → Unicode重开持久化","passed":true,"evidence":"audio-inline-rename/inline-rename-evidence.json"}));
    Ok(())
}

fn write_test_wav(path: &Path, seconds: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for sample in 0..(8000 * seconds) {
        let value = ((sample as f32 * 0.08).sin() * 6000.) as i16;
        writer.write_sample(value)?;
    }
    writer.finalize()?;
    Ok(())
}

fn run_short_audio_merge_suggestion(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(parent.root.join("audio-short-merge-suggestion"))?;
    let source_dir = lib.root.join("Sentence Pack");
    fs::create_dir_all(&source_dir)?;
    write_test_wav(&source_dir.join("Lesson 10.wav"), 2)?;
    write_test_wav(&source_dir.join("Lesson 2.wav"), 2)?;
    write_test_wav(&source_dir.join("Lesson 3.wav"), 2)?;
    write_test_wav(&source_dir.join("Lesson 1.wav"), 12)?;
    fs::write(source_dir.join("Broken.mp3"), b"not valid mp3 data")?;
    fs::write(
        source_dir.join("Lesson 2.srt"),
        "1\n00:00:00,000 --> 00:00:01,500\nShort sentence two.\n",
    )?;

    let imported = lib.import_audio_directory(&source_dir)?;
    ensure!(
        imported.imported == 5 && imported.errors.is_empty(),
        "短音频目录导入数量不符：{:?}",
        imported.errors
    );
    let cancel = clarora_gpui::process::cancel_token();
    let candidates = clarora_gpui::audio_tools::scan_short_audios(
        &lib,
        &imported.group,
        clarora_gpui::audio_tools::SHORT_AUDIO_MAX_SECONDS,
        &cancel,
    )?;
    let names = candidates
        .iter()
        .map(|item| item.name.as_str())
        .collect::<Vec<_>>();
    ensure!(
        names == vec!["Lesson 2", "Lesson 3", "Lesson 10"],
        "≤10秒候选筛选或自然排序错误：{names:?}"
    );
    ensure!(
        candidates[0].has_subtitle && !candidates[1].has_subtitle && !candidates[2].has_subtitle,
        "候选字幕状态标记错误：{candidates:?}"
    );
    let suggestion =
        audio_library::ShortMergeSuggestion::new(imported.group.clone(), candidates.clone());
    ensure!(
        suggestion.selected_count() == 3
            && suggestion.has_mixed_subtitles()
            && (suggestion.selected_duration() - 6.).abs() < 0.5,
        "短音频推荐摘要统计错误"
    );

    // Exact boundary check on pure selector (10.0 included, >10.0 / 0 / NaN excluded).
    let rows = lib.list("listening_audios")?;
    let merges = clarora_gpui::audio_tools::Catalog::load(&lib, &rows)?;
    let mut synthetic = std::collections::BTreeMap::new();
    for row in &rows {
        let id = text(row, "id");
        match text(row, "name").as_str() {
            "Lesson 2" => {
                synthetic.insert(id, 10.0);
            }
            "Lesson 3" => {
                synthetic.insert(id, 10.01);
            }
            "Lesson 10" => {
                synthetic.insert(id, 0.0);
            }
            "Lesson 1" => {
                synthetic.insert(id, f64::NAN);
            }
            _ => {}
        }
    }
    let boundary = clarora_gpui::audio_tools::select_short_candidates(
        &rows,
        &merges,
        &imported.group,
        &synthetic,
        clarora_gpui::audio_tools::SHORT_AUDIO_MAX_SECONDS,
    );
    ensure!(
        boundary.len() == 1 && boundary[0].name == "Lesson 2",
        "10秒精确边界判定错误：{boundary:?}"
    );

    // Confirm merging the 3 short clips (no extra silence -> ~6s merged output).
    let merge_rows = candidates
        .iter()
        .filter_map(|item| rows.iter().find(|row| text(row, "id") == item.id).cloned())
        .collect::<Vec<_>>();
    let merged = clarora_gpui::audio_tools::merge(&lib, &merge_rows, &imported.group, &cancel)?;
    ensure!(
        merged.sources == 3 && !merged.subtitles_complete,
        "短音频合并结果异常"
    );
    let merged_duration = clarora_gpui::audio_tools::probe_duration(
        Path::new(&text(&merged.row, "audio_uri")),
        &cancel,
    )?;
    ensure!(
        (merged_duration - 6.).abs() < 0.5,
        "不加额外静音合并后的时长偏离预期：{merged_duration}"
    );
    // Re-scanning must exclude both hidden sources and the merged track itself (even though 6s <= 10s).
    let after_merge = clarora_gpui::audio_tools::scan_short_audios(
        &lib,
        &imported.group,
        clarora_gpui::audio_tools::SHORT_AUDIO_MAX_SECONDS,
        &cancel,
    )?;
    ensure!(
        after_merge.is_empty(),
        "合并后仍重复推荐已合并源音频或合并产物：{after_merge:?}"
    );

    // Group with only 1 short clip must not produce >= 2 candidates.
    let single_dir = lib.root.join("Single Short");
    fs::create_dir_all(&single_dir)?;
    write_test_wav(&single_dir.join("Only One.wav"), 3)?;
    write_test_wav(&single_dir.join("Long Track.wav"), 12)?;
    let single_group = lib.import_audio_directory(&single_dir)?;
    let single_candidates = clarora_gpui::audio_tools::scan_short_audios(
        &lib,
        &single_group.group,
        clarora_gpui::audio_tools::SHORT_AUDIO_MAX_SECONDS,
        &cancel,
    )?;
    ensure!(
        single_candidates.len() < 2,
        "仅 1 条短音频误触发合并推荐：{single_candidates:?}"
    );

    fs::write(
        lib.root.join("short-merge-suggestion-evidence.json"),
        serde_json::to_vec_pretty(&json!({
            "threshold_seconds": clarora_gpui::audio_tools::SHORT_AUDIO_MAX_SECONDS,
            "natural_order_candidates": names,
            "merged_duration_seconds": merged_duration,
            "post_merge_candidates": after_merge.len(),
            "single_short_candidates": single_candidates.len(),
            "boundary_10s_exact": true
        }))?,
    )?;
    results.push(json!({
        "workflow": "短音频合并推荐（≤10秒、无额外静音）：目录导入扫描 → 自然排序/坏文件容错/10秒边界 → 确认合并 → 合并后不重复推荐",
        "passed": true,
        "evidence": "audio-short-merge-suggestion/short-merge-suggestion-evidence.json"
    }));
    Ok(())
}

fn run_audio_discover_e2e(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    use clarora_gpui::audio_discover::{self, Category};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    // 1. Curated catalog integrity & SSRF protection checks.
    for cat in Category::ALL {
        let shows = audio_discover::curated_shows(cat);
        ensure!(!shows.is_empty(), "精选推荐分类 {cat:?} 为空");
        let mut urls = BTreeSet::new();
        for show in &shows {
            clarora_gpui::web_doc::validate_web_url(&show.feed_url)?;
            ensure!(
                urls.insert(show.feed_url.clone()),
                "精选推荐存在重复 RSS：{}",
                show.feed_url
            );
        }
    }
    let cancel = clarora_gpui::process::cancel_token();
    ensure!(
        audio_discover::fetch_feed_episodes("http://127.0.0.1:9/feed.xml", &cancel).is_err()
            && audio_discover::fetch_feed_episodes("file:///etc/passwd", &cancel).is_err(),
        "生产 RSS 读取未拦截 loopback 或 file:// 地址"
    );

    for cat in [Category::Learning, Category::Toefl, Category::Daily] {
        let shows = audio_discover::curated_shows(cat);
        ensure!(
            shows.iter().any(|s| s.has_official_transcript),
            "精选播客分类 {cat:?} 缺少含官方字幕的节目"
        );
    }

    // 2. iTunes search JSON parsing & deduplication.
    let parsed_search = audio_discover::parse_itunes_search_json(
        r#"{"resultCount":3,"results":[
            {"collectionName":"6 Minute English","artistName":"BBC","feedUrl":"https://example.com/a.rss","primaryGenreName":"Education","trackCount":120},
            {"collectionName":"Duplicate Feed","artistName":"BBC","feedUrl":"https://example.com/a.rss"},
            {"collectionName":"No Feed","artistName":"Nobody"}
        ]}"#,
    )?;
    ensure!(
        parsed_search.len() == 1 && parsed_search[0].title == "6 Minute English",
        "iTunes 搜索结果解析或去重异常：{parsed_search:?}"
    );

    // 3. Real local HTTP server serving RSS + WAV audio + VTT transcript + 404 transcript + HTML error audio.
    let lib = Library::open(parent.root.join("audio-discover-e2e"))?;
    let sample_wav_path = lib.root.join("fixture-ep.wav");
    write_test_wav(&sample_wav_path, 2)?;
    let wav_bytes = fs::read(&sample_wav_path)?;
    let vtt_bytes =
        b"WEBVTT\n\n00:00:00.000 --> 00:00:01.500\nWelcome to academic English listening.\n"
            .to_vec();

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let base = format!("http://{addr}");
    let rss_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:podcast="https://podcastindex.org/namespace/1.0">
  <channel>
    <title>TOEFL Science Daily</title>
    <link>{base}/show</link>
    <itunes:author>Clarora Fixture</itunes:author>
    <description><![CDATA[<p>Short <b>academic</b> talks.</p>]]></description>
    <item>
      <guid>ep-1</guid>
      <link>{base}/episode?a=1&amp;b=2</link>
      <title>Ep 1: Ocean Currents</title>
      <pubDate>Mon, 20 Oct 2026 08:00:00 GMT</pubDate>
      <itunes:duration>06:12</itunes:duration>
      <enclosure url="{base}/ep1.wav" type="audio/wav"/>
      <podcast:transcript url="{base}/ep1.vtt" type="text/vtt"/>
    </item>
    <item>
      <guid>ep-2</guid>
      <title>Ep 2: Missing Transcript</title>
      <itunes:duration>185</itunes:duration>
      <enclosure url="{base}/ep2.wav" type="audio/wav"/>
      <podcast:transcript url="{base}/missing.srt" type="application/srt"/>
    </item>
    <item>
      <guid>ep-3</guid>
      <link>file:///invalid</link>
      <title>Ep 3: Broken HTML Audio</title>
      <enclosure url="{base}/broken.mp3" type="audio/mpeg"/>
    </item>
  </channel>
</rss>"#
    )
    .into_bytes();

    let mut huge_rss = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><title>Huge Archive Podcast</title>"#,
    );
    for i in 1..=30 {
        huge_rss.push_str(&format!(
            r#"<item><guid>h-{i}</guid><title>Episode {i}</title><enclosure url="{base}/ep1.wav" type="audio/wav"/></item>"#
        ));
    }
    // Append > 5 MiB of trailing old archive data after the first 25 episodes.
    huge_rss.push_str("<!--");
    huge_rss.push_str(&"x".repeat(5 * 1024 * 1024));
    huge_rss.push_str("--></channel></rss>");
    let huge_rss_xml = huge_rss.into_bytes();

    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server_stop = stop.clone();
    listener.set_nonblocking(true)?;
    let server = std::thread::spawn(move || {
        while !server_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut req = [0u8; 4096];
                    let n = stream.read(&mut req).unwrap_or(0);
                    let first_line = String::from_utf8_lossy(&req[..n])
                        .lines()
                        .next()
                        .unwrap_or("")
                        .to_string();
                    let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                    let (status, ct, body): (&str, &str, &[u8]) = match path {
                        "/feed.xml" => ("200 OK", "application/rss+xml; charset=utf-8", &rss_xml),
                        "/huge-feed.xml" => (
                            "200 OK",
                            "application/rss+xml; charset=utf-8",
                            &huge_rss_xml,
                        ),
                        "/ep1.wav" | "/ep2.wav" => ("200 OK", "audio/wav", &wav_bytes),
                        "/ep1.vtt" => ("200 OK", "text/vtt; charset=utf-8", &vtt_bytes),
                        "/broken.mp3" => (
                            "200 OK",
                            "text/html; charset=utf-8",
                            b"<!DOCTYPE html><html>error</html>",
                        ),
                        _ => ("404 Not Found", "text/plain", b"not found"),
                    };
                    let header = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body);
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let test_result = (|| -> Result<()> {
        let feed = audio_discover::fetch_feed_local_fixture(&format!("{base}/feed.xml"), &cancel)?;
        let huge_feed =
            audio_discover::fetch_feed_local_fixture(&format!("{base}/huge-feed.xml"), &cancel)?;
        ensure!(
            huge_feed.show_title == "Huge Archive Podcast" && huge_feed.episodes.len() == 25,
            "超大归档 RSS 未按前 25 集流式截断解析：{:?}",
            huge_feed.episodes.len()
        );
        ensure!(
            feed.show_title == "TOEFL Science Daily"
                && feed.episodes.len() == 3
                && feed.show_link == format!("{base}/show")
                && feed.episodes[0].web_url == Some(format!("{base}/episode?a=1&b=2"))
                && feed.episodes[1].web_url.is_none()
                && feed.episodes[2].web_url.is_none()
                && feed.episodes[0].duration_seconds == Some(372)
                && feed.episodes[0].transcript_ext.as_deref() == Some("vtt")
                && feed.episodes[1].duration_seconds == Some(185),
            "RSS 解析字段不符：{feed:?}"
        );

        // Failed first imports must leave no group or published media.
        let groups_before = lib.list("listening_practices")?;
        let media_files = || -> Result<BTreeSet<std::path::PathBuf>> {
            Ok(fs::read_dir(lib.root.join("media"))?
                .map(|entry| entry.map(|e| e.path()))
                .collect::<std::io::Result<_>>()?)
        };
        let files_before = media_files()?;
        let mut missing = feed.episodes[0].clone();
        missing.audio_url = format!("{base}/missing.wav");
        let import_first = |ep| {
            audio_discover::import_episode_local_fixture(&lib, &feed.show_title, None, ep, &cancel)
        };
        let missing_error = import_first(&missing).expect_err("missing audio was imported");
        ensure!(
            format!("{missing_error:#}").contains("404")
                && lib.list("listening_practices")? == groups_before
                && media_files()? == files_before,
            "404 left behind a podcast group or files"
        );
        lib.db()?.execute_batch("CREATE TRIGGER reject_podcast BEFORE INSERT ON listening_audios BEGIN SELECT RAISE(ABORT,'reject podcast'); END;")?;
        let rejected = import_first(&feed.episodes[0]);
        lib.db()?.execute_batch("DROP TRIGGER reject_podcast")?;
        ensure!(
            rejected.is_err_and(|e| format!("{e:#}").contains("reject podcast"))
                && lib.list("listening_practices")? == groups_before
                && media_files()? == files_before,
            "failed insert left a group, audio or subtitle behind"
        );

        // Import Ep 1: auto-creates show group and imports converted SRT transcript.
        let ep1 = audio_discover::import_episode_local_fixture(
            &lib,
            &feed.show_title,
            None,
            &feed.episodes[0],
            &cancel,
        )?;
        ensure!(
            ep1.group_name == "TOEFL Science Daily" && ep1.subtitle_imported,
            "单集 1 未自动建组或未导入官方字幕：{ep1:?}"
        );
        let rows = lib.list("listening_audios")?;
        let ep1_row = rows
            .iter()
            .find(|r| text(r, "id") == ep1.audio_id)
            .context("找不到单集 1 记录")?;
        let srt_body = fs::read_to_string(text(ep1_row, "subtitle_uri"))?;
        ensure!(
            srt_body.contains("Welcome to academic English listening."),
            "导入的官方 VTT 字幕内容不符：{srt_body:?}"
        );

        // Re-importing Ep 1 into the same group deduplicates the name cleanly.
        let ep1_dup = audio_discover::import_episode_local_fixture(
            &lib,
            &feed.show_title,
            Some(&ep1.group_id),
            &feed.episodes[0],
            &cancel,
        )?;
        ensure!(
            ep1_dup.group_id == ep1.group_id && ep1_dup.audio_name.ends_with("(2)"),
            "重复导入未自动避让同名：{ep1_dup:?}"
        );

        // Import Ep 2: 404 transcript must NOT fail audio import.
        let ep2 = audio_discover::import_episode_local_fixture(
            &lib,
            &feed.show_title,
            Some(&ep1.group_id),
            &feed.episodes[1],
            &cancel,
        )?;
        ensure!(
            !ep2.subtitle_imported && ep2.subtitle_note.is_some(),
            "官方字幕 404 时未优雅降级：{ep2:?}"
        );

        // Import Ep 3: HTML error page masquerading as audio must be rejected cleanly.
        let count_before = lib.list("listening_audios")?.len();
        ensure!(
            audio_discover::import_episode_local_fixture(
                &lib,
                &feed.show_title,
                Some(&ep1.group_id),
                &feed.episodes[2],
                &cancel,
            )
            .is_err(),
            "伪装音频的 HTML 错误页未被拒绝"
        );
        ensure!(
            lib.list("listening_audios")?.len() == count_before,
            "失败导入残留了数据库记录"
        );

        // Stream preflight and optional subtitles are independent jobs.
        for (i, suffix) in [(0, "/ep1.wav"), (1, "/ep2.wav")] {
            let ep = &feed.episodes[i];
            let stream =
                audio_discover::resolve_preview_stream_local_fixture(&ep.audio_url, &cancel)?;
            ensure!(stream.stream_url.ends_with(suffix), "试听地址错误");
            let cues = audio_discover::fetch_preview_subtitles_local_fixture(
                ep.transcript_url.as_deref().context("缺少测试字幕链接")?,
                &cancel,
            )?;
            if i == 0 {
                ensure!(
                    cues.len() == 1
                        && cues[0]
                            .text
                            .contains("Welcome to academic English listening."),
                    "VTT 解析失败"
                );
            } else {
                ensure!(cues.is_empty(), "404 字幕应返回空列表");
            }
        }
        ensure!(
            audio_discover::resolve_preview_stream_local_fixture(
                &feed.episodes[2].audio_url,
                &cancel
            )
            .is_err(),
            "流式试听预检未拒绝 HTML 错误页"
        );

        // Preview clip buffering (uses reqwest path rather than raw URL in mpv).
        let preview_path = audio_discover::fetch_preview_clip_local_fixture(
            &lib,
            &feed.episodes[0].audio_url,
            &feed.episodes[0].audio_mime,
            &cancel,
        )?;
        ensure!(
            preview_path.is_file() && fs::metadata(&preview_path)?.len() > 0,
            "音频试听缓存文件未生成：{preview_path:?}"
        );
        ensure!(
            audio_discover::fetch_preview_clip_local_fixture(
                &lib,
                &feed.episodes[2].audio_url,
                &feed.episodes[2].audio_mime,
                &cancel,
            )
            .is_err(),
            "试听缓存未拒绝 HTML 错误页"
        );

        // Cancelled download must abort with zero writes.
        let cancelled = clarora_gpui::process::cancel_token();
        cancelled.store(true, Ordering::SeqCst);
        ensure!(
            audio_discover::import_episode_local_fixture(
                &lib,
                &feed.show_title,
                Some(&ep1.group_id),
                &feed.episodes[0],
                &cancelled,
            )
            .is_err()
                && lib.list("listening_audios")?.len() == count_before,
            "取消下载仍写入了音频记录"
        );

        fs::write(
            lib.root.join("audio-discover-evidence.json"),
            serde_json::to_vec_pretty(&json!({
                "curated_total": audio_discover::curated_shows(Category::All).len(),
                "ssrf_rejected": true,
                "itunes_dedup": true,
                "rss_episodes": feed.episodes.len(),
                "ep1_subtitle_imported": ep1.subtitle_imported,
                "ep1_dup_name": ep1_dup.audio_name,
                "ep2_graceful_fallback": !ep2.subtitle_imported && ep2.subtitle_note.is_some(),
                "first_import_404_clean":true,
                "first_import_sql_rollback_clean":true,
                "html_audio_rejected": true,
                "cancel_clean": true
            }))?,
        )?;
        Ok(())
    })();
    stop.store(true, Ordering::SeqCst);
    let _ = server.join();
    test_result?;
    results.push(json!({
        "workflow": "英语音频发现与导入：精选清单/SSRF拦截 → 本机HTTP RSS解析 → 官方VTT字幕自动挂载 → 404字幕降级/HTML拒绝/取消清理",
        "passed": true,
        "evidence": "audio-discover-e2e/audio-discover-evidence.json"
    }));
    Ok(())
}

fn run_video_discover_e2e(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    use clarora_gpui::video_discover::{self, Category};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    for cat in Category::ALL {
        let channels = video_discover::curated_channels(cat);
        ensure!(!channels.is_empty(), "精选视频频道分类 {cat:?} 为空");
        let mut ids = BTreeSet::new();
        for ch in &channels {
            clarora_gpui::web_doc::validate_web_url(&ch.feed_url())?;
            ensure!(
                ids.insert(ch.channel_id.clone()),
                "精选视频频道重复：{}",
                ch.channel_id
            );
        }
    }

    let cancel = clarora_gpui::process::cancel_token();
    ensure!(
        video_discover::resolve_preview_stream("http://127.0.0.1:9/v", "x", None, &cancel).is_err()
            && video_discover::resolve_preview_stream("file:///etc/passwd", "x", None, &cancel)
                .is_err(),
        "视频试看流解析未拦截 loopback 或 file:// 地址"
    );

    // yt-dlp --dump-single-json preview & subtitle track detection.
    let bilingual_stream = video_discover::parse_preview_stream_json(
        r#"{"title":"Sleep Inertia","url":"https://example.com/v1.mp4","subtitles":{"en":[{"ext":"vtt","url":"https://example.com/en.vtt"}],"zh-Hans":[{"ext":"vtt","url":"https://example.com/zh.vtt"}]}}"#,
        "https://www.youtube.com/watch?v=vid1",
        "Fallback",
        None,
    )?;
    ensure!(
        bilingual_stream.detected_subs == video_discover::DetectedSubtitles::Bilingual
            && bilingual_stream.title == "Sleep Inertia"
            && bilingual_stream.en_sub_url.as_deref() == Some("https://example.com/en.vtt")
            && bilingual_stream.zh_sub_url.as_deref() == Some("https://example.com/zh.vtt"),
        "双语官方字幕检测异常：{bilingual_stream:?}"
    );
    let merged_preview = video_discover::merge_bilingual_cues(
        vec![clarora_gpui::subtitles::Cue {
            start: 0.0,
            end: 3.0,
            text: "Why do we sleep?".into(),
            track: None,
        }],
        &[clarora_gpui::subtitles::Cue {
            start: 0.2,
            end: 2.8,
            text: "我们为什么要睡觉？".into(),
            track: None,
        }],
    );
    ensure!(
        merged_preview.len() == 1
            && merged_preview[0].text == "Why do we sleep?\n我们为什么要睡觉？",
        "视频试看双语字幕合并异常：{merged_preview:?}"
    );
    let english_stream = video_discover::parse_preview_stream_json(
        r#"{"requested_formats":[{"url":"https://example.com/v2.mp4"}],"subtitles":{"en-US":[{"ext":"vtt"}]}}"#,
        "https://www.youtube.com/watch?v=vid2",
        "Fallback Title",
        None,
    )?;
    ensure!(
        english_stream.detected_subs == video_discover::DetectedSubtitles::English
            && english_stream.title == "Fallback Title"
            && english_stream.stream_url == "https://example.com/v2.mp4",
        "英文官方字幕或 requested_formats 回退检测异常：{english_stream:?}"
    );
    let auto_stream = video_discover::parse_preview_stream_json(
        r#"{"url":"https://example.com/v3.mp4","subtitles":{"live_chat":[]},"automatic_captions":{"en":[{"ext":"vtt"}]}}"#,
        "https://www.youtube.com/watch?v=vid3",
        "Auto Only",
        None,
    )?;
    ensure!(
        auto_stream.detected_subs == video_discover::DetectedSubtitles::AutoOnly,
        "仅自动字幕检测异常：{auto_stream:?}"
    );

    // yt-dlp JSONL search parser.
    let parsed_jsonl = video_discover::parse_ytdlp_search_jsonl(
        "WARNING: ignored\n\
         {\"id\":\"abc123\",\"title\":\"Brain Science & Memory\",\"channel\":\"TED-Ed\",\"duration\":293.4,\"description\":\"Short talk.\",\"webpage_url\":\"https://www.youtube.com/watch?v=abc123\"}\n\
         {\"id\":\"abc123\",\"title\":\"Duplicate\",\"channel\":\"TED-Ed\"}\n\
         {\"id\":\"def456\",\"title\":\"Daily Idioms\",\"uploader\":\"BBC Learning English\",\"duration\":180}\n",
    );
    ensure!(
        parsed_jsonl.len() == 2
            && parsed_jsonl[0].video_id == "abc123"
            && parsed_jsonl[0].duration_seconds == Some(293)
            && parsed_jsonl[1].watch_url == "https://www.youtube.com/watch?v=def456",
        "yt-dlp 搜索 JSONL 解析异常：{parsed_jsonl:?}"
    );

    // Local TCP HTTP YouTube Atom RSS server.
    let atom_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" xmlns:media="http://search.yahoo.com/mrss/" xmlns="http://www.w3.org/2005/Atom">
  <title>TED-Ed Fixture</title>
  <entry>
    <yt:videoId>vid001</yt:videoId>
    <title>How Memory Works &amp; Why We Forget</title>
    <link rel="alternate" href="https://www.youtube.com/watch?v=vid001"/>
    <author><name>TED-Ed</name></author>
    <published>2026-10-20T12:00:00+00:00</published>
    <media:group>
      <media:description>Explore how memory consolidates during sleep.</media:description>
    </media:group>
  </entry>
  <entry>
    <yt:videoId>vid002</yt:videoId>
    <title>Ocean Acidification Explained</title>
    <author><name>TED-Ed</name></author>
    <published>2026-10-18T09:00:00+00:00</published>
  </entry>
</feed>"#
        .to_vec();

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let feed_url = format!("http://{addr}/videos.xml");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server_stop = stop.clone();
    listener.set_nonblocking(true)?;
    let server = std::thread::spawn(move || {
        while !server_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut req = [0u8; 2048];
                    let _ = stream.read(&mut req);
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/atom+xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        atom_xml.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&atom_xml);
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let feed = video_discover::fetch_channel_local_fixture(&feed_url, &cancel);
    stop.store(true, Ordering::SeqCst);
    let _ = server.join();
    let feed = feed?;
    ensure!(
        feed.channel_title == "TED-Ed Fixture"
            && feed.videos.len() == 2
            && feed.videos[0].video_id == "vid001"
            && feed.videos[0].title == "How Memory Works & Why We Forget"
            && feed.videos[0].published == "2026-10-20"
            && feed.videos[0].summary.contains("memory consolidates")
            && feed.videos[1].watch_url == "https://www.youtube.com/watch?v=vid002",
        "YouTube Atom RSS 解析结果不符：{feed:?}"
    );

    let out_dir = parent.root.join("video-discover-e2e");
    fs::create_dir_all(&out_dir)?;
    fs::write(
        out_dir.join("video-discover-evidence.json"),
        serde_json::to_vec_pretty(&json!({
            "curated_channels": video_discover::curated_channels(Category::All).len(),
            "ssrf_rejected": true,
            "jsonl_parsed": parsed_jsonl.len(),
            "atom_videos": feed.videos.len(),
            "entity_decoded": feed.videos[0].title
        }))?,
    )?;
    results.push(json!({
        "workflow": "英语视频发现：精选YouTube频道清单/SSRF拦截 → 本机HTTP Atom RSS解析 → yt-dlp JSONL检索解析",
        "passed": true,
        "evidence": "video-discover-e2e/video-discover-evidence.json"
    }));
    Ok(())
}
