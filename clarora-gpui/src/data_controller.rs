//! Accept complete background snapshots at the UI boundary.
use super::*;
use clarora_gpui::library_controller::{Controller, Key, Snapshot};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Loads {
    controller: Controller,
    requested: Option<Key>,
    accepted: Option<Key>,
    pub(super) play_pending: bool,
    pub(super) restore_pending: bool,
    pub(super) restore_audio: Option<(String, f64)>,
    pub(super) discover_due: HashSet<String>,
    pub(super) discover_favorites: HashSet<String>,
    pub(super) error: String,
    #[cfg(feature = "probes")]
    refresh_count: u64,
}

impl Loads {
    #[cfg(feature = "probes")]
    pub(super) fn refresh_count(&self) -> u64 {
        self.refresh_count
    }
}

impl AppView {
    fn data_key(&self) -> Key {
        Key {
            page: self.page.clone(),
            practice_id: self.audio.practice_id.clone(),
            card_filter: self.card_filter.clone(),
            due: self.due,
            saved_only: self.saved_only,
            selected_audio_id: self.audio.current_id.clone(),
            selected_subtitle_uri: self
                .selected()
                .map(|r| text(&r, "subtitle_uri"))
                .unwrap_or_default(),
            library_selected: self.audio.library.selected.clone(),
            library_filter: self.audio.library.filter,
            library_sort: self.audio.library.sort,
            library_show_sources: self.audio.library.show_sources,
            video_path: if self.page == "video" {
                self.video
                    .path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                String::new()
            },
        }
    }

    pub(super) fn refresh(&mut self) {
        #[cfg(feature = "probes")]
        {
            self.loads.refresh_count = self.loads.refresh_count.wrapping_add(1);
        }
        self.media.preloaded_index = None;
        let key = self.data_key();
        let runtime = self.page == "settings" || self.settings.runtime.components.is_empty();
        self.loads
            .controller
            .request(&self.lib, key.clone(), runtime);
        self.loads.requested = Some(key);
        self.loads.error.clear();
    }

    pub(super) fn refresh_view_data(&mut self) {
        self.refresh();
    }

    pub(super) fn stats_loading(&self) -> bool {
        self.loads.controller.is_loading()
            && self
                .loads
                .requested
                .as_ref()
                .is_some_and(|key| key.page == "stats")
    }

    pub(super) fn stats_loaded(&self) -> bool {
        self.loads
            .accepted
            .as_ref()
            .is_some_and(|key| key.page == "stats")
    }

    pub(super) fn stats_error(&self) -> &str {
        &self.loads.error
    }

    pub(super) fn cards_ready(&self) -> bool {
        !self.loads.controller.is_loading()
            && self.loads.accepted.as_ref().is_some_and(|key| {
                key.page == self.page
                    && key.card_filter == self.card_filter
                    && key.due == self.due
                    && key.saved_only == self.saved_only
            })
    }

    pub(super) fn defer_card_play(&mut self) -> bool {
        if self.loads.controller.is_loading() || !self.cards_ready() {
            self.loads.play_pending = true;
            self.media.player.set("pause", "yes");
            return true;
        }
        false
    }

    /// Remember the visible card for the current flashcard scope. Only an
    /// accepted snapshot of the same page may be saved: while a new scope is
    /// still loading `self.cards` can belong to the previous page.
    pub(super) fn save_flashcard_position(&self) -> Result<()> {
        // A refresh of the same scope still holds the visible list, so loading
        // alone must not drop the position. A different accepted scope means
        // `self.cards` belongs to the previous page or filter.
        let accepted = self.loads.accepted.as_ref().is_some_and(|key| {
            key.page == "flashcard" && key.card_filter == self.card_filter && key.due == self.due
        });
        if self.page != "flashcard" || !accepted {
            return Ok(());
        }
        let Some(card) = self.cards.get(self.index) else {
            return Ok(());
        };
        flashcard_resume::save(&self.lib, self.due, &self.card_filter, card, self.index)
    }

