//! Light/full backup acceptance for all supported online video sources.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    backup, bilibili, chat_store, data::Library, process, subtitles, video_library, video_progress,
    video_qa, video_source, video_subtitles,
};
use rusqlite::OptionalExtension;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

struct PlatformCase {
    name: &'static str,
    url: &'static str,
    cache_folder: &'static str,
    id: &'static str,
}

const CASES: &[PlatformCase] = &[
    PlatformCase {
        name: "YouTube",
        url: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
        cache_folder: "remote-youtube",
        id: "jNQXAC9IVRw",
    },
    PlatformCase {
        name: "抖音",
        url: "https://www.douyin.com/video/7607104129969849061",
        cache_folder: "remote-douyin",
        id: "7607104129969849061",
    },
    PlatformCase {
        name: "TikTok",
        url: "https://www.tiktok.com/@fixture/video/7607104129969849062",
        cache_folder: "remote-tiktok",
        id: "7607104129969849062",
    },
    PlatformCase {
        name: "微博",
        url: "https://weibo.com/0/FBqgOmDxO",
        cache_folder: "remote-weibo",
        id: "FBqgOmDxO",
    },
    PlatformCase {
        name: "X",
        url: "https://x.com/i/web/status/7607104129969849063",
        cache_folder: "remote-x",
        id: "7607104129969849063",
    },
    PlatformCase {
        name: "Facebook",
        url: "https://www.facebook.com/reel/1195289147628387",
        cache_folder: "remote-facebook",
        id: "1195289147628387",
    },
    PlatformCase {
        name: "Instagram",
        url: "https://www.instagram.com/reel/Chunk8-jurw/",
        cache_folder: "remote-instagram",
        id: "Chunk8-jurw",
    },
];

