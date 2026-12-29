use super::*;
impl AppView {
    pub(super) fn select_source_only(
        &mut self,
        key: &str,
        play: bool,
        from_start: bool,
    ) -> Result<bool> {
        let mut videos = video_library::Collection::load(&self.lib)?;
        let video = videos
            .items
            .iter()
            .find(|v| v.id == key)
            .context("该视频已移出收藏")?
            .clone();
        let trusted_playable = video.playable_path().filter(|path| {
            video.keep_local
                || video.origin.as_ref().is_none_or(|origin| {
                    clarora_gpui::video_source::verify_media(path, origin)
                        == clarora_gpui::video_source::MediaEvidence::Verified
                })
        });
        if trusted_playable.is_some() || !video.can_download() {
            return Ok(false);
        }
        if video.series.is_none() {
            if !play {
                return Ok(false);
            }
            let origin = video.origin.clone().context("视频来源缺失")?;
            self.save_media_position();
            self.save_video_progress();
            videos.selected = Some(key.into());
            videos.save(&self.lib)?;
            self.reset_video_sentence_request();
            self.media.player.command(["stop"]);
            self.media.release();
            self.video.section = crate::app_state::VideoSection::Study;
            self.video.path = Some(video.path.clone());
            match video_subtitles::load(&self.lib, &video.path) {
                Ok(cues) => self.video.set_cues(cues),
                Err(_) => {
                    // Do not keep the previous video's subtitle lines visible.
                    self.video.set_cues(vec![]);
                    self.video.material = None;
                    self.video.material_error.clear();
                }
            }
            self.video.active = None;
            self.video.caption_source = VideoCaptionSource::Hidden;
            self.video.material = None;
            self.video.material_error.clear();
            self.video.series = None;
            self.video.collection = videos;
            self.video.tab = 0;
            self.video.tools_open = false;
            let key = key.to_owned();
            let browser = self.video.youtube_browser;
            let label = origin.platform.label();
            self.begin_scoped(
                TaskScope::Application,
                &format!("正在下载 {label} 视频…"),
                move |lib, cancel, report| {
                    let mut collection = video_library::Collection::load(&lib)?;
                    let video = collection
                        .items
                        .iter()
                        .find(|video| video.id == key)
                        .context("该视频已移出收藏")?
                        .clone();
                    let origin = video.origin.clone().context("视频来源缺失")?;
                    let target = origin.resolve_restore_path(&lib)?;
                    let part = clarora_gpui::video_model::PartKey::Single;
                    let task_target =
                        clarora_gpui::video_model::ensure_target_slot(&lib, &key, &part, &target)
                            .map_err(anyhow::Error::msg)?;
                    // A file counts as downloaded only when its sidecar proves
                    // the same source. Legacy/partial files are replaced.
                    let trusted = clarora_gpui::video_source::verify_media(&target, &origin)
                        == clarora_gpui::video_source::MediaEvidence::Verified;
                    let mut stored_origin = origin.clone();
                    let mut downloaded_credential = false;
                    if !trusted {
                        let source = origin.platform.external().context("该视频来源不支持下载")?;
                        let (path, used_credentials) = process::download_external_with_progress(
                            source,
                            &lib.root,
                            &origin.url,
                            browser,
                            &cancel,
                            crate::task_controller::video_download_reporter(&report),
                        )?;
                        downloaded_credential = used_credentials
                            || clarora_gpui::video_source::Origin::read_sidecar(&path).is_some_and(
                                |existing| {
                                    existing.source_key() == stored_origin.source_key()
                                        && existing.requires_credentials
                                },
                            );
                        anyhow::ensure!(
                            clarora_gpui::video_model::install_download_at(
                                &lib,
                                &task_target,
                                &path,
                                Some(&target)
                            )?,
                            "视频已下载但目标绑定失效，未写回"
                        );
                    } else {
                        anyhow::ensure!(
                            clarora_gpui::video_model::install_download_at(
                                &lib,
                                &task_target,
                                &target,
                                Some(&target)
                            )?,
                            "视频已下载但目标绑定失效，未写回"
                        );
                    }
                    // Inherit a previously recorded credential requirement and
                    // record a browser-assisted download, so later light
                    // backups keep the original instead of relying on an
                    // anonymous re-download.
                    if clarora_gpui::video_source::Origin::read_sidecar(&target).is_some_and(
                        |existing| {
                            existing.source_key() == stored_origin.source_key()
                                && existing.requires_credentials
                        },
                    ) || downloaded_credential
                    {
                        stored_origin.requires_credentials = true;
                    }
                    stored_origin.write_sidecar(&target)?;
                    if let Some(video) = collection.items.iter_mut().find(|v| v.id == key) {
                        let old_path = video.path.clone();
                        video.path = target.clone();
                        video.origin = Some(stored_origin);
                        clarora_gpui::clip_marks::relocate_video_source(&lib, &old_path, &target)?;
                    }
                    collection.save(&lib)?;
                    Ok(Outcome::VideoSourceReady {
                        key,
                        path: target,
                        play,
                        from_start,
                    })
                },
            );
            return Ok(true);
        }
        let series = video.series.unwrap();
        let index = series.current.unwrap_or(series.requested);
        self.save_media_position();
        self.save_video_progress();
        videos.selected = Some(key.into());
        videos.save(&self.lib)?;
        series.save(&self.lib)?;
        self.reset_video_sentence_request();
        self.media.player.command(["stop"]);
        self.media.release();
        if let Some(path) = series.parts.get(index).and_then(|part| part.path.clone()) {
            self.video.section = crate::app_state::VideoSection::Study;
            self.video.path = Some(path.clone());
            match video_subtitles::load(&self.lib, &path) {
                Ok(cues) => self.video.set_cues(cues),
                Err(_) => {
                    self.video.set_cues(vec![]);
                    self.video.material = None;
                    self.video.material_error.clear();
                }
            }
        } else {
            self.video.path = None;
            self.video.set_cues(vec![]);
        }
        self.video.active = None;
        self.video.caption_source = VideoCaptionSource::Hidden;
        self.video.material = None;
        self.video.material_error.clear();
        self.video.series = Some(series);
        self.video.collection = videos;
        let key = self
            .video
            .series
            .as_ref()
            .map(|series| {
                clarora_gpui::video_model::parts_key_for_series_lib(
                    &self.lib,
                    &self.video.collection,
                    series,
                )
                .ok()
                .flatten()
                .unwrap_or_else(|| video_progress::series_key(series))
            })
            .unwrap_or_default();
        if self.video.parts_series_key.as_deref() != Some(&key) {
            self.video.parts_series_key = Some(key.clone());
            self.restore_parts_anchor(Some(&key));
        }
        self.video.section = crate::app_state::VideoSection::Study;
        self.video.tab = 1;
        self.video.tools_open = false;
        if play {
            if from_start {
                self.start_part_from_start(index);
            } else {
                self.start_part(index);
            }
        }
        Ok(true)
    }
    pub(super) fn video_current_star_key(&self) -> Option<String> {
        if let Some(series) = &self.video.series {
            series
                .current
                .and_then(|index| clarora_gpui::video_stars::part_key(series, index))
        } else {
            self.media.session.path.as_ref().and_then(|path| {
                self.video
                    .collection
                    .items
                    .iter()
                    .find(|video| &video.path == path)
                    .map(clarora_gpui::video_stars::video_key)
            })
        }
    }

