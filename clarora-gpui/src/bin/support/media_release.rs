//! Real SQLite, object storage protocol, filesystem, and FFmpeg after recovery.
use super::cloud_fixture::Cloud;
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    backup::{self, BackupScope},
    data::{Library, id, text},
    local_cache, process, waveform,
};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

pub fn run(output: &Path, results: &mut Vec<Value>) -> Result<()> {
    let root = output.join(format!("media-release-{}", id()));
    let lib = Library::open(root.clone())?;
    let cloud = Cloud::new()?;
    let storage = cloud.storage()?;
    let cancel = process::cancel_token();
    let audio = root.join("media/verified.wav");
    let changed = root.join("media/changed.wav");
    let shared = root.join("media/shared.wav");
    let unbacked = root.join("recordings/unbacked.wav");
    let late = root.join("media/late.wav");
    let subtitle = root.join("media/verified.srt");
    fs::create_dir_all(unbacked.parent().context("recordings directory")?)?;
    let ffmpeg = process::tool("ffmpeg")?;
    let make_audio = |path: &Path| -> Result<()> {
        let args = [
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
        ]
        .map(String::from)
        .into_iter()
        .chain([path.to_string_lossy().into_owned()])
        .collect::<Vec<_>>();
        process::run(&ffmpeg, &args, &cancel, Duration::from_secs(10))?;
        Ok(())
    };
    make_audio(&audio)?;
    let original = fs::read(&audio)?;
    let sha = backup::cloud::checksum(&original);
    for path in [&changed, &shared, &unbacked] {
        fs::write(path, &original)?;
    }
    let edited_subtitle = "1\n00:00:00,000 --> 00:00:00,800\nEdited subtitle\n";
    fs::write(
        &subtitle,
        "1\n00:00:00,000 --> 00:00:00,800\nOld subtitle\n",
    )?;
    lib.put("listening_practices", json!({"id":"practice","name":"Release fixture","note":"","created_at":"2026-11-20 01:00:00"}))?;
    let add = |id: &str, path: &Path, sub: &str| {
        lib.put("listening_audios", json!({"id":id,"name":id,"practice_id":"practice","audio_uri":path.to_string_lossy(),"subtitle_uri":sub,"note":"","created_at":"2026-11-20 01:00:01"}))
    };
    add("verified", &audio, &subtitle.to_string_lossy())?;
    add("changed", &changed, "")?;
    add("shared", &shared, "")?;
    lib.put("clip_cards", json!({"id":"card","en_text":"shared","zh_text":"","audio_uri":shared.to_string_lossy(),"start_ms":0,"end_ms":250,"created_at":"2026-11-20 01:00:02"}))?;
    ensure!(
        local_cache::preview(&lib, Some(&storage), &[], &cancel)?.files() == 0,
        "uncommitted content eligible"
    );
    let key = storage.upload_incremental_scope(&lib, &cancel, BackupScope::Full, |_| {})?;
    add("unbacked", &unbacked, "")?;
    let mut edited = original.clone();
    *edited.last_mut().context("fixture audio")? ^= 1;
    fs::write(&changed, &edited)?;
    fs::write(&subtitle, edited_subtitle)?;
    let active = vec![audio.clone()];
    ensure!(
        local_cache::preview(&lib, Some(&storage), &active, &cancel)?.files() == 0,
        "active content eligible"
    );

    let plan = local_cache::preview(&lib, Some(&storage), &[], &cancel)?;
    ensure!(
        plan.files() == 1 && plan.bytes() == original.len() as u64,
        "preview included unsafe files"
    );
    ensure!(audio.is_file(), "preview removed local content");
    let blob = cloud
        .objects
        .lock()
        .unwrap()
        .keys()
        .find(|key| key.ends_with(&sha))
        .cloned()
        .context("backup audio object")?;
    let object = cloud
        .objects
        .lock()
        .unwrap()
        .remove(&blob)
        .context("backup audio object")?;
    let checked = local_cache::verify(&lib, &storage, plan.clone(), &cancel)?;
    let skipped = local_cache::release(&lib, &storage, checked, &[])?;
    ensure!(
        skipped.files == 0 && skipped.skipped == 1 && audio.is_file(),
        "missing cloud object allowed release"
    );
    cloud.objects.lock().unwrap().insert(blob, object);

    let checked = local_cache::verify(&lib, &storage, plan.clone(), &cancel)?;
    let skipped = local_cache::release(&lib, &storage, checked, &active)?;
    ensure!(
        skipped.files == 0 && audio.is_file(),
        "new playback allowed release"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let directory = audio.parent().context("media directory")?;
        let permissions = fs::metadata(directory)?.permissions();
        let checked = local_cache::verify(&lib, &storage, plan.clone(), &cancel)?;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o500))?;
        let attempt = local_cache::release(&lib, &storage, checked, &[]);
        fs::set_permissions(directory, permissions)?;
        ensure!(
            attempt?.files == 0 && audio.is_file(),
            "release should skip an unlink failure"
        );
        let journal = lib.setting("released_local_media_v1")?;
        ensure!(
            journal.is_empty() || journal == "[]",
            "failed unlink left a stale recovery record"
        );
    }
    fs::write(&late, &original)?;
    add("late", &late, "")?;
    let before = lib.vault()?;
    let checked = local_cache::verify(&lib, &storage, plan, &cancel)?;
    let released = local_cache::release(&lib, &storage, checked, &[])?;
    ensure!(
        released.files == 1 && released.bytes == original.len() as u64 && !audio.exists(),
        "confirmed media not correctly released"
    );
    ensure!(before == lib.vault()?, "release changed library data");
    ensure!(
        fs::read(&changed)? == edited && [&shared, &unbacked, &late].iter().all(|p| p.is_file()),
        "protected media changed"
    );

    let reopened = Library::open(root.clone())?;
    let mut recovery = local_cache::released(&reopened)?;
    ensure!(
        recovery.len() == 1 && recovery[0].version == key,
        "recovery pointer lost on reopen"
    );
    let cancel = process::cancel_token();
    ensure!(
        backup::estimate(&reopened, BackupScope::Full).is_err(),
        "backup silently omitted released media"
    );
    local_cache::restore(&reopened, &storage, &recovery.remove(0), &cancel)?;
    let row = reopened
        .list("listening_audios")?
        .into_iter()
        .find(|row| row["id"] == "verified")
        .context("original audio entry")?;
    let restored = std::path::PathBuf::from(text(&row, "audio_uri"));
    let restored_hash = backup::cloud::checksum(&fs::read(&restored)?);
    let duration = waveform::extract(&reopened, &restored, &cancel)?.duration;
    ensure!(
        restored_hash == sha && (duration - 1.).abs() < 0.1,
        "restored media no longer decodes"
    );
    ensure!(
        fs::read_to_string(&subtitle)? == edited_subtitle,
        "new subtitle was lost"
    );
    ensure!(
        local_cache::released(&reopened)?.is_empty(),
        "restored item is still shown as released"
    );
    let evidence = json!({
        "workflow":"Audio release → restart → exact-version restore and FFmpeg decode",
        "passed":true, "backup":key, "bytes":released.bytes, "pre_release_sha256":sha,
        "restored_sha256":restored_hash, "decoded_seconds":duration, "database":root.join("clarora.db"),
        "protected":["unbacked","changed_same_length","shared","imported_after_preview"],
        "skipped":["active","missing_remote_object"], "subtitle_preserved":true,
    });
    let report = root.join("media-release-report.json");
    fs::write(&report, serde_json::to_vec_pretty(&evidence)?)?;
    results.push(json!({"workflow":evidence["workflow"],"passed":true,"report":report}));
    video_release(&root, results)?;
    delete_one(&root, results)?;
    orphan_cache(&root, results)?;
    synced_media(&root, results)
}