pub fn run(parent: &Library, fixture: &Path, results: &mut Vec<serde_json::Value>) -> Result<()> {
    let root = parent.root.join("video-light-backup");
    fs::create_dir_all(&root)?;
    let source = Library::open(root.join("source"))?;
    phase_a1_trust(&root, fixture)?;
    if std::env::var_os("CLARORA_V4_B1").is_some() {
        phase_b1_model(&root, fixture)?;
    }
    if std::env::var_os("CLARORA_V4_B2").is_some() {
        phase_b2_migration(&root, fixture)?;
    }
    let cancel = process::cancel_token();
    let mut collection = video_library::Collection::default();
    let group = collection.create_group("六平台")?;
    let mut before_qa = BTreeMap::new();
    let mut video_ids = Vec::new();
    let mut youtube_qa_context = String::new();

    // Bilibili keeps its multi-part structure; the other five use the generic origin.
    let bili_a = source
        .root
        .join("downloads/remote-bilibili/fixture/video.mp4");
    fs::create_dir_all(bili_a.parent().unwrap())?;
    copy_unique(fixture, &bili_a, "bili-p1")?;
    let bili_b = source
        .root
        .join("downloads/remote-bilibili/fixture-b/video.mp4");
    fs::create_dir_all(bili_b.parent().unwrap())?;
    copy_unique(fixture, &bili_b, "bili-p2")?;
    let series = bilibili::Series {
        title: "Bilibili fixture".into(),
        base: "https://www.bilibili.com/video/BV1xx411c7mD".into(),
        parts: vec![
            bilibili::Part {
                number: 1,
                title: "P1".into(),
                duration: 1.,
                path: Some(bili_a.clone()),
            },
            bilibili::Part {
                number: 2,
                title: "P2".into(),
                duration: 1.,
                path: Some(bili_b.clone()),
            },
        ],
        requested: 0,
        current: Some(0),
    };
    let ids = collection.add_in_group_with_origin(
        std::slice::from_ref(&bili_a),
        Some(&series),
        &group,
        Some(&video_source::Origin::from_bilibili_series(&series, 0)?),
    )?;
    video_ids.extend(ids.clone());
    for (index, path) in [&bili_a, &bili_b].into_iter().enumerate() {
        video_source::Origin::from_bilibili_series(&series, index)?.write_sidecar(path)?;
    }
    for (index, path) in [&bili_a, &bili_b].into_iter().enumerate() {
        let cues = cues_for(&format!("Bilibili P{}", index + 1));
        video_subtitles::save(&source, path, &cues, &cancel)?;
        let origin = video_source::Origin::from_bilibili_series(&series, index)?;
        before_qa.insert(
            origin.source_key(),
            video_qa::build_for_origin(&origin, path, &cues, video_qa::Scope::All, 0., "")?.key,
        );
    }

    for video in &collection.items {
        if let Some(origin) = &video.origin {
            origin.write_sidecar(&video.path)?;
        }
        if let Some(series) = &video.series {
            for (index, part) in series.parts.iter().enumerate() {
                if let Some(path) = &part.path {
                    video_source::Origin::from_bilibili_series(series, index)?
                        .write_sidecar(path)?;
                }
            }
        }
    }

    // A legacy cache is only backfilled when its directory name proves the URL.
    for case in CASES {
        let canonical = backfill_url(case);
        let probe = source
            .root
            .join("downloads")
            .join(case.cache_folder)
            .join(format!("v2-{}", sha256(&canonical)))
            .join(format!("Probe [{}].mp4", case.id));
        fs::create_dir_all(probe.parent().unwrap())?;
        copy_unique(fixture, &probe, case.name)?;
        let backfilled = video_source::Origin::from_cached_path(&probe)
            .with_context(|| format!("{} 旧缓存未补录来源", case.name))?;
        ensure!(
            backfilled.id == case.id && backfilled.platform.label() == case.name,
            "{} 旧缓存补录了错误的来源",
            case.name
        );
        let unverified = source
            .root
            .join("downloads")
            .join(case.cache_folder)
            .join(format!("Unverified [{}].mp4", case.id));
        copy_unique(fixture, &unverified, case.name)?;
        ensure!(
            video_source::Origin::from_cached_path(&unverified).is_none(),
            "{} 未验证缓存被补录来源",
            case.name
        );
    }
    for case in CASES {
        let path = source
            .root
            .join("downloads")
            .join(case.cache_folder)
            .join(format!("Fixture [{}].mp4", case.id));
        fs::create_dir_all(path.parent().unwrap())?;
        copy_unique(fixture, &path, case.name)?;
        let origin = video_source::Origin::parse_url(case.url)?;
        let ids = collection.add_in_group_with_origin(
            std::slice::from_ref(&path),
            None,
            &group,
            Some(&origin),
        )?;
        video_ids.extend(ids);
        let cues = cues_for(case.name);
        origin.write_sidecar(&path)?;
        video_subtitles::save(&source, &path, &cues, &cancel)?;
        let qa_key =
            video_qa::build_for_origin(&origin, &path, &cues, video_qa::Scope::All, 0., "")?.key;
        before_qa.insert(origin.source_key(), qa_key.clone());
        if case.name == "YouTube" {
            youtube_qa_context = sha256(&format!("video:{qa_key}"));
            chat_store::save(
                &source,
                "video-chat",
                &youtube_qa_context,
                "YouTube",
                &[json!({"role":"user","content":"Explain this video"})],
            )?;
        }
    }

    // The same TikTok video can be imported through URL variants that keep or
    // drop the username. Both map to one source key; a backup must still import.
    let tiktok_variant = source
        .root
        .join("downloads/remote-tiktok/Variant [7607104129969849062].mp4");
    copy_unique(fixture, &tiktok_variant, "tiktok-variant")?;
    let tiktok_variant_origin =
        video_source::Origin::parse_url("https://www.tiktok.com/video/7607104129969849062")?;
    let variant_ids = collection.add_in_group_with_origin(
        std::slice::from_ref(&tiktok_variant),
        None,
        &group,
        Some(&tiktok_variant_origin),
    )?;
    video_ids.extend(variant_ids);
    tiktok_variant_origin.write_sidecar(&tiktok_variant)?;
    video_subtitles::save(&source, &tiktok_variant, &cues_for("TikTok"), &cancel)?;

    // Unknown local file and a known credential-dependent source must stay media.
    let local = source.root.join("media/local-only.mp4");
    copy_unique(fixture, &local, "local-only")?;
    ensure!(
        video_source::Origin::from_cached_path(&local).is_none(),
        "本地导入被误补录为在线来源"
    );
    let local_ids = collection.add_in_group(std::slice::from_ref(&local), None, &group)?;
    video_ids.extend(local_ids);
    video_subtitles::save(&source, &local, &cues_for("Local"), &cancel)?;

    // An unverified cache-looking file must stay a local attachment in light mode.
    let unverified = source
        .root
        .join("downloads/remote-youtube/Unverified [unverified].mp4");
    copy_unique(fixture, &unverified, "unverified")?;
    let unverified_ids =
        collection.add_in_group(std::slice::from_ref(&unverified), None, &group)?;
    video_ids.extend(unverified_ids);
    video_subtitles::save(&source, &unverified, &cues_for("Unverified"), &cancel)?;

    let youtube_private = source
        .root
        .join("downloads/remote-youtube/private [privateID01].mp4");
    fs::create_dir_all(youtube_private.parent().unwrap())?;
    copy_unique(fixture, &youtube_private, "private-youtube")?;
    let mut private_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=privateID01")?;
    private_origin.requires_credentials = true;
    let private_ids = collection.add_in_group_with_origin(
        std::slice::from_ref(&youtube_private),
        None,
        &group,
        Some(&private_origin),
    )?;
    video_ids.extend(private_ids);
    video_subtitles::save(&source, &youtube_private, &cues_for("Private"), &cancel)?;

    // A user-linked fallback file must be kept by light backups.
    let keep_local_path = source.root.join("media/keep-local-online.mp4");
    copy_unique(fixture, &keep_local_path, "keep-local")?;
    let keep_local_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=keeplocal01")?;
    let keep_local_ids = collection.add_in_group_with_origin(
        std::slice::from_ref(&keep_local_path),
        None,
        &group,
        Some(&keep_local_origin),
    )?;
    if let Some(video) = collection
        .items
        .iter_mut()
        .find(|video| video.id == keep_local_ids[0])
    {
        video.keep_local = true;
    }
    video_ids.extend(keep_local_ids);
    video_subtitles::save(&source, &keep_local_path, &cues_for("KeepLocal"), &cancel)?;

    collection.select(&video_ids[0])?;
    collection.save(&source)?;
    series.save(&source)?;
    let mut progress = video_progress::Progress::load(&source);
    let progress_item = |position: f64| video_progress::Item {
        position,
        completed: false,
        sentence_repeat: None,
        repeat_mode: 0,
        reading: video_progress::Reading {
            cue_start: Some(0.),
            active_start: Some(0.),
            ..Default::default()
        },
        updated_ms: 0,
    };
    if let Some(video) = collection.items.iter().find(|video| video.series.is_some()) {
        progress.record(format!("v:{}:1", video.id), progress_item(0.25))?;
        progress.record(format!("v:{}:2", video.id), progress_item(0.75))?;
    }
    for (index, id) in video_ids.iter().enumerate() {
        if collection
            .items
            .iter()
            .find(|video| &video.id == id)
            .is_some_and(|video| video.series.is_some())
        {
            continue;
        }
        progress.record(
            format!("v:{id}:0"),
            progress_item(0.1 + (index as f64 * 0.01)),
        )?;
    }
    progress.save(&source)?;
    let clip = source.root.join("media/exported-clip.mp4");
    copy_unique(fixture, &clip, "exported-clip")?;
    source.put(
        "video_clips",
        json!({
            "id": "exported-clip",
            "en_text": "Exported clip",
            "zh_text": "导出片段",
            "video_uri": clip.to_string_lossy(),
            "created_at": "2026-01-01T00:00:00Z"
        }),
    )?;

    // Upgrade an old cached download with no sidecar: source metadata and the
    // existing subtitle cache must both survive the one-time backfill.
    let legacy = Library::open(root.join("legacy-migration"))?;
    let legacy_url = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let legacy_path = legacy
        .root
        .join("downloads/remote-youtube")
        .join(format!("v2-{}", sha256(legacy_url)))
        .join("Legacy [jNQXAC9IVRw].mp4");
    fs::create_dir_all(legacy_path.parent().unwrap())?;
    copy_unique(fixture, &legacy_path, "legacy")?;
    let mut legacy_collection = video_library::Collection::default();
    legacy_collection.add(std::slice::from_ref(&legacy_path), None)?;
    legacy_collection.save(&legacy)?;
    video_subtitles::save(&legacy, &legacy_path, &cues_for("Legacy"), &cancel)?;
    let migrated = video_library::Collection::load(&legacy)?;
    let migrated_video = migrated.items.first().context("旧视频迁移丢失收藏")?;
    let migrated_origin = migrated_video.origin.as_ref().context("旧缓存未补录来源")?;
    ensure!(
        migrated_origin.id == "jNQXAC9IVRw"
            && video_subtitles::load(&legacy, &legacy_path)?[0]
                .text
                .contains("Legacy"),
        "旧视频补录来源时丢失字幕缓存"
    );

    let (light_estimate, full_estimate) = backup::estimates(&source)?;
    let light_zip = root.join("light.zip");
    let full_zip = root.join("full.zip");
    backup::export_local_scope(&source, &light_zip, backup::BackupScope::Light, &cancel)?;
    backup::export_local_scope(&source, &full_zip, backup::BackupScope::Full, &cancel)?;
    let light_manifest = manifest_of(&light_zip)?;
    let full_manifest = manifest_of(&full_zip)?;
    ensure!(
        light_manifest["sources"]
            .as_object()
            .is_some_and(|sources| sources.len() >= 6),
        "轻量备份没有为六个平台保存来源"
    );
    ensure!(
        full_manifest["sources"]
            .as_object()
            .is_none_or(|sources| sources.len() < 6),
        "完整备份仍把已有视频降级为来源"
    );
    ensure!(
        light_estimate.link_only >= 6 && full_estimate.bytes > light_estimate.bytes,
        "两种范围的大小/链接数量不符合预期"
    );

    // Restore light backup and verify source slots, subtitles and Q&A survive a re-download.
    let light_lib = Library::open(root.join("restore-light"))?;
    backup::import_local(&light_lib, &light_zip)?;
    let restored = video_library::Collection::load(&light_lib)?;
    let restored_progress = video_progress::Progress::load(&light_lib);
    let restored_bilibili = restored
        .items
        .iter()
        .find(|video| video.series.is_some())
        .context("轻量恢复丢失 bilibili 收藏")?;
    ensure!(
        restored_progress
            .get(&format!("v:{}:1", restored_bilibili.id))
            .is_some_and(|item| (item.position - 0.25).abs() < 0.001)
            && restored_progress
                .get(&format!("v:{}:2", restored_bilibili.id))
                .is_some_and(|item| (item.position - 0.75).abs() < 0.001),
        "轻量恢复丢失 bilibili 分 P 播放进度"
    );
    let mut local_markers = Vec::new();
    let mut light_checks = Vec::new();
    for video in &restored.items {
        if video.title == "Bilibili fixture" {
            let series = video.series.as_ref().context("bilibili series missing")?;
            for (index, part) in series.parts.iter().enumerate() {
                let path = part.path.as_ref().context("part path missing")?;
                ensure!(!path.is_file(), "轻量恢复不应下载视频");
                let marker = format!("Bilibili P{}", index + 1);
                let cues = video_subtitles::load(&light_lib, path)?;
                ensure!(
                    cues.len() == 1 && cues[0].text.contains(&marker),
                    "轻量恢复 bilibili 分 P 字幕串绑：{marker}"
                );
                let origin = video_source::Origin::from_bilibili_series(series, index)?;
                let before = before_qa
                    .get(&origin.source_key())
                    .context("bilibili QA fixture missing")?;
                let after =
                    video_qa::build_for_origin(&origin, path, &cues, video_qa::Scope::All, 0., "")?
                        .key;
                ensure!(&after == before, "bilibili 问答上下文未接回");
                let download = path.clone();
                fs::create_dir_all(download.parent().context("bilibili part parent")?)?;
                fs::copy(fixture, &download)?;
                video_source::stamp_path(
                    &download,
                    &video_source::Origin::from_bilibili_series(series, index)?,
                );
                ensure!(
                    video_subtitles::load(&light_lib, &download)?[0]
                        .text
                        .contains(&marker),
                    "重新下载后 bilibili 字幕未接回"
                );
                light_checks.push(json!({"platform":"bilibili","part":index+1,"source_only":true,"relinked":true}));
            }
            continue;
        }
        let Some(origin) = &video.origin else {
            let cues = video_subtitles::load(&light_lib, &video.path)?;
            ensure!(video.path.is_file(), "轻量恢复丢失无来源本地视频");
            ensure!(cues.len() == 1, "轻量恢复丢失本地视频字幕");
            local_markers.push(cues[0].text.clone());
            continue;
        };
        let expected = match origin.id.as_str() {
            "keeplocal01" => "KeepLocal",
            "privateID01" => "Private",
            id => CASES
                .iter()
                .find(|case| case.id == id)
                .map(|case| case.name)
                .context("轻量恢复出现未知来源")?,
        };
        if video.keep_local || origin.requires_credentials {
            ensure!(video.path.is_file(), "轻量恢复丢失应保留的原件：{expected}");
            let cues = video_subtitles::load(&light_lib, &video.path)?;
            ensure!(
                cues.len() == 1 && cues[0].text.contains(expected),
                "轻量恢复应保留视频的字幕不匹配：{expected}"
            );
            continue;
        }
        ensure!(
            !video.path.is_file(),
            "轻量恢复不应下载 {}",
            origin.platform.label()
        );
        let cues = video_subtitles::load(&light_lib, &video.path)?;
        ensure!(
            cues.len() == 1 && cues[0].text.contains(expected),
            "轻量恢复字幕与来源不匹配：{expected}"
        );
        let before = before_qa
            .get(&origin.source_key())
            .context("QA fixture missing")?;
        let before_key =
            video_qa::build_for_origin(origin, &video.path, &cues, video_qa::Scope::All, 0., "")?
                .key;
        ensure!(
            &before_key == before,
            "{} 问答上下文未接回",
            origin.platform.label()
        );
        let target = origin.restore_path(&light_lib)?;
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(fixture, &target)?;
        origin.write_sidecar(&target)?;
        let downloaded_cues = video_subtitles::load(&light_lib, &target)?;
        ensure!(
            downloaded_cues.len() == 1 && downloaded_cues[0].text.contains(expected),
            "重新下载后 {} 字幕未接回",
            origin.platform.label()
        );
        let after_key = video_qa::build_for_origin(
            origin,
            &target,
            &downloaded_cues,
            video_qa::Scope::All,
            0.,
            "",
        )?
        .key;
        ensure!(
            &after_key == before,
            "重新下载后 {} 问答上下文未接回",
            origin.platform.label()
        );
        if origin.platform.label() == "YouTube" {
            let chats = chat_store::list(&light_lib, &youtube_qa_context)?;
            ensure!(!chats.is_empty(), "轻量恢复丢失视频问答");
        }
        light_checks
            .push(json!({"platform":origin.platform.label(),"source_only":true,"relinked":true}));
    }
    ensure!(
        local_markers.iter().any(|text| text.contains("Local"))
            && local_markers.iter().any(|text| text.contains("Unverified")),
        "轻量恢复丢失无来源本地视频或未验证缓存原件"
    );
    ensure!(
        restored.items.iter().any(|video| video
            .origin
            .as_ref()
            .is_some_and(|o| o.requires_credentials)
            && video.path.is_file()),
        "轻量恢复丢失依赖凭证的视频原件"
    );
    ensure!(
        restored
            .items
            .iter()
            .any(|video| video.keep_local && video.path.is_file()),
        "轻量恢复丢失手工关联的本地兜底文件"
    );
    ensure!(
        !light_lib.list("video_clips")?.is_empty(),
        "轻量恢复丢失独立导出片段"
    );

    let cloud = super::backup_library::Cloud::start()?;
    let storage = cloud.storage()?;
    let cloud_light = storage.upload_scope(&source, &cancel, backup::BackupScope::Light, |_| {})?;
    let cloud_light_manifest: serde_json::Value =
        serde_json::from_slice(&cloud.objects.lock().unwrap()[&cloud_light])?;
    ensure!(
        cloud_light_manifest["sources"]
            .as_object()
            .is_some_and(|sources| sources.len() >= 6),
        "云端轻量备份没有保存六平台来源"
    );
    let cloud_light_media_bytes: u64 = cloud
        .objects
        .lock()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.contains("/media/"))
        .map(|(_, bytes)| bytes.len() as u64)
        .sum();
    let cloud_full = storage.upload_scope(&source, &cancel, backup::BackupScope::Full, |_| {})?;
    let cloud_full_manifest: serde_json::Value =
        serde_json::from_slice(&cloud.objects.lock().unwrap()[&cloud_full])?;
    let cloud_full_media_bytes: u64 = cloud
        .objects
        .lock()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.contains("/media/"))
        .map(|(_, bytes)| bytes.len() as u64)
        .sum();
    ensure!(
        cloud_full_manifest["sources"]
            .as_object()
            .is_none_or(|sources| sources.len() < 6)
            && cloud_full_media_bytes > cloud_light_media_bytes,
        "云端完整备份没有保留本机视频原件"
    );
    let before_light_first = v3_bytes(&cloud.objects);
    storage.upload_incremental_scope(&source, &cancel, backup::BackupScope::Light, |_| {})?;
    let after_light_first = v3_bytes(&cloud.objects);
    let before_light_second = after_light_first;
    storage.upload_incremental_scope(&source, &cancel, backup::BackupScope::Light, |_| {})?;
    let after_light_second = v3_bytes(&cloud.objects);
    let before_full_first = after_light_second;
    storage.upload_incremental_scope(&source, &cancel, backup::BackupScope::Full, |_| {})?;
    let after_full_first = v3_bytes(&cloud.objects);
    let before_full_second = after_full_first;
    storage.upload_incremental_scope(&source, &cancel, backup::BackupScope::Full, |_| {})?;
    let after_full_second = v3_bytes(&cloud.objects);
    let light_first = after_light_first.saturating_sub(before_light_first);
    let light_second_bytes = after_light_second.saturating_sub(before_light_second);
    let full_first = after_full_first.saturating_sub(before_full_first);
    let full_second_bytes = after_full_second.saturating_sub(before_full_second);
    ensure!(
        light_first > 0 && light_second_bytes == 0 && full_first > 0 && full_second_bytes == 0,
        "S3/R2 连续备份没有按块复用：{:?}",
        (
            light_first,
            light_second_bytes,
            full_first,
            full_second_bytes
        )
    );

    let cloud_restored = Library::open(root.join("restore-cloud-light"))?;
    storage.restore(&cloud_restored, &cloud_light, &cancel)?;
    let cloud_restored_videos = video_library::Collection::load(&cloud_restored)?;
    ensure!(
        cloud_restored_videos
            .items
            .iter()
            .any(|video| video.origin.is_some() && !video.path.is_file()),
        "云端轻量恢复没有保留仅来源视频"
    );

    let full_lib = Library::open(root.join("restore-full"))?;
    backup::import_local(&full_lib, &full_zip)?;
    let full_restored = video_library::Collection::load(&full_lib)?;
    ensure!(
        full_restored.items.iter().all(|video| video.path.is_file()),
        "完整恢复缺少本机视频文件"
    );
    let mut full_local_markers = Vec::new();
    for video in &full_restored.items {
        if let Some(series) = &video.series {
            for (index, part) in series.parts.iter().enumerate() {
                let path = part.path.as_ref().context("完整恢复缺少分 P 路径")?;
                let cues = video_subtitles::load(&full_lib, path)?;
                ensure!(
                    cues.len() == 1 && cues[0].text.contains(&format!("Bilibili P{}", index + 1)),
                    "完整恢复 bilibili 分 P 字幕串绑"
                );
            }
            continue;
        }
        let cues = video_subtitles::load(&full_lib, &video.path)?;
        'some_subtitle: {
            let Some(origin) = &video.origin else {
                ensure!(cues.len() == 1, "完整恢复丢失本地视频字幕");
                full_local_markers.push(cues[0].text.clone());
                break 'some_subtitle;
            };
            let expected = match origin.id.as_str() {
                "keeplocal01" => "KeepLocal",
                "privateID01" => "Private",
                id => CASES
                    .iter()
                    .find(|case| case.id == id)
                    .map(|case| case.name)
                    .context("完整恢复出现未知来源")?,
            };
            ensure!(
                cues.len() == 1 && cues[0].text.contains(expected),
                "完整恢复字幕与来源不匹配：{expected}"
            );
        }
    }
    ensure!(
        full_local_markers.iter().any(|text| text.contains("Local"))
            && full_local_markers
                .iter()
                .any(|text| text.contains("Unverified")),
        "完整恢复丢失无来源本地视频或未验证缓存原件"
    );
    ensure!(
        full_restored
            .items
            .iter()
            .filter(|video| video
                .origin
                .as_ref()
                .is_some_and(|o| !o.requires_credentials))
            .all(|video| video.path.is_file()),
        "完整恢复仍把可用视频留作仅来源"
    );
    ensure!(
        !full_lib.list("video_clips")?.is_empty(),
        "完整恢复丢失独立导出片段"
    );
    ensure!(
        !chat_store::list(&full_lib, &youtube_qa_context)?.is_empty(),
        "完整恢复丢失视频问答"
    );
    let full_progress = video_progress::Progress::load(&full_lib);
    let full_bilibili = full_restored
        .items
        .iter()
        .find(|video| video.series.is_some())
        .context("完整恢复丢失 bilibili 收藏")?;
    ensure!(
        full_progress
            .get(&format!("v:{}:1", full_bilibili.id))
            .is_some()
            && full_progress
                .get(&format!("v:{}:2", full_bilibili.id))
                .is_some(),
        "完整恢复丢失 bilibili 分 P 播放进度"
    );
    let full_youtube = full_restored
        .items
        .iter()
        .find(|video| {
            video
                .origin
                .as_ref()
                .is_some_and(|origin| origin.id == "jNQXAC9IVRw")
        })
        .context("完整恢复丢失 YouTube 收藏")?;
    ensure!(
        full_progress
            .get(&format!("v:{}:0", full_youtube.id))
            .is_some(),
        "完整恢复丢失普通视频播放进度"
    );

    // Regression: a legacy library can contain two favorites for the same
    // online source through different paths. Export must merge them before the
    // light projection, otherwise the archive cannot be restored.
    let duplicates = Library::open(root.join("legacy-duplicates"))?;
    let dup_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=jNQXAC9IVRw")?;
    let dup_a = duplicates.root.join("media/duplicate-a.mp4");
    let dup_b = duplicates.root.join("media/duplicate-b.mp4");
    copy_unique(fixture, &dup_a, "duplicate-a")?;
    copy_unique(fixture, &dup_b, "duplicate-b")?;
    let mut dup_collection = video_library::Collection::default();
    for (id, path) in [("duplicate-a", &dup_a), ("duplicate-b", &dup_b)] {
        dup_collection.items.push(video_library::Video {
            id: id.into(),
            path: path.clone(),
            title: id.into(),
            series: None,
            origin: Some(dup_origin.clone()),
            keep_local: false,
            group: String::new(),
        });
    }
    dup_collection.save(&duplicates)?;
    let mut dup_progress = video_progress::Progress::load(&duplicates);
    dup_progress.record(
        "v:duplicate-b:0".into(),
        video_progress::Item {
            position: 0.5,
            completed: false,
            sentence_repeat: None,
            repeat_mode: 0,
            reading: video_progress::Reading::default(),
            updated_ms: 10,
        },
    )?;
    dup_progress.save(&duplicates)?;
    // Backup collection is read-only; legacy duplicate migration is an explicit
    // startup/upgrade step, so materialize it before taking the snapshot.
    video_library::Collection::load(&duplicates)?;
    let duplicate_zip = root.join("legacy-duplicates-light.zip");
    backup::export_local_scope(
        &duplicates,
        &duplicate_zip,
        backup::BackupScope::Light,
        &cancel,
    )
    .context("旧同源收藏导出失败")?;
    let duplicate_restored = Library::open(root.join("restore-legacy-duplicates"))?;
    backup::import_local(&duplicate_restored, &duplicate_zip).context("旧同源轻量备份无法恢复")?;
    let deduped = video_library::Collection::load(&duplicate_restored)?;
    ensure!(
        deduped.items.len() == 1,
        "旧同源收藏恢复后仍为 {} 条",
        deduped.items.len()
    );
    let deduped_progress = video_progress::Progress::load(&duplicate_restored);
    ensure!(
        deduped_progress.get("v:duplicate-a:0").is_some(),
        "旧同源收藏合并后进度未迁移"
    );

    // Regression: a bare X source must not reuse a cached /video/N file just
    // because its filename carries the same post id.
    let x_cache = Library::open(root.join("x-cache"))?;
    let x_part_url = "https://x.com/i/web/status/7607104129969849063/video/2";
    let stale_dir = x_cache
        .root
        .join("downloads/remote-x")
        .join(format!("v2-{}", sha256(x_part_url)));
    std::fs::create_dir_all(&stale_dir)?;
    let stale = stale_dir.join("Part2 [7607104129969849063].mp4");
    copy_unique(fixture, &stale, "x-video-2")?;
    let bare_x = video_source::Origin::parse_url("https://x.com/i/web/status/7607104129969849063")?;
    let bare_target = bare_x.resolve_restore_path(&x_cache)?;
    ensure!(
        bare_target != stale && !bare_target.is_file(),
        "无序号 X 来源复用了 /video/2 旧缓存"
    );

    // Regression: re-importing the same source must not replace a user-linked
    // protected file, and must keep a known credential requirement.
    let merge_lib = Library::open(root.join("merge-keep-local"))?;
    let mut merge_collection = video_library::Collection::default();
    let keep_a = merge_lib.root.join("media/keep-a.mp4");
    let keep_b = merge_lib.root.join("media/keep-b.mp4");
    copy_unique(fixture, &keep_a, "keep-a")?;
    copy_unique(fixture, &keep_b, "keep-b")?;
    let keep_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=keeplocal01")?;
    let keep_ids = merge_collection.add_in_group_with_origin(
        std::slice::from_ref(&keep_a),
        None,
        "",
        Some(&keep_origin),
    )?;
    if let Some(video) = merge_collection
        .items
        .iter_mut()
        .find(|video| video.id == keep_ids[0])
    {
        video.keep_local = true;
    }
    merge_collection.save(&merge_lib)?;
    // Re-importing the same source with a different path must keep the
    // user-linked protected file.
    let reimport_ids = merge_collection.add_in_group_with_origin(
        std::slice::from_ref(&keep_b),
        None,
        "",
        Some(&keep_origin),
    )?;
    ensure!(reimport_ids == keep_ids, "同源重导入创建了重复收藏");
    merge_collection.save(&merge_lib)?;
    let reimported = video_library::Collection::load(&merge_lib)?;
    let merged_keep = reimported
        .items
        .iter()
        .find(|video| {
            video
                .origin
                .as_ref()
                .is_some_and(|origin| origin.id == "keeplocal01")
        })
        .context("同源合并丢失手工关联收藏")?;
    ensure!(
        merged_keep.path == keep_a && merged_keep.keep_local,
        "同源重导入替换了手工关联原件"
    );
    // A known credential requirement must survive a same-source re-import.
    let mut credential_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=privateID01")?;
    credential_origin.requires_credentials = true;
    let credential_ids = merge_collection.add_in_group_with_origin(
        std::slice::from_ref(&keep_b),
        None,
        "",
        Some(&credential_origin),
    )?;
    ensure!(!credential_ids.is_empty(), "凭证收藏添加失败");
    let anonymous = video_source::Origin::parse_url("https://www.youtube.com/watch?v=privateID01")?;
    merge_collection.add_in_group_with_origin(
        std::slice::from_ref(&keep_b),
        None,
        "",
        Some(&anonymous),
    )?;
    merge_collection.save(&merge_lib)?;
    let merged = video_library::Collection::load(&merge_lib)?;
    let merged_private = merged
        .items
        .iter()
        .find(|video| {
            video
                .origin
                .as_ref()
                .is_some_and(|origin| origin.id == "privateID01")
        })
        .context("同源合并丢失凭证收藏")?;
    ensure!(
        merged_private
            .origin
            .as_ref()
            .is_some_and(|origin| origin.requires_credentials),
        "同源合并丢失凭证标记"
    );

    // Regression: restoring into a non-empty progress map merges entries
    // instead of keeping or replacing the whole value.
    let progress_lib = Library::open(root.join("progress-restore"))?;
    progress_lib.set_setting(
        "video_progress_v1",
        &json!({
            "version": 1,
            "recent": null,
            "items": {
                "v:local-keep:0": {"position": 0.2, "updated_ms": 200}
            },
            "parts": {}
        })
        .to_string(),
    )?;
    backup::import_local(&progress_lib, &light_zip)?;
    let merged_progress = video_progress::Progress::load(&progress_lib);
    ensure!(
        merged_progress.get("v:local-keep:0").is_some(),
        "恢复覆盖了本机已有播放进度"
    );
    ensure!(
        merged_progress
            .get(&format!("v:{}:1", restored_bilibili.id))
            .is_some(),
        "恢复到非空库时未合入备份播放进度"
    );

    // Regression: legacy per-device video Q&A contexts follow the source
    // identity migration instead of becoming unreachable.
    let legacy_qa = Library::open(root.join("legacy-qa"))?;
    let qa_url = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let qa_path = legacy_qa
        .root
        .join("downloads/remote-youtube")
        .join(format!("v2-{}", sha256(qa_url)))
        .join("QA [jNQXAC9IVRw].mp4");
    std::fs::create_dir_all(qa_path.parent().unwrap())?;
    copy_unique(fixture, &qa_path, "legacy-qa")?;
    let qa_cues = cues_for("LegacyQA");
    video_subtitles::save(&legacy_qa, &qa_path, &qa_cues, &cancel)?;
    let qa_canonical = qa_path.canonicalize()?;
    let qa_meta = fs::metadata(&qa_canonical)?;
    let qa_old_identity = format!(
        "{}:{}:{:?}",
        qa_canonical.display(),
        qa_meta.len(),
        qa_meta.modified()?
    );
    let stamp = |time: f64| {
        let ms = (time.max(0.) * 1000.).round() as u64;
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3600000,
            ms / 60000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let qa_body = qa_cues
        .iter()
        .map(|cue| format!("[{}–{}] {}\n", stamp(cue.start), stamp(cue.end), cue.text))
        .collect::<String>();
    let qa_label = format!("整段字幕 · {} 句", qa_cues.len());
    let qa_text = format!(
        "视频：QA [jNQXAC9IVRw].mp4\n引用范围：{qa_label}\n以下仅为字幕文本，不包含画面信息：\n{qa_body}"
    );
    let qa_old_key = sha256(&format!("video-qa:{qa_old_identity}:all:{qa_text}"));
    let qa_old_context = sha256(&format!("video:{qa_old_key}"));
    chat_store::save(
        &legacy_qa,
        "legacy-qa-chat",
        &qa_old_context,
        "Legacy QA",
        &[json!({"role":"user","content":"old question"})],
    )?;
    let mut qa_fixture = video_library::Collection::default();
    qa_fixture.items.push(video_library::Video {
        id: "legacy-qa".into(),
        path: qa_path.clone(),
        title: "Legacy QA".into(),
        series: None,
        origin: None,
        keep_local: false,
        group: String::new(),
    });
    qa_fixture.save(&legacy_qa)?;
    let qa_collection = video_library::Collection::load(&legacy_qa)?;
    ensure!(
        qa_collection
            .items
            .first()
            .and_then(|video| video.origin.as_ref())
            .is_some(),
        "旧问答夹具未补录来源"
    );
    let qa_material = video_qa::build(&qa_path, &qa_cues, video_qa::Scope::All, 0., "")?;
    let qa_new_context = sha256(&format!("video:{}", qa_material.key));
    ensure!(
        !chat_store::list(&legacy_qa, &qa_new_context)?.is_empty(),
        "旧视频问答上下文未迁移"
    );

    // Two user-protected originals for the same online source must both stay
    // referenced through a light backup and restore.
    let protected_lib = Library::open(root.join("double-protected"))?;
    let protected_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=jNQXAC9IVRw")?;
    let protected_a = protected_lib.root.join("media/protected-a.mp4");
    let protected_b = protected_lib.root.join("media/protected-b.mp4");
    copy_unique(fixture, &protected_a, "protected-a")?;
    copy_unique(fixture, &protected_b, "protected-b")?;
    let mut protected_collection = video_library::Collection::default();
    for (id, path) in [("protected-a", &protected_a), ("protected-b", &protected_b)] {
        protected_collection.items.push(video_library::Video {
            id: id.into(),
            path: path.clone(),
            title: id.into(),
            series: None,
            origin: Some(protected_origin.clone()),
            keep_local: true,
            group: String::new(),
        });
    }
    protected_collection.save(&protected_lib)?;
    let protected_zip = root.join("double-protected-light.zip");
    backup::export_local_scope(
        &protected_lib,
        &protected_zip,
        backup::BackupScope::Light,
        &cancel,
    )?;
    let protected_restored = Library::open(root.join("restore-double-protected"))?;
    backup::import_local(&protected_restored, &protected_zip)?;
    let protected_restored_collection = video_library::Collection::load(&protected_restored)?;
    ensure!(
        protected_restored_collection.items.len() == 2
            && protected_restored_collection
                .items
                .iter()
                .all(|video| video.keep_local && video.path.is_file()),
        "两条同源受保护原件未同时保留"
    );

    // A stale non-empty file at the canonical slot must not be stamped or
    // played; the restore path hands out a pending slot instead.
    let slot_lib = Library::open(root.join("stale-slot"))?;
    let slot_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=privateID01")?;
    let stable = slot_origin.restore_path(&slot_lib)?;
    std::fs::create_dir_all(stable.parent().unwrap())?;
    copy_unique(fixture, &stable, "stale-slot")?;
    let pending = slot_origin.resolve_restore_path(&slot_lib)?;
    ensure!(
        pending != stable && !pending.is_file(),
        "非可信稳定槽仍被直接复用"
    );
    let mut slot_collection = video_library::Collection::default();
    slot_collection.items.push(video_library::Video {
        id: "stale-slot".into(),
        path: stable.clone(),
        title: "stale-slot".into(),
        series: None,
        origin: Some(slot_origin.clone()),
        keep_local: false,
        group: String::new(),
    });
    slot_collection.save(&slot_lib)?;
    let _ = video_library::Collection::load(&slot_lib)?;
    ensure!(
        clarora_gpui::video_source::Origin::read_sidecar(&stable).is_none()
            && !clarora_gpui::video_source::media_matches_origin(&stable, &slot_origin),
        "收藏加载给非可信稳定槽补盖了来源身份"
    );

    // Reusing a cache that already records a credential requirement must not
    // downgrade it to anonymous.
    let credential_lib = Library::open(root.join("credential-cache"))?;
    let credential_url = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let credential_cache = credential_lib
        .root
        .join("downloads/remote-youtube")
        .join(format!("v2-{}", sha256(credential_url)))
        .join("Credential [jNQXAC9IVRw].mp4");
    std::fs::create_dir_all(credential_cache.parent().unwrap())?;
    copy_unique(fixture, &credential_cache, "credential-cache")?;
    let mut recorded = video_source::Origin::parse_url(credential_url)?;
    recorded.requires_credentials = true;
    recorded.write_sidecar(&credential_cache)?;
    let anonymous = video_source::Origin::parse_url(credential_url)?;
    let reused = anonymous.resolve_restore_path(&credential_lib)?;
    ensure!(
        reused == credential_cache
            && clarora_gpui::video_source::Origin::read_sidecar(&reused)
                .is_some_and(|origin| origin.requires_credentials),
        "缓存复用时丢失凭证标记"
    );

    // Restoring a same-source light backup over an unverified canonical slot
    // must route to a pending slot instead of trusting the old file.
    let slot_source = Library::open(root.join("stale-slot-source"))?;
    let slot_url = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let slot_origin = video_source::Origin::parse_url(slot_url)?;
    let slot_media = slot_source.root.join("media/slot-source.mp4");
    copy_unique(fixture, &slot_media, "slot-source")?;
    let mut slot_source_collection = video_library::Collection::default();
    slot_source_collection.add_in_group_with_origin(
        std::slice::from_ref(&slot_media),
        None,
        "",
        Some(&slot_origin),
    )?;
    slot_source_collection.save(&slot_source)?;
    let slot_zip = root.join("stale-slot-light.zip");
    backup::export_local_scope(&slot_source, &slot_zip, backup::BackupScope::Light, &cancel)?;
    let slot_target = Library::open(root.join("stale-slot-target"))?;
    let stale_slot = slot_origin.restore_path(&slot_target)?;
    std::fs::create_dir_all(stale_slot.parent().unwrap())?;
    copy_unique(fixture, &stale_slot, "slot-target-stale")?;
    let mut slot_target_collection = video_library::Collection::default();
    slot_target_collection.items.push(video_library::Video {
        id: "stale-target".into(),
        path: stale_slot.clone(),
        title: "stale target".into(),
        series: None,
        origin: Some(slot_origin.clone()),
        keep_local: false,
        group: String::new(),
    });
    slot_target_collection.save(&slot_target)?;
    backup::import_local(&slot_target, &slot_zip)?;
    let slot_restored = video_library::Collection::load(&slot_target)?;
    let slot_video = slot_restored
        .items
        .iter()
        .find(|video| video.id == "stale-target")
        .context("稳定槽恢复丢失收藏")?;
    ensure!(
        slot_video.path != stale_slot
            && !slot_video.path.is_file()
            && clarora_gpui::video_source::Origin::read_sidecar(&stale_slot).is_none(),
        "恢复仍把非可信稳定槽当作可信媒体"
    );

    let stale_video = video_library::Video {
        id: "stale-resume".into(),
        path: stale_slot.clone(),
        title: "stale resume".into(),
        series: None,
        origin: Some(slot_origin.clone()),
        keep_local: false,
        group: String::new(),
    };
    ensure!(
        stale_video.resume_path().is_none(),
        "未验证稳定槽仍被 resume_path 选中"
    );

    // A reused cache sidecar that records a credential requirement must be
    // merged back into an anonymous restored favorite and keep the file in the
    // next light backup.
    let credential_source = Library::open(root.join("credential-source"))?;
    let credential_url = "https://www.youtube.com/watch?v=credential1";
    let credential_origin = video_source::Origin::parse_url(credential_url)?;
    let mut credential_source_collection = video_library::Collection::default();
    credential_source_collection
        .items
        .push(video_library::Video {
            id: "credential-source".into(),
            path: credential_source.root.join("media/not-downloaded.mp4"),
            title: "credential source".into(),
            series: None,
            origin: Some(credential_origin.clone()),
            keep_local: false,
            group: String::new(),
        });
    credential_source_collection.save(&credential_source)?;
    let credential_zip = root.join("credential-light.zip");
    backup::export_local_scope(
        &credential_source,
        &credential_zip,
        backup::BackupScope::Light,
        &cancel,
    )?;
    let credential_target = Library::open(root.join("credential-target"))?;
    let cached_file = credential_target
        .root
        .join("downloads/remote-youtube")
        .join(format!("v2-{}", sha256(credential_url)))
        .join("Cached [credential1].mp4");
    std::fs::create_dir_all(cached_file.parent().unwrap())?;
    copy_unique(fixture, &cached_file, "credential-target-cache")?;
    let mut recorded = credential_origin.clone();
    recorded.requires_credentials = true;
    recorded.write_sidecar(&cached_file)?;
    backup::import_local(&credential_target, &credential_zip)?;
    let credential_restored = video_library::Collection::load(&credential_target)?;
    let credential_video = credential_restored
        .items
        .first()
        .context("匿名包恢复后丢失收藏")?;
    ensure!(
        credential_video.path == cached_file
            && credential_video
                .origin
                .as_ref()
                .is_some_and(|origin| origin.requires_credentials),
        "恢复没有复用缓存或丢失缓存已知的凭证要求"
    );
    let credential_rezip = root.join("credential-restored-light.zip");
    backup::export_local_scope(
        &credential_target,
        &credential_rezip,
        backup::BackupScope::Light,
        &cancel,
    )?;
    let credential_manifest = manifest_of(&credential_rezip)?;
    ensure!(
        credential_manifest["sources"]
            .as_object()
            .is_none_or(|s| s.is_empty()),
        "凭证恢复后再次轻量备份仍按匿名来源省略原件"
    );

    // Full backup must never attach an unverified canonical slot as trusted
    // media; it becomes a source reference instead.
    let unverified_lib = Library::open(root.join("unverified-full"))?;
    let unverified_origin =
        video_source::Origin::parse_url("https://www.youtube.com/watch?v=jNQXAC9IVRw")?;
    let unverified_slot = unverified_origin.restore_path(&unverified_lib)?;
    std::fs::create_dir_all(unverified_slot.parent().unwrap())?;
    copy_unique(fixture, &unverified_slot, "unverified-full")?;
    let mut unverified_collection = video_library::Collection::default();
    unverified_collection.items.push(video_library::Video {
        id: "unverified-full".into(),
        path: unverified_slot.clone(),
        title: "unverified full".into(),
        series: None,
        origin: Some(unverified_origin.clone()),
        keep_local: false,
        group: String::new(),
    });
    unverified_collection.save(&unverified_lib)?;
    let unverified_zip = root.join("unverified-full.zip");
    backup::export_local_scope(
        &unverified_lib,
        &unverified_zip,
        backup::BackupScope::Full,
        &cancel,
    )?;
    let unverified_manifest = manifest_of(&unverified_zip)?;
    ensure!(
        unverified_manifest["sources"]
            .as_object()
            .is_some_and(|sources| !sources.is_empty()),
        "完整备份把未验证稳定槽当成可信附件"
    );

    // A corrupt progress entity inside a backup must not replace a readable
    // local map.
    let bad_zip = root.join("bad-progress-light.zip");
    rewrite_manifest(&light_zip, &bad_zip, |manifest| {
        if let Some(settings) = manifest
            .get_mut("library")
            .and_then(|library| library.get_mut("settings"))
            .and_then(serde_json::Value::as_object_mut)
        {
            settings.insert(
                "video_progress_v1".into(),
                json!(
                    json!({
                        "version": 1,
                        "recent": null,
                        "items": {
                            "v:local-valid:0": {"position": 5.0, "updated_ms": 99,
                                "reading": {"tab": 4}}
                        },
                        "parts": {"bad": {"offset": 9.0}}
                    })
                    .to_string()
                ),
            );
        }
    })?;
    let bad_progress_lib = Library::open(root.join("bad-progress"))?;
    bad_progress_lib.set_setting(
        "video_progress_v1",
        &json!({
            "version": 1,
            "recent": null,
            "items": {"v:local-valid:0": {"position": 0.4, "updated_ms": 1}},
            "parts": {}
        })
        .to_string(),
    )?;
    backup::import_local(&bad_progress_lib, &bad_zip)?;
    let bad_progress = video_progress::Progress::load(&bad_progress_lib);
    ensure!(
        bad_progress
            .get("v:local-valid:0")
            .is_some_and(|item| (item.position - 0.4).abs() < 1e-9),
        "坏进度备份覆盖了本机有效进度"
    );

    // A corrupt progress entity inside a backup must not replace a readable
    // local map.
    let bad_zip = root.join("bad-progress-light.zip");
    rewrite_manifest(&light_zip, &bad_zip, |manifest| {
        if let Some(settings) = manifest
            .get_mut("library")
            .and_then(|library| library.get_mut("settings"))
            .and_then(serde_json::Value::as_object_mut)
        {
            settings.insert(
                "video_progress_v1".into(),
                json!(
                    json!({
                        "version": 1,
                        "recent": null,
                        "items": {"v:bad:0": {"position": "oops"}},
                        "parts": {}
                    })
                    .to_string()
                ),
            );
        }
    })?;
    let bad_progress_lib = Library::open(root.join("bad-progress"))?;
    bad_progress_lib.set_setting(
        "video_progress_v1",
        &json!({
            "version": 1,
            "recent": null,
            "items": {"v:local-valid:0": {"position": 0.4, "updated_ms": 1}},
            "parts": {}
        })
        .to_string(),
    )?;
    backup::import_local(&bad_progress_lib, &bad_zip)?;
    let bad_progress = video_progress::Progress::load(&bad_progress_lib);
    ensure!(
        bad_progress.get("v:local-valid:0").is_some(),
        "坏进度备份覆盖了本机有效进度"
    );

    let report = json!({
        "workflow": "多平台视频轻量/完整备份、来源恢复和重新下载后的学习资料接回",
        "passed": true,
        "platforms": ["bilibili", "YouTube", "抖音", "TikTok", "微博", "X", "Facebook", "Instagram"],
        "estimate": {
            "light_bytes": light_estimate.bytes,
            "light_link_only": light_estimate.link_only,
            "full_bytes": full_estimate.bytes,
            "full_link_only": full_estimate.link_only
        },
        "zip_bytes": {
            "light": fs::metadata(&light_zip)?.len(),
            "full": fs::metadata(&full_zip)?.len()
        },
        "cloud_media_bytes": {
            "light": cloud_light_media_bytes,
            "full": cloud_full_media_bytes
        },
        "incremental_upload_bytes": {
            "light_first": light_first,
            "light_second": light_second_bytes,
            "full_first": full_first,
            "full_second": full_second_bytes
        },
        "legacy_backfill": {"source": true, "subtitle_kept": true},
        "light_manifest_sources": light_manifest["sources"].as_object().map_or(0, |s| s.len()),
        "full_manifest_sources": full_manifest["sources"].as_object().map_or(0, |s| s.len()),
        "checks": light_checks,
        "light_zip": light_zip,
        "full_zip": full_zip,
    });
    let path = root.join("video-light-backup-report.json");
    fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
    results.push(json!({"workflow": report["workflow"], "passed": true, "report": path}));
    Ok(())
}

