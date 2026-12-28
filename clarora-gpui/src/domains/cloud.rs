//! Cloud commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    List,
    TestStorage,
    Backup,
    Restore(String),
    Sync,
    AutoSync,
    Retention(u8, usize),
    CleanupPreview,
    Cleanup,
}
impl Command {
    pub(super) fn effects(&self, _app: &AppView) -> Effects {
        Effects::default()
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::List => {
                app.begin_scoped(
                    TaskScope::Application,
                    "正在读取备份版本…",
                    move |lib, cancel, _| {
                        Ok(Outcome::CloudVersions(
                            backup::Storage::load(&lib)?.versions(&cancel)?,
                        ))
                    },
                );
            }

            Command::TestStorage => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请先完成当前任务再测试存储连接"
                );
                app.begin_scoped(
                    TaskScope::Application,
                    "正在测试存储连接…",
                    move |lib, cancel, _| {
                        let storage = backup::Storage::load(&lib)?;
                        let versions = storage.versions(&cancel)?;
                        Ok(Outcome::Message(format!(
                            "存储连接正常，读取到 {} 个备份版本",
                            versions.len()
                        )))
                    },
                );
            }

            Command::Backup => {
                ensure!(
                    !app.tasks.cloud.is_running(),
                    "已有云备份任务正在执行，请完成或取消后重试"
                );
                #[cfg(feature = "probes")]
                let fixture = app.tasks.backup_fixture;
                let scope = app.settings.backup_scope;
                let started =
                    app.begin_cloud("正在整理云备份…", move |lib, cancel, tx| {
                        #[cfg(feature = "probes")]
                        let storage = fixture
                            .map(backup::Storage::loopback_fixture)
                            .unwrap_or_else(|| backup::Storage::load(&lib))?;
                        #[cfg(not(feature = "probes"))]
                        let storage = backup::Storage::load(&lib)?;
                        let incremental = storage.incremental_supported();
                        let progress = move |progress| {
                            let _ = tx.send(TaskUpdate::BackupProgress(progress));
                        };
                        let result = if incremental {
                            storage.upload_incremental_scope(&lib, &cancel, scope, progress)
                        } else {
                            storage.upload_scope(&lib, &cancel, scope, progress)
                        };
                        Ok(match result {
                            Ok(key) => Outcome::BackupCreated(key, if incremental { 3 } else { 2 }),
                            Err(error) => Outcome::BackupFailed(format!("{error:#}")),
                        })
                    });
                if !started {
                    return Ok(());
                }
                app.tasks.backup_progress = Some(backup::UploadProgress {
                    stage: backup::UploadStage::Preparing,
                    bytes_sent: 0,
                    bytes_total: 0,
                    bytes_reused: 0,
                    files_done: 0,
                    files_total: 0,
                    current_name: String::new(),
                });
            }

            Command::Restore(key) => {
                ensure!(!app.tasks.cloud.is_running(), "请先完成或取消当前云任务");
                // Persist the in-memory playback position before the restore
                // replaces the progress map; otherwise it would be lost.
                let _ = app.exit_audio_sense_groups(false);
                app.invalidate_audio_sense_groups_for_library_reload();
                app.save_media_position();
                app.save_video_progress();
                app.begin_cloud("正在校验并恢复备份…", move |lib, cancel, _| {
                    let count =
                        backup::Storage::load(&lib)?.restore_checked(&lib, &key, &cancel)?;
                    let videos = video_library::Collection::load(&lib)
                        .context("资料已恢复，但重新载入视频库失败，请刷新")?;
                    Ok(Outcome::LibraryRestored(count, videos))
                });
            }

            Command::Sync => app.cloud_sync(window, cx)?,

            Command::AutoSync => {
                let automatic = !app.cloud.automatic;
                app.lib.set_setting(
                    "cloud_auto_sync_v3",
                    if automatic { "true" } else { "false" },
                )?;
                app.cloud.automatic = automatic;
                if automatic {
                    app.cloud.last_attempt = Instant::now() - Duration::from_secs(300);
                }
                app.report_status(
                    FeedbackKind::Info,
                    if app.cloud.automatic {
                        "自动同步已开启：每5分钟在页面空闲时检查"
                    } else {
                        "自动同步已关闭，仍可手动同步"
                    }
                    .into(),
                );
            }

            Command::Retention(which, value) => {
                let mut retention = app.cloud.retention.clone();
                match which {
                    0 => {
                        ensure!((1..=10000).contains(&value), "保留份数无效");
                        retention.keep_last = value;
                    }
                    1 => {
                        ensure!(value <= 36500, "保留天数无效");
                        retention.keep_days = value as u64;
                    }
                    2 => {
                        ensure!((1..=36500).contains(&value), "孤立对象宽限无效");
                        retention.orphan_days = value as u64;
                    }
                    _ => anyhow::bail!("保留策略无效"),
                }
                app.lib
                    .set_setting("cloud_retention_v3", &serde_json::to_string(&retention)?)?;
                app.cloud.retention = retention;
                app.cloud.plan = None;
            }

            Command::CleanupPreview => {
                let policy = app.cloud.retention.clone();
                app.begin_scoped(
                    TaskScope::Application,
                    "正在检查可清理版本和附件…",
                    move |lib, cancel, _| {
                        Ok(Outcome::CloudCleanupPlan(
                            backup::Storage::load(&lib)?.preview_cleanup(policy, &cancel)?,
                        ))
                    },
                );
            }

            Command::Cleanup => {
                let plan = app.cloud.plan.clone().context("请先预览可清理内容")?;
                ensure!(!app.tasks.cloud.is_running(), "请先完成或取消当前云任务");
                app.begin_cloud(
                    "正在按预览清理云端对象…",
                    move |lib, cancel, _| {
                        let storage = backup::Storage::load(&lib)?;
                        let result = storage.cleanup(&plan, &cancel)?;
                        Ok(Outcome::CloudCleaned(result, storage.versions(&cancel)?))
                    },
                );
                app.cloud.plan = None;
            }
        }
        Ok(())
    }
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
pub(super) enum Completed {
    LibraryRestored(usize, video_library::Collection),
    BackupCreated(String, u32),
    BackupFailed(String),
    CloudVersions(Vec<backup::BackupVersion>),
    CloudCleanupPlan(backup::CleanupPlan),
    CloudCleaned(backup::CleanupResult, Vec<backup::BackupVersion>),
    CloudSynced(backup::SyncResult, video_library::Collection),
}
impl Completed {
    pub(super) fn apply(
        self,
        app: &mut AppView,
        context: &mut Completion,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        match self {
            Completed::CloudVersions(v) => {
                app.backups = v.iter().map(|x| x.key.clone()).collect();
                app.cloud.versions = v;
                app.report_status(
                    FeedbackKind::Info,
                    format!("已读取 {} 个云备份版本", app.cloud.versions.len()),
                );
            }

            Completed::CloudCleanupPlan(plan) => {
                app.report_status(
                    FeedbackKind::Info,
                    format!(
                        "清理预览：{} 个旧版本、{} 个未引用对象；确认后才会删除",
                        plan.snapshots.len(),
                        plan.objects.len()
                    ),
                );
                app.cloud.plan = Some(plan);
            }

            Completed::CloudCleaned(report, versions) => {
                app.backups = versions.iter().map(|v| v.key.clone()).collect();
                app.cloud.versions = versions;
                app.cloud.plan = None;
                app.report_status(
                    FeedbackKind::Info,
                    format!(
                        "清理完成：{} 个版本、{} 个对象，释放约 {:.1} MiB",
                        report.snapshots_deleted,
                        report.objects_deleted,
                        report.bytes_freed as f64 / 1048576.
                    ),
                );
            }

            Completed::CloudSynced(report, videos) => {
                app.settings.backup_estimate = None;
                app.settings.backup_estimate_error = None;
                context.cancelled = false;
                app.video.collection = videos;
                app.video.refresh_stars(&app.lib);
                if app.video.group != video_library::UNGROUPED
                    && !app.video.collection.has_group(&app.video.group)
                {
                    app.video.group.clear();
                }
                app.cloud.plan = None;
                app.cloud.status = report.summary.clone();
                app.settings.target_lang =
                    clarora_gpui::language::TargetLang::from_library(&app.lib);
                app.refresh_view_data();
                app.report_status(FeedbackKind::Info, report.summary);
            }

            Completed::BackupCreated(key, format_version) => {
                app.cloud.versions.insert(
                    0,
                    backup::BackupVersion {
                        key: key.clone(),
                        created_at: chrono::Utc::now().to_rfc3339(),
                        format_version,
                    },
                );
                app.cloud.plan = None;
                // Media selection may have changed migration state; require a
                // fresh explicit estimate instead of showing a stale one.
                app.settings.backup_estimate = None;
                app.settings.backup_estimate_error = None;
                // A confirmed remote commit wins over a simultaneous cancel.
                context.cancelled = false;
                if !app.backups.contains(&key) {
                    app.backups.insert(0, key);
                }
                if let Some(progress) = &mut app.tasks.backup_progress {
                    progress.stage = backup::UploadStage::Completed;
                    progress.bytes_sent = progress.bytes_total;
                    progress.files_done = progress.files_total;
                    progress.current_name.clear();
                }
                let detail = app
                    .tasks
                    .backup_progress
                    .as_ref()
                    .map(backup::UploadProgress::label)
                    .unwrap_or_else(|| "云备份完成".into());
                app.report_status(FeedbackKind::Info, detail);
            }

            Completed::BackupFailed(message) => {
                // Preserve an uncertain manifest publication or HTTP error,
                // even if cancellation was requested at the same time.
                context.cancelled = message == "已取消";
                app.report_status(
                    if context.cancelled {
                        FeedbackKind::Info
                    } else {
                        FeedbackKind::Error
                    },
                    if context.cancelled {
                        "云备份已取消".into()
                    } else {
                        message
                    },
                );
            }

            Completed::LibraryRestored(_count, videos) => {
                if app.video.path.as_ref().is_none_or(|path| !path.is_file())
                    && let Some(video) = videos.active().filter(|v| v.path.is_file())
                {
                    app.video.path = Some(video.path.clone());
                    app.video.series = video.series.clone();
                }
                app.video.collection = videos;
                app.video.refresh_stars(&app.lib);
                if app
                    .reading
                    .pdf_path
                    .as_ref()
                    .is_none_or(|path| !path.is_file())
                    && let Ok(saved) = app.lib.setting("pdf_current")
                    && let Ok(value) = serde_json::from_str::<Value>(&saved)
                {
                    let path = PathBuf::from(value["path"].as_str().unwrap_or(""));
                    if path.is_file() && ebook::supported(&path) {
                        app.reading.pdf_path = Some(path);
                        app.reading.pdf_page =
                            value["page"].as_u64().unwrap_or(0).min(u16::MAX as u64) as u16;
                        app.reading.pdf_width =
                            value["width"].as_i64().unwrap_or(1000).clamp(300, 3000) as i32;
                        app.reading.pdf_image = None;
                        app.reading.ebook_reading = None;
                        app.reading.document_text.clear();
                    }
                }
                app.focus_notes = focus_notes::list(&app.lib, 100).unwrap_or_default();
                app.reconcile_focus_note_edit_after_reload(window, cx);
                app.settings.backup_estimate = None;
                app.settings.backup_estimate_error = None;
                // The restore just merged per-video progress in SQLite; reload it
                // so the stale in-memory map cannot write over the merged values.
                app.video_progress = video_progress::Progress::load(&app.lib);
                app.reload_learning_skills();
                app.settings.target_lang =
                    clarora_gpui::language::TargetLang::from_library(&app.lib);
                app.invalidate_audio_sense_groups_for_library_reload();
                app.refresh_view_data();
                app.report_status(FeedbackKind::Info, "资料、附件与学习进度已恢复".into());
            }
        }
    }
}

impl AppView {
    pub(crate) fn update_backup_progress(&mut self, progress: backup::UploadProgress) {
        if self.tasks.cloud.cancel_token().is_some_and(|t| {
            !t.load(Ordering::SeqCst) || progress.stage == backup::UploadStage::Completed
        }) {
            let label = progress.label();
            if !self.tasks.foreground.is_running() {
                self.report_status(FeedbackKind::Progress, label.clone());
            }
            if let Some(notice) = self
                .tasks
                .cloud_notice
                .as_mut()
                .filter(|n| n.state == TaskState::Running)
            {
                notice.detail = label;
            }
            self.tasks.backup_progress = Some(progress);
        }
    }
}
