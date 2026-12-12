use super::*;
fn model_language_compatible(current: &str, candidate: &str) -> bool {
    if current == "auto" {
        candidate == "auto"
    } else {
        candidate == "auto" || candidate == current
    }
}

fn local_model_rank(id: &str) -> u8 {
    match id {
        "tiny.en" => 1,
        "base" | "base.en" => 2,
        "small" | "small.en" => 3,
        "medium.en" | "sense-voice" => 4,
        "large-v3-turbo" => 5,
        _ => 0,
    }
}

impl AppView {
    /// Human-readable model used by the next subtitle transcription task.
    pub(super) fn transcription_model_label(&self, model: Option<&str>) -> String {
        if let Some(id) = model {
            return clarora_gpui::ai::local_model(id)
                .map(|model| format!("本机 · {}", model.name))
                .unwrap_or_else(|| format!("本机 · {id}"));
        }
        let config = self
            .data
            .saved_ai
            .clone()
            .or_else(|| clarora_gpui::ai::load_config(&self.lib).ok())
            .unwrap_or_default();
        if config.engine.is_empty() || config.engine == "local" {
            let id = if config.local_model.trim().is_empty() {
                "base.en"
            } else {
                config.local_model.trim()
            };
            clarora_gpui::ai::local_model(id)
                .map(|model| format!("本机 · {}", model.name))
                .unwrap_or_else(|| format!("本机 · {id}"))
        } else {
            let id = if !config.asr_model.trim().is_empty() {
                config.asr_model.trim()
            } else {
                config.model.trim()
            };
            if id.is_empty() {
                "远端转写 API".into()
            } else {
                format!("远端 · {id}")
            }
        }
    }

    pub(super) fn stronger_local_model(
        &self,
    ) -> Option<(&'static clarora_gpui::ai::LocalModel, String)> {
        // Render from the last loaded snapshot; starting the job rechecks the
        // model file. Never change an auto-language transcript to English-only.
        let config = self.data.saved_ai.as_ref()?;
        if config.engine != "local" {
            // A local model override would silently replace a remote ASR service.
            return None;
        }
        let current = config.local_model.clone();
        let current_language = clarora_gpui::ai::local_model(&current)
            .map(|model| model.language)
            .unwrap_or("auto");
        let current_rank = local_model_rank(&current);
        clarora_gpui::ai::LOCAL_MODELS
            .iter()
            .filter(|model| {
                self.data.asr_models.contains(model.id)
                    && model_language_compatible(current_language, model.language)
                    && local_model_rank(model.id) > current_rank
            })
            .max_by_key(|model| local_model_rank(model.id))
            .map(|model| (model, current))
    }

    fn video_source_for_path(&self, path: &std::path::Path) -> Option<&video_library::Video> {
        let selected = self.video.collection.selected.as_deref();
        self.video
            .collection
            .items
            .iter()
            .find(|video| Some(video.id.as_str()) == selected && video.contains(path))
            .or_else(|| {
                self.video
                    .collection
                    .items
                    .iter()
                    .find(|video| video.contains(path))
            })
    }

    pub(super) fn begin_background_subtitles_stronger(&mut self, model: &str) -> Result<()> {
        ensure!(
            self.tasks.video_job.is_none(),
            "已有后台视频字幕任务，可先取消或等待完成"
        );
        ensure!(
            !(self.tasks.foreground.is_running() && self.tasks.chat_request.is_none()),
            "请先完成当前前台任务"
        );
        ensure!(self.page == "video", "请先进入视频学习");
        let path = self.video.path.clone().context("请先选择视频")?;
        let source = self.video_source_for_path(&path).context("请先导入视频")?;
        let model_label = self.transcription_model_label(Some(model));
        let title = format!("用 {model_label} 重新生成字幕 · {}", source.title);
        let mut plan = video_jobs::Plan::current(source.id.clone(), path)
            .with_targets(&self.lib, &source.id)?;
        plan.skip_existing = false;
        plan.model = Some(model.into());
        self.video.repeat_resume = self.video.sentence_repeat.map(Some);
        self.tasks.video_error.clear();
        self.tasks.video_notice = Some(
            TaskNotice::new(
                &title,
                "会覆盖当前英文字幕和已有中文译文；可继续切换页面，任务在后台进行。",
            )
            .with_model(model_label),
        );
        self.tasks.video_job = Some(video_jobs::Job::start(
            self.lib.clone(),
            plan,
            self.tasks.downloads.clone(),
        ));
        Ok(())
    }

