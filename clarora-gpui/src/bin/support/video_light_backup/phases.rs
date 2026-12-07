//! Video light backup model, migration, and trust-gate verification phases.
use super::*;

pub(super) fn phase_b2_migration(root: &Path, fixture: &Path) -> Result<()> {
    let out = root.join("B2-migration");
    fs::create_dir_all(&out)?;
    let lib = Library::open(root.join("b2-migration"))?;
    let path = lib.root.join("media/b2-video.mp4");
    copy_unique(fixture, &path, "b2-video")?;
    let origin = video_source::Origin::parse_url("https://www.youtube.com/watch?v=b2Fixture01")?;
    let mut collection = video_library::Collection::default();
    collection.items.push(video_library::Video {
        id: "b2-favorite".into(),
        path: path.clone(),
        title: "B2 fixture".into(),
        series: None,
        origin: Some(origin),
        keep_local: true,
        group: String::new(),
    });
    collection.save(&lib)?;
    // Simulate a pre-Phase-B library for the migration/checkpoint assertions.
    lib.set_setting("video_model_v1", "")?;
    lib.set_setting(
        "last_video_position",
        &json!({"path": path, "position": 2.5}).to_string(),
    )?;
    let mut progress = clarora_gpui::video_progress::Progress::load(&lib);
    progress.record(
        "v:b2-favorite:0".into(),
        clarora_gpui::video_progress::Item {
            position: 2.5,
            completed: false,
            sentence_repeat: None,
            repeat_mode: 0,
            reading: clarora_gpui::video_progress::Reading::default(),
            updated_ms: 0,
        },
    )?;
    progress.record(
        format!("f:{}", path.canonicalize()?.to_string_lossy()),
        clarora_gpui::video_progress::Item {
            position: 4.5,
            completed: false,
            sentence_repeat: None,
            repeat_mode: 0,
            reading: clarora_gpui::video_progress::Reading::default(),
            updated_ms: 0,
        },
    )?;
    progress.save(&lib)?;
    let qa_cues = [clarora_gpui::subtitles::Cue {
        track: None,
        start: 0.,
        end: 1.,
        text: "Legacy QA subtitle.".into(),
    }];
    video_subtitles::save(&lib, &path, &qa_cues, &process::cancel_token())?;
    let legacy_qa = video_qa::build(&path, &qa_cues, video_qa::Scope::All, 0., "")?;
    let legacy_context = hex::encode(Sha256::digest(
        format!("video:{}", legacy_qa.key).as_bytes(),
    ));
    lib.put(
        "ai_records",
        json!({
            "id": "b2-legacy-qa",
            "kind": "chat",
            "payload": json!({"context": legacy_context, "messages": []}).to_string(),
            "created_at": clarora_gpui::data::now(),
        }),
    )?;
    clarora_gpui::video_model::migrate(&lib, false).context("B2 first migration")?;
    let migrated_qa = lib
        .rows(
            "SELECT payload FROM ai_records WHERE id='b2-legacy-qa'",
            &[],
        )?
        .into_iter()
        .find_map(|row| serde_json::from_str::<serde_json::Value>(row["payload"].as_str()?).ok())
        .and_then(|payload| payload["context"].as_str().map(str::to_owned))
        .context("B2 旧 QA 记录丢失")?;
    anyhow::ensure!(
        migrated_qa != legacy_context,
        "B2 旧 QA context 未迁移到实例"
    );
    anyhow::ensure!(
        lib.root.join("clarora.db.video-model-pre-v2").is_file(),
        "B2 升级前检查点缺失"
    );
    let active_favorite: Option<String> = lib
        .db()?
        .query_row(
            "SELECT active_favorite_id FROM video_device_state WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    anyhow::ensure!(
        active_favorite.is_some(),
        "B2 last_video_position 未迁移到设备状态"
    );
    let migrated_raw = lib.setting("video_progress_v1")?;
    let migrated_json: serde_json::Value = serde_json::from_str(&migrated_raw)?;
    anyhow::ensure!(
        migrated_json["items"]
            .as_object()
            .is_some_and(|items| items.keys().any(|key| key.starts_with("vp:v2:"))),
        "B2 旧 v: 进度未迁移为 vp:v2"
    );
    let first = clarora_gpui::video_model::graph(&lib)?;
    clarora_gpui::video_model::migrate(&lib, true)?;
    let second = clarora_gpui::video_model::graph(&lib)?;
    let stable = first["favorites"] == second["favorites"]
        && first["instances"] == second["instances"]
        && first["bindings"] == second["bindings"]
        && first["locations"] == second["locations"];
    fs::write(
        out.join("before-after.json"),
        serde_json::to_vec_pretty(&json!({
            "stable": stable,
            "first": first,
            "second": second,
        }))?,
    )?;
    fs::write(
        out.join("unresolved.json"),
        serde_json::to_vec_pretty(&first["unresolved"])?,
    )?;
    anyhow::ensure!(stable, "B2 迁移重入后实例图不稳定");
    let recent_lib = Library::open(root.join("b2-recent-videos"))?;
    let recent_path = recent_lib.root.join("media/recent.mp4");
    copy_unique(fixture, &recent_path, "b2-recent")?;
    recent_lib.set_setting(
        "recent_videos",
        &serde_json::to_string(&vec![recent_path.clone()])?,
    )?;
    let recent_report = clarora_gpui::video_model::migrate(&recent_lib, false)
        .context("B2 recent_videos migration")?;
    let recent_graph = clarora_gpui::video_model::graph(&recent_lib)?;
    anyhow::ensure!(
        recent_report.favorites == 1
            && recent_graph["bindings"]
                .as_array()
                .is_some_and(|bindings| bindings.len() == 1),
        "B2 recent_videos 未迁移为 typed favorite"
    );
    // Two favorites can intentionally share one device path; migration must
    // keep a location row for each typed binding.
    let shared_lib = Library::open(root.join("b2-shared-path"))?;
    let shared = shared_lib.root.join("media/shared.mp4");
    copy_unique(fixture, &shared, "b2-shared")?;
    let shared_items = ["shared-a", "shared-b"]
        .into_iter()
        .map(|id| {
            json!({
                "id": id,
                "path": shared,
                "title": id,
                "keep_local": true,
            })
        })
        .collect::<Vec<_>>();
    shared_lib.set_setting(
        "video_favorites_v1",
        &json!({"version":1,"items":shared_items,"selected":null,"groups":[]}).to_string(),
    )?;
    shared_lib.set_setting("video_model_v1", "")?;
    shared_lib.set_setting("video_model_v1", "")?;
    clarora_gpui::video_model::migrate(&shared_lib, true)?;
    let shared_locations: i64 =
        shared_lib
            .db()?
            .query_row("SELECT COUNT(*) FROM video_locations", [], |row| row.get(0))?;
    anyhow::ensure!(
        shared_locations == 2,
        "B2 同路径双收藏丢失 location：{shared_locations}"
    );
    let bad_progress_lib = Library::open(root.join("b2-bad-progress"))?;
    let bad_progress_video = bad_progress_lib.root.join("media/bad-progress.mp4");
    copy_unique(fixture, &bad_progress_video, "b2-bad-progress")?;
    bad_progress_lib.set_setting(
        "recent_videos",
        &serde_json::to_string(&vec![bad_progress_video])?,
    )?;
    bad_progress_lib.set_setting("video_progress_v1", "{bad progress")?;
    let bad_progress_report = clarora_gpui::video_model::migrate(&bad_progress_lib, false)?;
    anyhow::ensure!(
        bad_progress_report.unresolved >= 1
            && bad_progress_lib.db()?.query_row(
                "SELECT COUNT(*) FROM video_legacy_unresolved WHERE error_code='BAD_PROGRESS_JSON'",
                [],
                |row| row.get::<_, i64>(0),
            )? >= 1,
        "B2 坏进度 JSON 未落 unresolved"
    );
    let bad_recent_lib = Library::open(root.join("b2-bad-recent"))?;
    bad_recent_lib.set_setting("recent_videos", "{bad recent")?;
    let bad_recent_report = clarora_gpui::video_model::migrate(&bad_recent_lib, false)?;
    anyhow::ensure!(
        bad_recent_report.unresolved >= 1
            && bad_recent_lib.db()?.query_row(
                "SELECT COUNT(*) FROM video_legacy_unresolved WHERE error_code='BAD_RECENT_JSON'",
                [],
                |row| row.get::<_, i64>(0),
            )? >= 1,
        "B2 坏 recent_videos 未落 unresolved"
    );
    let bad_lib = Library::open(root.join("b2-bad-json"))?;
    bad_lib.set_setting("video_favorites_v1", "{not valid json")?;
    let bad_report =
        clarora_gpui::video_model::migrate(&bad_lib, false).context("B2 bad migration")?;
    let unresolved: i64 = bad_lib.db()?.query_row(
        "SELECT COUNT(*) FROM video_legacy_unresolved WHERE error_code='BAD_LEGACY_JSON'",
        [],
        |row| row.get(0),
    )?;
    anyhow::ensure!(
        bad_report.unresolved == 1 && unresolved == 1,
        "B2 坏 JSON 未落 unresolved"
    );
    Ok(())
}

