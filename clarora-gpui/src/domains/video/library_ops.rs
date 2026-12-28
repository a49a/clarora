//! Video link/batch import, collection groups, favorite removal, and auth prompts.
use super::*;

impl AppView {
    /// Follow group renames recorded while an import task was in flight and
    /// fall back to the ungrouped bucket if the target was deleted.
    pub(crate) fn resolve_import_group(&self, group: &str) -> String {
        if self.video.import_active
            && let Some(draft) = &self.video.import_draft
        {
            return if draft.group.is_empty() {
                String::new()
            } else {
                draft.group.clone()
            };
        }
        let mut current = group.to_owned();
        let mut seen = std::collections::BTreeSet::new();
        while seen.insert(current.clone()) {
            let Some(next) = self.video.group_aliases.get(&current) else {
                break;
            };
            current.clone_from(next);
        }
        if !current.is_empty() && self.video.collection.has_group(&current) {
            current
        } else {
            String::new()
        }
    }

    pub(crate) fn begin_video_link_import(
        &mut self,
        link: &str,
        parts_only: bool,
        group: String,
        selected_part: Option<usize>,
    ) -> Result<()> {
        ensure!(self.page == "video", "请先进入视频学习");
        ensure!(
            !self.tasks.foreground.is_running(),
            "请完成或取消当前任务后再导入视频"
        );
        ensure!(
            !link.trim().is_empty(),
            "请先粘贴视频链接或输入 BV / av 编号"
        );
        let parsed = process::normalize_video_link(link)?;
        if selected_part.is_some() && !matches!(parsed, process::VideoLink::Bilibili(_)) {
            anyhow::bail!("该来源没有可选分P，请直接下载");
        }
        let normalized = match &parsed {
            process::VideoLink::External(_, url) | process::VideoLink::Bilibili(url) => {
                Some(url.clone())
            }
        };
        self.video.import_draft = Some(app_state::VideoImportDraft {
            raw: link.to_owned(),
            normalized,
            part: selected_part,
            group: group.clone(),
        });
        self.video.import_recovery = None;
        self.video.import_active = true;
        match parsed {
            process::VideoLink::External(source, url) => {
                ensure!(!parts_only, "{} 视频请点击「下载并导入」", source.label());
                self.begin_external_download(
                    source,
                    url,
                    if source == process::VideoSource::YouTube {
                        self.video.youtube_browser
                    } else {
                        None
                    },
                    self.media.session.revision(),
                    group,
                );
            }
            process::VideoLink::Bilibili(url) => {
                let origin = self.media.session.revision();
                let previous = self.video.series.clone();
                let downloads = self.tasks.downloads.clone();
                let (scope, label) = if parts_only {
                    (TaskScope::Material, "正在读取 bilibili 分P列表…")
                } else {
                    (TaskScope::Application, "正在识别分P并导入所选集…")
                };
                self.begin_scoped(scope, label, move |lib, cancel, _| {
                    let mut series = bilibili::fetch(&url, &cancel)?;
                    if let Some(previous) = previous.filter(|p| p.base == series.base) {
                        for part in &mut series.parts {
                            part.path = previous
                                .parts
                                .iter()
                                .find(|p| p.number == part.number)
                                .and_then(|p| p.path.clone());
                        }
                        if parts_only {
                            series.current = previous.current.filter(|i| *i < series.parts.len());
                        }
                    }
                    if parts_only {
                        return Ok(Outcome::Parts(series));
                    }
                    if let Some(index) = selected_part {
                        ensure!(index < series.parts.len(), "所选分P不存在，请重新读取选集");
                        series.requested = index;
                    }
                    let index = series.requested;
                    let target = match video_library::Collection::load(&lib) {
                        Ok(videos) => {
                            let favorite = videos
                                .items
                                .iter()
                                .find(|video| {
                                    video
                                        .series
                                        .as_ref()
                                        .is_some_and(|candidate| candidate.base == series.base)
                                })
                                .map(|video| video.id.clone());
                            match favorite {
                                Some(favorite) => {
                                    let part = clarora_gpui::video_model::PartKey::BilibiliPart(
                                        series.parts.get(index).context("分P不存在")?.number,
                                    );
                                    let slot = series
                                        .parts
                                        .get(index)
                                        .and_then(|part| part.path.clone())
                                        .or_else(|| {
                                            series.url(index).ok().and_then(|_url| {
                                                clarora_gpui::video_source::Origin::from_bilibili_series(&series, index)
                                                    .ok()
                                                    .and_then(|origin| origin.restore_path(&lib).ok())
                                            })
                                        })
                                        .context("无法确定分P下载槽位")?;
                                    Some(
                                        clarora_gpui::video_model::ensure_target_slot(
                                            &lib, &favorite, &part, &slot,
                                        )
                                        .map_err(anyhow::Error::msg)?,
                                    )
                                }
                                None => None,
                            }
                        }
                        Err(_) => None,
                    };
                    let path = downloads.obtain(&lib, &series, index, &cancel)?;
                    Ok(Outcome::PartVideo {
                        series,
                        index,
                        path,
                        target,
                        origin,
                        from_end: false,
                        resume: false,
                        group,
                    })
                });
            }
        }
        if !self.tasks.foreground.is_running() {
            self.video.import_active = false;
            anyhow::bail!("{}", self.status);
        }
        Ok(())
    }