    /// Save the position chosen while accepting this snapshot. `cards_ready`
    /// cannot be used here because the accepted key still names the old scope.
    fn persist_flashcard_position(&self) {
        if self.page != "flashcard" {
            return;
        }
        if let Some(card) = self.cards.get(self.index) {
            let _ =
                flashcard_resume::save(&self.lib, self.due, &self.card_filter, card, self.index);
        }
    }

    pub(super) fn poll_data(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = self.data_key();
        if self.loads.requested.as_ref() != Some(&key) {
            self.refresh();
        }
        let Some(result) = self.loads.controller.poll(&key) else {
            return false;
        };
        match result {
            Ok(snapshot) => self.accept_data(snapshot, window, cx),
            Err(error) => {
                self.loads.error = error.clone();
                self.report_status(
                    FeedbackKind::Error,
                    format!("资料读取失败，保留上次内容：{error}"),
                );
            }
        }
        true
    }

    fn accept_data(&mut self, mut snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot_key = snapshot.key.clone();
        let scope_changed = self.loads.accepted.as_ref().is_none_or(|previous| {
            previous.page != snapshot_key.page
                || previous.card_filter != snapshot_key.card_filter
                || previous.due != snapshot_key.due
                || previous.saved_only != snapshot_key.saved_only
        });
        if snapshot_key.page == "flashcard" && scope_changed {
            self.grade_undo = None;
            self.review_session.reset();
        }
        self.audio.practices = snapshot.practices;
        self.audio.audios = snapshot.audios;
        self.audio.practice_id = snapshot.practice_id;
        self.audio.checked = audio_library::scoped_ids(
            &self.audio.audios,
            &self.audio.practice_id,
            &self.audio.checked,
        )
        .into_iter()
        .collect();
        if self.audio.library.renaming.as_ref().is_some_and(|target| {
            target.group != self.audio.practice_id
                || !self.audio.audios.iter().any(|row| {
                    text(row, "id") == target.id && text(row, "practice_id") == target.group
                })
        }) {
            self.audio.library.cancel_rename();
        }
        self.audio.library.selected = snapshot.audio_library.selected;
        self.audio.library.subtitle_ids = snapshot.audio_library.subtitle_ids;
        self.audio.library.starred = snapshot.audio_library.starred;
        self.audio.library.preview = snapshot.audio_library.preview;
        self.audio.library.subtitle_count = snapshot.audio_library.subtitle_count;
        self.audio.library.merges = snapshot.audio_library.merges;
        self.audio
            .library
            .prune_short_merge(&self.audio.practice_id, &self.audio.audios);
        let mut refocus_due = false;
        let mut restored_position = false;
        if let Some(cards) = snapshot.cards {
            self.cards = cards;
            if self.index >= self.cards.len() {
                self.index = 0;
            }
            if self.page != "flashcard" {
                self.pending_card_focus = None;
                self.restore_flashcard_position = false;
            } else if snapshot_key.page == "flashcard"
                && snapshot_key.card_filter == self.card_filter
                && snapshot_key.due == self.due
                && let Some(id) = self.pending_card_focus.clone()
            {
                // Locating a freshly saved sentence card wins over resuming an
                // older position.
                self.restore_flashcard_position = false;
                if let Some(index) = self.cards.iter().position(|card| card.id == id) {
                    self.pending_card_focus = None;
                    self.index = index;
                    self.revealed = false;
                    self.history.clear();
                    self.page_scroll.set_offset(Point::default());
                    self.persist_flashcard_position();
                } else if self.due {
                    // The new card may be hidden by today's new-card limit;
                    // switch to free browsing once so the user can see it. Do
                    // this after this snapshot is marked accepted so the new
                    // request is not mistaken for the old one.
                    refocus_due = true;
                } else {
                    self.pending_card_focus = None;
                }
            } else if self.restore_flashcard_position
                && snapshot_key.page == "flashcard"
                && snapshot_key.card_filter == self.card_filter
                && snapshot_key.due == self.due
            {
                self.restore_flashcard_position = false;
                self.revealed = false;
                self.history.clear();
                self.page_scroll.set_offset(Point::default());
                if self.cards.is_empty() {
                    self.index = 0;
                } else if let Some(saved) =
                    flashcard_resume::load(&self.lib, self.due, &self.card_filter)
                {
                    self.index = flashcard_resume::resolve_index(&self.cards, &saved);
                    // The saved card may have moved (or left the queue): rewrite
                    // the normalized card/index so the next restore is stable.
                    self.persist_flashcard_position();
                } else {
                    self.index = 0;
                }
                // Start playback only after the restored index is in place.
                restored_position = true;
            }
        }
        if let Some(summary) = snapshot.card_summary {
            self.card_summary = Some(summary);
        }
        if snapshot_key.page == "flashcard"
            && snapshot_key.due
            && !self.cards.is_empty()
            && self.review_session.started.is_none()
            && !self.review_session.finished
        {
            self.review_session.start();
        }
        // Card identity is final here; refresh notes for the visible card so a
        // draft from the previous card can never appear on this one.
        self.sync_card_notes(window, cx);
        if let Some(cues) = snapshot.cues
            && !same_cues(&cues, &self.audio.cues)
        {
            self.audio
                .pending_repeat_pause
                .get_or_insert(self.media.player.snapshot().paused);
            self.audio
                .pending_repeat_position
                .get_or_insert(self.media.player.snapshot().position);
            self.reset_audio_sentence_request();
            self.audio.cues = cues;
            self.invalidate_blind();
            self.audio.scroll.reset(self.audio.cues.len());
            self.audio.active = None;
            self.audio.center.reset();
            self.audio.current_scroll.set_offset(Point::default());
            self.refresh_annotation_placements();
        }
        if let Some(points) = snapshot.audio_key_points {
            self.audio.key_points = points;
        }
        self.sync_audio_sense_groups();
        self.check_audio_sense_groups_after_cues_change();
        if let Some(cues) = snapshot.video_cues
            && !same_cues(&cues, &self.video.cues)
        {
            // set_cues already resets the active cue unless a saved reading
            // snapshot is being restored for this load.
            self.video.set_cues(cues);
            self.video.material = None;
            self.video.material_error.clear();
        }
        // New audio/video subtitles may be the material a page or video switch
        // was waiting for. Replace the automatic background here; explicit
        // references and unsent question drafts are left untouched.
        if (self.assistant.pending_auto_background
            || (self.assistant_open && self.assistant.auto_background))
            && let Err(error) = self.refresh_auto_background(cx)
        {
            self.report_status(
                FeedbackKind::Error,
                format!("刷新当前全文背景失败：{error:#}"),
            );
        }
        self.clip_catalog = snapshot.clip_catalog;
        self.refresh_saved_ranges();
        snapshot.data.revision = self.data.revision.wrapping_add(1);
        self.data = snapshot.data;
        if let Some(runtime) = snapshot.runtime {
            self.settings.runtime = runtime;
        }
        if let Some(due) = snapshot.discover_due {
            self.loads.discover_due = due.into_iter().collect();
        }
        if let Some(favorites) = snapshot.discover_favorites {
            self.loads.discover_favorites = favorites.into_iter().collect();
        }
        self.loads.restore_audio = snapshot.restore_audio;
        self.loads.error.clear();
        // Normalising a removed group/selection is part of accepting this snapshot.
        let current = self.data_key();
        self.loads.requested = Some(current.clone());
        self.loads.accepted = Some(current);
        if refocus_due {
            self.due = false;
            self.loads.requested = None;
            self.loads.accepted = None;
            self.loads.play_pending = true;
            self.report_status(
                FeedbackKind::Info,
                "今日新卡额度已满，已临时切到自由浏览显示刚保存的卡片".into(),
            );
            self.refresh();
        }
        if self.loads.restore_pending {
            self.loads.restore_pending = false;
            if self.page == "listening"
                && !self.audio_preview_active()
                && self.audio.discover.preview_loading_url.is_none()
            {
                self.restore_listening_cached();
            }
        }
        if restored_position {
            self.loads.play_pending = true;
        }
        if self.loads.play_pending {
            self.loads.play_pending = false;
            if self.page == "discover" || self.page == "flashcard" {
                self.play_card();
            }
        }
    }
}

fn same_cues(a: &[Cue], b: &[Cue]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.start == b.start && a.end == b.end && a.text == b.text && a.track == b.track
        })
}