    pub(super) fn begin_background_subtitles(&mut self, all: bool) -> Result<()> {
        ensure!(
            self.tasks.video_job.is_none(),
            "已有后台视频字幕任务，可先取消或等待完成"
        );
        ensure!(
            !(self.tasks.foreground.is_running() && self.tasks.chat_request.is_none()),
            "请先完成当前前台任务"
        );
        ensure!(self.page == "video", "请先进入视频学习");
        let path = self.video.path.clone().context("请先选择视频")?;
        let source = self.video_source_for_path(&path).context("请先导入视频")?;
        let source_id = source.id.clone();
        let source_title = source.title.clone();
        let stored = source.series.clone();
        let (plan, title) = if all {
            let stored = stored.context("当前视频没有分P选集")?;
            let series = self
                .video
                .series
                .as_ref()
                .filter(|s| s.base == stored.base)
                .unwrap_or(&stored)
                .clone();
            let title = format!("生成全部 {} P 字幕 · {}", series.parts.len(), source_title);
            (video_jobs::Plan::all(source_id.clone(), series), title)
        } else {
            (
                video_jobs::Plan::current(source_id.clone(), path),
                "生成当前视频字幕".into(),
            )
        };
        self.video.repeat_resume = self.video.sentence_repeat.map(Some);
        self.tasks.video_error.clear();
        let plan = plan.with_targets(&self.lib, &source_id)?;
        self.tasks.video_notice = Some(
            TaskNotice::new(&title, "后台队列已开始，可继续切换分P和播放")
                .with_model(self.transcription_model_label(None)),
        );
        self.tasks.video_job = Some(video_jobs::Job::start(
            self.lib.clone(),
            plan,
            self.tasks.downloads.clone(),
        ));
        Ok(())
    }
    pub(super) fn begin_background_translation_all(&mut self) -> Result<()> {
        ensure!(
            self.tasks.video_job.is_none(),
            "已有后台视频字幕任务，可先取消或等待完成"
        );
        ensure!(
            !(self.tasks.foreground.is_running() && self.tasks.chat_request.is_none()),
            "请先完成当前前台任务"
        );
        ensure!(self.page == "video", "请先进入视频学习");
        let path = self.video.path.clone().context("请先选择视频")?;
        let source = self.video_source_for_path(&path).context("请先导入视频")?;
        let source_id = source.id.clone();
        let source_title = source.title.clone();
        let stored = source.series.clone().context("当前视频没有分P选集")?;
        let series = self
            .video
            .series
            .as_ref()
            .filter(|s| s.base == stored.base)
            .unwrap_or(&stored)
            .clone();
        let count = series.parts.len();
        let plan = video_jobs::Plan::translate_all(source_id.clone(), series)
            .with_targets(&self.lib, &source_id)?;
        let job = video_jobs::Job::start(self.lib.clone(), plan, self.tasks.downloads.clone());
        let translation_label = self.ui_lang.translation_name(job.translation_target);
        let (title, detail) = match self.ui_lang {
            UiLang::Zh => (
                format!("全部 {count} P 翻译{translation_label} · {source_title}"),
                format!(
                    "已有{translation_label}字幕的P会跳过；缺少英文字幕的P会自动先生成英文再翻译。"
                ),
            ),
            UiLang::Es => (
                format!("Traducir las {count} partes al {translation_label} · {source_title}"),
                format!(
                    "Se omitirán las partes con subtítulos en {translation_label}. Si faltan subtítulos en inglés, se generarán automáticamente antes de traducir."
                ),
            ),
        };
        self.tasks.video_error.clear();
        self.tasks.video_notice = Some(TaskNotice::new(&title, &detail));
        self.tasks.video_job = Some(job);
        Ok(())
    }
    pub(super) fn poll_background_subtitles(&mut self) -> bool {
        let Some(job) = &self.tasks.video_job else {
            return false;
        };
        let translation_target = job.translation_target;
        let cancelling = job.cancel.load(Ordering::SeqCst);
        let mut events = vec![];
        let disconnected = loop {
            match job.events.try_recv() {
                Ok(event) => events.push(event),
                Err(mpsc::TryRecvError::Empty) => break false,
                Err(mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        let mut changed = !events.is_empty();
        if let Some(n) = &mut self.tasks.video_notice {
            if cancelling && n.state == TaskState::Running {
                n.state = TaskState::Cancelling;
                n.detail = "正在停止后台字幕队列，已完成的字幕会保留".into();
                changed = true;
            }
            if n.active() && n.elapsed != n.started.elapsed().as_secs() {
                n.elapsed = n.started.elapsed().as_secs();
                changed = true;
            }
        }
        for event in events {
            match event {
                video_jobs::Event::Progress(detail) => {
                    if let Some(n) = self
                        .tasks
                        .video_notice
                        .as_mut()
                        .filter(|n| n.state == TaskState::Running)
                    {
                        n.detail = detail;
                    }
                }
                video_jobs::Event::Downloaded {
                    source_id,
                    index,
                    path,
                    target,
                } => {
                    let saved = (|| -> Result<()> {
                        if let Some(target) = &target
                            && !clarora_gpui::video_model::install_download(
                                &self.lib, target, &path,
                            )?
                        {
                            anyhow::bail!("TASK_STALE：下载目标已变化");
                        }
                        let mut videos = video_library::Collection::load(&self.lib)?;
                        let Some(base) = videos.cache_part(&source_id, index, &path)? else {
                            return Ok(());
                        };
                        videos.save(&self.lib)?;
                        self.video.collection = videos;
                        if let Some(active) = self.video.series.as_mut().filter(|s| s.base == base)
                        {
                            if let Some(part) = active.parts.get_mut(index) {
                                part.path = Some(path);
                            }
                            active.save(&self.lib)?;
                        }
                        Ok(())
                    })();
                    if let Err(e) = saved {
                        self.tasks.video_error = format!("保存分P下载记录失败：{e:#}");
                    }
                }
                video_jobs::Event::Ready {
                    source_id,
                    path,
                    subtitle,
                    cues,
                    target,
                } => {
                    if let Some(target) = &target
                        && (!clarora_gpui::video_model::target_is_current(&self.lib, target)
                            || target.favorite_id
                                != clarora_gpui::video_model::favorite_uuid(&source_id)
                            || self
                                .video
                                .collection
                                .selected
                                .as_deref()
                                .is_some_and(|selected| selected != source_id))
                    {
                        self.report_status(
                            FeedbackKind::Info,
                            "TASK_STALE：字幕结果对应的目标或当前收藏已变化".into(),
                        );
                        continue;
                    }
                    if self.page == "video"
                        && self.media.session.is_video()
                        && self.video.path.as_ref() == Some(&path)
                        && self.media.session.path.as_ref() == Some(&path)
                        && (source_id.is_empty()
                            || self
                                .video
                                .collection
                                .items
                                .iter()
                                .any(|v| v.id == source_id))
                    {
                        self.video.set_cues(cues);
                        self.video.active = None;
                        self.video.caption_source = VideoCaptionSource::Transcript;
                        self.video.material = None;
                        self.video.material_error.clear();
                        self.media
                            .player
                            .command(["sub-add".into(), subtitle, "select".into()]);
                        let paused = self.video_playback_paused();
                        if let Some(total) = self.video.repeat_resume.take() {
                            let index = video_subtitles::active(
                                &self.video.cues,
                                self.media.snapshot.position,
                            )
                            .or_else(|| {
                                self.video
                                    .cues
                                    .iter()
                                    .position(|cue| cue.start > self.media.snapshot.position)
                            });
                            if let Err(error) = self.start_video_sentence_repeat(index, total) {
                                self.report_status(
                                    FeedbackKind::Error,
                                    format!("字幕已生成，但恢复逐句重复失败：{error:#}"),
                                );
                            } else if paused {
                                self.media.player.set("pause", "yes");
                            }
                        }
                        self.refresh_saved_ranges();
                        self.refresh();
                    }
                }
                video_jobs::Event::Finished(report) => {
                    if let Some(n) = &mut self.tasks.video_notice {
                        n.elapsed = n.started.elapsed().as_secs();
                        n.state = if report.cancelled {
                            TaskState::Cancelled
                        } else if !report.failed.is_empty() || !self.tasks.video_error.is_empty() {
                            TaskState::Failed
                        } else {
                            TaskState::Succeeded
                        };
                        n.detail = if report.mode == video_jobs::Mode::Chinese {
                            let language = self.ui_lang.translation_name(translation_target);
                            let (total, translated, generated, skipped, failed) = (
                                report.total,
                                report.translated,
                                report.generated,
                                report.skipped,
                                report.failed.len(),
                            );
                            match self.ui_lang {
                                UiLang::Zh if generated > 0 => format!(
                                    "共 {total} P · 已翻译 {translated} · 自动生成英文 {generated} · 已有{language}字幕跳过 {skipped} · 失败 {failed}。已完成结果已保存。"
                                ),
                                UiLang::Zh => format!(
                                    "共 {total} P · 已翻译 {translated} · 已有{language}字幕跳过 {skipped} · 失败 {failed}。已完成结果已保存。"
                                ),
                                UiLang::Es if generated > 0 => format!(
                                    "{total} partes · Traducidas {translated} · Inglés generado {generated} · Omitidas {skipped} por tener subtítulos en {language} · Fallidas {failed}. Se guardaron los resultados completados."
                                ),
                                UiLang::Es => format!(
                                    "{total} partes · Traducidas {translated} · Omitidas {skipped} por tener subtítulos en {language} · Fallidas {failed}. Se guardaron las traducciones completadas."
                                ),
                            }
                        } else {
                            format!(
                                "共 {} 项 · 已生成 {} · 已有字幕跳过 {} · 失败 {}。已完成字幕已保存，可再次生成以处理未完成的P。",
                                report.total,
                                report.generated,
                                report.skipped,
                                report.failed.len()
                            )
                        };
                        for (label, error) in report.failed {
                            n.detail.push_str(&format!("\n{label}：{error}"));
                        }
                        if !self.tasks.video_error.is_empty() {
                            n.detail.push_str(&format!("\n{}", self.tasks.video_error));
                        }
                    }
                    self.video.repeat_resume = None;
                    self.tasks.video_job = None;
                }
            }
        }
        if disconnected && self.tasks.video_job.is_some() {
            self.tasks.video_job = None;
            if let Some(n) = &mut self.tasks.video_notice {
                n.state = TaskState::Failed;
                n.detail = "后台字幕任务意外结束，已保存的字幕保留，请重试".into();
            }
            changed = true;
        }
        changed
    }
}
