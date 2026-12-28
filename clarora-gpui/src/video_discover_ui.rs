//! English YouTube channel RSS discovery, yt-dlp keyword search, in-app
//! streaming preview (on the main video stage), and one-click download.
use super::*;
use clarora_gpui::video_discover::{
    self, Category, DetectedSubtitles, SubtitleSupport, VideoChannel, VideoItem,
};

fn channel_sub_badge(sub: SubtitleSupport, cx: &Context<AppView>) -> Div {
    let (bg, fg) = match sub {
        SubtitleSupport::Bilingual => (cx.theme().primary.opacity(0.15), cx.theme().primary),
        SubtitleSupport::English => (cx.theme().primary.opacity(0.10), cx.theme().primary),
        SubtitleSupport::Partial => (cx.theme().accent, cx.theme().muted_foreground),
    };
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(bg)
        .text_xs()
        .text_color(fg)
        .child(sub.channel_label())
}

fn detected_sub_badge(sub: DetectedSubtitles, cx: &Context<AppView>) -> Div {
    let (bg, fg) = match sub {
        DetectedSubtitles::Bilingual => (cx.theme().primary.opacity(0.16), cx.theme().primary),
        DetectedSubtitles::English => (cx.theme().primary.opacity(0.11), cx.theme().primary),
        DetectedSubtitles::AutoOnly | DetectedSubtitles::None => {
            (cx.theme().accent, cx.theme().muted_foreground)
        }
    };
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(bg)
        .text_xs()
        .text_color(fg)
        .child(sub.label())
}

impl AppView {
    pub(super) fn video_preview_active(&self) -> bool {
        self.media.session.owner() == Some(&PlaybackOwner::VideoPreview)
            && self.video.discover.preview_active.is_some()
    }

    pub(super) fn start_video_discover_channel(&mut self, channel: VideoChannel) {
        let feed_url = channel.feed_url();
        if let Some(cached) = self.video.discover.channel_cache.get(&feed_url).cloned() {
            self.video.discover.active_channel = Some(cached);
            self.video.discover.search_results = None;
            self.video.discover.error = None;
            self.video.discover.loading_label = None;
            self.video.discover.worker = None;
            return;
        }
        self.video.discover.seq = self.video.discover.seq.wrapping_add(1);
        let id = self.video.discover.seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.video.discover.active_channel = None;
        self.video.discover.search_results = None;
        self.video.discover.error = None;
        self.video.discover.loading_label = Some(format!("正在读取「{}」最新视频…", channel.title));
        self.video.discover.worker = Some(app_state::VideoDiscoverWorker { id, cancel, rx });
        std::thread::spawn(move || {
            let result = video_discover::fetch_channel_videos(&channel, &worker_cancel)
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(app_state::VideoDiscoverOutcome::Channel(result));
        });
    }

    pub(super) fn start_video_discover_search(&mut self, query: String) {
        self.video.discover.seq = self.video.discover.seq.wrapping_add(1);
        let id = self.video.discover.seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.video.discover.active_channel = None;
        self.video.discover.error = None;
        self.video.discover.loading_label = Some(format!("正在搜索 YouTube「{query}」…"));
        self.video.discover.worker = Some(app_state::VideoDiscoverWorker { id, cancel, rx });
        std::thread::spawn(move || {
            let result = video_discover::search_youtube_videos(&query, &worker_cancel)
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(app_state::VideoDiscoverOutcome::Search(result));
        });
    }

