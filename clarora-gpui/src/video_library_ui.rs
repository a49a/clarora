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
            "video-header-group",
            match ui {
                UiLang::Zh => format!("视频分组：{label} ▾"),
                UiLang::Es => format!("Grupo de vídeos: {label} ▾"),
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

    pub(super) fn video_collection_panel(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running();
        let filter = self.video.group.clone();
        let groups = self.video.collection.groups.clone();
        let mut body = div()
            .id("video-collection")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "B 站分 P 视频可在「选集」中切换",
                        "Cambia de parte de Bilibili en «Episodios»",
                    )),
            );
        let mut shown = 0;
        for video in self.video.collection.items.iter().filter(|video| {
            video_library::matches_group(video, &filter)
                && (!self.video.star_only
                    || clarora_gpui::video_stars::video_starred_in(&self.video.starred_keys, video))
        }) {
            shown += 1;
            let key = video.id.clone();
            let selected = self.video.collection.selected.as_ref() == Some(&key);
            let missing = !self.video.is_playable_cached(video);
            let can_download = video.can_download();
            let resume = self.resume_state(video);
            let primary = if missing && can_download {
                (
                    ui.text("下载并播放", "Descargar y reproducir"),
                    Action::VideoSelect(key.clone()),
                )
            } else {
                match resume {
                    clarora_gpui::video_progress::Resume::Continue => (
                        ui.text("继续播放", "Reanudar"),
                        Action::VideoSelect(key.clone()),
                    ),
                    clarora_gpui::video_progress::Resume::Replay => (
                        ui.text("重播", "Volver a reproducir"),
                        Action::VideoSelectFromStart(key.clone()),
                    ),
                    clarora_gpui::video_progress::Resume::None if selected => (
                        ui.text("从头播放", "Reproducir desde el inicio"),
                        Action::VideoSelect(key.clone()),
                    ),
                    clarora_gpui::video_progress::Resume::None => (
                        ui.text("选择播放", "Seleccionar y reproducir"),
                        Action::VideoSelect(key.clone()),
                    ),
                }
            };
            let source = if video.series.is_some() {
                "bilibili"
            } else if let Some(origin) = &video.origin {
                origin.platform.label()
            } else if let Ok(download) = video.path.strip_prefix(self.lib.root.join("downloads")) {
                download
                    .iter()
                    .next()
                    .and_then(|folder| folder.to_str())
                    .and_then(process::VideoSource::from_cache_folder)
                    .map_or(
                        ui.text("在线视频", "Vídeo en línea"),
                        process::VideoSource::label,
                    )
            } else {
                ui.text("本地文件", "Archivo local")
            };
            let group_label = if video.group.is_empty() {
                ui.text("未分组", "Sin grupo")
            } else {
                video.group.as_str()
            };
            let path_label = video
                .path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let click_key = key.clone();
            let mut video_groups = vec![(
                ui.text("未分组", "Sin grupo").to_string(),
                Action::VideoSetGroup(key.clone(), String::new()),
                video.group.is_empty(),
                busy,
            )];
            for group in &groups {
                video_groups.push((
                    group.clone(),
                    Action::VideoSetGroup(key.clone(), group.clone()),
                    video.group == *group,
                    busy,
                ));
            }
            body = body.child(
                div()
                    .id(SharedString::from(format!("video-favorite-{key}")))
                    .when(!busy && (!missing || can_download), |v| {
                        v.cursor_pointer()
                            .hover(|v| v.bg(cx.theme().accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.handle(Action::VideoSelect(click_key.clone()), window, cx)
                            }))
                    })
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(if selected {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .bg(if selected {
                        cx.theme().accent
                    } else {
                        cx.theme().background
                    })
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(video.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px_2()
                                    .py_1()
                                    .rounded_full()
                                    .bg(if video.group.is_empty() {
                                        cx.theme().accent
                                    } else {
                                        cx.theme().primary
                                    })
                                    .text_color(if video.group.is_empty() {
                                        cx.theme().muted_foreground
                                    } else {
                                        cx.theme().background
                                    })
                                    .text_xs()
                                    .child(group_label.chars().take(14).collect::<String>()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} · {source}",
                                if missing && can_download {
                                    ui.text(
                                        "仅保存来源链接 · 播放时下载",
                                        "Solo enlace guardado · Se descargará al reproducir",
                                    )
                                } else if missing {
                                    ui.text("文件已移动或删除", "El archivo se movió o se eliminó")
                                } else if selected {
                                    ui.text("当前选中", "Selección actual")
                                } else {
                                    ui.text("已收藏", "Guardado")
                                }
                            )),
                    )
                    .when(video.keep_local, |v| {
                        v.child(
                            div()
                                .text_xs()
                                .text_color(if missing {
                                    cx.theme().danger
                                } else {
                                    cx.theme().primary
                                })
                                .child(if missing {
                                    ui.text(
                                        "手工关联的本地原件已丢失",
                                        "No se encuentra el archivo local vinculado",
                                    )
                                } else {
                                    ui.text(
                                        "已保留本地原件 · 轻量备份不会省略",
                                        "Se conservará el archivo original en la copia ligera",
                                    )
                                }),
                        )
                    })
                    .when_some(video.series.as_ref(), |v, series| {
                        v.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(match ui {
                                    UiLang::Zh => format!(
                                        "共 {} P · 已下载 {} P{}",
                                        series.parts.len(),
                                        (0..series.parts.len())
                                            .filter(|i| series.cached(*i).is_some())
                                            .count(),
                                        series
                                            .current
                                            .map(|i| format!(" · 上次 P{}", i + 1))
                                            .unwrap_or_default()
                                    ),
                                    UiLang::Es => format!(
                                        "{} partes · {} descargadas{}",
                                        series.parts.len(),
                                        (0..series.parts.len())
                                            .filter(|i| series.cached(*i).is_some())
                                            .count(),
                                        series
                                            .current
                                            .map(|i| format!(" · 上次 P{}", i + 1))
                                            .unwrap_or_default()
                                    ),
                                }),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(path_label),
                    )
                    .child(if let Some(series) = &video.series {
                        let starred = clarora_gpui::video_stars::starred_parts_in(
                            &self.video.starred_keys,
                            series,
                        );
                        div()
                            .text_xs()
                            .text_color(if starred > 0 {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(if starred > 0 {
                                match ui {
                                    UiLang::Zh => format!("★ {starred} 个星标 P"),
                                    UiLang::Es => format!("★ {starred} partes destacadas"),
                                }
                            } else {
                                ui.text(
                                    "在「选集」里给单个 P 加星标",
                                    "Marca partes individuales en «Episodios»",
                                )
                                .into()
                            })
                    } else {
                        let key = clarora_gpui::video_stars::video_key(video);
                        let starred = clarora_gpui::video_stars::is_starred_in(
                            &self.video.starred_keys,
                            &key,
                        );
                        let star = design::star_accent(cx);
                        div().child(
                            self.button(
                                SharedString::from(format!("video-star-{key}")),
                                if starred {
                                    ui.text("★ 已标星", "★ Destacado")
                                } else {
                                    ui.text("☆ 标星", "☆ Destacar")
                                },
                                Action::VideoStar(key),
                                cx,
                            )
                            .outline()
                            .when(starred, |b| b.text_color(star)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .mt_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    SharedString::from(format!("video-select-{key}")),
                                    primary.0,
                                    primary.1,
                                    cx,
                                )
                                .disabled(busy || (missing && !can_download)),
                            )
                            .when(missing && video.origin.is_some(), |v| {
                                v.child(
                                    self.button(
                                        SharedString::from(format!("video-relink-{key}")),
                                        ui.text("关联本地文件", "Vincular archivo local"),
                                        Action::VideoRelink(key.clone()),
                                        cx,
                                    )
                                    .outline()
                                    .disabled(busy),
                                )
                            })
                            .when(
                                resume == clarora_gpui::video_progress::Resume::Continue,
                                |v| {
                                    v.child(
                                        self.button(
                                            SharedString::from(format!("video-from-start-{key}")),
                                            ui.text("从头播放", "Reproducir desde el inicio"),
                                            Action::VideoSelectFromStart(key.clone()),
                                            cx,
                                        )
                                        .disabled(busy),
                                    )
                                },
                            )
                            .when(video.series.is_some(), |v| {
                                v.child(
                                    self.button(
                                        SharedString::from(format!("video-episodes-{key}")),
                                        ui.text("查看选集", "Ver episodios"),
                                        Action::VideoEpisodes(key.clone()),
                                        cx,
                                    )
                                    .disabled(busy),
                                )
                            })
                            .child(self.button_menu(
                                SharedString::from(format!("video-group-{key}")),
                                ui.text("移动到分组", "Mover a un grupo").into(),
                                video_groups,
                                cx,
                            ))
                            .child(
                                self.button(
                                    SharedString::from(format!("video-file-actions-{key}")),
                                    ui.text("管理文件…", "Gestionar archivo…"),
                                    Action::ManageLocalMedia(local_media_ui::ManageTarget::Video(
                                        key,
                                    )),
                                    cx,
                                )
                                .disabled(busy),
                            ),
                    ),
            );
        }
        if self.video.star_only
            && self.video.collection.items.iter().all(|video| {
                !clarora_gpui::video_stars::video_starred_in(&self.video.starred_keys, video)
            })
        {
            return div()
                .p_5()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(ui.text(
                    "还没有星标视频。点视频或 B 站分 P 旁的「☆ 标星」，即可加入「只看星标」。",
                    "Aún no hay vídeos destacados. Pulsa «☆ Destacar» en un vídeo o una parte de Bilibili para verlo con «Solo destacadas».",
                ))
                .into_any_element();
        }
        if self.video.collection.items.is_empty() {
            body =
                body.child(
                    div()
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().text_lg().child(
                            ui.text("收藏想学的视频", "Guarda los vídeos que quieras estudiar"),
                        ))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(ui.text(
                                "点击标题栏「＋导入视频」添加本地文件或粘贴视频链接。",
                                "Usa «＋ Importar vídeo» para añadir un archivo o pegar un enlace.",
                            )),
                        ),
                );
        } else if shown == 0 {
            body = body
                .child(
                    div()
                        .p_4()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text(
                            "这个分组还没有视频。可以切换分组，或导入新视频到当前分组。",
                            "Este grupo está vacío. Cambia de grupo o importa un vídeo aquí.",
                        )),
                )
                .child(self.button(
                    "video-group-show-all",
                    ui.text("查看全部视频", "Ver todos los vídeos"),
                    Action::VideoGroupFilter(String::new()),
                    cx,
                ));
        }
        body.into_any_element()
    }
}