    /// Import several pasted links in one task. Each link uses its own
    /// bilibili `?p=` part; the single-link dialog keeps the explicit part
    /// picker. Successful downloads are kept even if another link fails.
    pub(crate) fn begin_video_links_import(
        &mut self,
        links: &[String],
        group: String,
    ) -> Result<()> {
        ensure!(self.page == "video", "请先进入视频学习");
        ensure!(
            !self.tasks.foreground.is_running(),
            "请完成或取消当前任务后再导入视频"
        );
        ensure!(!links.is_empty(), "请先粘贴至少一个视频链接");
        ensure!(links.len() <= 50, "一次最多导入 50 个视频链接");
        let mut seen = std::collections::BTreeSet::new();
        let mut raw = Vec::new();
        let mut normalized = Vec::new();
        for link in links {
            let parsed = process::normalize_video_link(link)
                .with_context(|| format!("视频链接无效：{}", link.trim()))?;
            let url = match parsed {
                process::VideoLink::External(_, url) | process::VideoLink::Bilibili(url) => url,
            };
            if seen.insert(url.clone()) {
                raw.push(link.trim().to_owned());
                normalized.push(url);
            }
        }
        ensure!(!raw.is_empty(), "没有可导入的视频链接");
        self.video.import_draft = Some(app_state::VideoImportDraft {
            raw: raw.join("\n"),
            normalized: normalized.first().cloned(),
            part: None,
            group: group.clone(),
        });
        self.video.import_recovery = None;
        self.video.import_active = true;
        let downloads = self.tasks.downloads.clone();
        let browser = self.video.youtube_browser;
        let origin = self.media.session.revision();
        let count = raw.len();
        self.begin_scoped(
            TaskScope::Application,
            &format!("正在导入 {count} 个视频…"),
            move |lib, cancel, report| {
                let mut videos = Vec::new();
                let mut failed = Vec::new();
                for link in &raw {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = report.send(TaskUpdate::VideoDownloadProgress(None));
                    let result = (|| -> Result<video_jobs::DownloadedVideo> {
                        match process::resolve_video_link(link, &cancel)? {
                            process::VideoLink::External(source, url) => {
                                let (path, used_credentials) =
                                    process::download_external_with_progress(
                                        source,
                                        &lib.root,
                                        &url,
                                        if source == process::VideoSource::YouTube {
                                            browser
                                        } else {
                                            None
                                        },
                                        &cancel,
                                        crate::task_controller::video_download_reporter(&report),
                                    )?;
                                let origin =
                                    clarora_gpui::video_source::Origin::from_link_for_path(
                                        &process::VideoLink::External(source, url),
                                        &path,
                                        used_credentials,
                                    )
                                    .ok();
                                if let Some(origin) = &origin {
                                    clarora_gpui::video_source::stamp_path(&path, origin);
                                }
                                Ok(video_jobs::DownloadedVideo {
                                    path,
                                    series: None,
                                    origin,
                                })
                            }
                            process::VideoLink::Bilibili(url) => {
                                let mut series = bilibili::fetch(&url, &cancel)?;
                                let index = series.requested;
                                let path = downloads.obtain(&lib, &series, index, &cancel)?;
                                series.parts[index].path = Some(path.clone());
                                let origin =
                                    clarora_gpui::video_source::Origin::from_bilibili_series(
                                        &series, index,
                                    )
                                    .ok();
                                Ok(video_jobs::DownloadedVideo {
                                    path,
                                    series: Some(series),
                                    origin,
                                })
                            }
                        }
                    })();
                    match result {
                        Ok(video) => videos.push(video),
                        Err(_) if cancel.load(Ordering::SeqCst) => break,
                        Err(error) => failed.push((link.clone(), format!("{error:#}"))),
                    }
                }
                Ok(Outcome::VideoBatch {
                    pending: raw.into_iter().skip(videos.len() + failed.len()).collect(),
                    videos,
                    failed,
                    group,
                    origin,
                })
            },
        );
        if !self.tasks.foreground.is_running() {
            self.video.import_active = false;
            anyhow::bail!("{}", self.status);
        }
        Ok(())
    }