    pub(super) fn video_current_star_button(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let Some(key) = self.video_current_star_key() else {
            return div().into_any_element();
        };
        let starred = clarora_gpui::video_stars::is_starred_in(&self.video.starred_keys, &key);
        let star = design::star_accent(cx);
        self.button(
            "video-current-star",
            if starred {
                ui.text("★ 已标星", "★ Destacado")
            } else {
                ui.text("☆ 标星", "☆ Destacar")
            },
            Action::VideoStar(key),
            cx,
        )
        .ghost()
        .text_color(if starred {
            star
        } else {
            cx.theme().muted_foreground
        })
        .tooltip(if starred {
            ui.text("取消当前视频的星标", "Quitar la estrella de este vídeo")
        } else {
            ui.text(
                "给当前视频加星标，之后只看星标复习",
                "Marcar este vídeo para repasarlo después",
            )
        })
        .into_any_element()
    }

    pub(super) fn video_group_header_menu(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running();
        let filter = self.video.group.clone();
        let label = if filter.is_empty() {
            ui.text("全部视频", "Todos los vídeos").to_string()
        } else if filter == video_library::UNGROUPED {
            ui.text("未分组", "Sin grupo").to_string()
        } else {
            filter.chars().take(16).collect::<String>()
        };
        let mut options = vec![(
            match ui {
                UiLang::Zh => format!("全部视频 · {}", self.video.collection.items.len()),
                UiLang::Es => format!("Todos los vídeos · {}", self.video.collection.items.len()),
            },
            Action::VideoGroupFilter(String::new()),
            filter.is_empty(),
            false,
        )];
        for group in &self.video.collection.groups {
            options.push((
                format!("{} · {}", group, self.video.collection.group_count(group)),
                Action::VideoGroupFilter(group.clone()),
                filter == *group,
                false,
            ));
        }
        options.push((
            match ui {
                UiLang::Zh => format!(
                    "未分组 · {}",
                    self.video.collection.group_count(video_library::UNGROUPED)
                ),
                UiLang::Es => format!(
                    "Sin grupo · {}",
                    self.video.collection.group_count(video_library::UNGROUPED)
                ),
            },
            Action::VideoGroupFilter(video_library::UNGROUPED.into()),
            filter == video_library::UNGROUPED,
            false,
        ));
        options.push((
            ui.text("＋ 新建分组", "＋ Nuevo grupo").to_string(),
            Action::VideoGroupNew,
            false,
            busy,
        ));
        if !filter.is_empty() && filter != video_library::UNGROUPED {
            options.push((
                ui.text("重命名当前分组…", "Cambiar nombre del grupo…")
                    .to_string(),
                Action::VideoGroupRename,
                false,
                busy,
            ));
            options.push((
                ui.text("删除当前分组…", "Eliminar grupo…").to_string(),
                Action::VideoGroupDelete,
                false,
                busy,
            ));
        }
        self.group_menu(
            if self.video.tab == 3 {
                "video-header-group"
            } else {
                "video-directory-group"
            },
            match ui {
                UiLang::Zh => format!("{label} ▾"),
                UiLang::Es => format!("{label} ▾"),
            },
            options,
            ui.text(
                "切换视频分组，管理当前分组",
                "Elegir o gestionar el grupo de vídeos",
            ),
            cx,
        )
        .into_any_element()
    }