pub(super) fn phase_b1_model(root: &Path, fixture: &Path) -> Result<()> {
    let out = root.join("B1-model");
    fs::create_dir_all(&out)?;
    let lib = Library::open(root.join("b1-model"))?;
    let first = lib.root.join("media/b1-first.mp4");
    let second = lib.root.join("media/b1-second.mp4");
    copy_unique(fixture, &first, "b1-first")?;
    copy_unique(fixture, &second, "b1-second")?;
    let origin = video_source::Origin::parse_url("https://www.youtube.com/watch?v=b1Fixture01")?;
    let mut collection = video_library::Collection::default();
    for (id, path, title) in [
        ("b1-favorite-a", &first, "B1 fixture A"),
        ("b1-favorite-b", &second, "B1 fixture B"),
    ] {
        collection.items.push(video_library::Video {
            id: id.into(),
            path: path.clone(),
            title: title.into(),
            series: None,
            origin: Some(origin.clone()),
            keep_local: false,
            group: String::new(),
        });
    }
    collection.save(&lib)?;
    clarora_gpui::video_model::migrate(&lib, true)?;
    let graph = clarora_gpui::video_model::graph(&lib)?;
    fs::write(out.join("graph.json"), serde_json::to_vec_pretty(&graph)?)?;
    let favorites = graph["favorites"].as_array().map_or(0, Vec::len);
    let instances = graph["instances"].as_array().map_or(0, Vec::len);
    let bindings = graph["bindings"].as_array().map_or(0, Vec::len);
    let distinct = graph["instances"]
        .as_array()
        .map(|items: &Vec<serde_json::Value>| {
            items
                .iter()
                .filter_map(|item| item["instance_id"].as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        })
        .unwrap_or(0);
    anyhow::ensure!(
        favorites == 2 && instances == 2 && bindings == 2 && distinct == 2,
        "B1 模型未保留两个独立实例：favorites={favorites} instances={instances} bindings={bindings} distinct={distinct}"
    );
    // B3: subtitles must follow the instance, not the shared source/path.
    let cancel = process::cancel_token();
    video_subtitles::save(
        &lib,
        &first,
        &[clarora_gpui::subtitles::Cue {
            track: None,
            start: 0.,
            end: 1.,
            text: "First instance subtitle.".into(),
        }],
        &cancel,
    )?;
    video_subtitles::save(
        &lib,
        &second,
        &[clarora_gpui::subtitles::Cue {
            track: None,
            start: 0.,
            end: 1.,
            text: "Second instance subtitle.".into(),
        }],
        &cancel,
    )?;
    let first_cues = video_subtitles::load(&lib, &first)?;
    let second_cues = video_subtitles::load(&lib, &second)?;
    anyhow::ensure!(
        first_cues
            .first()
            .is_some_and(|cue| cue.text == "First instance subtitle.")
            && second_cues
                .first()
                .is_some_and(|cue| cue.text == "Second instance subtitle."),
        "B3 字幕未按实例隔离：first={first_cues:?} second={second_cues:?}"
    );
    // B4: after migration the UI collection is a read-only typed projection and
    // must preserve both independent favorites, not re-dedupe them.
    let projected = video_library::Collection::load(&lib)?;
    anyhow::ensure!(
        projected.items.len() == 2
            && projected
                .items
                .iter()
                .any(|video| video.id == "b1-favorite-a")
            && projected
                .items
                .iter()
                .any(|video| video.id == "b1-favorite-b"),
        "B4 投影未保留两个独立收藏：{:?}",
        projected
            .items
            .iter()
            .map(|video| &video.id)
            .collect::<Vec<_>>()
    );
    // B4 CRUD: rename/group/delete must persist through the typed projection,
    // and re-importing a deleted path must not hit an orphan location conflict.
    let mut edited = video_library::Collection::load(&lib)?;
    edited.groups.push("B4 group".into());
    if let Some(video) = edited
        .items
        .iter_mut()
        .find(|video| video.id == "b1-favorite-a")
    {
        video.title = "B4 renamed".into();
        video.group = "B4 group".into();
    }
    edited.items.retain(|video| video.id != "b1-favorite-b");
    edited.save(&lib).context("B4 edited save")?;
    let reloaded = video_library::Collection::load(&lib)?;
    anyhow::ensure!(
        reloaded.items.len() == 1
            && reloaded.items[0].title == "B4 renamed"
            && reloaded.items[0].group == "B4 group",
        "B4 投影未持久化改名/分组/删除：{:?}",
        reloaded
            .items
            .iter()
            .map(|video| (&video.title, &video.group))
            .collect::<Vec<_>>()
    );
    let mut readded = reloaded.clone();
    readded.items.push(video_library::Video {
        id: "b1-favorite-b".into(),
        path: second.clone(),
        title: "B1 fixture B".into(),
        series: None,
        origin: Some(video_source::Origin::parse_url(
            "https://www.youtube.com/watch?v=b1Fixture01",
        )?),
        keep_local: false,
        group: String::new(),
    });
    readded.save(&lib).context("B4 readded save")?;
    let restored = video_library::Collection::load(&lib)?;
    anyhow::ensure!(
        restored.items.len() == 2
            && restored
                .items
                .iter()
                .all(|video| !video.path.as_os_str().is_empty()),
        "B4 删除后重导路径为空：{:?}",
        restored
            .items
            .iter()
            .map(|video| &video.path)
            .collect::<Vec<_>>()
    );
    let mut protected = video_library::Collection::load(&lib)?;
    if let Some(video) = protected
        .items
        .iter_mut()
        .find(|video| video.id == "b1-favorite-a")
    {
        video.keep_local = true;
    }
    protected.save(&lib)?;
    let protected_reload = video_library::Collection::load(&lib)?;
    anyhow::ensure!(
        protected_reload
            .items
            .iter()
            .find(|video| video.id == "b1-favorite-a")
            .is_some_and(|video| video.keep_local),
        "B4 keep_local 未经 typed 表持久化"
    );
    // B4: versioned progress/parts keys must be materialized next to legacy keys.
    let v2_key = clarora_gpui::video_model::progress_key_for_path(&lib, &projected, &first)?
        .context("B4 vp:v2 key missing")?;
    anyhow::ensure!(
        v2_key.starts_with("vp:v2:"),
        "B4 vp:v2 key format invalid: {v2_key}"
    );
    let mut progress = clarora_gpui::video_progress::Progress::load(&lib);
    progress.record_alias(
        v2_key.clone(),
        clarora_gpui::video_progress::Item {
            position: 1.5,
            completed: false,
            sentence_repeat: None,
            repeat_mode: 0,
            reading: clarora_gpui::video_progress::Reading::default(),
            updated_ms: 0,
        },
    )?;
    progress.save(&lib)?;
    let reloaded_progress = clarora_gpui::video_progress::Progress::load(&lib);
    anyhow::ensure!(
        reloaded_progress
            .get(&v2_key)
            .is_some_and(|item| (item.position - 1.5).abs() < 0.001),
        "B4 vp:v2 进度未持久化"
    );
    // B5: a Plan must capture a concrete target before the task starts.
    let plan = clarora_gpui::video_jobs::Plan::current("b1-favorite-a".into(), first.clone())
        .with_targets(&lib, "b1-favorite-a")?;
    anyhow::ensure!(
        plan.targets.first().is_some_and(Option::is_some),
        "B5 Plan 未捕获 TargetToken"
    );
    let v2_subtitles: i64 = lib.db()?.query_row(
        "SELECT COUNT(*) FROM app_settings WHERE key LIKE 'sub:v2:%'",
        [],
        |row| row.get(0),
    )?;
    anyhow::ensure!(v2_subtitles >= 1, "B3 sub:v2 字幕键缺失");
    // B3: QA material keys must follow the instance, not the shared source.
    let qa_cues = [clarora_gpui::subtitles::Cue {
        track: None,
        start: 0.,
        end: 1.,
        text: "QA instance subtitle.".into(),
    }];
    let qa_first = clarora_gpui::video_qa::build_for_lib(
        &lib,
        &first,
        &qa_cues,
        clarora_gpui::video_qa::Scope::All,
        0.,
        "",
    )?;
    let qa_second = clarora_gpui::video_qa::build_for_lib(
        &lib,
        &second,
        &qa_cues,
        clarora_gpui::video_qa::Scope::All,
        0.,
        "",
    )?;
    anyhow::ensure!(qa_first.key != qa_second.key, "B3 问答上下文未按实例隔离");
    let journal_count: i64 =
        lib.db()?
            .query_row("SELECT COUNT(*) FROM video_model_journal", [], |row| {
                row.get(0)
            })?;
    anyhow::ensure!(
        journal_count > 0,
        "B2 typed 表变更未进入 video_model_journal"
    );
    let read_only = video_library::Collection::load_read_only(&lib)?;
    anyhow::ensure!(
        read_only.items.len() == projected.items.len(),
        "B4 load_read_only 未使用 typed projection"
    );
    // B5: install_download must verify the digest before marking a location.
    let install_target = clarora_gpui::video_model::target_token(
        &lib,
        "b1-favorite-a",
        &clarora_gpui::video_model::PartKey::Single,
    )?
    .context("B5 install target missing")?;
    anyhow::ensure!(
        clarora_gpui::video_model::install_download(&lib, &install_target, &first)?,
        "B5 install_download 拒绝了有效文件"
    );
    let installed_verified: i64 = lib.db()?.query_row(
        "SELECT verified FROM video_locations WHERE instance_id=?",
        rusqlite::params![install_target.instance_id],
        |row| row.get(0),
    )?;
    anyhow::ensure!(installed_verified == 1, "B5 install_download 未写 verified");
    // B5: stale target install must not touch the source file or locations.
    let mut stale_target = install_target.clone();
    stale_target.binding_revision = "stale-binding".into();
    let stale_source = lib.root.join("media/b5-stale-install.mp4");
    copy_unique(fixture, &stale_source, "b5-stale-install")?;
    anyhow::ensure!(
        !clarora_gpui::video_model::install_download_at(&lib, &stale_target, &stale_source, None)?,
        "B5 stale install 未被拒绝"
    );
    anyhow::ensure!(stale_source.is_file(), "B5 stale install 破坏了源文件");
    // B5: instance-scoped subtitle save must reject a stale target inside its
    // write transaction and leave the active revision untouched.
    let before_active: String =
        lib.setting(&format!("sub:v2:{}:active", install_target.instance_id))?;
    let stale_cues = [clarora_gpui::subtitles::Cue {
        track: None,
        start: 0.,
        end: 1.,
        text: "stale subtitle".into(),
    }];
    let saved = clarora_gpui::video_subtitles::save_for_instance(
        &lib,
        &first,
        &stale_cues,
        &clarora_gpui::process::cancel_token(),
        &install_target.instance_id,
        &stale_target,
    );
    anyhow::ensure!(saved.is_err(), "B5 stale 字幕保存未被拒绝");
    anyhow::ensure!(
        lib.setting(&format!("sub:v2:{}:active", install_target.instance_id))? == before_active,
        "B5 stale 字幕保存改动了 active revision"
    );
    // B5: every series part, including an undownloaded one, gets a target slot.
    let series_lib = Library::open(root.join("b5-series"))?;
    let p1 = series_lib.root.join("media/b5-p1.mp4");
    copy_unique(fixture, &p1, "b5-p1")?;
    let series = bilibili::Series {
        title: "B5 series".into(),
        base: "https://www.bilibili.com/video/BV1xx411c7mB".into(),
        parts: vec![
            bilibili::Part {
                number: 1,
                title: "P1".into(),
                duration: 1.,
                path: Some(p1.clone()),
            },
            bilibili::Part {
                number: 2,
                title: "P2".into(),
                duration: 1.,
                path: None,
            },
        ],
        requested: 0,
        current: Some(0),
    };
    let mut series_collection = video_library::Collection::default();
    series_collection.items.push(video_library::Video {
        id: "b5-series-favorite".into(),
        path: p1,
        title: "B5 series".into(),
        series: Some(series.clone()),
        origin: None,
        keep_local: false,
        group: String::new(),
    });
    series_collection.save(&series_lib)?;
    clarora_gpui::video_model::migrate(&series_lib, true)?;
    let plan = clarora_gpui::video_jobs::Plan::all("b5-series-favorite".into(), series)
        .with_targets(&series_lib, "b5-series-favorite")?;
    anyhow::ensure!(
        plan.targets.len() == 2 && plan.targets.iter().all(Option::is_some),
        "B5 未下载分 P 未创建 TargetToken：{:?}",
        plan.targets
    );
    let series_projection = video_library::Collection::load(&series_lib)?;
    anyhow::ensure!(
        series_projection
            .items
            .iter()
            .all(|video| video.path.is_absolute()),
        "B4 投影产生非绝对空路径"
    );
    anyhow::ensure!(
        series_projection.items.first().is_some_and(|video| {
            video
                .series
                .as_ref()
                .and_then(|series| series.parts.get(1))
                .is_some_and(|part| part.path.is_none())
        }),
        "B5 with_targets 改写了未下载分 P 的 path"
    );
    series_projection.save(&series_lib)?;
    // B5: a changed binding revision makes a captured target stale.
    lib.db()?.execute(
        "UPDATE video_favorite_parts SET binding_revision='stale' WHERE favorite_id=? AND part_key=?",
        rusqlite::params![
            clarora_gpui::video_model::favorite_uuid("b1-favorite-a"),
            clarora_gpui::video_model::PartKey::Single.as_str()
        ],
    )?;
    anyhow::ensure!(
        !clarora_gpui::video_model::target_is_current(&lib, &install_target),
        "B5 绑定修订变化后 target 仍被当作当前目标"
    );
    anyhow::ensure!(
        !clarora_gpui::video_model::install_download(&lib, &install_target, &first)?,
        "B5 stale target 仍被 install_download 接受"
    );
    // B5: a task target captured before switching favorites must remain stable.
    let token_b = clarora_gpui::video_model::target_token(
        &lib,
        "b1-favorite-b",
        &clarora_gpui::video_model::PartKey::Single,
    )?
    .context("B5 target token missing")?;
    clarora_gpui::video_model::record_active(&lib, "b1-favorite-a", &first)?;
    clarora_gpui::video_model::record_active(&lib, "b1-favorite-b", &second)?;
    let token_b_after = clarora_gpui::video_model::target_token(
        &lib,
        "b1-favorite-b",
        &clarora_gpui::video_model::PartKey::Single,
    )?
    .context("B5 target token lost after switch")?;
    let device = clarora_gpui::video_model::graph(&lib)?;
    let active = device["device"][0]["active_favorite_id"]
        .as_str()
        .unwrap_or_default();
    anyhow::ensure!(
        token_b == token_b_after
            && active == clarora_gpui::video_model::favorite_uuid("b1-favorite-b"),
        "B5 target changed after favorite switch: before={token_b:?} after={token_b_after:?} active={active}"
    );
    Ok(())
}

pub(super) fn phase_a1_trust(root: &Path, fixture: &Path) -> Result<()> {
    let out = root.join("a1-trust");
    fs::create_dir_all(&out)?;
    let mut cases = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    // A. Importing P2 must not rewrite P1's current path, origin or sidecar.
    let p2_lib = Library::open(root.join("a1-p2"))?;
    let base = "https://www.bilibili.com/video/BV1xx411c7mD";
    let p1 = p2_lib.root.join("downloads/remote-bilibili/a1p1/video.mp4");
    let p2 = p2_lib.root.join("downloads/remote-bilibili/a1p2/video.mp4");
    fs::create_dir_all(p1.parent().unwrap())?;
    fs::create_dir_all(p2.parent().unwrap())?;
    copy_unique(fixture, &p1, "a1-p1")?;
    copy_unique(fixture, &p2, "a1-p2")?;
    let mut series = bilibili::Series {
        title: "A1 分P".into(),
        base: base.to_owned(),
        parts: vec![
            bilibili::Part {
                number: 1,
                title: "P1".into(),
                duration: 1.,
                path: Some(p1.clone()),
            },
            bilibili::Part {
                number: 2,
                title: "P2".into(),
                duration: 1.,
                path: Some(p2.clone()),
            },
        ],
        requested: 0,
        current: Some(0),
    };
    let p1_origin = video_source::Origin::from_bilibili_series(&series, 0)?;
    let p2_origin = video_source::Origin::from_bilibili_series(&series, 1)?;
    p1_origin.write_sidecar(&p1)?;
    let p1_sidecar_path = video_source::Origin::sidecar_path(&p1).context("A1 P1 sidecar")?;
    let p1_sidecar_before = fs::read(&p1_sidecar_path)?;
    // Re-stamping an already matching part must not fsync/rename its sidecar:
    // switching P used to rewrite every part and caused visible lag.
    let marker = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&p1_sidecar_path)?
        .set_modified(marker)
        .context("设置 A1 P1 来源文件的修改时间")?;
    video_source::stamp_path(&p1, &p1_origin);
    let restamp_preserved = fs::metadata(&p1_sidecar_path)?
        .modified()
        .is_ok_and(|modified| modified == marker);
    cases.push(json!({
        "case": "A1-restamp-preserves-sidecar",
        "passed": restamp_preserved,
    }));
    if !restamp_preserved {
        failures.push("re-stamping an unchanged part rewrote its sidecar".into());
    }
    let mut collection = video_library::Collection::default();
    collection.add_in_group_with_origin(
        std::slice::from_ref(&p1),
        Some(&series),
        "",
        Some(&p1_origin),
    )?;
    collection.save(&p2_lib)?;
    // P2 import uses the same series base but a different current part.
    series.current = Some(1);
    let mut collection = video_library::Collection::load(&p2_lib)?;
    collection.add_in_group_with_origin(
        std::slice::from_ref(&p2),
        Some(&series),
        "",
        Some(&p2_origin),
    )?;
    collection.save(&p2_lib)?;
    let collection = video_library::Collection::load(&p2_lib)?;
    let video = collection
        .items
        .first()
        .context("A1 P2 import lost favorite")?;
    let sidecar_after =
        video_source::Origin::sidecar_path(&p1).and_then(|path| fs::read(path).ok());
    let p1_preserved = video.path == p1
        && sidecar_after.as_deref() == Some(p1_sidecar_before.as_slice())
        && video
            .origin
            .as_ref()
            .is_some_and(|origin| origin.part.as_deref() == Some("1"));
    cases.push(json!({
        "case": "A1-P2-import-preserves-P1",
        "passed": p1_preserved,
        "favorite_path": video.path,
        "origin": video.origin,
        "p1": p1,
        "p2": p2,
    }));
    if !p1_preserved {
        failures.push("P2 import rewrote P1 path/origin/sidecar".into());
    }

    // B. Canonical/pending slots with unverified bytes stay untrusted and
    // un-stamped by read-only resolution.
    let evidence = Library::open(root.join("a1-evidence"))?;
    let origin = video_source::Origin::parse_url("https://www.youtube.com/watch?v=jNQXAC9IVRw")?;
    let stable = origin.restore_path(&evidence)?;
    fs::create_dir_all(stable.parent().unwrap())?;
    copy_unique(fixture, &stable, "a1-stable-bad")?;
    let resolved = origin.resolve_restore_path(&evidence)?;
    let canonical_untrusted = resolved != stable
        && !video_source::media_matches_origin(&stable, &origin)
        && video_source::Origin::read_sidecar(&stable).is_none();
    cases.push(json!({"case":"A1-canonical-unverified","passed":canonical_untrusted,"resolved":resolved,"stable":stable}));
    if !canonical_untrusted {
        failures.push("unverified canonical slot was trusted/stamped".into());
    }
    let pending = origin.pending_restore_path(&evidence)?;
    fs::create_dir_all(pending.parent().unwrap())?;
    copy_unique(fixture, &pending, "a1-pending-bad")?;
    let resolved = origin.resolve_restore_path(&evidence)?;
    let pending_untrusted =
        resolved == pending && video_source::Origin::read_sidecar(&pending).is_none();
    cases.push(
        json!({"case":"A1-pending-unverified","passed":pending_untrusted,"resolved":resolved}),
    );
    if !pending_untrusted {
        failures.push("non-empty pending slot was stamped by resolution".into());
    }

    // C. Bilibili canonical path alone must not prove its bytes.
    let bili_origin =
        video_source::Origin::parse_url("https://www.bilibili.com/video/BV1xx411c7mD?p=1")?;
    let bili_stable = bili_origin.restore_path(&evidence)?;
    fs::create_dir_all(bili_stable.parent().unwrap())?;
    copy_unique(fixture, &bili_stable, "a1-bili-bad")?;
    let bili_trusted = video_source::media_matches_origin(&bili_stable, &bili_origin);
    cases.push(
        json!({"case":"A1-bilibili-path-no-evidence","passed":!bili_trusted,"path":bili_stable}),
    );
    if bili_trusted {
        failures.push("bilibili canonical path shape was accepted without sidecar".into());
    }

    // D. Five-state evidence classification: missing, malformed, mismatched
    // and absent evidence must not collapse to Verified.
    let absent_path = evidence.root.join("media/a1-absent.mp4");
    let absent_state = video_source::verify_media(&absent_path, &origin);
    let invalid_path = evidence.root.join("media/a1-invalid.mp4");
    copy_unique(fixture, &invalid_path, "a1-invalid")?;
    let invalid_sidecar =
        video_source::Origin::sidecar_path(&invalid_path).context("invalid sidecar")?;
    fs::write(&invalid_sidecar, b"{not valid json")?;
    let invalid_state = video_source::verify_media(&invalid_path, &origin);
    let mismatch_path = evidence.root.join("media/a1-mismatch.mp4");
    copy_unique(fixture, &mismatch_path, "a1-mismatch")?;
    let other = video_source::Origin::parse_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ")?;
    other.write_sidecar(&mismatch_path)?;
    let mismatch_state = video_source::verify_media(&mismatch_path, &origin);
    let unreadable_path = evidence.root.join("media/a1-unreadable.mp4");
    copy_unique(fixture, &unreadable_path, "a1-unreadable")?;
    if let Some(sidecar) = video_source::Origin::sidecar_path(&unreadable_path) {
        fs::create_dir_all(&sidecar)?;
    }
    let unreadable_state = video_source::verify_media(&unreadable_path, &origin);
    let states_ok = absent_state == video_source::MediaEvidence::Absent
        && invalid_state == video_source::MediaEvidence::Invalid
        && mismatch_state == video_source::MediaEvidence::Mismatch
        && unreadable_state == video_source::MediaEvidence::Unreadable;
    cases.push(json!({
        "case": "A1-evidence-five-states",
        "passed": states_ok,
        "absent": format!("{absent_state:?}"),
        "invalid": format!("{invalid_state:?}"),
        "mismatch": format!("{mismatch_state:?}"),
        "unreadable": format!("{unreadable_state:?}"),
    }));
    if !states_ok {
        failures
            .push("evidence states did not distinguish absent/invalid/mismatch/unreadable".into());
    }

    let report = json!({
        "phase": "A1",
        "fixture": fixture,
        "cases": cases,
        "failures": failures,
    });
    fs::write(out.join("cases.json"), serde_json::to_vec_pretty(&report)?)?;
    ensure!(
        failures.is_empty(),
        "A1 red baseline: {}",
        failures.join("; ")
    );
    Ok(())
}