fn cues_for(label: &str) -> Vec<subtitles::Cue> {
    subtitles::parse(&format!(
        "1\n00:00:00,000 --> 00:00:01,000\n{label} sentence\n{label} 译文\n"
    ))
}

/// Canonical URL the downloader hashed into the legacy cache directory name.
fn backfill_url(case: &PlatformCase) -> String {
    match case.name {
        "YouTube" => format!("https://www.youtube.com/watch?v={}", case.id),
        "抖音" => format!("https://www.douyin.com/video/{}", case.id),
        "TikTok" => format!("https://www.tiktok.com/@_/video/{}", case.id),
        "微博" => format!("https://weibo.com/0/{}", case.id),
        "X" => format!("https://x.com/i/web/status/{}", case.id),
        "Facebook" => format!("https://www.facebook.com/watch/?v={}", case.id),
        "Instagram" => format!("https://www.instagram.com/p/{}/", case.id),
        other => panic!("未知平台夹具：{other}"),
    }
}

/// Phase A1 red-baseline fixture: current evidence boundary must preserve P1
/// when P2 is imported, and must not promote untrusted bytes.
fn phase_b2_migration(root: &Path, fixture: &Path) -> Result<()> {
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

fn phase_b1_model(root: &Path, fixture: &Path) -> Result<()> {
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

fn phase_a1_trust(root: &Path, fixture: &Path) -> Result<()> {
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

fn rewrite_manifest(
    source: &Path,
    target: &Path,
    edit: impl FnOnce(&mut serde_json::Value),
) -> Result<()> {
    let mut archive = zip::ZipArchive::new(fs::File::open(source)?)?;
    let mut manifest: serde_json::Value = {
        let mut raw = String::new();
        use std::io::Read;
        archive.by_name("manifest.json")?.read_to_string(&mut raw)?;
        serde_json::from_str(&raw)?
    };
    edit(&mut manifest);
    let mut writer = zip::ZipWriter::new(fs::File::create(target)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.to_string();
        writer.start_file(&name, options)?;
        if name == "manifest.json" {
            use std::io::Write;
            writer.write_all(serde_json::to_string(&manifest)?.as_bytes())?;
        } else {
            std::io::copy(&mut entry, &mut writer)?;
        }
    }
    writer.finish()?;
    Ok(())
}

fn manifest_of(path: &Path) -> Result<serde_json::Value> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let mut raw = String::new();
    use std::io::Read;
    zip.by_name("manifest.json")?.read_to_string(&mut raw)?;
    Ok(serde_json::from_str(&raw)?)
}
fn sha256(value: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(value.as_bytes()))
}
fn copy_unique(source: &Path, target: &Path, tag: &str) -> Result<()> {
    fs::copy(source, target)?;
    use std::io::Write;
    let mut file = fs::OpenOptions::new().append(true).open(target)?;
    file.write_all(tag.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

fn v3_bytes(objects: &std::sync::Arc<std::sync::Mutex<BTreeMap<String, Vec<u8>>>>) -> u64 {
    objects
        .lock()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.contains("/v3/objects/"))
        .map(|(_, bytes)| bytes.len() as u64)
        .sum()
}
