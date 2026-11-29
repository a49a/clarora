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
    video_release(&root, results)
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
