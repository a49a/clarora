//! Public English podcast recommendations, Apple Podcasts search, RSS episode
//! browser, in-player streaming preview, and one-click import into listening groups.
use super::*;
use clarora_gpui::audio_discover::{self, Category, PodcastEpisode};

fn podcast_browser(id: String, ep: &PodcastEpisode, show_link: &str) -> Option<Button> {
    let open_url = [
        ep.web_url.as_deref().unwrap_or_default(),
        show_link,
        &ep.audio_url,
    ]
    .into_iter()
    .map(str::trim)
    .find(|url| audio_discover::looks_like_url(url))?
    .to_owned();
    Some(
        Button::new(SharedString::from(id))
            .small()
            .ghost()
            .label("↗")
            .tooltip("在浏览器打开原网页")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&open_url);
            }),
    )
}

const MAX_MEMORY_COVERS: usize = 64;

impl AppView {
    pub(crate) fn discover_back_button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        self.button(id, label, action, cx)
            .h(px(32.))
            .px_3()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().primary.opacity(0.10))
                    .foreground(cx.theme().primary)
                    .hover(cx.theme().primary.opacity(0.18))
                    .active(cx.theme().primary.opacity(0.24)),
            )
            .border_1()
            .border_color(cx.theme().primary.opacity(0.35))
    }

    pub(super) fn audio_preview_active(&self) -> bool {
        self.media.session.owner() == Some(&PlaybackOwner::AudioPreview)
            && self.audio.discover.preview_active.is_some()
    }

    fn discover_cover_cache_dir(&self) -> PathBuf {
        self.lib.root.join("cache").join("discover-covers")
    }

    pub(super) fn ensure_discover_cover(&mut self, feed_url: &str, artwork_url: Option<&str>) {
        if feed_url.is_empty()
            || self.audio.discover.covers.contains_key(feed_url)
            || self.audio.discover.cover_pending.contains(feed_url)
        {
            return;
        }
        let cache_dir = self.discover_cover_cache_dir();
        self.audio
            .discover
            .cover_pending
            .insert(feed_url.to_string());
        if self.audio.discover.cover_worker.is_none() {
            let cancel = process::cancel_token();
            let worker_cancel = cancel.clone();
            let (req_tx, req_rx) = mpsc::channel::<(String, Option<String>)>();
            let (res_tx, res_rx) = mpsc::channel();
            std::thread::spawn(move || {
                while let Ok((url, artwork)) = req_rx.recv() {
                    if worker_cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let decoded = audio_discover::fetch_or_load_cover(
                        &cache_dir,
                        &url,
                        artwork.as_deref(),
                        &worker_cancel,
                    )
                    .ok()
                    .and_then(|bytes| {
                        clarora_gpui::focus_notes::render_image(&bytes, Some(160)).ok()
                    });
                    if res_tx.send((url, decoded)).is_err() {
                        break;
                    }
                }
            });
            self.audio.discover.cover_worker = Some(app_state::DiscoverCoverWorker {
                cancel,
                tx: req_tx,
                rx: res_rx,
            });
        }
        if let Some(worker) = &self.audio.discover.cover_worker {
            let _ = worker
                .tx
                .send((feed_url.to_string(), artwork_url.map(str::to_string)));
        }
    }

    pub(super) fn ensure_discover_visible_covers(&mut self) {
        if let Some(feed) = self.audio.discover.active_feed.clone() {
            self.ensure_discover_cover(&feed.feed_url, feed.artwork_url.as_deref());
            return;
        }
        let shows = match &self.audio.discover.search_results {
            Some(list) => list.clone(),
            None => audio_discover::curated_shows(self.audio.discover.category),
        };
        for show in shows {
            self.ensure_discover_cover(&show.feed_url, show.artwork_url.as_deref());
        }
    }

    fn discover_cover_thumb(
        &self,
        feed_url: &str,
        title: &str,
        size_px: f32,
        cx: &Context<Self>,
    ) -> Div {
        let cover = self
            .audio
            .discover
            .covers
            .get(feed_url)
            .and_then(|entry| entry.clone());
        let tile = div()
            .flex_shrink_0()
            .size(px(size_px))
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().primary.opacity(0.10));
        match cover {
            Some(image) => tile.child(img(image).size_full().object_fit(ObjectFit::Cover)),
            None => {
                let monogram = title
                    .trim()
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "♪".to_string());
                tile.flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().primary)
                    .child(monogram)
            }
        }
    }

    pub(super) fn start_discover_search(&mut self, query: String) {
        self.audio.discover.seq = self.audio.discover.seq.wrapping_add(1);
        let id = self.audio.discover.seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.audio.discover.active_feed = None;
        self.audio.discover.error = None;
        self.audio.discover.loading_label = Some(format!("正在搜索「{query}」…"));
        self.audio.discover.worker = Some(app_state::DiscoverWorker { id, cancel, rx });
        std::thread::spawn(move || {
            let result = audio_discover::search_podcasts(&query, &worker_cancel)
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(app_state::DiscoverOutcome::Search(result));
        });
    }

    pub(super) fn start_discover_feed(&mut self, feed_url: String) {
        if self.audio.current_id.is_empty()
            && !self.audio_preview_active()
            && !self.audio.discover.import_target_customized
        {
            self.audio.discover.import_to_current_group = self
                .audio
                .practices
                .iter()
                .any(|r| text(r, "id") == self.audio.practice_id);
        }
        if let Some(cached) = self.audio.discover.feed_cache.get(&feed_url).cloned() {
            self.ensure_discover_cover(&cached.feed_url, cached.artwork_url.as_deref());
            self.audio.discover.active_feed = Some(cached);
            self.audio.discover.error = None;
            self.audio.discover.loading_label = None;
            self.audio.discover.worker = None;
            return;
        }
        self.audio.discover.seq = self.audio.discover.seq.wrapping_add(1);
        let id = self.audio.discover.seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.audio.discover.active_feed = None;
        self.audio.discover.error = None;
        self.audio.discover.loading_label = Some("正在读取节目单集列表…".into());
        self.audio.discover.worker = Some(app_state::DiscoverWorker { id, cancel, rx });
        std::thread::spawn(move || {
            let result = audio_discover::fetch_feed_episodes(&feed_url, &worker_cancel)
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(app_state::DiscoverOutcome::Feed(result));
        });
    }

    pub(super) fn poll_audio_discover(&mut self, _cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if self.page == "listening"
            && self.audio.current_id.is_empty()
            && !self.loads.restore_pending
            && self.cards_ready()
            && self.audio.discover.covers.is_empty()
            && self.audio.discover.cover_pending.is_empty()
        {
            self.ensure_discover_visible_covers();
        }
        let mut arrived_covers = Vec::new();
        let mut cover_disconnected = false;
        if let Some(worker) = &self.audio.discover.cover_worker {
            loop {
                match worker.rx.try_recv() {
                    Ok(item) => arrived_covers.push(item),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        cover_disconnected = true;
                        break;
                    }
                }
            }
        }
        if cover_disconnected {
            self.audio.discover.cover_worker = None;
            self.audio.discover.cover_pending.clear();
        }
        for (url, image) in arrived_covers {
            self.audio.discover.cover_pending.remove(&url);
            if !self.audio.discover.covers.contains_key(&url) {
                self.audio.discover.cover_order.push_back(url.clone());
            }
            self.audio.discover.covers.insert(url, image);
            while self.audio.discover.covers.len() > MAX_MEMORY_COVERS {
                if let Some(evicted) = self.audio.discover.cover_order.pop_front() {
                    self.audio.discover.covers.remove(&evicted);
                } else {
                    break;
                }
            }
            changed = true;
        }
        let preview_outcome = match self
            .audio
            .discover
            .preview_worker
            .as_ref()
            .map(|worker| worker.rx.try_recv())
        {
            Some(Ok(result)) => Some(result),
            Some(Err(mpsc::TryRecvError::Empty)) | None => None,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.audio.discover.preview_worker = None;
                self.audio.discover.preview_loading_url = None;
                changed = true;
                None
            }
        };
        if let Some(result) = preview_outcome
            && let Some(worker) = self.audio.discover.preview_worker.take()
            && worker.id == self.audio.discover.preview_seq
        {
            self.audio.discover.preview_loading_url = None;
            changed = true;
            match result {
                Ok(stream) => {
                    self.save_media_position();
                    self.audio.discover.error = None;
                    self.audio.discover.preview_active = Some(app_state::AudioPreviewActive {
                        feed_url: worker.feed_url.clone(),
                        show_title: worker.show_title.clone(),
                        episode: worker.episode.clone(),
                    });
                    self.audio.discover.preview_active_cue = None;
                    self.audio.discover.preview_follow = true;
                    self.media
                        .player
                        .set("http-proxy", stream.http_proxy.as_deref().unwrap_or(""));
                    self.media.open(
                        PlaybackOwner::AudioPreview,
                        PathBuf::from(&stream.stream_url),
                        0.,
                        0.,
                        false,
                        PlaybackMode::Normal,
                    );
                    self.media.player.set("speed", self.media.rate);
                    if let Some(url) = worker.episode.transcript_url.clone() {
                        self.audio.discover.preview_subtitles = Some(
                            app_state::PreviewSubtitles::start(worker.id, move |cancel| {
                                audio_discover::fetch_preview_subtitles(&url, cancel)
                            }),
                        );
                    }
                }
                Err(error) => {
                    self.audio.discover.preview_active = None;
                    self.audio.discover.error = Some(format!("试听失败：{error}"));
                }
            }
        }
        if self.audio_preview_active() {
            let d = &mut self.audio.discover;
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
            .audio
            .discover
            .worker
            .as_ref()
            .map(|worker| worker.rx.try_recv())
        {
            Some(Ok(outcome)) => outcome,
            Some(Err(mpsc::TryRecvError::Empty)) | None => return changed,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.audio.discover.worker = None;
                self.audio.discover.loading_label = None;
                return true;
            }
        };
        let Some(worker) = self.audio.discover.worker.take() else {
            return changed;
        };
        if worker.id != self.audio.discover.seq {
            return changed;
        }
        self.audio.discover.loading_label = None;
        match outcome {
            app_state::DiscoverOutcome::Search(Ok(shows)) => {
                self.audio.discover.error = None;
                self.audio.discover.search_results = Some(shows);
                self.ensure_discover_visible_covers();
            }
            app_state::DiscoverOutcome::Search(Err(error)) => {
                self.audio.discover.error = Some(error);
            }
            app_state::DiscoverOutcome::Feed(Ok(feed)) => {
                self.audio.discover.error = None;
                self.ensure_discover_cover(&feed.feed_url, feed.artwork_url.as_deref());
                self.audio
                    .discover
                    .feed_cache
                    .insert(feed.feed_url.clone(), feed.clone());
                self.audio.discover.active_feed = Some(feed);
            }
            app_state::DiscoverOutcome::Feed(Err(error)) => {
                self.audio.discover.error = Some(error);
            }
        }
        true
    }

    pub(super) fn toggle_discover_preview(
        &mut self,
        show_title: &str,
        mut episode: PodcastEpisode,
    ) -> Result<()> {
        let audio_url = episode.audio_url.clone();
        if self
            .audio
            .discover
            .preview_active
            .as_ref()
            .is_some_and(|active| active.episode.audio_url == audio_url)
            || self.audio.discover.preview_loading_url.as_deref() == Some(audio_url.as_str())
        {
            self.stop_discover_preview_and_restore();
            return Ok(());
        }
        let parsed = clarora_gpui::web_doc::validate_web_url(&audio_url)?;
        self.stop_discover_preview();
        self.audio.discover.error = None;
        self.audio.discover.preview_seq = self.audio.discover.preview_seq.wrapping_add(1);
        let id = self.audio.discover.preview_seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let url_owned = parsed.as_str().to_string();
        self.loads.restore_pending = false;
        // Freeze the channel fallback before the user opens a different feed.
        if episode.web_url.is_none()
            && let Some(feed) = &self.audio.discover.active_feed
            && audio_discover::looks_like_url(&feed.show_link)
        {
            episode.web_url = Some(feed.show_link.clone());
        }
        let feed_url = self
            .audio
            .discover
            .active_feed
            .as_ref()
            .map(|feed| feed.feed_url.clone())
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        self.audio.discover.preview_loading_url = Some(audio_url);
        self.audio.discover.preview_worker = Some(app_state::DiscoverPreviewWorker {
            id,
            feed_url,
            show_title: show_title.to_string(),
            episode,
            cancel,
            rx,
        });
        std::thread::spawn(move || {
            let result = audio_discover::resolve_preview_stream(&url_owned, &worker_cancel)
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
        Ok(())
    }

    pub(super) fn stop_discover_preview(&mut self) {
        self.audio.discover.preview_active = None;
        self.audio.discover.preview_cues.clear();
        self.audio.discover.preview_scroll.reset(0);
        self.audio.discover.preview_active_cue = None;
        self.audio.discover.preview_loading_url = None;
        self.audio.discover.preview_worker = None;
        self.audio.discover.preview_subtitles = None;
        self.audio.discover.preview_center.reset();
        if self.media.session.owner() == Some(&PlaybackOwner::AudioPreview) {
            self.media.player.set("pause", "yes");
            self.media.release();
        }
    }

    pub(super) fn stop_discover_preview_and_restore(&mut self) {
        let was_preview = self.media.session.owner() == Some(&PlaybackOwner::AudioPreview)
            || self.audio.discover.preview_active.is_some();
        self.stop_discover_preview();
        if was_preview && self.page == "listening" && !self.audio.current_id.is_empty() {
            self.restore_listening();
        }
    }

    pub(super) fn audio_preview_stage(&self, cx: &Context<Self>) -> AnyElement {
        let Some(active) = self.audio.discover.preview_active.as_ref() else {
            return div().flex_1().into_any_element();
        };
        let busy = self.tasks.foreground.is_running();
        let ep = &active.episode;
        let imported = self.audio.discover.imported_urls.contains(&ep.audio_url);
        let mut meta_parts = vec![active.show_title.clone()];
        if !ep.published.is_empty() {
            meta_parts.push(ep.published.clone());
        }
        if let Some(secs) = ep.duration_seconds {
            meta_parts.push(audio_discover::format_duration(secs));
        }
        let meta_text = meta_parts.join(" · ");

        if !self.audio.discover.preview_cues.is_empty() {
            let app = cx.weak_entity();
            self.audio
                .discover
                .preview_scroll
                .set_scroll_handler(move |_, _, cx| {
                    let _ = app.update(cx, |this, cx| {
                        if this.audio.discover.preview_follow {
                            this.audio.discover.preview_follow = false;
                            cx.notify();
                        }
                    });
                });
            let immersive = self.audio.layout == crate::app_state::AudioLayout::Immersive;
            let follow = self.audio.discover.preview_follow;
            let active_idx = self.audio.discover.preview_active_cue;
            let focused = self.audio.discover.preview_center.focused(active_idx, true);
            let transcript = centered_list(
                &self.audio.discover.preview_center,
                self.audio.discover.preview_scroll.clone(),
                follow,
                active_idx,
                cx.processor(move |this, i: usize, _, cx| {
                    let Some(cue) = this.audio.discover.preview_cues.get(i) else {
                        return div().into_any_element();
                    };
                    let active = this.audio.discover.preview_active_cue == Some(i);
                    let (original, translation) = subtitles::languages(std::slice::from_ref(cue));
                    let skill_flags = this.skill_word_matches(&original);
                    let skill_word_spans = if !skill_flags.is_empty() {
                        clarora_gpui::annotations::word_byte_spans(&original)
                    } else {
                        Vec::new()
                    };
                    let skill_accent = design::skill_accent(cx);
                    let emphasis = immersive && focused == Some(i);
                    let font = this.audio.font_size as f32;
                    let distant = immersive && focused.is_some_and(|n| n.abs_diff(i) > 1);
                    let ink = cx.theme().foreground;
                    let muted = cx.theme().muted_foreground;
                    let mut line = div()
                        .flex()
                        .flex_wrap()
                        .gap_x_1()
                        .gap_y_1()
                        .items_center()
                        .when(immersive, |v| v.justify_center())
                        .when(emphasis, |v| v.font_weight(FontWeight::SEMIBOLD));
                    let words = subtitles::words(cue);
                    if words.is_empty() {
                        let start = cue.start;
                        line = line.child(
                            div()
                                .id(("preview-cue-text", i))
                                .cursor_pointer()
                                .text_size(px(if emphasis { font + 6. } else { font }))
                                .text_color(if distant { muted } else { ink })
                                .whitespace_normal()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle(Action::SeekTo(start), window, cx);
                                }))
                                .child(original.clone()),
                        );
                    } else {
                        for (j, word) in words.into_iter().enumerate() {
                            let current = active
                                && word.start <= this.media.snapshot.position
                                && this.media.snapshot.position < word.end;
                            let skill_matched = skill_flags.get(j).copied().unwrap_or(false);
                            let skill_word_range = skill_matched
                                .then(|| skill_word_spans.get(j).cloned())
                                .flatten();
                            let hover_bg = if skill_word_range.is_some() {
                                skill_accent.opacity(0.18)
                            } else {
                                cx.theme().accent
                            };
                            let word_start = word.start;
                            let word_el = div()
                                .id(("preview-audio-word", i * 100000 + j))
                                .text_size(px(if emphasis { font + 6. } else { font }))
                                .px_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_color(if current {
                                    cx.theme().primary
                                } else if distant {
                                    muted
                                } else if immersive && !active {
                                    ink.blend(muted.opacity(0.42))
                                } else {
                                    ink
                                })
                                .when(current, |v| v.bg(cx.theme().accent))
                                .when(skill_matched, |v| {
                                    v.underline()
                                        .text_decoration_2()
                                        .text_decoration_color(skill_accent)
                                        .when(!current, |w| w.text_color(skill_accent))
                                })
                                .hover(move |v| v.bg(hover_bg))
                                .child(word.text)
                                .when(skill_word_range.is_none(), |v| {
                                    v.on_click(cx.listener(move |this, _, window, cx| {
                                        this.handle(Action::SeekTo(word_start), window, cx);
                                    }))
                                });
                            if let Some(word_range) = skill_word_range {
                                line = line.child(this.learning_skill_word_popover(
                                    format!("preview-audio-skill-word-{i}-{j}"),
                                    &original,
                                    word_range,
                                    word_el,
                                    true,
                                    cx,
                                ));
                            } else {
                                line = line.child(word_el);
                            }
                        }
                    }
                    let cue_start = cue.start;
                    let body = div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(line)
                        .when(
                            !this.audio.original_subtitles_only && !translation.is_empty(),
                            |v| {
                                v.child(
                                    div()
                                        .when(immersive, |v| v.text_center())
                                        .text_size(px(if emphasis {
                                            font
                                        } else {
                                            (font - 2.).max(12.)
                                        }))
                                        .text_color(if emphasis {
                                            ink.blend(muted.opacity(0.65))
                                        } else {
                                            muted
                                        })
                                        .whitespace_normal()
                                        .child(translation),
                                )
                            },
                        )
                        .when(immersive, |v| {
                            v.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(clock(cue_start)),
                            )
                        });
                    div()
                        .id(("preview-audio-cue", i))
                        .w_full()
                        .flex()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .rounded_xl()
                        .when(!immersive && active, |row| {
                            row.bg(cx.theme().primary.opacity(0.09))
                        })
                        .when(!immersive, |v| {
                            v.child(
                                div()
                                    .id(("preview-audio-cue-time", i))
                                    .w(px(40.))
                                    .flex_shrink_0()
                                    .pt_1()
                                    .text_xs()
                                    .text_color(muted)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.handle(Action::SeekTo(cue_start), window, cx);
                                    }))
                                    .child(clock(cue_start)),
                            )
                        })
                        .child(body)
                        .into_any_element()
                }),
            )
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(760.));

            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .flex_shrink_0()
                        .px_4()
                        .py_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().muted.opacity(0.45))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(cx.theme().primary.opacity(0.14))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().primary)
                                        .child("在线试听"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(ep.title.clone()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().primary.opacity(0.12))
                                        .text_xs()
                                        .text_color(cx.theme().primary)
                                        .child(format!(
                                            "官方字幕 · {} 句",
                                            self.audio.discover.preview_cues.len()
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .flex_shrink_0()
                                .child(
                                    self.button(
                                        "audio-preview-import",
                                        if imported {
                                            "已导入 · 再导一份"
                                        } else {
                                            "导入到组"
                                        },
                                        Action::DiscoverImportEpisode {
                                            show_title: active.show_title.clone(),
                                            episode: Box::new(ep.clone()),
                                        },
                                        cx,
                                    )
                                    .when(!imported, Button::primary)
                                    .when(imported, Button::outline)
                                    .disabled(busy),
                                )
                                .children(podcast_browser("audio-preview-browser".into(), ep, "")),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(transcript),
                )
                .into_any_element();
        }

        div()
            .id("audio-preview-stage")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(640.))
                    .p_6()
                    .rounded_xl()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted.opacity(0.45))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(cx.theme().primary.opacity(0.14))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().primary)
                                    .child("在线试听中"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(meta_text),
                            )
                            .when(ep.transcript_url.is_some(), |row| {
                                row.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().primary.opacity(0.12))
                                        .text_xs()
                                        .text_color(cx.theme().primary)
                                        .child("含官方字幕"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .child(self.discover_cover_thumb(
                                &active.feed_url,
                                &active.show_title,
                                56.,
                                cx,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_normal()
                                    .child(ep.title.clone()),
                            ),
                    )
                    .when(!ep.summary.is_empty(), |card| {
                        card.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .whitespace_normal()
                                .child(ep.summary.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .pt_1()
                            .child(
                                self.button(
                                    "audio-preview-import",
                                    if imported {
                                        "已导入 · 再导一份"
                                    } else {
                                        "导入到组"
                                    },
                                    Action::DiscoverImportEpisode {
                                        show_title: active.show_title.clone(),
                                        episode: Box::new(ep.clone()),
                                    },
                                    cx,
                                )
                                .when(!imported, Button::primary)
                                .when(imported, Button::outline)
                                .disabled(busy),
                            )
                            .children(podcast_browser("audio-preview-browser".into(), ep, "")),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(cx.theme().primary.opacity(0.08))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .whitespace_normal()
                            .child(if self.audio.discover.preview_subtitles.is_some() {
                                "正在加载官方字幕…"
                            } else {
                                "当前单集暂无可用官方字幕，导入到组后可生成双语字幕。"
                            }),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn audio_discover_panel(&self, cx: &Context<Self>) -> Div {
        let home = self.audio.current_id.is_empty()
            && !self.audio_preview_active()
            && self.audio.discover.active_feed.is_some();
        let busy = self.tasks.foreground.is_running();
        let discover = &self.audio.discover;
        let current_group_name = self
            .audio
            .practices
            .iter()
            .find(|r| text(r, "id") == self.audio.practice_id)
            .map(|r| text(r, "name"));

        let mut card = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_3()
            .w_full()
            .min_w_0()
            .when(!home, |card| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("发现公开英语音频"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("点单集即可流式试听，喜欢的再导入精听"),
                                ),
                        )
                        .child(
                            self.button("discover-close", "收起", Action::AudioDiscoverToggle, cx)
                                .ghost(),
                        ),
                )
            })
            .when(discover.last_imported_audio.is_some() && !busy, |card| {
                card.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(cx.theme().primary.opacity(0.08))
                        .border_1()
                        .border_color(cx.theme().primary.opacity(0.28))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("已导入新音频，可继续挑选或立即精听"),
                        )
                        .child(
                            self.button(
                                "discover-study-imported",
                                "立即精听 →",
                                Action::DiscoverStudyImported,
                                cx,
                            )
                            .primary(),
                        ),
                )
            })
            .when(!home, |card| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.inputs[InputKey::AudioDiscoverSearch]).small(),
                            ),
                        )
                        .child(
                            self.button(
                                "discover-search-submit",
                                "搜索",
                                Action::DiscoverSearch,
                                cx,
                            )
                            .outline(),
                        )
                        .when(discover.search_results.is_some(), |row| {
                            row.child(
                                self.button(
                                    "discover-search-clear",
                                    "精选",
                                    Action::DiscoverClearSearch,
                                    cx,
                                )
                                .ghost(),
                            )
                        }),
                )
            });

        if let Some(label) = &discover.loading_label {
            card = card.child(
                div()
                    .px_3()
                    .py_3()
                    .rounded_md()
                    .bg(cx.theme().accent)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(label.clone()),
            );
        }

        if let Some(error) = &discover.error {
            card = card.child(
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
                    .child(div().text_sm().text_color(cx.theme().danger).child(error.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("如连接海外播客源超时，请检查系统代理设置，或直接粘贴可访问的 RSS 链接。"),
                    ),
            );
        }

        if let Some(feed) = &discover.active_feed {
            let show_title = feed.show_title.clone();
            let target_label = if discover.import_to_current_group
                && let Some(group_name) = &current_group_name
            {
                format!("导入到当前组「{group_name}」")
            } else {
                format!(
                    "按节目名建组「{}」",
                    audio_discover::sanitize_episode_name(&show_title)
                )
            };
            card = card
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_shrink_0()
                        .child(self.discover_back_button(
                            "discover-back-shows",
                            "← 节目列表",
                            Action::DiscoverBackToShows,
                            cx,
                        ))
                        .when(current_group_name.is_some(), |row| {
                            row.child(
                                self.button(
                                    "discover-toggle-target",
                                    target_label,
                                    Action::DiscoverToggleTargetGroup,
                                    cx,
                                )
                                .ghost()
                                .tooltip(
                                    "点击切换：按播客节目自动建组，或直接导入当前选中的练习组",
                                ),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_3()
                        .pb_2()
                        .flex_shrink_0()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(self.discover_cover_thumb(&feed.feed_url, &feed.show_title, 60., cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(feed.show_title.clone()),
                                )
                                .when(!feed.show_author.is_empty(), |box_el| {
                                    box_el.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(feed.show_author.clone()),
                                    )
                                })
                                .when(!feed.show_summary.is_empty(), |box_el| {
                                    box_el.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .whitespace_normal()
                                            .line_clamp(2)
                                            .child(feed.show_summary.clone()),
                                    )
                                }),
                        ),
                );

            let mut episodes_col = div()
                .id("discover-episodes-scroll")
                .flex_1()
                .min_h_0()
                .when(!home, |v| v.overflow_y_scroll())
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .min_w_0();
            for (idx, ep) in feed.episodes.iter().enumerate() {
                let previewing = discover
                    .preview_active
                    .as_ref()
                    .is_some_and(|active| active.episode.audio_url == ep.audio_url);
                let preview_loading =
                    discover.preview_loading_url.as_deref() == Some(ep.audio_url.as_str());
                let imported = discover.imported_urls.contains(&ep.audio_url);
                let mut meta_parts = Vec::new();
                if !ep.published.is_empty() {
                    meta_parts.push(ep.published.clone());
                }
                if let Some(secs) = ep.duration_seconds {
                    meta_parts.push(audio_discover::format_duration(secs));
                }
                let meta_text = meta_parts.join(" · ");
                let has_transcript = ep.transcript_url.is_some();
                let preview_action = Action::DiscoverPreview {
                    show_title: show_title.clone(),
                    episode: Box::new(ep.clone()),
                };
                let card_preview_action = preview_action.clone();
                let import_action = Action::DiscoverImportEpisode {
                    show_title: show_title.clone(),
                    episode: Box::new(ep.clone()),
                };
                let owner_import = cx.entity().downgrade();

                episodes_col = episodes_col.child(
                    div()
                        .id(SharedString::from(format!("discover-ep-{idx}")))
                        .w_full()
                        .min_w_0()
                        .p_3()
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
                        .hover(|s| s.bg(cx.theme().accent.opacity(0.55)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(card_preview_action.clone(), window, cx);
                        }))
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_normal()
                                        .child(ep.title.clone()),
                                )
                                .children(podcast_browser(
                                    format!("discover-browser-{idx}"),
                                    ep,
                                    &feed.show_link,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .when(!meta_text.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(meta_text),
                                    )
                                })
                                .when(has_transcript, |row| {
                                    row.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(cx.theme().primary.opacity(0.12))
                                            .text_xs()
                                            .text_color(cx.theme().primary)
                                            .child("含官方字幕"),
                                    )
                                }),
                        )
                        .when(!ep.summary.is_empty(), |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .whitespace_normal()
                                    .line_clamp(2)
                                    .child(ep.summary.clone()),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .pt_1()
                                .child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .bg(if previewing || preview_loading {
                                            cx.theme().primary.opacity(0.14)
                                        } else {
                                            cx.theme().muted
                                        })
                                        .text_color(if previewing || preview_loading {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(if preview_loading {
                                            "缓冲中…"
                                        } else if previewing {
                                            "❚❚ 试听中"
                                        } else {
                                            "▶ 试听"
                                        }),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "discover-ep-import-{idx}"
                                    )))
                                    .small()
                                    .label(if imported {
                                        "✓ 已导入"
                                    } else {
                                        "导入到组"
                                    })
                                    .when(previewing && !imported, Button::primary)
                                    .when(!previewing && !imported, Button::outline)
                                    .when(imported, Button::ghost)
                                    .disabled(busy)
                                    .on_click(
                                        move |_, window, cx| {
                                            cx.stop_propagation();
                                            let _ = owner_import.update(cx, |app, cx| {
                                                app.handle(import_action.clone(), window, cx)
                                            });
                                        },
                                    ),
                                ),
                        ),
                );
            }
            return card.child(episodes_col);
        }

        // Category pills (only when browsing curated recommendations).
        if discover.search_results.is_none() {
            let mut pills = div().flex().flex_wrap().gap_1p5();
            for cat in Category::ALL {
                pills = pills.child(
                    self.button(
                        format!("discover-cat-{cat:?}"),
                        cat.label(),
                        Action::DiscoverCategory(cat),
                        cx,
                    )
                    .outline()
                    .selected(discover.category == cat),
                );
            }
            card = card.child(pills);
        }

        let shows = match &discover.search_results {
            Some(results) => results.clone(),
            None => audio_discover::curated_shows(discover.category),
        };

        if shows.is_empty() && discover.loading_label.is_none() {
            return card.child(
                div()
                    .py_6()
                    .text_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("没有找到匹配的播客，换个英文关键词或直接粘贴 RSS 链接试试。"),
            );
        }

        let mut list = div()
            .id("discover-shows-scroll")
            .flex_1()
            .min_h_0()
            .when(!home, |v| v.overflow_y_scroll())
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w_0();
        for (idx, show) in shows.into_iter().enumerate() {
            let feed_url = show.feed_url.clone();
            let has_transcript = show.has_official_transcript
                || discover
                    .feed_cache
                    .get(&feed_url)
                    .is_some_and(|feed| feed.episodes.iter().any(|ep| ep.transcript_url.is_some()));
            let mut badge_parts = Vec::new();
            if !show.level.is_empty() {
                badge_parts.push(show.level.clone());
            }
            if !show.typical_duration.is_empty() {
                badge_parts.push(show.typical_duration.clone());
            }
            let badge = badge_parts.join(" · ");
            let cover_thumb = self.discover_cover_thumb(&feed_url, &show.title, 48., cx);
            list = list.child(
                div()
                    .id(SharedString::from(format!("discover-show-{idx}")))
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .hover(|s| s.bg(cx.theme().accent))
                    .cursor_pointer()
                    .flex()
                    .items_start()
                    .gap_3()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle(Action::DiscoverOpenFeed(feed_url.clone()), window, cx);
                    }))
                    .child(cover_thumb)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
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
                                            .child(show.title),
                                    )
                                    .when(has_transcript, |row| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(cx.theme().primary.opacity(0.14))
                                                .text_xs()
                                                .text_color(cx.theme().primary)
                                                .child("含官方字幕"),
                                        )
                                    }),
                            )
                            .when(!show.author.is_empty() || !badge.is_empty(), |card| {
                                card.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1p5()
                                        .when(!show.author.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(show.author),
                                            )
                                        })
                                        .when(!badge.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(cx.theme().accent)
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(badge),
                                            )
                                        }),
                                )
                            })
                            .when(!show.summary.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .whitespace_normal()
                                        .child(show.summary),
                                )
                            }),
                    ),
            );
        }
        card.child(list)
    }
}