    pub(super) fn toggle_video_discover_preview(
        &mut self,
        watch_url: &str,
        title: &str,
        channel: &str,
    ) -> Result<()> {
        if self
            .video
            .discover
            .preview_active
            .as_ref()
            .is_some_and(|(url, _, _)| url == watch_url)
            || self.video.discover.preview_loading_url.as_deref() == Some(watch_url)
        {
            self.finish_video_preview();
            return Ok(());
        }
        let parsed = clarora_gpui::web_doc::validate_web_url(watch_url)?;
        self.stop_video_discover_preview();
        self.video.discover.error = None;
        self.video.discover.preview_seq = self.video.discover.preview_seq.wrapping_add(1);
        let id = self.video.discover.preview_seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let url_owned = parsed.as_str().to_string();
        let title_owned = title.to_string();
        let browser = self.video.youtube_browser;
        let (tx, rx) = mpsc::channel();
        self.video.discover.preview_loading_url = Some(watch_url.to_string());
        self.video.discover.preview_worker = Some(app_state::VideoPreviewWorker {
            id,
            watch_url: watch_url.to_string(),
            channel: channel.to_string(),
            cancel,
            rx,
        });
        std::thread::spawn(move || {
            let result = video_discover::resolve_preview_stream(
                &url_owned,
                &title_owned,
                browser,
                &worker_cancel,
            )
            .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
        Ok(())
    }

    /// Explicit stop returns to local study. Navigation and opening another
    /// file only tear down the preview, without starting a second load.
    pub(super) fn finish_video_preview(&mut self) {
        let restore = self.video_preview_active()
            || (self.video.discover.preview_loading_url.is_some()
                && self.media.session.owner().is_none());
        self.stop_video_discover_preview();
        if restore {
            self.restore_local_video();
        }
    }

    pub(super) fn stop_video_discover_preview(&mut self) {
        self.video.discover.preview_loading_url = None;
        self.video.discover.preview_active = None;
        self.video.discover.preview_cues.clear();
        self.video.discover.preview_active_cue = None;
        self.video.discover.preview_worker = None;
        self.video.discover.preview_subtitles = None;
        self.video.discover.preview_center.reset();
        self.video.discover.preview_scroll.reset(0);
        if self.media.session.owner() == Some(&PlaybackOwner::VideoPreview) {
            self.media.player.set("pause", "yes");
            self.media.release();
        }
    }

    pub(super) fn poll_video_discover(&mut self, _cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let preview_outcome = match self
            .video
            .discover
            .preview_worker
            .as_ref()
            .map(|worker| worker.rx.try_recv())
        {
            Some(Ok(result)) => Some(result),
            Some(Err(mpsc::TryRecvError::Empty)) | None => None,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.finish_video_preview();
                changed = true;
                None
            }
        };
        if let Some(result) = preview_outcome
            && let Some(worker) = self.video.discover.preview_worker.take()
            && worker.id == self.video.discover.preview_seq
        {
            changed = true;
            match result {
                Ok(stream) => {
                    self.video.discover.preview_loading_url = None;
                    if self.media.session.is_video() {
                        self.save_video_progress();
                    }
                    self.video.discover.error = None;
                    self.video
                        .discover
                        .detected_subs
                        .insert(worker.watch_url.clone(), stream.detected_subs);
                    self.video.discover.preview_active = Some((
                        worker.watch_url.clone(),
                        stream.title,
                        worker.channel.clone(),
                    ));
                    self.video.discover.preview_active_cue = None;
                    self.media
                        .player
                        .set("http-proxy", stream.http_proxy.as_deref().unwrap_or(""));
                    self.media.open(
                        PlaybackOwner::VideoPreview,
                        PathBuf::from(&stream.stream_url),
                        0.,
                        0.,
                        false,
                        PlaybackMode::Normal,
                    );
                    self.media.player.set("speed", self.media.rate);
                    self.subtitle_text.borrow_mut().clear();
                    if stream.en_sub_url.is_some() || stream.zh_sub_url.is_some() {
                        self.video.discover.preview_subtitles = Some(
                            app_state::PreviewSubtitles::start(worker.id, move |cancel| {
                                video_discover::fetch_preview_subtitles(
                                    stream.en_sub_url.as_deref(),
                                    stream.zh_sub_url.as_deref(),
                                    cancel,
                                )
                            }),
                        );
                    }
                }
                Err(error) => {
                    self.finish_video_preview();
                    self.video.discover.error = Some(error);
                }
            }
        }

        if self.video_preview_active() {
            let d = &mut self.video.discover;
            if let Some(cues) =
                app_state::PreviewSubtitles::poll(&mut d.preview_subtitles, d.preview_seq)
            {
                d.preview_scroll.reset(cues.len());
                d.preview_active_cue = video_subtitles::active(&cues, self.media.snapshot.position);
                if let Some(i) = d.preview_active_cue {
                    d.preview_center.request(i);
                }
                d.preview_cues = cues;
                changed = true;
            }
        }
        let outcome = match self
            .video
            .discover
            .worker
            .as_ref()
            .map(|worker| worker.rx.try_recv())
        {
            Some(Ok(outcome)) => outcome,
            Some(Err(mpsc::TryRecvError::Empty)) | None => return changed,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.video.discover.worker = None;
                self.video.discover.loading_label = None;
                return true;
            }
        };
        let Some(worker) = self.video.discover.worker.take() else {
            return changed;
        };
        if worker.id != self.video.discover.seq {
            return changed;
        }
        self.video.discover.loading_label = None;
        match outcome {
            app_state::VideoDiscoverOutcome::Channel(Ok(feed)) => {
                self.video.discover.error = None;
                self.video
                    .discover
                    .channel_cache
                    .insert(feed.feed_url.clone(), feed.clone());
                self.video.discover.active_channel = Some(feed);
            }
            app_state::VideoDiscoverOutcome::Channel(Err(error)) => {
                self.video.discover.error = Some(error);
            }
            app_state::VideoDiscoverOutcome::Search(Ok(items)) => {
                self.video.discover.error = None;
                self.video.discover.search_results = Some(items);
            }
            app_state::VideoDiscoverOutcome::Search(Err(error)) => {
                self.video.discover.error = Some(error);
            }
        }
        true
    }