    pub(super) fn begin_external_download(
        &mut self,
        source: process::VideoSource,
        url: String,
        browser: Option<process::YoutubeBrowser>,
        origin_revision: u64,
        group: String,
    ) {
        let started = self.begin_scoped(
            TaskScope::Application,
            &format!("正在下载 {} 视频…", source.label()),
            move |lib, cancel, report| {
                let (source, url) = match process::resolve_video_link(&url, &cancel)? {
                    process::VideoLink::External(source, url) => (source, url),
                    process::VideoLink::Bilibili(_) => {
                        anyhow::bail!("视频来源在下载前发生了变化")
                    }
                };
                match process::download_external_with_progress(
                    source,
                    &lib.root,
                    &url,
                    browser,
                    &cancel,
                    crate::task_controller::video_download_reporter(&report),
                ) {
                    Ok((path, used_credentials)) => {
                        let video_origin = clarora_gpui::video_source::Origin::from_link_for_path(
                            &process::VideoLink::External(source, url),
                            &path,
                            used_credentials,
                        )
                        .ok();
                        if let Some(origin) = &video_origin {
                            clarora_gpui::video_source::stamp_path(&path, origin);
                        }
                        Ok(Outcome::VideoDownloaded(
                            path,
                            video_origin,
                            origin_revision,
                            group,
                            source,
                        ))
                    }
                    Err(error)
                        if source == process::VideoSource::YouTube
                            && process::should_prompt_video_auth(browser, &error) =>
                    {
                        Ok(Outcome::VideoAuthRequired(
                            url,
                            origin_revision,
                            group,
                            source,
                        ))
                    }
                    Err(error) => Err(error),
                }
            },
        );
        if started {
            self.video.import_active = true;
        }
    }
    pub(super) fn open_video_group_dialog(
        &mut self,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = self.ui_lang;
        let title = if group.is_some() {
            ui.text("重命名视频分组", "Cambiar nombre del grupo de vídeos")
        } else {
            ui.text("新建视频分组", "Nuevo grupo de vídeos")
        };
        let current = group.clone().unwrap_or_default();
        self.set(crate::InputKey::VideoGroupName, current, window, cx);
        let input = self.inputs[crate::InputKey::VideoGroupName].clone();
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, _cx| {
            let view = view.clone();
            let group = group.clone();
            let input = input.clone();
            let ok_input = input.clone();
            let ok_view = view.clone();
            let ok_group = group.clone();
            dialog
                .title(title)
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(440.)))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text(ui.text("取消", "Cancelar"))
                        .ok_text(ui.text("保存", "Guardar")),
                )
                .child(div().w_full().child(Input::new(&input)))
                .on_ok(move |_, _, cx| {
                    let name = ok_input.read(cx).value().to_string();
                    ok_view
                        .update(cx, |this, cx| {
                            let result = if let Some(group) = &ok_group {
                                this.rename_video_group(group, &name)
                            } else {
                                this.create_video_group(&name)
                            };
                            match result {
                                Ok(()) => {
                                    cx.notify();
                                    true
                                }
                                Err(error) => {
                                    this.report_status(
                                        FeedbackKind::Error,
                                        format!("保存视频分组失败：{error:#}"),
                                    );
                                    cx.notify();
                                    false
                                }
                            }
                        })
                        .unwrap_or(true)
                })
        });
        self.inputs[crate::InputKey::VideoGroupName]
            .update(cx, |input, cx| input.focus(window, cx));
    }
    fn create_video_group(&mut self, name: &str) -> Result<()> {
        let mut collection = video_library::Collection::load(&self.lib)?;
        let group = collection.create_group(name)?;
        collection.save(&self.lib)?;
        self.video.collection = collection;
        self.video.group = group.clone();
        self.video.group_aliases.remove(&group);
        self.lib.set_setting("video_group_filter", &group)?;
        self.report_status(FeedbackKind::Info, format!("已创建视频分组“{group}”"));
        Ok(())
    }
    pub(crate) fn rename_video_group(&mut self, old: &str, name: &str) -> Result<()> {
        let mut collection = video_library::Collection::load(&self.lib)?;
        let new = collection.rename_group(old, name)?;
        collection.save(&self.lib)?;
        self.video.collection = collection;
        if old != new {
            self.video.group_aliases.insert(old.to_owned(), new.clone());
            for draft in [
                self.video.import_draft.as_mut(),
                self.video.import_recovery.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                if draft.group == old {
                    draft.group = new.clone();
                }
            }
        }
        if self.video.group == old {
            self.video.group = new.clone();
            self.lib.set_setting("video_group_filter", &new)?;
        }
        self.report_status(FeedbackKind::Info, format!("已重命名为“{new}”"));
        Ok(())
    }
    pub(crate) fn delete_video_group(&mut self, group: &str) -> Result<()> {
        let (moved, _) = self.delete_video_group_records(group, false)?;
        self.report_status(
            FeedbackKind::Info,
            format!("已删除视频分组；{moved} 个视频变为未分组"),
        );
        Ok(())
    }

    pub(crate) fn delete_video_group_and_videos(
        &mut self,
        group: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (_, removed) = self.delete_video_group_records(group, true)?;
        let active = self
            .video
            .path
            .as_ref()
            .is_some_and(|path| removed.iter().any(|video| video.contains(path)));
        self.clear_removed_video_playback(&removed, window, cx)?;
        if active {
            self.video.tab = 3;
        }
        self.report_status(
            FeedbackKind::Info,
            format!(
                "已删除视频分组和 {} 个视频收藏；视频和字幕文件保留",
                removed.len()
            ),
        );
        Ok(())
    }

    fn delete_video_group_records(
        &mut self,
        group: &str,
        delete_videos: bool,
    ) -> Result<(usize, Vec<video_library::Video>)> {
        let mut collection = video_library::Collection::load(&self.lib)?;
        let removed = if delete_videos {
            collection
                .items
                .iter()
                .filter(|video| video.group == group)
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        for video in &removed {
            if let Some(job) = self
                .tasks
                .video_job
                .as_ref()
                .filter(|job| job.source_id == video.id)
            {
                job.cancel.store(true, Ordering::SeqCst);
            }
            collection.remove(&video.id)?;
        }
        let moved = collection.remove_group(group)?;
        collection.save(&self.lib)?;
        self.video.collection = collection;
        self.card_notes.loaded_target = None;
        self.video
            .group_aliases
            .insert(group.to_owned(), String::new());
        for draft in [
            self.video.import_draft.as_mut(),
            self.video.import_recovery.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            if draft.group == group {
                draft.group.clear();
            }
        }
        if self.video.group == group {
            self.video.group.clear();
            self.lib.set_setting("video_group_filter", "")?;
        }
        Ok((moved, removed))
    }

    pub(crate) fn remove_video_favorite(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let mut videos = video_library::Collection::load(&self.lib)?;
        if let Some(job) = self.tasks.video_job.as_ref().filter(|j| j.source_id == key) {
            job.cancel.store(true, Ordering::SeqCst);
        }
        let video = videos.remove(key)?;
        if self
            .video
            .path
            .as_deref()
            .is_some_and(|path| video.contains(path))
        {
            self.save_video_progress();
        }
        videos.save(&self.lib)?;
        self.video.collection = videos;
        self.clear_removed_video_playback(std::slice::from_ref(&video), window, cx)?;
        // A linked card whose video left the library now keeps its own notes.
        self.card_notes.loaded_target = None;
        self.video.tab = 3;
        Ok(())
    }

    fn clear_removed_video_playback(
        &mut self,
        removed: &[video_library::Video],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(path) = self.video.path.as_ref() else {
            return Ok(());
        };
        if !removed.iter().any(|video| video.contains(path)) {
            return Ok(());
        }
        self.leave_video_fullscreen(window, cx);
        if self.media.session.is_video() || self.media.session.path.is_none() {
            self.clear_video_sentence_repeat();
            self.media.player.command(["stop"]);
            self.media.snapshot = Playback::default();
            self.media.release();
            self.media.session.loop_a = None;
            self.media.session.loop_b = None;
            self.media.session.mode = PlaybackMode::Normal;
            self.media.session.end_handled = true;
        }
        self.video.path = None;
        self.video.series = None;
        self.video.set_cues(vec![]);
        self.refresh_video_annotations();
        self.refresh_saved_ranges();
        self.video.active = None;
        self.video.material = None;
        self.video.material_error.clear();
        self.output.clear();
        self.chat.reasoning.clear();
        self.lib.set_setting("bilibili_series", "")?;
        self.lib.set_setting("last_video_position", "")?;
        Ok(())
    }

    pub(super) fn confirm_video_group_delete(
        &mut self,
        group: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = self.ui_lang;
        let count = self.video.collection.group_count(&group);
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            let view = view.clone();
            let group = group.clone();
            let dialog = dialog
                .title(ui.text("删除这个视频分组？", "¿Eliminar el grupo de vídeos?"))
                .w((window.viewport_size().width - px(32.)).min(px(480.)))
                .margin_top(((window.viewport_size().height - px(280.)) / 2.).max(px(16.)))
                .child(div().text_sm().child(format!("{} {group}", ui.text("分组：", "Grupo:"))));
            if count == 0 {
                let confirm = view.clone();
                return dialog
                    .confirm()
                    .button_props(
                        DialogButtonProps::default()
                            .cancel_text(ui.text("取消", "Cancelar"))
                            .ok_text(ui.text("删除分组", "Eliminar grupo"))
                            .ok_variant(ButtonVariant::Danger),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("这个分组没有视频，删除后不会影响其他内容。", "El grupo está vacío. Puedes eliminarlo sin afectar al resto de la biblioteca.")),
                    )
                    .on_ok(move |_, _, cx| {
                        confirm
                            .update(cx, |this, cx| match this.delete_video_group(&group) {
                                Ok(()) => {
                                    cx.notify();
                                    true
                                }
                                Err(error) => {
                                    this.report_status(
                                        FeedbackKind::Error,
                                        format!("删除视频分组失败：{error:#}"),
                                    );
                                    cx.notify();
                                    false
                                }
                            })
                            .unwrap_or(true)
                    });
            }
            let keep_view = view.clone();
            let all_view = view.clone();
            let keep_group = group.clone();
            let all_group = group.clone();
            dialog
                .close_button(false)
                .on_cancel(|_, _, _| true)
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "组内 {count} 个视频可以只移出分组，也可以连同收藏一起移除；两种方式都会保留视频和字幕文件。"
                        )),
                )
                .footer(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .children(vec![
                            Button::new("video-group-delete-cancel")
                                .label(ui.text("取消", "Cancelar"))
                                .on_click(|_, window, cx| window.close_dialog(cx))
                                .into_any_element(),
                            Button::new("video-group-delete-keep")
                                .label(ui.text("仅删除分组", "Eliminar solo el grupo"))
                                .on_click({
                                    let view = keep_view.clone();
                                    let group = keep_group.clone();
                                    move |_, window, cx| {
                                        let close = view
                                            .update(cx, |this, cx| {
                                                match this.delete_video_group(&group) {
                                                    Ok(()) => {
                                                        cx.notify();
                                                        true
                                                    }
                                                    Err(error) => {
                                                        this.report_status(
                                                            FeedbackKind::Error,
                                                            format!("删除视频分组失败：{error:#}"),
                                                        );
                                                        cx.notify();
                                                        false
                                                    }
                                                }
                                            })
                                            .unwrap_or(true);
                                        if close {
                                            window.close_dialog(cx);
                                        }
                                    }
                                })
                                .into_any_element(),
                            Button::new("video-group-delete-all")
                                .label(format!("删除分组和 {count} 个视频"))
                                .danger()
                                .on_click({
                                    let view = all_view.clone();
                                    let group = all_group.clone();
                                    move |_, window, cx| {
                                        let close = view
                                            .update(cx, |this, cx| {
                                                match this
                                                    .delete_video_group_and_videos(&group, window, cx)
                                                {
                                                    Ok(()) => {
                                                        cx.notify();
                                                        true
                                                    }
                                                    Err(error) => {
                                                        this.report_status(
                                                            FeedbackKind::Error,
                                                            format!(
                                                                "删除视频分组和视频失败：{error:#}"
                                                            ),
                                                        );
                                                        cx.notify();
                                                        false
                                                    }
                                                }
                                            })
                                            .unwrap_or(true);
                                        if close {
                                            window.close_dialog(cx);
                                        }
                                    }
                                })
                                .into_any_element(),
                        ]),
                )
        });
    }

    pub(super) fn show_video_auth(
        &mut self,
        url: String,
        origin: u64,
        group: String,
        source: process::VideoSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            let mut browsers = div().flex().flex_wrap().gap_2();
            for browser in process::YOUTUBE_BROWSERS {
                let weak = view.clone();
                let retry_url = url.clone();
                let retry_group = group.clone();
                let browser = *browser;
                let button =
                    Button::new(SharedString::from(format!("video-auth-{}", browser.id())));
                let button = if cfg!(windows) && browser == process::YoutubeBrowser::Firefox {
                    button.label("Firefox（推荐）").primary()
                } else {
                    button.label(browser.label()).outline()
                };
                browsers = browsers.child(button.on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                let _ =
                                    this.lib.set_setting("youtube_cookie_browser", browser.id());
                                this.video.youtube_browser = Some(browser);
                                let group = this.resolve_import_group(&retry_group);
                                this.begin_external_download(
                                    source,
                                    retry_url.clone(),
                                    Some(browser),
                                    origin,
                                    group,
                                );
                                cx.notify();
                            });
                            window.close_dialog(cx);
                        }),
                );
            }
            let instructions = if cfg!(windows) {
                format!(
                    "推荐在 Firefox 普通窗口打开 {} 并登录。也可以选择已登录的其他浏览器，部分 Chrome、Edge 等浏览器的 Cookie 可能受加密保护而无法读取。",
                    source.label()
                )
            } else {
                format!(
                    "请先在浏览器中打开 {} 并登录或刷新页面，再选择该浏览器重试。",
                    source.label()
                )
            };
            dialog
                .title(format!("{} 需要浏览器验证", source.label()))
                .w((window.viewport_size().width - px(32.)).min(px(520.)))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text("关闭")
                        .ok_variant(ButtonVariant::Secondary),
                )
                .child(div().text_sm().child(instructions))
                .child(browsers)
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                    "Cookie 由本机 yt-dlp 使用。应用会记住浏览器，你可在「导入视频」弹窗中清除。",
                ))
        });
    }
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
