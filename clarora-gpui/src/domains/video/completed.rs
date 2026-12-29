//! Background video task completion handlers.
use super::*;

pub(in crate::domains) enum Completed {
    Parts(bilibili::Series),
    PartVideo {
        series: bilibili::Series,
        index: usize,
        path: PathBuf,
        target: Option<clarora_gpui::video_model::TargetToken>,
        origin: u64,
        from_end: bool,
        resume: bool,
        group: String,
    },
    VideoDownloaded(
        PathBuf,
        Option<clarora_gpui::video_source::Origin>,
        u64,
        String,
        &'static str,
    ),
    VideoAuthRequired(String, u64, String, process::VideoSource),
    VideoSourceReady {
        key: String,
        path: PathBuf,
        play: bool,
        from_start: bool,
    },
    VideoBatch {
        pending: Vec<String>,
        videos: Vec<video_jobs::DownloadedVideo>,
        failed: Vec<(String, String)>,
        group: String,
        origin: u64,
    },
    ClipSaved,
}
impl Completed {
    pub(in crate::domains) fn apply(
        self,
        app: &mut AppView,
        context: &mut Completion,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        match self {
            Completed::Parts(series) if !context.cancelled => {
                app.report_status(
                    FeedbackKind::Info,
                    format!("已识别 {} P，点击列表选集播放", series.parts.len()),
                );
                if let Err(e) = series.save(&app.lib) {
                    app.report_status(FeedbackKind::Error, format!("保存分P列表失败：{e}"));
                }
                let key = clarora_gpui::video_model::parts_key_for_series_lib(
                    &app.lib,
                    &app.video.collection,
                    &series,
                )
                .ok()
                .flatten()
                .unwrap_or_else(|| video_progress::series_key(&series));
                app.video.series = Some(series);
                if app.video.parts_series_key.as_deref() != Some(&key) {
                    app.video.parts_series_key = Some(key);
                    app.restore_parts_anchor(app.video.parts_series_key.as_deref());
                }
                if app.page == "video" {
                    app.video.section = crate::app_state::VideoSection::Study;
                    app.video.tab = 1;
                }
            }

            Completed::VideoAuthRequired(url, origin, group, source) => {
                if context.cancelled {
                    app.report_status(
                        FeedbackKind::Info,
                        format!("已取消 {} 视频导入", source.label()),
                    );
                } else {
                    app.report_status(
                        FeedbackKind::Error,
                        format!("{} 需要浏览器验证，请选择 Cookie 重试", source.label()),
                    );
                    let group = app.resolve_import_group(&group);
                    app.show_video_auth(url, origin, group, source, window, cx);
                }
            }

            Completed::VideoSourceReady {
                key,
                path,
                play,
                from_start,
            } => {
                if context.cancelled {
                    app.report_status(FeedbackKind::Info, "已取消视频下载".into());
                } else {
                    match video_library::Collection::load(&app.lib) {
                        Ok(videos) => {
                            app.video.collection = videos;
                            if app.page == "video" && play {
                                app.save_media_position();
                                app.save_video_progress();
                                let opened = if from_start {
                                    app.open_from_start(path, true)
                                } else {
                                    app.open_continue(path, true)
                                };
                                if opened {
                                    app.video.tools_open = false;
                                    app.report_status(
                                        FeedbackKind::Info,
                                        "视频已下载，学习资料已接回".into(),
                                    );
                                }
                            }
                        }
                        Err(error) => app.report_status(
                            FeedbackKind::Error,
                            format!("视频已下载，但重新载入收藏失败：{error:#}"),
                        ),
                    }
                }
                let _ = key;
            }

            Completed::VideoDownloaded(path, video_origin, origin, group, source) => {
                if context.cancelled {
                    // A finished download stays in the reusable cache; a real cancel
                    // during yt-dlp is cleaned up before it returns.
                    app.report_status(FeedbackKind::Info, format!("已取消 {} 视频导入", source));
                } else {
                    let group = app.resolve_import_group(&group);
                    let activate = app.page == "video" && app.media.session.revision() == origin;
                    let result = if activate {
                        app.save_media_position();
                        app.save_video_progress();
                        app.open_downloaded_video_with_origin(path, &group, video_origin)
                            .then_some(())
                            .context(app.status.clone())
                    } else {
                        (|| -> Result<()> {
                            let mut videos = video_library::Collection::load(&app.lib)?;
                            videos.add_in_group_with_origin(
                                std::slice::from_ref(&path),
                                None,
                                &group,
                                video_origin.as_ref(),
                            )?;
                            videos.save(&app.lib)?;
                            app.video.collection = videos;
                            Ok(())
                        })()
                    };
                    match result {
                        Ok(()) if activate => {
                            app.video.tab = 3;
                            app.video.tools_open = false;
                            app.report_status(
                                FeedbackKind::Info,
                                format!("已导入 {} 视频，可在“我的视频”切换", source),
                            );
                        }
                        Ok(()) => app.report_status(
                            FeedbackKind::Info,
                            format!("{} 视频已导入，返回视频页可在“我的视频”播放", source),
                        ),
                        Err(error) => app.report_status(
                            FeedbackKind::Error,
                            format!("{} 视频导入失败：{error:#}", source),
                        ),
                    }
                }
            }

            Completed::VideoBatch {
                pending,
                videos,
                failed,
                group,
                origin,
            } => {
                let group = app.resolve_import_group(&group);
                type BatchResult = (
                    usize,
                    Option<(PathBuf, Option<clarora_gpui::video_source::Origin>)>,
                );
                let result = (|| -> Result<BatchResult> {
                    if videos.is_empty() {
                        return Ok((0, None));
                    }
                    let mut collection = video_library::Collection::load(&app.lib)?;
                    let mut ids = std::collections::BTreeSet::new();
                    let mut first = None;
                    for video in &videos {
                        let added = collection.add_in_group_with_origin(
                            std::slice::from_ref(&video.path),
                            video.series.as_ref(),
                            &group,
                            video.origin.as_ref(),
                        )?;
                        ids.extend(added);
                        if first.is_none() {
                            first = Some((video.path.clone(), video.origin.clone()));
                        }
                    }
                    collection.save(&app.lib)?;
                    app.video.collection = collection;
                    Ok((ids.len(), first))
                })();
                match result {
                    Ok((count, first)) => {
                        let activate = !context.cancelled
                            && app.page == "video"
                            && app.media.session.revision() == origin
                            && first.is_some();
                        if activate {
                            app.save_media_position();
                            app.save_video_progress();
                            if let Some((path, video_origin)) = first {
                                app.open_downloaded_video_with_origin(path, &group, video_origin);
                                app.video.tab = 3;
                                app.video.tools_open = false;
                            }
                        }
                        if failed.is_empty() && pending.is_empty() {
                            app.video.import_recovery = None;
                            app.report_status(
                                FeedbackKind::Info,
                                if context.cancelled {
                                    format!("已取消，已导入 {count} 个视频")
                                } else if activate {
                                    format!("已导入 {count} 个视频，可在“我的视频”切换")
                                } else {
                                    format!("已导入 {count} 个视频，返回视频页可播放")
                                },
                            );
                        } else {
                            let raw = failed
                                .iter()
                                .map(|(link, _)| link.as_str())
                                .chain(pending.iter().map(String::as_str))
                                .collect::<Vec<_>>()
                                .join("\n");
                            app.video.import_recovery = Some(app_state::VideoImportDraft {
                                raw,
                                normalized: None,
                                part: None,
                                group,
                            });
                            if context.cancelled {
                                app.report_status(
                                    FeedbackKind::Info,
                                    format!(
                                        "已取消，已导入 {count} 个视频，{} 个失败，{} 个未完成",
                                        failed.len(),
                                        pending.len()
                                    ),
                                );
                                return;
                            }
                            let detail = failed
                                .first()
                                .map(|(_, error)| error.as_str())
                                .unwrap_or("未知错误");
                            app.report_status(
                                FeedbackKind::Error,
                                format!("已导入 {count} 个视频，{} 个失败：{detail}", failed.len()),
                            );
                        }
                    }
                    Err(error) => {
                        app.video.import_recovery = app.video.import_draft.clone();
                        app.report_status(
                            FeedbackKind::Error,
                            format!("批量视频导入失败：{error:#}"),
                        );
                    }
                }
            }

            Completed::PartVideo {
                mut series,
                index,
                path,
                target,
                origin,
                from_end,
                resume,
                group,
            } => {
                if context.cancelled {
                    app.report_status(FeedbackKind::Info, "已取消分P下载".into());
                } else {
                    let group = app.resolve_import_group(&group);
                    series.parts[index].path = Some(path.clone());
                    let position = if resume {
                        app.part_resume_position(&series, index).unwrap_or(0.)
                    } else {
                        0.
                    };
                    let reading = if resume {
                        app.part_reading(&series, index)
                    } else {
                        None
                    };
                    // A downloaded part may complete after leaving and returning
                    // to the same file, or after selecting another empty source.
                    // Only the initiating playback generation may activate it;
                    // the shared cache and collection still keep completed files.
                    let activate = app.page == "video" && app.media.session.revision() == origin;
                    if activate {
                        series.current = Some(index);
                    }
                    let saved = (|| -> Result<()> {
                        if let Some(target) = &target {
                            anyhow::ensure!(
                                clarora_gpui::video_model::install_download_at(
                                    &app.lib, target, &path, None
                                )?,
                                "视频已下载但目标绑定失效，未写回"
                            );
                        }
                        let mut videos = video_library::Collection::load(&app.lib)?;
                        if activate || !videos.cache_series_part(&series, index, &path)? {
                            videos.add_in_group(
                                std::slice::from_ref(&path),
                                Some(&series),
                                &group,
                            )?;
                        }
                        videos.save(&app.lib)?;
                        if !activate
                            && let Some(active) =
                                app.video.series.as_mut().filter(|s| s.base == series.base)
                            && let Some(saved) = videos
                                .items
                                .iter()
                                .filter_map(|video| video.series.as_ref())
                                .find(|s| s.base == active.base)
                        {
                            active.parts.clone_from(&saved.parts);
                        }
                        app.video.collection = videos;
                        Ok(())
                    })();
                    if activate && saved.is_ok() {
                        app.save_video_progress();
                        app.video.series = Some(series);
                        // Opening media reloads subtitles; keep the panel the user is viewing.
                        let panel = app.video.tab;
                        let restore_tab = reading.is_some();
                        if app.open_part_video_at(path, position, from_end, reading, true, true) {
                            if !restore_tab {
                                app.video.tab = panel;
                            }
                            if app.video.sentence_repeat.is_none() && !from_end {
                                app.media.player.set("pause", "no");
                            }
                            app.report_status(
                                FeedbackKind::Info,
                                if from_end {
                                    format!("正在定位 P{} 的最后一句", index + 1)
                                } else if let Some(total) = app.video.sentence_repeat {
                                    format!(
                                        "正在准备 P{} 的{}播放",
                                        index + 1,
                                        clarora_gpui::video_repeat::label(total)
                                    )
                                } else {
                                    format!("正在播放 P{}", index + 1)
                                },
                            );
                        }
                    } else {
                        app.report_status(
                            FeedbackKind::Info,
                            "分P已下载，返回视频页选集播放".into(),
                        );
                    }
                    if let Err(e) = saved {
                        app.report_status(
                            FeedbackKind::Error,
                            format!("分P已导入，但保存列表失败：{e}"),
                        );
                    }
                }
            }

            Completed::ClipSaved => {
                let start = app.media.session.loop_a;
                app.media.session.loop_a = None;
                app.media.session.loop_b = None;
                let restored_mode = app
                    .video
                    .clip_saved_repeat_mode
                    .take()
                    .filter(|mode| *mode != PlaybackMode::Ab)
                    .unwrap_or(PlaybackMode::Normal);
                if app.media.session.mode == PlaybackMode::Ab {
                    app.media.session.mode = restored_mode;
                }
                app.video.repeat_mode = if app.media.session.mode == PlaybackMode::Track {
                    PlaybackMode::Track
                } else {
                    PlaybackMode::Normal
                };
                app.clear_audio_clip_draft(window, cx);
                if let Some(start) = start {
                    app.media.player.command([
                        "seek".into(),
                        start.to_string(),
                        "absolute+exact".into(),
                    ]);
                }
                if let Some(Some(total)) = app.video.clip_saved_sentence_repeat.take() {
                    let _ = app.start_video_sentence_repeat(None, Some(total));
                }
                app.report_status(FeedbackKind::Info, "片段已存为闪卡，字幕已加下划线".into());
            }

            _ => app.report_status(FeedbackKind::Info, "已取消".into()),
        }
    }
}