    pub(super) fn video_discover_panel(&self, cx: &Context<Self>) -> Stateful<Div> {
        let busy = self.tasks.foreground.is_running();
        let discover = &self.video.discover;
        let mut body = div()
            .id("video-discover-panel")
            .track_scroll(&self.video.discovery_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3();

        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.inputs[InputKey::VideoDiscoverSearch]).small()),
                )
                .child(
                    self.button(
                        "video-discover-search",
                        "搜索",
                        Action::VideoDiscoverSearch,
                        cx,
                    )
                    .outline(),
                )
                .when(discover.search_results.is_some(), |row| {
                    row.child(
                        self.button(
                            "video-discover-clear",
                            "精选",
                            Action::VideoDiscoverClearSearch,
                            cx,
                        )
                        .ghost(),
                    )
                }),
        );

        if let Some(label) = &discover.loading_label {
            body = body.child(
                div()
                    .px_3()
                    .py_2p5()
                    .rounded_md()
                    .bg(cx.theme().accent)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label.clone()),
            );
        }

        if let Some(error) = &discover.error {
            body = body.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().danger.opacity(0.4))
                    .bg(cx.theme().danger.opacity(0.06))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .whitespace_normal()
                            .child(error.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("如解析试看流受限，可点击卡片上的「浏览器」直接预览，喜欢再点「下载精听」。"),
                    ),
            );
        }

        // Render video list (either from an opened channel RSS or keyword search results).
        let channel_title = discover
            .active_channel
            .as_ref()
            .map(|feed| feed.channel_title.clone());
        let channel_sub = discover
            .active_channel
            .as_ref()
            .and_then(|feed| feed.channel_subtitles);
        let videos: Option<&[VideoItem]> = discover
            .active_channel
            .as_ref()
            .map(|feed| feed.videos.as_slice())
            .or(discover.search_results.as_deref());

        if let Some(videos) = videos {
            if let Some(title) = channel_title {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            self.button(
                                "video-discover-back",
                                "← 精选频道",
                                Action::VideoDiscoverBackToChannels,
                                cx,
                            )
                            .outline(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .when_some(channel_sub, |row, sub| {
                            row.child(channel_sub_badge(sub, cx))
                        }),
                );
            }
            let mut list = div().flex().flex_col().gap_2().w_full().min_w_0();
            for (idx, item) in videos.iter().enumerate() {
                let previewing = self.video_preview_active()
                    && discover
                        .preview_active
                        .as_ref()
                        .is_some_and(|(u, _, _)| u == &item.watch_url);
                let loading_preview =
                    discover.preview_loading_url.as_deref() == Some(item.watch_url.as_str());
                let detected_sub = discover.detected_subs.get(&item.watch_url).copied();
                let inherited_hint = if detected_sub.is_none() {
                    channel_sub.and_then(SubtitleSupport::item_hint)
                } else {
                    None
                };
                let mut meta_parts = Vec::new();
                if !item.channel.is_empty() {
                    meta_parts.push(item.channel.clone());
                }
                if !item.published.is_empty() {
                    meta_parts.push(item.published.clone());
                }
                if let Some(secs) = item.duration_seconds {
                    meta_parts.push(clarora_gpui::audio_discover::format_duration(secs));
                }
                let meta = meta_parts.join(" · ");
                let open_url = item.watch_url.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("video-discover-item-{idx}")))
                        .w_full()
                        .min_w_0()
                        .p_2p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(if previewing {
                            cx.theme().primary.opacity(0.6)
                        } else {
                            cx.theme().border
                        })
                        .bg(if previewing {
                            cx.theme().primary.opacity(0.06)
                        } else {
                            cx.theme().background
                        })
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_normal()
                                .child(item.title.clone()),
                        )
                        .when(
                            !meta.is_empty() || detected_sub.is_some() || inherited_hint.is_some(),
                            |card| {
                                card.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1p5()
                                        .when(!meta.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(meta),
                                            )
                                        })
                                        .when_some(detected_sub, |row, sub| {
                                            row.child(detected_sub_badge(sub, cx))
                                        })
                                        .when_some(inherited_hint, |row, hint| {
                                            row.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(cx.theme().primary.opacity(0.10))
                                                    .text_xs()
                                                    .text_color(cx.theme().primary)
                                                    .child(hint),
                                            )
                                        }),
                                )
                            },
                        )
                        .when(!item.summary.is_empty(), |card| {
                            card.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .whitespace_normal()
                                    .line_clamp(2)
                                    .child(item.summary.clone()),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .pt_1()
                                .child(
                                    self.button(
                                        format!("video-discover-preview-{idx}"),
                                        if loading_preview {
                                            "解析试看…"
                                        } else if previewing {
                                            "停止试看"
                                        } else {
                                            "试看"
                                        },
                                        Action::VideoDiscoverPreview {
                                            watch_url: item.watch_url.clone(),
                                            title: item.title.clone(),
                                            channel: item.channel.clone(),
                                        },
                                        cx,
                                    )
                                    .outline()
                                    .selected(previewing || loading_preview),
                                )
                                .child(
                                    self.button(
                                        format!("video-discover-download-{idx}"),
                                        "下载精听",
                                        Action::VideoDiscoverDownload {
                                            watch_url: item.watch_url.clone(),
                                            channel: item.channel.clone(),
                                        },
                                        cx,
                                    )
                                    .primary()
                                    .disabled(busy),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "video-discover-browser-{idx}"
                                    )))
                                    .small()
                                    .ghost()
                                    .label("浏览器")
                                    .on_click(
                                        move |_, _, cx| {
                                            cx.open_url(&open_url);
                                        },
                                    ),
                                ),
                        ),
                );
            }
            return body.child(list);
        }

        // Default curated YouTube channels view.
        let mut pills = div().flex().flex_wrap().gap_1p5();
        for cat in Category::ALL {
            pills = pills.child(
                self.button(
                    format!("video-discover-cat-{cat:?}"),
                    cat.label(),
                    Action::VideoDiscoverCategory(cat),
                    cx,
                )
                .outline()
                .selected(discover.category == cat),
            );
        }
        body = body.child(pills).child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("标注「官方中英字幕 / 官方英文字幕」的频道下载时会自动附带官方字幕；点「试看」也会实时检测本集字幕轨道。"),
        );

        let mut channels = div().flex().flex_col().gap_2().w_full().min_w_0();
        for (idx, channel) in video_discover::curated_channels(discover.category)
            .into_iter()
            .enumerate()
        {
            let channel_action = channel.clone();
            let sub_support = channel.subtitles;
            channels = channels.child(
                div()
                    .id(SharedString::from(format!("video-discover-ch-{idx}")))
                    .w_full()
                    .min_w_0()
                    .p_2p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .hover(|s| s.bg(cx.theme().accent))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle(
                            Action::VideoDiscoverOpenChannel(channel_action.clone()),
                            window,
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(channel.title),
                            )
                            .child(channel_sub_badge(sub_support, cx)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(channel.level),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .whitespace_normal()
                            .child(channel.summary),
                    ),
            );
        }
        body.child(channels)
    }
}