fn video_release(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    use clarora_gpui::{video_library::Collection, video_source::Origin};
    let lib = Library::open(root.join("video"))?;
    let fixture = Cloud::new()?;
    let storage = fixture.storage()?;
    let cancel = process::cancel_token();
    let video = lib.root.join("media/plain.mp4");
    let keep = lib.root.join("media/keep.mp4");
    let link = lib.root.join("downloads/link.mp4");
    let args = [
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:size=160x90:duration=1",
        "-c:v",
        "mpeg4",
    ]
    .map(String::from)
    .into_iter()
    .chain([video.to_string_lossy().into_owned()])
    .collect::<Vec<_>>();
    process::run(
        &process::tool("ffmpeg")?,
        &args,
        &cancel,
        Duration::from_secs(10),
    )?;
    fs::copy(&video, &keep)?;
    fs::create_dir_all(link.parent().context("downloads directory")?)?;
    fs::copy(&video, &link)?;
    let origin = Origin::parse_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ")?;
    origin.write_sidecar(&link)?;
    let sidecar = Origin::sidecar_path(&link).context("video source data")?;
    let source_before = fs::read(&sidecar)?;

    let mut collection = Collection::default();
    collection.add(&[video.clone(), keep.clone()], None)?;
    collection
        .items
        .iter_mut()
        .find(|item| item.path == keep)
        .context("protected favorite")?
        .keep_local = true;
    collection.add_in_group_with_origin(std::slice::from_ref(&link), None, "", Some(&origin))?;
    collection.save(&lib)?;
    storage.upload_incremental_scope(&lib, &cancel, BackupScope::Light, |_| {})?;

    let plan = local_cache::preview(&lib, Some(&storage), &[], &cancel)?;
    ensure!(
        plan.files() == 1 && plan.retained.iter().any(|(_, reason)| *reason == "link"),
        "light backup treated a video source link as a backed-up file: {:?}",
        plan.retained
    );
    let bytes = fs::read(&video)?;
    let verified = local_cache::verify(&lib, &storage, plan, &cancel)?;
    let outcome = local_cache::release(&lib, &storage, verified, &[])?;
    ensure!(
        outcome.files == 1 && !video.exists() && keep.is_file() && link.is_file(),
        "release removed a protected or link-only video"
    );
    let reopened = Library::open(lib.root.clone())?;
    let item = local_cache::released(&reopened)?
        .pop()
        .context("released video recovery pointer")?;
    local_cache::restore(&reopened, &storage, &item, &cancel)?;
    ensure!(
        fs::read(&video)? == bytes && fs::read(&sidecar)? == source_before,
        "video recovery changed content or source metadata"
    );
    // A downloadable source still supports lightweight backup after releasing
    // its independently verified full-backup bytes.
    let mut collection = Collection::load(&reopened)?;
    collection
        .items
        .iter_mut()
        .find(|item| item.path == video)
        .context("ordinary favorite")?
        .keep_local = true;
    collection.save(&reopened)?;
    storage.upload_incremental_scope(&reopened, &cancel, BackupScope::Full, |_| {})?;
    let link_plan = local_cache::preview(&reopened, Some(&storage), &[], &cancel)?;
    ensure!(
        link_plan.files() == 1,
        "expected only the backed-up source video to be releasable"
    );
    let checked = local_cache::verify(&reopened, &storage, link_plan, &cancel)?;
    ensure!(
        local_cache::release(&reopened, &storage, checked, &[])?.files == 1,
        "source video release failed"
    );
    ensure!(
        backup::estimate(&reopened, BackupScope::Light)?.link_only == 1,
        "light backup lost the released source reference"
    );
    ensure!(
        backup::estimate(&reopened, BackupScope::Full).is_err(),
        "full backup accepted missing media bytes"
    );
    let link_item = local_cache::released(&reopened)?
        .pop()
        .context("source recovery pointer")?;
    local_cache::restore(&reopened, &storage, &link_item, &cancel)?;
    results.push(json!({
        "workflow":"Video release → old path recovered, keep-local and link-only media retained",
        "passed":true,"backup":item.version,"sha256":backup::cloud::checksum(&bytes),"database":reopened.root.join("clarora.db"),
        "light_backup_preserves_released_source":true,
    }));
    Ok(())
}

