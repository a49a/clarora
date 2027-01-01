//! Video playback and sentence-repeat coordination.
use super::*;
use clarora_gpui::media::SEEK_STEP;

#[derive(PartialEq, Eq)]
pub(super) struct PartConfirmation {
    next: bool,
    path: PathBuf,
    base: String,
    current: usize,
    target: usize,
    number: u32,
    title: String,
}

impl AppView {
    pub(super) fn start_part(&mut self, index: usize) {
        self.start_part_with(index, false, true);
    }
    pub(super) fn start_part_from_start(&mut self, index: usize) {
        self.start_part_with(index, false, false);
    }
    pub(super) fn start_part_from(&mut self, index: usize, from_end: bool) {
        self.start_part_with(index, from_end, false);
    }
    pub(super) fn start_part_next(&mut self, index: usize) {
        self.start_part_with(index, false, false);
    }
    pub(super) fn same_media_path(left: &Path, right: &Path) -> bool {
        video_progress::same_media_path(left, right)
    }
    /// Subtitles may be stored under the active typed MediaInstance, a source
    /// key, or the legacy path key. `load` already resolves the instance first;
    /// probing it directly as well keeps a just-installed instance revision from
    /// being mistaken for "no subtitles" during an automatic part switch.
    fn has_video_subtitles(&self, path: &Path) -> bool {
        video_subtitles::load(&self.lib, path).is_ok_and(|cues| !cues.is_empty())
            || clarora_gpui::video_model::instance_for_path(&self.lib, path)
                .ok()
                .flatten()
                .is_some_and(|instance| {
                    video_subtitles::load_for_instance(&self.lib, path, &instance)
                        .is_ok_and(|cues| !cues.is_empty())
                })
    }
    /// Whether automatic next-part playback may start for the current snapshot.
    /// The caller passes the snapshot it just judged, not the previous frame's
    /// `self.media.snapshot`, which may still describe the file being left.
    pub(super) fn can_auto_advance_video(&self, snapshot: &Playback) -> bool {
        self.video_section() == app_state::VideoSection::Study
            && (self.video.auto_next_part
                || matches!(
                    self.media.session.mode,
                    PlaybackMode::Group | PlaybackMode::AcrossGroups
                ))
            && snapshot.error.is_empty()
            && !self.tasks.foreground.is_running()
            && self
                .media
                .session
                .path
                .as_ref()
                .is_some_and(|path| Self::same_media_path(path, Path::new(&snapshot.path)))
    }
    /// Open the next part, then the next video in the current list (wrapping
    /// within the group or across all groups when loop mode requires it).
    /// Returns whether a switch was started; the sentence-repeat mode is preserved.
    pub(super) fn advance_video_auto(&mut self) -> bool {
        let Some(current_path) = self.media.session.path.clone() else {
            return false;
        };
        if let Some(next) = self
            .video
            .series
            .as_ref()
            .and_then(|series| series.next_for(&current_path))
        {
            self.start_part_next(next);
            return true;
        }
        let mode = self.media.session.mode;
        let current_group = self.playing_video_group().to_string();
        let Some((next_id, next_group)) = self.next_video_in_collection(&current_path, mode) else {
            return false;
        };
        let same_video = self.video.collection.selected.as_deref() == Some(next_id.as_str());
        if same_video {
            if self
                .video
                .series
                .as_ref()
                .is_some_and(|series| series.parts.len() > 1)
            {
                self.start_part_next(0);
                return true;
            }
            if !self.open_auto_next(current_path) {
                return false;
            }
            self.video.tools_open = false;
            return true;
        }
        let Ok(mut videos) = video_library::Collection::load(&self.lib) else {
            return false;
        };
        let Ok(video) = videos.select(&next_id) else {
            return false;
        };
        if videos.save(&self.lib).is_err() {
            return false;
        }
        self.video.collection = videos;
        let crossed_group = next_group != current_group;
        if crossed_group && !self.video.group.is_empty() {
            self.video.group = next_group;
        }
        let Some(next_path) = video.resume_path() else {
            return false;
        };
        if !self.open_auto_next(next_path) {
            return false;
        }
        self.video.tools_open = false;
        self.report_status(
            FeedbackKind::Info,
            if crossed_group {
                format!("已跨组播放下一视频：{}", video.title)
            } else {
                format!("已自动播放下一视频：{}", video.title)
            },
        );
        true
    }
    pub(crate) fn playing_video_group(&self) -> &str {
        self.video
            .collection
            .active()
            .map(|v| {
                if v.group.is_empty() {
                    video_library::UNGROUPED
                } else {
                    &v.group
                }
            })
            .unwrap_or(&self.video.group)
    }
    pub(crate) fn video_queue(&self) -> impl Iterator<Item = &video_library::Video> {
        let group = self.playing_video_group();
        self.video
            .collection
            .items
            .iter()
            .filter(move |v| video_library::matches_group(v, group))
    }
    fn next_video_in_collection(
        &self,
        current_path: &Path,
        mode: PlaybackMode,
    ) -> Option<(String, String)> {
        video_library::next_video_in_loop(
            &self.video.collection.items,
            &self.video.collection.groups,
            self.playing_video_group(),
            self.video.collection.selected.as_deref(),
            current_path,
            mode.index(),
            |video| {
                !self.video.star_only
                    || clarora_gpui::video_stars::video_starred_in(&self.video.starred_keys, video)
            },
            |video| video.resume_path().is_some(),
        )
    }
    fn start_part_with(&mut self, index: usize, from_end: bool, resume: bool) {
        self.video.part_confirmation = None;
        if self.tasks.foreground.is_running() {
            self.report_status(FeedbackKind::Error, "请先完成或取消当前前台任务".into());
            return;
        }
        let Some(mut series) = self.video.series.clone() else {
            return;
        };
        if index >= series.parts.len() {
            return;
        }
        self.save_media_position();
        self.save_video_progress();
        let reading = resume.then(|| self.part_reading(&series, index)).flatten();
        let position = if resume && !from_end {
            self.part_resume_position(&series, index).unwrap_or(0.)
        } else {
            0.
        };
        if let Some(path) = self.tasks.downloads.cached(&series, index) {
            series.parts[index].path = Some(path.clone());
            series.current = Some(index);
            self.video.series = Some(series);
            let panel = self.video.tab;
            let restore_tab = reading.is_some();
            if self.open_part_video_at(path, position, from_end, reading, true, false) {
                if !restore_tab {
                    self.video.tab = panel;
                }
                if !from_end && self.video.sentence_repeat.is_none() {
                    self.media.player.set("pause", "no");
                }
                self.report_status(
                    FeedbackKind::Info,
                    if from_end {
                        format!("正在定位 P{} 的最后一句", index + 1)
                    } else if resume && position > 0.01 {
                        format!("继续播放 P{}", index + 1)
                    } else if let Some(total) = self.video.sentence_repeat {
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
            return;
        }
        let origin = self.media.session.revision();
        let group = self.video.group.clone();
        let downloads = self.tasks.downloads.clone();
        let target = match self
            .video
            .collection
            .items
            .iter()
            .find(|video| {
                video
                    .series
                    .as_ref()
                    .is_some_and(|candidate| candidate.base == series.base)
            })
            .map(|video| video.id.clone())
        {
            Some(favorite) => {
                let Some(part_number) = series.parts.get(index).map(|part| part.number) else {
                    return;
                };
                let slot = series
                    .parts
                    .get(index)
                    .and_then(|part| part.path.clone())
                    .or_else(|| {
                        series.url(index).ok().and_then(|_url| {
                            clarora_gpui::video_source::Origin::from_bilibili_series(&series, index)
                                .ok()
                                .and_then(|origin| origin.restore_path(&self.lib).ok())
                        })
                    });
                let Some(slot) = slot else {
                    self.report_status(
                        FeedbackKind::Error,
                        "无法确定分P下载槽位，请重新读取选集".into(),
                    );
                    return;
                };
                match clarora_gpui::video_model::ensure_target_slot(
                    &self.lib,
                    &favorite,
                    &clarora_gpui::video_model::PartKey::BilibiliPart(part_number),
                    &slot,
                ) {
                    Ok(target) => Some(target),
                    Err(error) => {
                        self.report_status(
                            FeedbackKind::Error,
                            format!("无法建立分P任务目标：{error}"),
                        );
                        return;
                    }
                }
            }
            None => None,
        };
        self.begin_scoped(
            TaskScope::Application,
            &format!("正在准备 P{}…", index + 1),
            move |lib, cancel, _| {
                let path = downloads.obtain(&lib, &series, index, &cancel)?;
                Ok(Outcome::PartVideo {
                    series,
                    index,
                    path,
                    target,
                    origin,
                    from_end,
                    resume,
                    group,
                })
            },
        );
    }
    fn attach_downloaded_subtitles(&mut self, video: &Path) {
        if video_subtitles::load(&self.lib, video).is_ok_and(|cues| !cues.is_empty()) {
            return;
        }
        let Some(subtitle) = process::downloaded_subtitle(video) else {
            return;
        };
        let result = (|| -> Result<Vec<Cue>> {
            let body = fs::read_to_string(&subtitle)
                .with_context(|| format!("无法读取下载字幕：{}", subtitle.display()))?;
            let mut cues = subtitles::parse(&body);
            cues.sort_by(|a, b| a.start.total_cmp(&b.start));
            ensure!(!cues.is_empty(), "下载的字幕没有有效时间轴");
            video_subtitles::save(&self.lib, video, &cues, &process::cancel_token())?;
            Ok(cues)
        })();
        match result {
            Ok(cues) => self.report_status(
                FeedbackKind::Info,
                format!("已使用视频自带字幕 · {} 句", cues.len()),
            ),
            Err(error) => self.report_status(
                FeedbackKind::Info,
                format!("视频已下载，但自带字幕未导入：{error:#}"),
            ),
        }
    }
    pub(super) fn open(&mut self, path: PathBuf) -> bool {
        self.open_at(path, 0., false)
    }
    #[cfg(feature = "probes")]
    pub(super) fn open_downloaded_video(&mut self, path: PathBuf, group: &str) -> bool {
        self.open_downloaded_video_with_origin(path, group, None)
    }
    pub(super) fn open_downloaded_video_with_origin(
        &mut self,
        path: PathBuf,
        group: &str,
        origin: Option<clarora_gpui::video_source::Origin>,
    ) -> bool {
        self.open_at_start(path, 0., false, false, Some(group), origin, true)
    }
    pub(super) fn open_at(&mut self, path: PathBuf, position: f64, paused: bool) -> bool {
        self.open_at_start(path, position, paused, false, None, None, false)
    }
    #[cfg(feature = "probes")]
    pub(super) fn open_part_video(&mut self, path: PathBuf, from_end: bool) -> bool {
        self.open_at_start(path, 0., false, from_end, None, None, false)
    }
    pub(super) fn open_part_video_at(
        &mut self,
        path: PathBuf,
        position: f64,
        from_end: bool,
        reading: Option<clarora_gpui::video_progress::Reading>,
        autoplay: bool,
        fresh_download: bool,
    ) -> bool {
        if !self.open_at_start(
            path,
            position,
            !autoplay,
            from_end,
            None,
            None,
            fresh_download,
        ) {
            return false;
        }
        if let Some(reading) = reading {
            self.video.tab = reading.tab.min(3);
            self.video.transcript_open = reading.transcript_open;
            self.video.reading_restore = Some(reading);
        }
        true
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_at_start(
        &mut self,
        path: PathBuf,
        position: f64,
        paused: bool,
        mut from_end: bool,
        download_group: Option<&str>,
        download_origin: Option<clarora_gpui::video_source::Origin>,
        fresh_download: bool,
    ) -> bool {
        self.save_parts_anchor();
        self.stop_video_discover_preview();
        self.video.picture_click = None;
        self.video.seek_dragging = false;
        self.audio.clip_draft_source = None;
        self.learning_skills.open_word_popover = None;
        // A restore snapshot belongs to the file being opened; callers that
        // want one install it after this reset.
        self.video.reading_restore = None;
        let result = (|| -> Result<_> {
            let mut videos = video_library::Collection::load(&self.lib)?;
            let (series, group) = match download_group {
                Some(group) => (None, group),
                None => (self.video.series.as_ref(), self.video.group.as_str()),
            };
            let ids = videos.activate_in_group_with_origin(
                &[path],
                series,
                group,
                download_origin.as_ref(),
            )?;
            let video = videos.select(&ids[0])?;
            videos.save(&self.lib)?;
            self.video.collection = videos;
            Ok(video)
        })();
        let video = match result {
            Ok(video) => video,
            Err(e) => {
                self.report_status(FeedbackKind::Error, format!("无法选择视频：{e:#}"));
                return false;
            }
        };
        let path = video.path;
        // B4: the active playback target is a typed binding, not the current
        // selected index or Series.base.
        let _ = clarora_gpui::video_model::record_active(&self.lib, &video.id, &path);
        self.video.progress_key = Some(video_progress::item_key(&self.video.collection, &path));
        self.reset_audio_sentence_request();
        self.reset_video_sentence_request();
        self.video.series = video.series;
        if let Some(cancel) = self.audio.waveform_cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.audio.waveform = None;
        self.audio.waveform_rx = None;
        self.audio.key_points.clear();
        if let Some(series) = &mut self.video.series {
            series.current = series.parts.iter().position(|p| {
                p.path
                    .as_deref()
                    .is_some_and(|candidate| Self::same_media_path(candidate, &path))
            });
            let _ = series.save(&self.lib);
        }
        let parts_key = self.video.series.as_ref().map(|series| {
            clarora_gpui::video_model::parts_key_for_series_lib(
                &self.lib,
                &self.video.collection,
                series,
            )
            .ok()
            .flatten()
            .unwrap_or_else(|| video_progress::series_key(series))
        });
        if parts_key != self.video.parts_series_key {
            self.video.parts_series_key = parts_key;
            self.restore_parts_anchor(self.video.parts_series_key.as_deref());
        }
        // Persistent video loop policies survive loading another video.
        let mode = if self.video.sentence_repeat.is_none()
            && matches!(
                self.video.repeat_mode,
                PlaybackMode::Track | PlaybackMode::Group | PlaybackMode::AcrossGroups
            ) {
            self.video.repeat_mode
        } else {
            PlaybackMode::Normal
        };
        let _ = clarora_gpui::local_cache::clear_manual_deletion(&self.lib, &path);
        self.video.section = crate::app_state::VideoSection::Study;
        self.video.path = Some(path.clone());
        self.attach_downloaded_subtitles(&path);
        if clarora_gpui::video_repeat::fresh_download_without_subtitles_clears(
            fresh_download,
            self.video.series.is_some(),
            self.has_video_subtitles(&path),
            self.video.sentence_repeat,
        ) {
            self.clear_video_sentence_repeat();
            from_end = false;
            self.report_status(
                FeedbackKind::Info,
                "下载的视频没有字幕，已切换为正常播放".into(),
            );
        }
        self.video.completion_marked = false;
        self.media.open(
            PlaybackOwner::Video,
            path.clone(),
            position,
            0.,
            paused || self.video.sentence_repeat.is_some() || from_end,
            mode,
        );
        self.audio.cues.clear();
        self.audio.current_id.clear();
        self.load_video_subtitles(&path);
        if self.video.sentence_repeat.is_some() || from_end {
            let resume_at =
                (!from_end && position.is_finite() && position > 0.01).then_some(position);
            self.video.pending_start = Some(app_state::PendingVideoStart {
                revision: self.media.session.revision(),
                path: path.clone(),
                paused,
                from_end,
                seek_to: None,
                selected_time: resume_at,
                within_sentence_seek: resume_at,
            });
            if from_end {
                self.report_status(
                    FeedbackKind::Info,
                    "正在等待上一视频字幕，从最后一句开始播放".into(),
                );
            }
        } else if position.is_finite() && position > 0.01 {
            self.video.pending_start = Some(app_state::PendingVideoStart {
                revision: self.media.session.revision(),
                path: path.clone(),
                paused,
                from_end: false,
                seek_to: Some(position),
                selected_time: None,
                within_sentence_seek: None,
            });
        }
        if self.video.series.is_none() {
            let _ = self.lib.set_setting("bilibili_series", "");
        }
        true
    }
    pub(super) fn prepare_video_material(&mut self, scope: video_qa::Scope) -> Result<()> {
        let path = self.media.session.path.as_ref().context("请先打开视频")?;
        match video_qa::build_for_lib(
            &self.lib,
            path,
            &self.video.cues,
            scope,
            self.media.snapshot.position,
            &self.media.snapshot.subtitle,
        ) {
            Ok(material) => {
                self.video.material = Some(material);
                self.video.material_error.clear();
                Ok(())
            }
            Err(error) => {
                self.video.material = None;
                self.video.material_error = error.to_string();
                Err(error)
            }
        }
    }
    /// Re-read the current video's annotations from its MediaInstance. Called
    /// when the video (and therefore the instance) changes and after an
    /// explicit annotation edit; rendering only reads the cached vectors.
    pub(super) fn refresh_video_annotations(&mut self) {
        let instance = self
            .video
            .path
            .as_ref()
            .and_then(|path| {
                clarora_gpui::video_model::instance_for_path(&self.lib, path)
                    .ok()
                    .flatten()
            })
            .unwrap_or_default();
        let changed = instance != self.video.annotation_instance;
        if changed {
            self.video.annotation_editor = None;
        }
        self.video.annotation_instance = instance;
        self.video.annotations = if self.video.annotation_instance.is_empty() {
            Vec::new()
        } else {
            match clarora_gpui::annotations::list(
                &self.lib,
                clarora_gpui::annotations::VIDEO,
                &self.video.annotation_instance,
            ) {
                Ok(annotations) => annotations,
                Err(error) => {
                    eprintln!("无法读取视频批注：{error:#}");
                    Vec::new()
                }
            }
        };
        self.video.rebuild_annotation_cues();
    }

    pub(super) fn load_video_subtitles(&mut self, path: &std::path::Path) {
        self.refresh_video_annotations();
        let selected_time = self
            .video
            .pending_start
            .as_ref()
            .filter(|p| p.revision == self.media.session.revision())
            .and_then(|p| p.selected_time);
        let within_sentence_seek = self
            .video
            .pending_start
            .as_ref()
            .filter(|p| p.revision == self.media.session.revision())
            .and_then(|p| p.within_sentence_seek);
        let from_end = self
            .video
            .pending_start
            .as_ref()
            .filter(|p| p.revision == self.media.session.revision())
            .is_some_and(|p| p.from_end);
        let paused = self
            .video
            .pending_start
            .as_ref()
            .filter(|p| p.revision == self.media.session.revision())
            .map(|p| p.paused)
            .unwrap_or_else(|| self.media.player.snapshot().paused);
        self.reset_video_sentence_request();
        if self.media.session.is_video()
            && (self.video.sentence_repeat.is_some() || from_end)
            && self.media.session.path.as_deref() == Some(path)
        {
            self.video.pending_start = Some(app_state::PendingVideoStart {
                revision: self.media.session.revision(),
                path: path.into(),
                paused,
                from_end,
                seek_to: None,
                selected_time,
                within_sentence_seek,
            });
            self.media.player.set("pause", "yes");
            self.report_status(
                FeedbackKind::Info,
                if from_end {
                    "正在等待当前视频字幕，以定位最后一句".into()
                } else {
                    format!(
                        "已保留{}，等待当前视频字幕；无字幕时可生成或导入",
                        self.video
                            .sentence_repeat
                            .map(clarora_gpui::video_repeat::label)
                            .unwrap_or_else(|| "逐句重复".into())
                    )
                },
            );
        }
        self.video.caption_source = VideoCaptionSource::Transcript;
        self.video.material = None;
        self.video.material_error.clear();
        self.video.set_cues(vec![]);
        self.refresh_saved_ranges();
        self.refresh();
        self.video.tab = 0;
    }
    pub(super) fn leave_video_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.video.picture_click = None;
        if !self.video.fullscreen {
            return;
        }
        if self.video.fullscreen_owned && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.video.fullscreen = false;
        self.video.fullscreen_owned = false;
        self.video.fullscreen_seen = false;
        window.focus(&self.focus, cx);
    }
    pub(super) fn clear_video_sentence_repeat(&mut self) {
        self.reset_video_sentence_request();
        self.video.sentence_repeat = None;
    }
    pub(super) fn remember_video_repeat_before_clip(&mut self) {
        if self.video.clip_saved_repeat_mode.is_none()
            && self.media.session.mode != PlaybackMode::Ab
        {
            self.video.clip_saved_repeat_mode = Some(self.media.session.mode);
        }
        if self.video.clip_saved_sentence_repeat.is_none() {
            self.video.clip_saved_sentence_repeat = Some(self.video.sentence_repeat);
        }
        self.clear_video_sentence_repeat();
    }
    pub(super) fn restore_video_repeat_after_clip(&mut self, seek_pos: Option<f64>) {
        let restored_mode = self
            .video
            .clip_saved_repeat_mode
            .take()
            .filter(|mode| *mode != PlaybackMode::Ab)
            .unwrap_or(PlaybackMode::Normal);
        if self.media.session.mode == PlaybackMode::Ab {
            self.media.session.mode = restored_mode;
        }
        self.video.repeat_mode = match self.media.session.mode {
            PlaybackMode::Track | PlaybackMode::Group | PlaybackMode::AcrossGroups => {
                self.media.session.mode
            }
            _ => PlaybackMode::Normal,
        };
        if let Some(start) = seek_pos {
            self.media
                .player
                .command(["seek".into(), start.to_string(), "absolute+exact".into()]);
        }
        if let Some(Some(total)) = self.video.clip_saved_sentence_repeat.take() {
            let _ = self.start_video_sentence_repeat(None, Some(total));
        }
    }
    pub(super) fn reset_video_sentence_request(&mut self) {
        self.video.part_confirmation = None;
        self.video.seek_drag_target = None;
        self.video.pending_start = None;
        if self.media.session.video_sentence().is_some() {
            self.media.session.set_video_sentence(None);
            self.media.player.clear_sentence_repeat();
        }
    }
    pub(super) fn video_playback_paused(&self) -> bool {
        self.video
            .pending_start
            .as_ref()
            .filter(|p| p.revision == self.media.session.revision())
            .map(|p| p.paused)
            .unwrap_or_else(|| self.media.player.snapshot().paused)
    }
    pub(super) fn toggle_pending_video_start(&mut self) -> bool {
        if self.page == "video"
            && self.media.session.is_video()
            && let Some(pending) = self
                .video
                .pending_start
                .as_mut()
                .filter(|p| p.revision == self.media.session.revision())
        {
            pending.paused = !pending.paused;
            return true;
        }
        false
    }
    pub(super) fn poll_pending_video_start(&mut self) -> bool {
        let Some(pending) = self.video.pending_start.as_ref() else {
            return false;
        };
        if self.page != "video"
            || !self.media.session.is_video()
            || pending.revision != self.media.session.revision()
            || self.video.path.as_ref() != Some(&pending.path)
            || self.media.session.path.as_ref() != Some(&pending.path)
        {
            self.video.pending_start = None;
            return true;
        }
        let state = self.media.player.snapshot();
        if !self.media.matches_snapshot(&state)
            || !Self::same_media_path(Path::new(&state.path), &pending.path)
            || !state.duration.is_finite()
            || state.duration <= 0.
            || !state.error.is_empty()
        {
            return false;
        }
        if let Some(position) = pending.seek_to {
            let target = position.clamp(0., state.duration);
            if (state.position - target).abs() <= 0.09 {
                let paused = pending.paused;
                self.video.pending_start = None;
                self.media
                    .player
                    .set("pause", if paused { "yes" } else { "no" });
                return true;
            }
            if (target - position).abs() > 0.001 {
                if let Some(pending) = self.video.pending_start.as_mut() {
                    pending.seek_to = Some(target);
                }
                self.media.player.command([
                    "seek".into(),
                    target.to_string(),
                    "absolute+exact".into(),
                ]);
            }
            return false;
        }
        let index = if let Some(time) = pending.selected_time {
            clarora_gpui::video_repeat::at_or_next(
                &self.video.cues,
                time.clamp(0., state.duration),
                state.duration,
            )
        } else if pending.from_end {
            clarora_gpui::video_repeat::adjacent(
                &self.video.cues,
                state.duration,
                false,
                state.duration,
            )
        } else {
            clarora_gpui::video_repeat::first(&self.video.cues, state.duration)
        };
        let Some(index) = index else {
            return false;
        };
        let paused = pending.paused;
        let within_sentence_seek = pending.within_sentence_seek;
        if self.video.sentence_repeat.is_none() {
            let position = self.video.cues[index].start;
            self.video.pending_start.as_mut().unwrap().seek_to = Some(position);
            self.media.player.command([
                "seek".into(),
                position.to_string(),
                "absolute+exact".into(),
            ]);
            self.video.active = Some(index);
            if self.video.follow {
                self.video.center.request(index);
            }
            return true;
        }
        self.video.pending_start = None;
        let started = (|| -> Result<()> {
            let total = self.video.sentence_repeat.or_else(|| {
                self.media
                    .session
                    .video_sentence()
                    .and_then(|session| session.total)
            });
            self.start_video_sentence_repeat(Some(index), total)?;
            if let Some(position) = within_sentence_seek {
                self.media
                    .session
                    .video_sentence()
                    .context("尚未建立重复句")?
                    .seek(
                        &self.media.player,
                        &PathBuf::from(&state.path),
                        &self.video.cues,
                        position,
                        state.duration,
                    )?;
            }
            Ok(())
        })();
        match started {
            Ok(()) => {
                self.media
                    .player
                    .set("pause", if paused { "yes" } else { "no" });
            }
            Err(error) => {
                self.clear_video_sentence_repeat();
                self.report_status(FeedbackKind::Error, format!("恢复逐句重复失败：{error:#}"));
            }
        }
        true
    }
    pub(super) fn seek_video_timeline_repeat(&mut self, time: f64) -> Result<()> {
        ensure!(time.is_finite(), "播放位置无效");
        let path = self.video.path.clone().context("请先打开视频")?;
        ensure!(
            self.media.session.is_video() && self.media.session.path.as_ref() == Some(&path),
            "视频正在切换"
        );
        let paused = self.video_playback_paused();
        let state = self.media.player.snapshot();
        let session = self
            .media
            .session
            .video_sentence()
            .filter(|session| session.total.is_some());
        let pending = self
            .video
            .pending_start
            .as_ref()
            .filter(|p| p.revision == self.media.session.revision());
        let from_end = session.is_none() && pending.is_some_and(|pending| pending.from_end);
        let anchor = session
            .map(|session| session.range.0)
            .or_else(|| pending.and_then(|pending| pending.selected_time))
            .or_else(|| {
                (self.media.matches_snapshot(&state)
                    && state.path == path.to_string_lossy()
                    && state.position.is_finite())
                .then_some(state.position.max(0.))
            })
            .unwrap_or(0.);
        let index = (self.media.matches_snapshot(&state)
            && state.path == path.to_string_lossy()
            && state.duration.is_finite()
            && state.duration > 0.
            && state.error.is_empty())
        .then(|| {
            session.map(|session| session.index).or_else(|| {
                if from_end {
                    clarora_gpui::video_repeat::adjacent(
                        &self.video.cues,
                        state.duration,
                        false,
                        state.duration,
                    )
                } else {
                    clarora_gpui::video_repeat::at_or_next(
                        &self.video.cues,
                        anchor.clamp(0., state.duration),
                        state.duration,
                    )
                }
            })
        })
        .flatten();
        if let Some(index) = index {
            if session.is_none()
                || session.is_some_and(|session| {
                    state.sentence_repeat.as_ref().is_some_and(|repeat| {
                        repeat.request_id == session.request_id && repeat.finished
                    })
                })
            {
                let total = self
                    .video
                    .sentence_repeat
                    .or_else(|| session.and_then(|session| session.total));
                self.start_video_sentence_repeat(Some(index), total)?;
            }
            let session = self
                .media
                .session
                .video_sentence()
                .context("尚未建立重复句")?;
            let target =
                clarora_gpui::media::sentence_seek_target(session.range.0, session.range.1, time)?;
            if self.video.seek_dragging
                && self
                    .video
                    .seek_drag_target
                    .is_some_and(|(request, previous)| {
                        request == session.request_id && (previous - target).abs() < 0.000_001
                    })
            {
                return Ok(());
            }
            session.seek(
                &self.media.player,
                &path,
                &self.video.cues,
                target,
                state.duration,
            )?;
            self.video.seek_drag_target = Some((session.request_id, target));
            if paused {
                self.media.player.set("pause", "yes");
            }
        } else {
            self.reset_video_sentence_request();
            self.video.pending_start = Some(app_state::PendingVideoStart {
                revision: self.media.session.revision(),
                path,
                paused,
                from_end,
                seek_to: None,
                selected_time: (!from_end).then_some(anchor),
                within_sentence_seek: Some(time),
            });
            self.media.player.set("pause", "yes");
            self.report_status(
                FeedbackKind::Info,
                "已保留当前句和音轨选点，等待字幕后在本句内定位".into(),
            );
        }
        Ok(())
    }
    pub(super) fn follow_video_repeat(&mut self, announce: bool) {
        if let Some(session) = self.media.session.video_sentence() {
            self.video.active = Some(session.index);
            if self.video.follow {
                self.video.center.request(session.index);
            }
            if announce {
                self.report_status(
                    FeedbackKind::Info,
                    format!(
                        "{}，播完自动下一句；← / → 切句后从第一遍开始",
                        session
                            .total
                            .map(clarora_gpui::video_repeat::label)
                            .unwrap_or_else(|| "逐句重复".into())
                    ),
                );
            }
        }
    }
    pub(super) fn poll_video_sentence_repeat(&mut self) -> bool {
        if self.page != "video" || self.video.part_confirmation.is_some() {
            return false;
        }
        let Some(mut session) = self.media.session.video_sentence() else {
            return false;
        };
        let Some(path) = self.video.path.as_ref() else {
            return false;
        };
        let snapshot = self.media.player.snapshot();
        match session.poll(&self.media.player, path, &self.video.cues, &snapshot) {
            Ok(clarora_gpui::video_repeat::Transition::Unchanged) => false,
            Ok(transition) => {
                self.media.session.set_video_sentence(Some(session));
                if transition == clarora_gpui::video_repeat::Transition::Advanced {
                    // Watching continues in the next sentence, so the video is
                    // no longer finished.
                    self.video.completion_marked = false;
                    self.follow_video_repeat(false);
                } else {
                    // `poll` only yields Completed when the final sentence has
                    // played its last repetition. Mark the video finished while
                    // `self.video.path` still points at it, exactly like the
                    // natural-EOF path does.
                    self.complete_video_once();
                    if self.can_auto_advance_video(&snapshot) && self.advance_video_auto() {
                        // The last sentence is finished: honour "auto next part"
                        // instead of pausing until the media EOF. The sentence
                        // repeat mode stays selected for the next part.
                    } else {
                        self.report_status(
                            FeedbackKind::Info,
                            format!(
                                "最后一句已播放{}，已暂停；← 切上一句，→ 确认下一 P",
                                session
                                    .total
                                    .map(|total| format!("{total}遍"))
                                    .unwrap_or_else(|| "完".into())
                            ),
                        );
                    }
                }
                true
            }
            Err(error) => {
                self.clear_video_sentence_repeat();
                if self.video.repeat_resume.is_none() {
                    self.report_status(FeedbackKind::Error, error.to_string());
                }
                true
            }
        }
    }
    pub(super) fn clear_finished_video_sentence_repeat(&mut self) {
        self.poll_video_sentence_repeat();
        if self.media.session.video_sentence().is_some_and(|session| {
            self.media
                .player
                .snapshot()
                .sentence_repeat
                .as_ref()
                .is_some_and(|state| state.request_id == session.request_id && state.finished)
        }) {
            self.clear_video_sentence_repeat();
        }
    }
    pub(super) fn video_horizontal_action(&self, next: bool) -> Action {
        Action::Seek(if next { SEEK_STEP } else { -SEEK_STEP })
    }
    /// Use raw key events in normal and fullscreen views so OS key repeat cannot
    /// turn one held arrow into two confirmations. Inputs keep their own arrows.
    pub(super) fn handle_video_arrow_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if self.page != "video"
            || modifiers.control
            || modifiers.platform
            || modifiers.alt
            || !window.focused(cx).is_some_and(|focus| {
                focus == self.focus || focus == self.subtitle_text.borrow().focus
            })
        {
            return false;
        }
        if self.video_preview_active() {
            let action = match event.keystroke.key.as_str() {
                "left" => Action::Seek(-SEEK_STEP),
                "right" => Action::Seek(SEEK_STEP),
                _ => return false,
            };
            self.handle(action, window, cx);
            return true;
        }
        let repeat_active = self.video.sentence_repeat.is_some()
            || self
                .media
                .session
                .video_sentence()
                .is_some_and(|session| session.total.is_some());
        let position = self.media.player.snapshot().position;
        let at_first_sentence = !repeat_active
            && self
                .video
                .cues
                .first()
                .is_some_and(|cue| position <= cue.start + 0.05);
        let at_last_sentence = !repeat_active
            && self
                .video
                .cues
                .last()
                .is_some_and(|cue| position >= cue.end - 0.05);
        let action = match event.keystroke.key.as_str() {
            "right" if modifiers.shift => Action::VideoArrow(true, event.is_held),
            "left" if modifiers.shift => Action::VideoArrow(false, event.is_held),
            // Plain arrows must not leave single-sentence repeat and fall back
            // to normal seek playback. At the first/last sentence, VideoArrow
            // also restores the previous/next video confirmation path.
            "right" if repeat_active || at_last_sentence => Action::VideoArrow(true, event.is_held),
            "left" if repeat_active || at_first_sentence => {
                Action::VideoArrow(false, event.is_held)
            }
            "right" => Action::Seek(SEEK_STEP),
            "left" => Action::Seek(-SEEK_STEP),
            "escape" if self.video.part_confirmation.is_some() => Action::VideoCancelPart,
            _ => return false,
        };
        self.handle(action, window, cx);
        true
    }
    pub(super) fn video_arrow(
        &mut self,
        next: bool,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.video.pending_start.is_some() {
            self.report_status(
                FeedbackKind::Info,
                "正在准备当前视频的字幕播放位置，请稍候".into(),
            );
            return;
        }
        if self
            .video
            .part_confirmation
            .as_ref()
            .is_some_and(|p| p.next != next)
        {
            self.video.part_confirmation = None;
            self.handle(Action::VideoSentence(next), window, cx);
            return;
        }
        let state = self.media.player.snapshot();
        let first = clarora_gpui::video_repeat::first(&self.video.cues, state.duration);
        let last = clarora_gpui::video_repeat::adjacent(
            &self.video.cues,
            state.duration,
            false,
            state.duration,
        );
        let current = self
            .media
            .session
            .video_sentence()
            .filter(|s| s.total.is_some())
            .map(|s| s.index)
            .or_else(|| video_subtitles::active(&self.video.cues, state.position))
            .or_else(|| {
                last.filter(|&i| state.position >= self.video.cues[i].end.min(state.duration))
            })
            .or_else(|| first.filter(|&i| state.position <= self.video.cues[i].start));
        let boundary = if next { last } else { first };
        if boundary.is_none() || current != boundary {
            self.video.part_confirmation = None;
            self.handle(Action::VideoSentence(next), window, cx);
            return;
        }
        if held {
            return;
        }
        let target = (|| {
            let path = self.video.path.as_ref()?;
            if self.page != "video"
                || self.media.session.path.as_ref() != Some(path)
                || state.path != path.to_string_lossy()
            {
                return None;
            }
            let series = self.video.series.as_ref()?;
            let current = series.current?;
            if series.parts.get(current)?.path.as_ref() != Some(path) {
                return None;
            }
            let target = if next {
                series.next_for(path)?
            } else {
                current.checked_sub(1)?
            };
            let part = series.parts.get(target)?;
            Some(PartConfirmation {
                next,
                path: path.clone(),
                base: series.base.clone(),
                current: series.current?,
                target,
                number: part.number,
                title: part.title.clone(),
            })
        })();
        let Some(target) = target else {
            self.video.part_confirmation = None;
            self.report_status(
                FeedbackKind::Info,
                if next {
                    "已经是最后一句，当前没有下一 P"
                } else {
                    "已经是第一句，当前没有上一 P"
                }
                .into(),
            );
            return;
        };
        if self.tasks.foreground.is_running() {
            self.video.part_confirmation = None;
            self.report_status(
                FeedbackKind::Info,
                "请先完成或取消当前任务，再切换视频".into(),
            );
            return;
        }
        if self.video.part_confirmation.as_ref() == Some(&target) {
            self.video.part_confirmation = None;
            if next {
                self.start_part_next(target.target);
            } else {
                self.handle(Action::SelectPartAtEnd(target.target), window, cx);
            }
        } else {
            self.media.player.set("pause", "yes");
            self.video.part_confirmation = Some(target);
        }
    }
    pub(super) fn dismiss_video_part_confirmation(&mut self) {
        let Some(prompt) = self.video.part_confirmation.take() else {
            return;
        };
        // A completed first cue must not auto-advance after cancelling its prompt.
        if !prompt.next
            && let Some(session) = self
                .media
                .session
                .video_sentence()
                .filter(|s| s.total.is_some())
        {
            let (index, total, request_id) = (session.index, session.total, session.request_id);
            if self
                .media
                .player
                .snapshot()
                .sentence_repeat
                .as_ref()
                .is_some_and(|s| s.request_id == request_id && s.finished)
            {
                if let Err(error) = self.start_video_sentence_repeat(Some(index), total) {
                    self.report_status(FeedbackKind::Error, error.to_string());
                }
                self.media.player.set("pause", "yes");
            }
        }
    }
    pub(super) fn video_part_confirmation_view(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let target = self
            .video
            .part_confirmation
            .as_ref()
            .filter(|_| self.page == "video")?;
        let width = (f32::from(window.viewport_size().width) - 32.).clamp(160., 460.);
        let (boundary, direction, arrow, button) = if target.next {
            ("最后一句", "下一", "→", "切换下一 P →")
        } else {
            ("第一句", "上一", "←", "← 切换上一 P")
        };
        Some(
            div()
                .id("video-part-confirmation")
                .absolute()
                .bottom_8()
                .left(px((f32::from(window.viewport_size().width) - width) / 2.))
                .w(px(width))
                .p_5()
                .rounded_xl()
                .shadow_lg()
                .bg(cx.theme().background)
                .border_2()
                .border_color(cx.theme().primary)
                .flex()
                .flex_col()
                .gap_3()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("已经是{boundary}")),
                )
                .child(div().text_sm().child(format!(
                    "{direction}视频：P{} · {}",
                    target.number, target.title
                )))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().primary)
                        .child(if target.next {
                            format!("再次按 {arrow} 从下一视频首句播放；按 Esc 取消")
                        } else {
                            format!("再次按 {arrow} 从上一视频末句播放；按 Esc 取消")
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            self.button(
                                "video-part-confirm",
                                button,
                                Action::VideoArrow(target.next, false),
                                cx,
                            )
                            .primary(),
                        )
                        .child(
                            self.button(
                                "video-part-cancel",
                                "取消 · Esc",
                                Action::VideoCancelPart,
                                cx,
                            )
                            .outline(),
                        ),
                )
                .into_any_element(),
        )
    }
    pub(super) fn can_move_video_sentence(&self, next: bool) -> bool {
        if let Some(session) = self
            .media
            .session
            .video_sentence()
            .filter(|s| s.total.is_some())
        {
            session
                .neighbor(&self.video.cues, next, self.media.snapshot.duration)
                .is_some()
        } else {
            clarora_gpui::video_repeat::adjacent(
                &self.video.cues,
                self.media.snapshot.position,
                next,
                self.media.snapshot.duration,
            )
            .is_some()
        }
    }
    pub(super) fn video_repeat_cue(&self) -> Option<usize> {
        self.media
            .session
            .video_sentence()
            .map(|session| session.index)
            .or_else(|| self.video.active_at(self.media.snapshot.position))
            .filter(|index| self.video.cues.get(*index).is_some())
    }
    pub(super) fn video_effective_lead_mode(
        &self,
        total: Option<u32>,
    ) -> clarora_gpui::video_repeat::RepeatLeadMode {
        clarora_gpui::video_repeat::RepeatLeadMode::effective(
            total.unwrap_or(4),
            self.video.repeat_lead_mode,
            true,
        )
    }

    pub(super) fn video_repeat_phase(&self) -> clarora_gpui::video_repeat::RepeatPhase {
        let Some(session) = self.media.session.video_sentence() else {
            return clarora_gpui::video_repeat::RepeatPhase::Normal;
        };
        let Some(total) = session.total else {
            return clarora_gpui::video_repeat::RepeatPhase::Normal;
        };
        let mode = self.video_effective_lead_mode(Some(total));
        let state = self
            .media
            .snapshot
            .sentence_repeat
            .as_ref()
            .filter(|state| state.request_id == session.request_id);
        let finished = state.is_some_and(|state| state.finished);
        let current_play = state.map(|state| state.current_play);
        clarora_gpui::video_repeat::repeat_phase(total, current_play, finished, mode)
    }

    /// True while a finite video sentence request is in its no-subtitle half.
    pub(super) fn video_repeat_blind(&self) -> bool {
        self.video_repeat_phase().is_blind()
    }

    /// True while a finite video sentence request hides English (either blind
    /// or translation-only lead passes).
    pub(super) fn video_repeat_masks_english(&self) -> bool {
        self.video_repeat_phase().masks_english()
    }

    pub(super) fn set_video_repeat_lead_mode(
        &mut self,
        mode: clarora_gpui::video_repeat::RepeatLeadMode,
    ) -> Result<()> {
        self.lib
            .set_setting("video_repeat_lead_mode", mode.serialize())?;
        self.video.repeat_lead_mode = Some(mode);
        if mode != clarora_gpui::video_repeat::RepeatLeadMode::ShowAll {
            if self.video.sentence_repeat.is_none()
                && self.video.path.is_some()
                && self.media.session.is_video()
            {
                self.start_video_sentence_repeat(None, Some(4))?;
            } else {
                self.ensure_captions_for_blind_repeat(self.video.sentence_repeat);
            }
        }
        Ok(())
    }

    fn ensure_captions_for_blind_repeat(&mut self, total: Option<u32>) {
        let Some(total) = total else {
            return;
        };
        let mode = self.video_effective_lead_mode(Some(total));
        let lead = clarora_gpui::video_repeat::lead_plays(total, mode);
        if lead == 0 {
            return;
        }
        let hidden =
            !self.video.captions_enabled || self.video.caption_source == VideoCaptionSource::Hidden;
        if !hidden {
            return;
        }
        self.video.captions_enabled = true;
        self.video.captions_explicit = true;
        let _ = self.lib.set_setting("video_captions_enabled", "true");
        if self.video.caption_source == VideoCaptionSource::Hidden {
            self.video.caption_source = if self.video.cues.is_empty() {
                VideoCaptionSource::Track
            } else {
                VideoCaptionSource::Transcript
            };
            self.media.player.set("sid", "auto");
        }
        self.media.player.set_subtitles_visible(
            self.video.text_mode == crate::app_state::VideoTextMode::Bilingual,
        );
        let revealed = total.saturating_sub(lead);
        let msg = match (self.ui_lang, mode) {
            (UiLang::Zh, clarora_gpui::video_repeat::RepeatLeadMode::ChineseFirst) => {
                format!("已开启字幕（前 {lead} 遍仅中文，后 {revealed} 遍英中）")
            }
            (UiLang::Zh, _) => format!("已开启字幕（前 {lead} 遍盲听，后 {revealed} 遍显示）"),
            (UiLang::Es, clarora_gpui::video_repeat::RepeatLeadMode::ChineseFirst) => format!(
                "Subtítulos activados ({lead} vueltas solo traducción y {revealed} bilingües)"
            ),
            (UiLang::Es, _) => format!(
                "Subtítulos activados ({lead} vueltas sin subtítulos y {revealed} con subtítulos)"
            ),
        };
        self.report_status(FeedbackKind::Info, msg);
    }

    pub(super) fn start_video_sentence_repeat(
        &mut self,
        index: Option<usize>,
        total: Option<u32>,
    ) -> Result<()> {
        ensure!(self.page == "video", "请先进入视频学习");
        let path = self.video.path.clone().context("请先打开视频")?;
        let playback = self.media.player.snapshot();
        ensure!(
            self.media.session.is_video() && self.media.session.path.as_ref() == Some(&path),
            "视频正在切换，请稍候再重复本句"
        );
        self.ensure_captions_for_blind_repeat(total);
        if total.is_some() && index.is_none() {
            // The mode menu is independent of a selected/active subtitle. Bind
            // its intent to this file and let the existing readiness path pick
            // the current cue, the next cue in a gap, or the last valid cue.
            let position = if self.media.matches_snapshot(&playback)
                && playback.path == path.to_string_lossy()
                && playback.position.is_finite()
            {
                playback.position.max(0.)
            } else {
                0.
            };
            let pending = self
                .video
                .pending_start
                .as_ref()
                .filter(|p| p.path == path && p.revision == self.media.session.revision());
            let from_end = pending.is_some_and(|p| p.from_end);
            let selected_time = pending
                .and_then(|p| p.selected_time)
                .or_else(|| (!from_end).then_some(position));
            self.reset_video_sentence_request();
            self.video.sentence_repeat = total;
            self.video.completion_marked = false;
            self.video.pending_start = Some(app_state::PendingVideoStart {
                revision: self.media.session.revision(),
                path,
                paused: false,
                from_end,
                seek_to: None,
                selected_time,
                within_sentence_seek: None,
            });
            self.media.session.mode = PlaybackMode::Normal;
            self.media.session.loop_a = None;
            self.media.session.loop_b = None;
            self.media.session.end_handled = true;
            self.media.player.set("pause", "yes");
            self.poll_pending_video_start();
            if self.video.pending_start.is_some() {
                self.report_status(
                    FeedbackKind::Info,
                    format!(
                        "已开启{}，等待当前视频和字幕就绪；可生成或导入字幕",
                        total
                            .map(clarora_gpui::video_repeat::label)
                            .unwrap_or_default()
                    ),
                );
            }
            return Ok(());
        }
        ensure!(
            self.media.matches_snapshot(&playback)
                && playback.path == path.to_string_lossy()
                && playback.duration.is_finite()
                && playback.duration > 0.,
            "视频正在切换，请稍候再重复本句"
        );
        let index = index
            .or_else(|| self.video_repeat_cue())
            .context("当前没有带时间轴的字幕，请先选择一句字幕")?;
        self.media.session.set_video_sentence(Some(
            clarora_gpui::video_repeat::Session::start_padded(
                &self.media.player,
                &path,
                &self.video.cues,
                index,
                total,
                playback.duration,
                f64::from(self.video.repeat_tail_ms) / 1000.,
            )?,
        ));
        self.video.sentence_repeat = total;
        self.video.completion_marked = false;
        self.video.pending_start = None;
        self.media.session.mode = PlaybackMode::Normal;
        self.media.session.loop_a = None;
        self.media.session.loop_b = None;
        self.media.session.end_handled = true;
        if total.is_some() {
            self.follow_video_repeat(true);
        } else {
            self.report_status(
                FeedbackKind::Info,
                "已开启单句循环；点击「单句循环」菜单可退出".into(),
            );
        }
        Ok(())
    }
}
