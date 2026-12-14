//! E2E verification for the daily learning roadmap (`study_plan`).
use anyhow::{Result, ensure};
use clarora_gpui::{
    backup,
    data::{self, Library},
    speaking,
    study_plan::{self, MaterialRef, NextTarget, PixelTheme, PlanGoal, manifest, store},
};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub fn run(output: &Path, results: &mut Vec<Value>) -> Result<()> {
    let root = output.join(format!("study-plan-{}", data::id()));
    let lib = Library::open(root.join("lib"))?;

    // 1. Empty library offline roadmap must not fail and creates valid weekly chapters.
    let goal = PlanGoal {
        template: "托福听说冲刺".into(),
        description: "每日精听与口语复述".into(),
        days: 10,
        daily_minutes: 30,
        ..PlanGoal::default()
    };
    let empty_plan = study_plan::build_offline_plan(&lib, &goal)?;
    ensure!(
        empty_plan.chapters.len() == 2
            && empty_plan
                .chapters
                .iter()
                .map(|c| c.stations.len())
                .collect::<Vec<_>>()
                == vec![7, 3]
            && empty_plan.total_stations() == 10,
        "10 天离线路线应生成 7 + 3 天的两个周章节，而不是旧的 2 × 5 站"
    );
    ensure!(
        empty_plan.chapters.iter().all(|c| c
            .stations
            .iter()
            .all(|s| s.items.len() == 2 && s.total_minutes() == 30)),
        "默认 30 分钟的一天应拆成 2 个 15 分钟任务，且总时长恰好 30 分钟"
    );
    ensure!(
        !empty_plan.title.contains("像素") && empty_plan.summary.contains("每周最后一天固定复盘"),
        "新建离线路线不应沿用旧像素标题，并应写明每周最后一天固定复盘"
    );
    ensure!(
        empty_plan.chapters[0].stations[0]
            .reason
            .contains("所选资料类型暂无匹配素材")
            && !empty_plan.chapters[0].stations[0]
                .reason
                .contains("资料库为空"),
        "空资料库回退不得声称资料库为空以外的虚构来源"
    );
    let plan_15 = study_plan::build_offline_plan(
        &lib,
        &PlanGoal {
            daily_minutes: 15,
            ..goal.clone()
        },
    )?;
    ensure!(
        plan_15
            .chapters
            .iter()
            .all(|c| c.stations.iter().all(|s| s.items.len() == 1
                && s.items[0].est_minutes == 15
                && s.total_minutes() == 15)),
        "15 分钟的一天应恰好拆成 1 个 15 分钟任务"
    );
    let plan_3h = study_plan::build_offline_plan(
        &lib,
        &PlanGoal {
            daily_minutes: 180,
            ..goal.clone()
        },
    )?;
    ensure!(
        plan_3h.total_stations() == empty_plan.total_stations()
            && plan_3h.chapters.iter().all(|c| c
                .stations
                .iter()
                .all(|s| s.items.len() == 4 && s.total_minutes() == 180))
            && plan_3h.chapters[0].stations[0].total_minutes()
                == empty_plan.chapters[0].stations[0].total_minutes() * 6,
        "3 小时的一天应拆成 4 个 45 分钟任务，且恰为 30 分钟布局的 6 倍"
    );
    ensure!(
        study_plan::parse_daily_hours("0.25")? == 15
            && study_plan::parse_daily_hours("0,25")? == 15
            && study_plan::parse_daily_hours("6")? == 360,
        "每日时长端点 0.25 / 6 小时应分别解析为 15 / 360 分钟"
    );
    for invalid in ["0", "0.2", "6.01", "-1", "abc", "NaN", "inf"] {
        ensure!(
            study_plan::parse_daily_hours(invalid).is_err(),
            "非法每日时长「{invalid}」必须被明确拒绝"
        );
    }
    ensure!(
        study_plan::display_title("托福冲刺 · 像素学习路线") == "托福冲刺 · 学习路线"
            && study_plan::display_title("我的自定义像素计划") == "我的自定义像素计划",
        "仅已知旧标题应在显示时清理，自定义标题必须保留"
    );
    let mut out_of_order = empty_plan.chapters[0].stations[0].clone();
    for (index, item) in out_of_order.items.iter_mut().enumerate() {
        item.done = index > 0;
    }
    ensure!(
        out_of_order.items.len() >= 2
            && out_of_order
                .next_undone()
                .is_some_and(|item| item.id == out_of_order.items[0].id),
        "[false,true] 旧进度仍应把第一个未完成任务作为下一项"
    );
    let mut skipped = empty_plan.clone();
    for station in &mut skipped.chapters[0].stations {
        for item in &mut station.items {
            item.done = true;
        }
    }
    for item in &mut skipped.chapters[1].stations[0].items {
        item.done = true;
    }
    ensure!(
        skipped.next_target_after(0, 0) == NextTarget::Chapter(1)
            && skipped.next_target_after(1, 0) == NextTarget::Station(1),
        "下一站/章必须跳过已完成的相邻站点与章节"
    );
    let mut all_done = empty_plan.clone();
    for chapter in &mut all_done.chapters {
        for station in &mut chapter.stations {
            for item in &mut station.items {
                item.done = true;
            }
        }
    }
    ensure!(
        all_done.next_target_after(0, 0) == NextTarget::NewRoute,
        "只有全部完成时才应提供新路线"
    );

    // 2. Populate local materials (including old vs newly uploaded audios) and verify sanitized manifest.
    let media_dir = lib.root.join("media");
    fs::create_dir_all(&media_dir)?;
    let old_audio = media_dir.join("old.mp3");
    let new_audio = media_dir.join("new.mp3");
    fs::write(&old_audio, b"ID3-old")?;
    fs::write(&new_audio, b"ID3-new")?;
    let db = lib.db()?;
    db.execute(
        "INSERT INTO listening_practices(id, name, created_at) VALUES('p-1', 'TPO', '2025-01-01 00:00:00')",
        [],
    )?;
    db.execute(
        "INSERT INTO listening_audios(id, practice_id, name, audio_uri, subtitle_uri, created_at)
         VALUES('a-old', 'p-1', 'Old Audio 2025', ?1, '', '2025-01-01 00:00:00'),
               ('a-new', 'p-1', 'Fresh Upload 2026', ?2, '', '2026-12-10 00:00:00')",
        [
            old_audio.to_string_lossy().as_ref(),
            new_audio.to_string_lossy().as_ref(),
        ],
    )?;
    drop(db);
    let group = speaking::create_group(&lib, "托福独立口语")?;
    let docs_dir = lib.root.join("documents");
    fs::create_dir_all(&docs_dir)?;
    fs::write(
        docs_dir.join("TPO_Reading.txt"),
        "Sample TOEFL reading text",
    )?;

    let inv = manifest::collect_inventory(&lib, &goal)?;
    ensure!(
        inv.audios.first().map(|a| a.id.as_str()) == Some("a-new"),
        "新上传的音频应优先排在旧音频之前"
    );
    let (manifest_text, allowed_refs) = manifest::build_manifest(&inv, &goal);
    ensure!(
        manifest_text.chars().count() <= manifest::MAX_MANIFEST_CHARS,
        "清单超出预算上限"
    );
    ensure!(
        !manifest_text.contains(lib.root.to_string_lossy().as_ref()),
        "清单不得泄露本机绝对路径"
    );
    let sp_ref = MaterialRef::SpeakingGroup(group.id.clone()).to_ref_string();
    let doc_ref = MaterialRef::Document("TPO_Reading.txt".into()).to_ref_string();
    ensure!(
        allowed_refs.contains(&sp_ref) && allowed_refs.contains(&doc_ref),
        "清单应收录真实口语分组与文档引用"
    );

    // 3. Offline plan + SQLite persistence + stamp deduplication on check/uncheck/recheck.
    let plan = study_plan::build_offline_plan(&lib, &goal)?;
    store::save_plan(&lib, &plan)?;
    let loaded = store::list_plans(&lib)?;
    ensure!(
        loaded.iter().any(|p| p.id == plan.id),
        "保存后的学习路线应可从 SQLite 读取"
    );

    let first_station = &plan.chapters[0].stations[0];
    let mut earned = None;
    for item in &first_station.items {
        let (_, stamp) = store::toggle_item(&lib, &plan.id, &item.id)?;
        if stamp.is_some() {
            earned = stamp;
        }
    }
    ensure!(earned.is_some(), "完成第 1 站全部任务后应颁发 1 枚邮票");
    // Uncheck and re-check the last item: stamp must NOT duplicate.
    let last_item_id = first_station.items.last().unwrap().id.clone();
    let _ = store::toggle_item(&lib, &plan.id, &last_item_id)?;
    let (rechecked, dup_stamp) = store::toggle_item(&lib, &plan.id, &last_item_id)?;
    ensure!(
        dup_stamp.is_none() && rechecked.visual.stamps.len() == 1,
        "重复完成同一站不得重复颁发邮票"
    );
    let latest = store::list_plans(&lib)?
        .into_iter()
        .find(|p| p.id == plan.id)
        .expect("完成首站后应能重新读取路线");
    ensure!(
        latest.active_station_in_chapter(0) == 1 && latest.active_chapter_index() == 0,
        "首站完成后学习位置应停在第 1 章第 2 站，而非跳到别处"
    );
    ensure!(
        latest.next_target_after(0, 0) == NextTarget::Station(1)
            && latest.next_target_after(0, 4) == NextTarget::Station(1)
            && latest.next_target_after(1, 4) == NextTarget::Chapter(0),
        "下一站/下一章 CTA 必须实际跳到第一个未完成站点"
    );

    // 4. Visual theme + budget persistence.
    let themed = store::update_visual(&lib, &plan.id, |v| {
        v.theme = PixelTheme::StarryLibrary;
        v.daily_budget = 15;
        v.reduced_motion = true;
    })?;
    ensure!(
        themed.visual.theme == PixelTheme::StarryLibrary
            && themed.visual.daily_budget == 15
            && themed.visual.reduced_motion,
        "像素主题与预算设置未持久化"
    );

    // 5. AI JSON parser anti-hallucination ref sanitization + cross-station audio deduplication.
    let fake_llm_reply = format!(
        "```json\n{{\"title\":\"AI 托福像素路线\",\"summary\":\"测试\",\"chapters\":[{{\"index\":1,\"title\":\"第 1 章\",\"focus\":\"听说\",\"stations\":[{{\"short_name\":\"音频1\",\"title\":\"精听1\",\"goal\":\"精听\",\"reason\":\"真实素材\",\"stamp_label\":\"开口达人\",\"is_capstone\":false,\"items\":[{{\"title\":\"精听音频1\",\"est_minutes\":15,\"skill\":\"listening\",\"material_ref\":\"audio:a-new\"}},{{\"title\":\"幻觉任务\",\"est_minutes\":10,\"skill\":\"audio\",\"material_ref\":\"audio:does_not_exist\"}}]}},{{\"short_name\":\"音频2\",\"title\":\"精听2\",\"goal\":\"精听\",\"reason\":\"模型偷懒重复了同一条\",\"stamp_label\":\"精听达人\",\"is_capstone\":false,\"items\":[{{\"title\":\"重复精听\",\"est_minutes\":15,\"skill\":\"listening\",\"material_ref\":\"audio:a-new\"}},{{\"title\":\"练口语\",\"est_minutes\":10,\"skill\":\"speaking\",\"material_ref\":\"{sp_ref}\"}}]}}]}}]}}\n```"
    );
    let mut ai_plan = study_plan::parse_ai_plan_json(&fake_llm_reply, &goal, &allowed_refs)?;
    study_plan::dedupe_station_audios(&mut ai_plan, &inv);
    let st0_items = &ai_plan.chapters[0].stations[0].items;
    let st1_items = &ai_plan.chapters[0].stations[1].items;
    ensure!(
        st0_items[0].material_ref == Some(MaterialRef::Audio("a-new".into()))
            && st0_items[1].material_ref.is_none()
            && st1_items[0].material_ref == Some(MaterialRef::Audio("a-old".into()))
            && st1_items[1].material_ref == Some(MaterialRef::SpeakingGroup(group.id)),
        "AI 幻觉引用未清洗或跨站重复音频未自动去重"
    );

    // 5b. Bounded v2 patch: zero index, invalid ref, and type-mismatched ref
    // must apply nothing, even when the same task also carries a new title.
    let mut patch_target = plan.clone();
    let before = patch_target.chapters[0].stations[0].items.clone();
    let invalid_patch = json!({
        "title": "不应生效的标题",
        "summary": "不应生效的总结",
        "weeks": [{
            "week": 1,
            "days": [{
                "day": 1,
                "tasks": [
                    {"index": 0, "title": "零点索引不应生效"},
                    {"index": 1, "title": "无效引用不应生效", "material_ref": "audio:does_not_exist"},
                    {"index": 2, "title": "类型错配不应生效", "skill": "speaking", "material_ref": "audio:a-new"}
                ]
            }]
        }]
    })
    .to_string();
    ensure!(
        study_plan::apply_ai_plan_patch(&mut patch_target, &invalid_patch, &allowed_refs).is_err(),
        "非法索引或引用不应产生任何 AI 计划修改"
    );
    ensure!(
        patch_target.chapters[0].stations[0].items == before
            && patch_target.title == plan.title
            && patch_target.summary == plan.summary,
        "非法索引或引用不得改动任务，也不得提前写入路线标题/总结"
    );

    // 5c. A valid patch may change titles/refs but must preserve all times.
    let times_before: Vec<Vec<Vec<u16>>> = plan
        .chapters
        .iter()
        .map(|c| {
            c.stations
                .iter()
                .map(|s| s.items.iter().map(|i| i.est_minutes).collect())
                .collect()
        })
        .collect();
    let mut valid_target = plan.clone();
    let valid_patch = json!({
        "weeks": [{
            "week": 1,
            "days": [{
                "day": 1,
                "tasks": [
                    {"index": 1, "title": "更新后的精听任务", "skill": "listening", "material_ref": "audio:a-new"},
                    {"index": 2, "title": "更新后的口语任务", "skill": "speaking", "material_ref": sp_ref}
                ]
            }]
        }]
    })
    .to_string();
    ensure!(
        study_plan::apply_ai_plan_patch(&mut valid_target, &valid_patch, &allowed_refs).is_ok(),
        "合法 AI 任务补丁应被接受"
    );
    let times_after: Vec<Vec<Vec<u16>>> = valid_target
        .chapters
        .iter()
        .map(|c| {
            c.stations
                .iter()
                .map(|s| s.items.iter().map(|i| i.est_minutes).collect())
                .collect()
        })
        .collect();
    ensure!(
        times_before == times_after
            && valid_target.chapters[0].stations[0].items[0].title == "更新后的精听任务"
            && valid_target.chapters[0].stations[0].items[1].title == "更新后的口语任务",
        "合法 AI 补丁应更新标题，但分钟数、天数与任务数量必须保持不变"
    );

    // 5d. Swapping to a valid but differently typed ref without a new title
    // must be rejected atomically, leaving the old title/ref pair intact.
    let mut ref_only_target = plan.clone();
    let ref_only_before = ref_only_target.chapters[0].stations[0].items.clone();
    let ref_only_patch = json!({
        "weeks": [{
            "week": 1,
            "days": [{
                "day": 1,
                "tasks": [{"index": 1, "material_ref": doc_ref}]
            }]
        }]
    })
    .to_string();
    ensure!(
        study_plan::apply_ai_plan_patch(&mut ref_only_target, &ref_only_patch, &allowed_refs)
            .is_err()
            && ref_only_target.chapters[0].stations[0].items == ref_only_before,
        "仅替换材料类型而缺少兼容标题时必须整项拒绝，不得留下旧标题配新材料"
    );

    // 6. Topic pixel-art SVG generation parser, XSS sanitizer, SQLite persistence & backup.
    let sample_svg_reply = r##"```json
    {"caption":"校园图书馆还书","keywords":[{"en":"return bin","zh":"还书箱"},{"en":"due date","zh":"到期日"}],"svg":"<svg viewBox=\"0 0 64 48\" xmlns=\"http://www.w3.org/2000/svg\"><rect x=\"0\" y=\"0\" width=\"64\" height=\"48\" fill=\"#d9ecde\"/><rect x=\"0\" y=\"34\" width=\"64\" height=\"14\" fill=\"#b99974\"/><rect x=\"18\" y=\"16\" width=\"28\" height=\"18\" fill=\"#2d6a4f\"/><circle cx=\"52\" cy=\"10\" r=\"4\" fill=\"#f4c15d\"/></svg>"}
    ```"##;
    let scene_art = clarora_gpui::audio_scene_art::parse_llm_response("a-new", sample_svg_reply)?;
    let parsed_svg = clarora_gpui::audio_scene_art::parse_safe_pixel_svg(&scene_art.svg)?;
    ensure!(
        parsed_svg.rects.len() >= 4 && scene_art.keywords.len() == 2,
        "主题像素 SVG 解析失败"
    );
    ensure!(
        clarora_gpui::audio_scene_art::parse_safe_pixel_svg(
            "<svg><script>alert(1)</script><rect x=\"0\" y=\"0\" width=\"10\" height=\"10\" fill=\"#fff\"/></svg>"
        )
        .is_err(),
        "不安全的 SVG 脚本标签必须被拒绝"
    );
    // Regression check (R-001): 3-byte non-ASCII hex values like "#红" or "#éa" must not panic.
    let non_ascii_color_svg = "<svg viewBox=\"0 0 64 48\"><rect x=\"0\" y=\"0\" width=\"64\" height=\"48\" fill=\"#红\"/><rect x=\"4\" y=\"4\" width=\"20\" height=\"20\" fill=\"#éa\"/><rect x=\"10\" y=\"10\" width=\"16\" height=\"16\" fill=\"#2d6a4f\"/></svg>";
    let parsed_non_ascii =
        clarora_gpui::audio_scene_art::parse_safe_pixel_svg(non_ascii_color_svg)?;
    ensure!(
        parsed_non_ascii.rects.len() == 1,
        "非 ASCII 3 字节色值应安全跳过而非 panic，实际保留 {} 个矩形",
        parsed_non_ascii.rects.len()
    );
    clarora_gpui::audio_scene_art::save(&lib, &scene_art)?;

    // 7. Backup & restore roundtrip preserves roadmap, stamps, and topic pixel SVG.
    let zip_path = root.join("roadmap-backup.zip");
    backup::export_local(&lib, &zip_path)?;
    let restored_lib = Library::open(root.join("restored-lib"))?;
    backup::import_local(&restored_lib, &zip_path)?;
    let restored_art = clarora_gpui::audio_scene_art::load(&restored_lib, "a-new")?;
    ensure!(
        restored_art.as_ref().map(|a| a.caption.as_str()) == Some("校园图书馆还书"),
        "备份恢复后主题像素 SVG 丢失"
    );
    let restored_plans = store::list_plans(&restored_lib)?;
    let restored = restored_plans
        .iter()
        .find(|p| p.id == plan.id)
        .expect("恢复后的库应包含原像素学习路线");
    ensure!(
        restored.visual.theme == PixelTheme::StarryLibrary
            && restored.visual.stamps.len() == 1
            && restored.chapters[0].stations[0].is_done(),
        "备份恢复后像素路线主题、邮票或打卡状态丢失"
    );

    let evidence = root.join("study-plan-evidence.json");
    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({
            "passed": true,
            "checks": [
                "empty-library-offline-plan",
                "legacy-title-display-cleanup",
                "sanitized-manifest-no-abs-path",
                "sqlite-save-toggle-stamp-dedup",
                "station-progress-and-next-cta-order",
                "visual-theme-and-budget-persist",
                "ai-json-anti-hallucination-ref",
                "ai-v2-index-and-ref-guard",
                "zip-backup-restore-roundtrip"
            ]
        }))?,
    )?;
    results.push(json!({
        "workflow": "学习路线：离线/AI规划、进度与下一站、标题显示清理、备份恢复",
        "passed": true,
        "checks": 9,
        "evidence": evidence.to_string_lossy()
    }));
    Ok(())
}