fn delete_one(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    use clarora_gpui::{local_cache::DeleteTarget, video_library::Collection};
    let lib = Library::open(root.join("delete-one"))?;
    let group = lib.practice("Single media deletion")?;
    let media = lib.root.join("media");
    let audio = media.join("selected.wav");
    let shared = media.join("shared.wav");
    let subtitle = media.join("selected.srt");
    let video = media.join("selected.mp4");
    let unrelated = media.join("unrelated.mp4");
    for path in [&audio, &shared, &video, &unrelated] {
        fs::write(path, b"original fixture bytes")?;
    }
    fs::write(
        &subtitle,
        "1\n00:00:00,000 --> 00:00:01,000\nKeep this subtitle.\n",
    )?;
    for (id, path) in [("audio", &audio), ("shared", &shared), ("other", &shared)] {
        lib.put("listening_audios", json!({
            "id":id,"name":id,"practice_id":group,"audio_uri":path,
            "subtitle_uri":if id == "audio" { subtitle.to_string_lossy().into_owned() } else { String::new() },
            "note":"Keep this note","created_at":"2026-11-20 01:00:01"
        }))?;
    }
    let mut videos = Collection::load(&lib)?;
    let keys = videos.add(&[video.clone(), unrelated.clone()], None)?;
    videos.save(&lib)?;
    let cue = clarora_gpui::subtitles::Cue {
        start: 0.,
        end: 1.,
        text: "Keep the video subtitle.".into(),
        track: None,
    };
    let cancel = process::cancel_token();
    clarora_gpui::video_subtitles::save(&lib, &video, &[cue], &cancel)?;
    let prior_zip = root.join("before-media-deletion.zip");
    backup::export_local(&lib, &prior_zip)?;
    let before = lib.vault()?;
    ensure!(
        local_cache::plan_delete(&lib, DeleteTarget::Audio("shared".into())).is_err(),
        "deletion permitted a shared attachment"
    );

    let stale = local_cache::plan_delete(&lib, DeleteTarget::Audio("audio".into()))?;
    fs::write(&audio, b"replacement fixture with a different size")?;
    ensure!(
        stale.delete(&lib).is_err() && audio.is_file(),
        "stale confirmation deleted replacement"
    );
    local_cache::plan_delete(&lib, DeleteTarget::Audio("audio".into()))?.delete(&lib)?;
    let mut keep_check = Collection::load(&lib)?;
    keep_check
        .items
        .iter_mut()
        .find(|v| v.id == keys[0])
        .context("target video")?
        .keep_local = true;
    keep_check.save(&lib)?;
    ensure!(
        local_cache::plan_delete(&lib, DeleteTarget::Video(keys[0].clone(), video.clone()))
            .is_err(),
        "deletion permitted a keep_local protected video"
    );
    keep_check
        .items
        .iter_mut()
        .find(|v| v.id == keys[0])
        .context("target video")?
        .keep_local = false;
    keep_check.save(&lib)?;
    local_cache::plan_delete(&lib, DeleteTarget::Video(keys[0].clone(), video.clone()))?
        .delete(&lib)?;
    ensure!(
        !audio.exists() && !video.exists(),
        "selected attachments still exist"
    );
    ensure!(
        subtitle.is_file() && shared.is_file() && unrelated.is_file(),
        "a different attachment was deleted"
    );
    ensure!(lib.vault()? == before, "deletion changed study records");
    ensure!(
        Collection::load(&lib)?.items.len() == 2,
        "deletion removed a video favorite"
    );

    ensure!(
        backup::estimate(&lib, BackupScope::Full).is_err(),
        "a new backup silently omitted a missing original"
    );
    let graph = clarora_gpui::video_model::graph(&lib)?;
    ensure!(
        graph["locations"]
            .as_array()
            .context("video location rows")?
            .iter()
            .filter(|location| location["device_path"]
                .as_str()
                .is_some_and(|path| Path::new(path) == video))
            .any(|location| location["available"] == 0 && location["verified"] == 0),
        "deleted file still marked available"
    );
    let restored = Library::open(root.join("delete-one-restored"))?;
    backup::import_local(&restored, &prior_zip)?;
    let row = restored
        .list("listening_audios")?
        .into_iter()
        .find(|row| text(row, "id") == "audio")
        .context("restored audio record")?;
    ensure!(
        text(&row, "note") == "Keep this note"
            && Path::new(&text(&row, "audio_uri")).is_file()
            && Path::new(&text(&row, "subtitle_uri")).is_file(),
        "prior backup no longer restores the audio and study records"
    );
    results.push(json!({"workflow":"Delete one local audio/video file, keep local learning records and preserve existing backups","passed":true,"backup":prior_zip}));
    Ok(())
}

