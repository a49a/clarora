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
        self.load_channel(feed_url, channel.title.clone(), move |cancel| {
            video_discover::fetch_channel_videos(&channel, cancel)
        });
    }

    pub(crate) fn open_domestic_channel(&mut self, url: &'static str, title: &'static str) {
        self.load_channel(url.into(), title.into(), move |cancel| {
            video_discover::domestic::episodes(url, title, cancel)
        });
    }

    fn load_channel(
        &mut self,
        feed_url: String,
        title: String,

        load: impl FnOnce(&process::Cancel) -> Result<video_discover::ChannelFeed> + Send + 'static,
    ) {
        self.video
            .discovery_scroll
            .set_offset(point(px(0.), px(0.)));
        if let Some(cached) = self.video.discover.channel_cache.get(&feed_url).cloned() {
            self.video.discover.search_results = None;
            self.video.discover.error = None;
            self.video.discover.loading_label = None;
            self.video.discover.worker = None;
            self.video.discover.active_channel = Some(cached);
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
        self.video.discover.loading_label = Some(format!("正在读取「{title}」的视频…"));
        self.video.discover.worker = Some(app_state::VideoDiscoverWorker { id, cancel, rx });
        std::thread::spawn(move || {
            let result = load(&worker_cancel).map_err(|error| format!("{error:#}"));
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
        if self.video_preview_active() {
            self.media.player.set("pause", "yes");
            self.video.discover.preview_subtitles = None;
        } else {
            self.stop_video_discover_preview();
        }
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
        self.video.discover.episodes_overlay = false;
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
                    self.stop_video_discover_preview();
                    if let Some(i) = self
                        .preview_episodes()
                        .iter()
                        .position(|v| v.watch_url == worker.watch_url)
                    {
                        self.video
                            .discover
                            .episodes_scroll
                            .scroll_to_item(i, gpui::ScrollStrategy::Center);
                    }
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
                    let bili = video_discover::domestic::bili(&stream.watch_url);
                    let path = PathBuf::from(&stream.stream_url);
                    self.media.open_video_preview(path, bili);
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
                    let was_previewing = self.video_preview_active();
                    self.finish_video_preview();
                    if was_previewing {
                        self.video.section = crate::app_state::VideoSection::Discover;
                    }
                    self.video.discover.error = Some(error.clone());
                    self.report_status(FeedbackKind::Error, format!("视频试看失败：{error}"));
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

    pub(crate) fn video_channel_header(
        &self,
        feed: &video_discover::ChannelFeed,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .px_3()
            .pt_2()
            .gap_2()
            .flex_shrink_0()
            .items_start()
            .child(self.discover_back_button(
                "video-discover-back",
                "← 返回发现视频",
                Action::VideoDiscoverBackToChannels,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child(feed.channel_title.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{} 个视频", feed.videos.len())),
                    )
                    .when_some(feed.channel_subtitles, |r, sub| {
                        r.child(channel_sub_badge(sub, cx))
                    }),
            )
    }

    pub(super) fn video_discover_panel(&self, narrow: bool, cx: &Context<Self>) -> Stateful<Div> {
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

        if discover.active_channel.is_none() {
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
                            "搜 YouTube",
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
        }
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
                            .child("播放受限时，可点击右侧「↗」在浏览器打开原站观看。"),
                    ),
            );
        }

        // Render video list (either from an opened channel RSS or keyword search results).
        let videos: Option<&[VideoItem]> = discover
            .active_channel
            .as_ref()
            .map(|feed| feed.videos.as_slice())
            .or(discover.search_results.as_deref());

        if let Some(videos) = videos {
            let is_channel = discover.active_channel.is_some();
            let mut list = div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .rounded_xl()
                .bg(cx.theme().background);
            for (idx, item) in videos.iter().enumerate() {
                let url = item.watch_url.clone();
                let loading = discover.preview_loading_url.as_ref() == Some(&url);
                let detected = discover.detected_subs.get(&url).copied().filter(|_| {
                    !video_discover::domestic::bili(&url)
                        && !video_discover::domestic::daily_article(&url)
                });
                let mut meta = Vec::new();
                if !is_channel && !item.channel.is_empty() {
                    meta.push(item.channel.clone());
                }
                if !item.published.is_empty() {
                    meta.push(item.published.clone());
                }
                if let Some(seconds) = item.duration_seconds {
                    meta.push(clarora_gpui::audio_discover::format_duration(seconds));
                }
                let preview = Action::VideoDiscoverPreview {
                    watch_url: url.clone(),
                    title: item.title.clone(),
                    channel: item.channel.clone(),
                };
                let previewing = discover
                    .preview_active
                    .as_ref()
                    .is_some_and(|(active_url, _, _)| active_url == &url);
                let play = self
                    .button(
                        format!("video-discover-preview-{idx}"),
                        if loading {
                            "取消加载"
                        } else if previewing {
                            "❚❚ 试看中"
                        } else {
                            "▶ 试看"
                        },
                        preview.clone(),
                        cx,
                    )
                    .when(previewing || loading, Button::primary)
                    .when(!previewing && !loading, Button::outline)
                    .h(px(32.));
                let actions = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(play)
                    .child(
                        self.button(
                            format!("video-discover-download-{idx}"),
                            if video_discover::domestic::bili(&url)
                                || video_discover::domestic::daily_article(&url)
                            {
                                "导入精听"
                            } else {
                                "下载精听"
                            },
                            Action::VideoDiscoverDownload {
                                watch_url: url.clone(),
                                channel: item.channel.clone(),
                            },
                            cx,
                        )
                        .when(previewing, Button::primary)
                        .when(!previewing, Button::outline)
                        .disabled(busy),
                    )
                    .child(
                        Button::new(("video-web", idx))
                            .ghost()
                            .small()
                            .label("↗")
                            .tooltip("在浏览器打开原网页")
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                list = list.child(
                    div()
                        .id(("episode", idx))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_4()
                        .when(idx != 0, |v| v.border_t_1().border_color(cx.theme().border))
                        .hover(|v| v.bg(cx.theme().accent.opacity(0.5)))
                        .when(!narrow, |v| {
                            v.child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{:02}", idx + 1)),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .gap_2()
                                .when(narrow, |v| v.flex_col())
                                .when(!narrow, |v| v.items_center())
                                .child(
                                    div()
                                        .id(("episode-play", idx))
                                        .cursor_pointer()
                                        .when(!narrow, |v| v.flex_1())
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.handle(preview.clone(), window, cx)
                                        }))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_base()
                                                .whitespace_normal()
                                                .child(item.title.clone()),
                                        )
                                        .when(!meta.is_empty() || detected.is_some(), |v| {
                                            v.child(
                                                div()
                                                    .flex()
                                                    .gap_2()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(meta.join(" · "))
                                                    .when_some(detected, |r, sub| {
                                                        r.child(detected_sub_badge(sub, cx))
                                                    }),
                                            )
                                        }),
                                )
                                .child(actions),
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

impl AppView {
    pub(crate) fn preview_episodes(&self) -> &[VideoItem] {
        let d = &self.video.discover;
        d.active_channel
            .as_ref()
            .map(|c| c.videos.as_slice())
            .or(d.search_results.as_deref())
            .unwrap_or_default()
    }
    pub(crate) fn preview_queue(&self, overlay: bool, cx: &mut Context<Self>) -> Div {
        let d = &self.video.discover;
        let n = self.preview_episodes().len();
        let title = d
            .active_channel
            .as_ref()
            .map(|f| f.channel_title.clone())
            .unwrap_or_else(|| "搜索结果".into());
        let list = uniform_list(
            "preview-episodes",
            n,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let item = this.preview_episodes().get(i)?;
                        let d = &this.video.discover;
                        let active = d
                            .preview_active
                            .as_ref()
                            .is_some_and(|(url, _, _)| *url == item.watch_url);
                        let loading = d.preview_loading_url.as_ref() == Some(&item.watch_url);
                        let action = Action::VideoDiscoverPreview {
                            watch_url: item.watch_url.clone(),
                            title: item.title.clone(),
                            channel: item.channel.clone(),
                        };
                        Some(
                            div()
                                .id(("preview-episode", i))
                                .w_full()
                                .h(px(68.))
                                .flex()
                                .items_center()
                                .px_3()
                                .gap_2()
                                .cursor_pointer()
                                .border_l_2()
                                .border_color(if active {
                                    cx.theme().primary
                                } else {
                                    gpui::transparent_black()
                                })
                                .when(active, |r| {
                                    r.bg(cx.theme().accent).text_color(cx.theme().primary)
                                })
                                .hover(|s| s.bg(cx.theme().accent))
                                .child(div().text_xs().w(px(24.)).child(if loading {
                                    "…".into()
                                } else if active {
                                    "▶".into()
                                } else {
                                    format!("{:02}", i + 1)
                                }))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_sm()
                                        .line_clamp(2)
                                        .child(item.title.clone()),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if active {
                                        this.video.discover.episodes_overlay = false;
                                    } else if !loading {
                                        this.handle(action.clone(), window, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(&d.episodes_scroll)
        .size_full();
        div()
            .flex()
            .flex_col()
            .h_full()
            .w(px(300.))
            .max_w_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .when(overlay, |r| {
                r.absolute().right_0().top_0().shadow_lg().occlude()
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{n} 集")),
                    )
                    .when(overlay, |r| {
                        r.child(
                            Button::new("close-episodes")
                                .ghost()
                                .label("收起")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.video.discover.episodes_overlay = false;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(div().min_h_0().flex_1().child(list))
    }
}
