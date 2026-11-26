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