    pub(super) fn video_row_menu(
        &self,
        video: &video_library::Video,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let ui = self.ui_lang;
        let key = &video.id;
        let busy = self.tasks.foreground.is_running();
        let mut options = vec![
            (
                ui.text("从头播放", "Reproducir desde el inicio").into(),
                Action::VideoSelectFromStart(key.clone()),
                false,
                busy,
            ),
            (
                ui.text("管理文件…", "Gestionar archivo…").into(),
                Action::ManageLocalMedia(local_media_ui::ManageTarget::Video(key.clone())),
                false,
                busy,
            ),
        ];
        if video.origin.is_some() && !self.video.is_playable_cached(video) {
            options.push((
                ui.text("关联本地文件", "Vincular archivo local").into(),
                Action::VideoRelink(key.clone()),
                false,
                busy,
            ));
        }
        for group in
            std::iter::once("").chain(self.video.collection.groups.iter().map(String::as_str))
        {
            let name = if group.is_empty() {
                ui.text("未分组", "Sin grupo")
            } else {
                group
            };
            options.push((
                format!("{} · {name}", ui.text("移到", "Mover a")),
                Action::VideoSetGroup(key.clone(), group.into()),
                video.group == group,
                busy,
            ));
        }
        self.button_menu(format!("directory-menu-{key}"), "···".into(), options, cx)
    }
}