fn orphan_cache(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    use clarora_gpui::{video_library::Collection, video_source::Origin};
    let lib = Library::open(root.join("orphan-cache"))?;
    let cancel = process::cancel_token();
    let make = |index: u64| -> Result<std::path::PathBuf> {
        let origin = Origin::parse_url(&format!("https://www.facebook.com/watch/?v={index}"))?;
        let path = origin.ensure_restore_slot(&lib)?;
        fs::create_dir_all(path.parent().context("fixture directory")?)?;
        fs::write(&path, b"verified cache fixture")?;
        origin.write_sidecar(&path)?;
        Ok(path)
    };
    let deleted = make(123456780)?;
    let favorite = make(123456781)?;
    let active = make(123456782)?;
    let late = make(123456783)?;
    let clip_source = make(123456784)?;
    let replaced = make(123456785)?;
    let typed_alias = make(123456786)?;
    let recent = make(123456787)?;
    let queued_part = make(123456788)?;
    let original = lib.root.join("media/original.mp4");
    let subtitle = deleted.with_extension("srt");
    fs::write(&original, b"original")?;
    fs::write(&subtitle, b"subtitle")?;
    let mut videos = Collection::load(&lib)?;
    videos.add(std::slice::from_ref(&favorite), None)?;
    videos.save(&lib)?;
    let database = lib.db()?;
    let bound: String = database.query_row(
        "SELECT instance_id FROM video_favorite_parts LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    database.execute(
        "INSERT INTO video_locations(location_id,instance_id,device_path,available,verified,updated_ms)
         VALUES(?1,?2,?3,0,0,0)",
        rusqlite::params![id(), bound, typed_alias.to_string_lossy()],
    )?;
    lib.set_setting(
        "video_progress_v1",
        &json!({"recent":format!("f:{}", recent.display()),"items":{}}).to_string(),
    )?;
    lib.set_setting("bilibili_series", &json!({
        "title":"Cached queue","base":"https://www.bilibili.com/video/BV1aa411c7mD","current":0,"requested":0,
        "parts":[{"number":1,"title":"queued","duration":1.0,"path":queued_part}]
    }).to_string())?;
    lib.put("ai_records", json!({
        "id":"clip-origin:video:protect","kind":"clip_origin","created_at":"2026-11-20 01:00:01",
        "payload":json!({"source":{"page":"video","key":clip_source},"start":0,"end":1}).to_string()
    }))?;
    let candidates =
        local_cache::preview_unreferenced_video(&lib, std::slice::from_ref(&active), &cancel)?;
    let candidate_paths = candidates
        .iter()
        .map(|entry| entry.path.as_path())
        .collect::<std::collections::BTreeSet<_>>();
    for path in [
        &favorite,
        &active,
        &clip_source,
        &original,
        &typed_alias,
        &recent,
        &queued_part,
    ] {
        ensure!(
            !candidate_paths.contains(path.as_path()),
            "protected path appeared in cleanup"
        );
    }
    let selected = candidates
        .into_iter()
        .filter(|entry| [&deleted, &late, &replaced].contains(&&entry.path))
        .collect::<Vec<_>>();
    ensure!(
        selected.len() == 3,
        "verified orphan candidates were not discovered"
    );
    videos.add(std::slice::from_ref(&late), None)?;
    videos.save(&lib)?;
    fs::write(&replaced, b"new bytes after preview")?;
    let lock_path = deleted
        .ancestors()
        .nth(2)
        .context("provider directory")?
        .join(".publish.lock");
    let lock = fs::File::create(lock_path)?;
    fs2::FileExt::try_lock_exclusive(&lock)?;
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let blocked = local_cache::clean_unreferenced_video(&lib, &selected, &[], &cancel)?;
    ensure!(
        blocked.files == 0 && deleted.is_file(),
        "cleanup raced with a download publisher"
    );
    drop(lock);
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    ensure!(
        local_cache::clean_unreferenced_video(&lib, &selected, &[], &cancelled).is_err()
            && deleted.is_file(),
        "cancelled cleanup deleted a file"
    );
    let summary = local_cache::clean_unreferenced_video(&lib, &selected, &[], &cancel)?;
    ensure!(
        summary.files == 1 && summary.skipped == 2 && !deleted.exists(),
        "cleanup did not revalidate references and file stamps"
    );
    for path in [
        &favorite,
        &active,
        &late,
        &clip_source,
        &replaced,
        &original,
        &subtitle,
    ] {
        ensure!(
            path.is_file(),
            "cleanup deleted a protected or unselected file"
        );
    }
    results.push(json!({"workflow":"Preview and clean selected unreferenced video caches with confirm-time revalidation","passed":true,"files_deleted":summary.files,"files_skipped":summary.skipped}));
    Ok(())
}

fn synced_media(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    use clarora_gpui::local_cache::DeleteTarget;
    let cloud = Cloud::new()?;
    let storage = cloud.storage()?;
    let cancel = process::cancel_token();
    let a = Library::open(root.join("delete-synced-device-a"))?;
    let b = Library::open(root.join("delete-synced-device-b"))?;
    let audio = a.root.join("media/synced-audio.wav");
    fs::write(&audio, b"existing synced audio file")?;
    let group = a.practice("Existing synced audio")?;
    a.put(
        "listening_audios",
        json!({
            "id":"synced-audio","name":"shared to another device","practice_id":group,
            "audio_uri":audio,"subtitle_uri":"","note":"note","created_at":"2026-11-20 01:00:01"
        }),
    )?;
    storage.synchronize(&a, &cancel, |_| {})?;
    storage.synchronize(&b, &cancel, |_| {})?;
    let attached = |lib: &Library| -> Result<std::path::PathBuf> {
        lib.list("listening_audios")?
            .into_iter()
            .find(|row| text(row, "id") == "synced-audio")
            .map(|row| std::path::PathBuf::from(text(&row, "audio_uri")))
            .context("synced audio record missing")
    };
    let other_copy = attached(&b)?;
    ensure!(other_copy.is_file(), "second device initially lacks audio");
    local_cache::plan_delete(&a, DeleteTarget::Audio("synced-audio".into()))?.delete(&a)?;
    let blocked = storage
        .synchronize(&a, &cancel, |_| {})
        .expect_err("a missing local file must not overwrite the sync head");
    ensure!(
        blocked.to_string().contains("以保留其他设备的媒体引用"),
        "sync did not report the local-only deletion"
    );
    storage.synchronize(&b, &cancel, |_| {})?;
    let c = Library::open(root.join("delete-synced-fresh-device"))?;
    storage.synchronize(&c, &cancel, |_| {})?;
    ensure!(
        attached(&c)?.is_file(),
        "existing cloud attachment was dropped"
    );
    ensure!(
        attached(&b)?.is_file() && other_copy.is_file(),
        "deleting only the local file detached the existing copy on another device"
    );
    ensure!(
        !attached(&a)?.exists(),
        "sync restored the explicitly deleted local file"
    );
    let path = attached(&a)?;
    fs::write(&path, b"existing synced audio file")?;
    local_cache::clear_manual_deletion(&a, &path)?;
    storage.synchronize(&a, &cancel, |_| {})?;
    results.push(json!({"workflow":"Deleting only a local file preserves an existing attachment on a synced device","passed":true}));
    Ok(())
}
