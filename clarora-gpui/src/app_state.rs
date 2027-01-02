//! Domain state owners. Views render snapshots; resource lifetimes live here.
use super::*;

/// Fixed height of one part row in the series list.
pub(super) const PART_ROW_HEIGHT: f32 = 64.;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TranscriptSelection {
    pub(super) anchor: (usize, usize),
    pub(super) focus: (usize, usize),
}

/// Maximum number of page hops kept for the global back shortcut.
pub(super) const NAV_HISTORY_LIMIT: usize = 20;

/// One page hop for the global lightweight back stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NavHistoryEntry {
    pub(super) page: String,
    /// Visible card when leaving flashcard review, restored on the way back.
    pub(super) card_id: Option<String>,
    /// Inline delete confirmation was open when leaving flashcard review.
    pub(super) card_delete_confirm: bool,
}

pub(super) struct AudioClipReview {
    pub(super) audio_id: String,
    pub(super) ranges: Vec<clip_marks::Range>,
    pub(super) index: usize,
    pub(super) started: Instant,
}
pub(super) enum FocusNoteDraftImage {
    /// A newly prepared image that will be written when the note is saved.
    New {
        image: clarora_gpui::focus_notes::PreparedImage,
        thumb: Option<std::sync::Arc<RenderImage>>,
    },
    /// An already stored image retained while editing an existing note.
    Stored {
        stored: String,
        thumb: Option<std::sync::Arc<RenderImage>>,
    },
}
impl FocusNoteDraftImage {
    pub(super) fn thumb(&self) -> Option<std::sync::Arc<RenderImage>> {
        match self {
            Self::New { thumb, .. } | Self::Stored { thumb, .. } => thumb.clone(),
        }
    }
}
pub(super) struct FocusNotePreview {
    /// Library-relative path, kept so the preview can copy the image.
    pub(super) stored: String,
    pub(super) image: std::sync::Arc<RenderImage>,
}
pub(super) struct AnnotationEditor {
    pub(super) id: Option<String>,
    pub(super) anchor: clarora_gpui::annotations::Anchor,
    pub(super) position: Option<Point<Pixels>>,
}
/// Cached notes for the visible flashcard. Rendering reads this state only;
/// SQLite is touched when the card target changes or after an explicit save.
#[derive(Default)]
pub(super) struct CardNotesState {
    /// Whether the note/annotation panel is expanded below the card.
    pub(super) open: bool,
    /// `card_target_id` that produced `note` and `annotations`.
    pub(super) loaded_target: Option<String>,
    /// Where the visible card's phrase annotations live: a linked source
    /// audio/video, or the card itself.
    pub(super) linked_target: Option<clarora_gpui::annotations::CardAnnotationTarget>,
    pub(super) note: String,
    pub(super) annotations: Vec<clarora_gpui::annotations::Annotation>,
    /// Annotation being edited; `None` while creating a new one.
    pub(super) editing_annotation: Option<String>,
    /// Whether the inline add/edit form is visible.
    pub(super) adding_annotation: bool,
    /// Saves the note on Cmd/Ctrl+Enter while its input owns focus.
    pub(super) subscription: Option<Subscription>,
    /// Painted window-space bounds of the notes panel, used to scroll the
    /// editor into view when an edit is requested from the card.
    pub(super) panel_bounds: std::rc::Rc<std::cell::RefCell<Option<Bounds<Pixels>>>>,
    /// Pending scroll to reveal the notes panel: `Some(align_bottom)`.
    pub(super) scroll_request: Option<bool>,
    /// The panel was laid out once since the request; its bounds are fresh.
    pub(super) scroll_armed: bool,
}
impl CardNotesState {
    /// A card counts once for its whole-card note plus every phrase annotation.
    pub(super) fn count(&self) -> usize {
        usize::from(!self.note.trim().is_empty()) + self.annotations.len()
    }
}

/// Jump target for a flashcard's original media, resolved when the visible card
/// changes so rendering never reads SQLite.
#[derive(Clone, Debug)]
pub(super) enum CardSourceLink {
    Audio {
        audio_id: String,
        practice_id: String,
        start: f64,
    },
    Video {
        path: PathBuf,
        start: f64,
    },
}

/// Per-card review metadata used by the compact "more" menu and the inline
/// delete confirmation. Loaded alongside the notes on card changes.
#[derive(Default)]
pub(super) struct CardContextState {
    /// `kind:id` that produced the current suspension/source values.
    pub(super) loaded: Option<String>,
    pub(super) suspended: bool,
    pub(super) source: Option<CardSourceLink>,
    /// Actual next-interval preview for the visible card's schedule row.
    pub(super) grade_preview: Option<clarora_gpui::data::GradePreview>,
}

/// Short-lived undo token for the last grade. Only the database snapshot,
/// card and queue position are held; timing is enforced at action time.
pub(super) struct GradeUndoState {
    pub(super) undo: clarora_gpui::data::GradeUndo,
    pub(super) card: crate::Card,
    pub(super) index: usize,
    pub(super) grade: String,
    pub(super) at: Instant,
}

/// In-memory summary for the current scheduled-review round.
#[derive(Default)]
pub(super) struct ReviewSessionState {
    pub(super) started: Option<Instant>,
    pub(super) elapsed: Duration,
    pub(super) again: u32,
    pub(super) hard: u32,
    pub(super) good: u32,
    pub(super) weak: Vec<crate::Card>,
    pub(super) summary_open: bool,
    pub(super) finished: bool,
}
impl ReviewSessionState {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
    pub(super) fn start(&mut self) {
        if self.started.is_none() {
            self.started = Some(Instant::now());
        }
    }
    pub(super) fn total(&self) -> u32 {
        self.again + self.hard + self.good
    }
    pub(super) fn elapsed(&self) -> Duration {
        if self.finished {
            self.elapsed
        } else {
            self.started
                .map(|start| start.elapsed())
                .unwrap_or(self.elapsed)
        }
    }
    pub(super) fn finish(&mut self) {
        if !self.finished {
            self.elapsed = self.elapsed();
            self.finished = true;
        }
        self.summary_open = true;
    }
    pub(super) fn undo_record(&mut self, card: &crate::Card, grade: &str) {
        match grade {
            "again" => self.again = self.again.saturating_sub(1),
            "hard" => self.hard = self.hard.saturating_sub(1),
            _ => self.good = self.good.saturating_sub(1),
        }
        if grade != "good" {
            self.weak
                .retain(|weak| !(weak.kind == card.kind && weak.id == card.id));
        }
    }
    pub(super) fn record(&mut self, card: &crate::Card, grade: &str) {
        self.start();
        match grade {
            "again" => self.again += 1,
            "hard" => self.hard += 1,
            _ => self.good += 1,
        }
        if grade != "good"
            && !self
                .weak
                .iter()
                .any(|weak| weak.kind == card.kind && weak.id == card.id)
        {
            self.weak.push(card.clone());
        }
    }
    pub(super) fn percent(&self, count: u32) -> u32 {
        let total = self.total();
        if total == 0 {
            0
        } else {
            (count as f64 * 100. / total as f64).round() as u32
        }
    }
}

pub(super) struct ShortMergeScan {
    pub(super) id: u64,
    pub(super) group: String,
    pub(super) open_drawer: bool,
    pub(super) cancel: Cancel,
    pub(super) rx: mpsc::Receiver<
        std::result::Result<Vec<clarora_gpui::audio_tools::ShortAudioCandidate>, String>,
    >,
}

impl Drop for ShortMergeScan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) enum DiscoverOutcome {
    Search(std::result::Result<Vec<clarora_gpui::audio_discover::PodcastShow>, String>),
    Feed(std::result::Result<clarora_gpui::audio_discover::FeedResult, String>),
}

pub(super) struct DiscoverWorker {
    pub(super) id: u64,
    pub(super) cancel: Cancel,
    pub(super) rx: mpsc::Receiver<DiscoverOutcome>,
}

impl Drop for DiscoverWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

#[derive(Clone, Debug)]
pub(super) struct AudioPreviewActive {
    pub(super) feed_url: String,
    pub(super) show_title: String,
    pub(super) episode: clarora_gpui::audio_discover::PodcastEpisode,
}

pub(super) struct PreviewSubtitles {
    seq: u64,
    cancel: Cancel,
    rx: mpsc::Receiver<Vec<Cue>>,
}
impl PreviewSubtitles {
    pub(super) fn start(
        seq: u64,
        fetch: impl FnOnce(&Cancel) -> Vec<Cue> + Send + 'static,
    ) -> Self {
        let cancel = process::cancel_token();
        let token = cancel.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let cues = fetch(&token);
            if !token.load(Ordering::SeqCst) {
                let _ = tx.send(cues);
            }
        });
        Self { seq, cancel, rx }
    }
    pub(super) fn poll(slot: &mut Option<Self>, seq: u64) -> Option<Vec<Cue>> {
        let task = slot.as_ref()?;
        if task.seq != seq {
            *slot = None;
            return None;
        }
        let cues = match task.rx.try_recv() {
            Ok(cues) => cues,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
        };
        *slot = None;
        Some(cues)
    }
}
impl Drop for PreviewSubtitles {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) struct DiscoverPreviewWorker {
    pub(super) id: u64,
    pub(super) feed_url: String,
    pub(super) show_title: String,
    pub(super) episode: clarora_gpui::audio_discover::PodcastEpisode,
    pub(super) cancel: Cancel,
    pub(super) rx: mpsc::Receiver<
        std::result::Result<clarora_gpui::audio_discover::AudioPreviewStream, String>,
    >,
}

impl Drop for DiscoverPreviewWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) struct DiscoverCoverWorker {
    pub(super) cancel: Cancel,
    pub(super) tx: mpsc::Sender<(String, Option<String>)>,
    pub(super) rx: mpsc::Receiver<(String, Option<std::sync::Arc<gpui::RenderImage>>)>,
}

impl Drop for DiscoverCoverWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) struct AudioDiscoverState {
    pub(super) open: bool,
    pub(super) category: clarora_gpui::audio_discover::Category,
    pub(super) search_results: Option<Vec<clarora_gpui::audio_discover::PodcastShow>>,
    pub(super) active_feed: Option<clarora_gpui::audio_discover::FeedResult>,
    pub(super) home_expanded: bool,
    pub(super) import_to_current_group: bool,
    pub(super) import_target_customized: bool,
    pub(super) preview_active: Option<AudioPreviewActive>,
    pub(super) preview_cues: Vec<Cue>,
    pub(super) preview_scroll: ListState,
    pub(super) preview_center: subtitle_follow_ui::Follow,
    pub(super) preview_active_cue: Option<usize>,
    pub(super) preview_follow: bool,
    pub(super) preview_loading_url: Option<String>,
    pub(super) preview_subtitles: Option<PreviewSubtitles>,
    pub(super) preview_seq: u64,
    pub(super) preview_worker: Option<DiscoverPreviewWorker>,
    pub(super) imported_urls: std::collections::BTreeSet<String>,
    pub(super) last_imported_audio: Option<(String, String)>,
    pub(super) loading_label: Option<String>,
    pub(super) error: Option<String>,
    pub(super) seq: u64,
    pub(super) worker: Option<DiscoverWorker>,
    pub(super) feed_cache:
        std::collections::HashMap<String, clarora_gpui::audio_discover::FeedResult>,
    pub(super) covers: std::collections::HashMap<String, Option<std::sync::Arc<gpui::RenderImage>>>,
    pub(super) cover_order: std::collections::VecDeque<String>,
    pub(super) cover_pending: std::collections::HashSet<String>,
    pub(super) cover_worker: Option<DiscoverCoverWorker>,
}

impl Default for AudioDiscoverState {
    fn default() -> Self {
        Self {
            open: false,
            category: clarora_gpui::audio_discover::Category::All,
            search_results: None,
            active_feed: None,
            home_expanded: false,
            import_to_current_group: false,
            import_target_customized: false,
            preview_active: None,
            preview_cues: Vec::new(),
            preview_scroll: ListState::new(0, ListAlignment::Top, px(200.)),
            preview_center: Default::default(),
            preview_active_cue: None,
            preview_follow: true,
            preview_loading_url: None,
            preview_seq: 0,
            preview_subtitles: None,
            preview_worker: None,
            imported_urls: Default::default(),
            last_imported_audio: None,
            loading_label: None,
            error: None,
            seq: 0,
            worker: None,
            feed_cache: Default::default(),
            covers: Default::default(),
            cover_order: Default::default(),
            cover_pending: Default::default(),
            cover_worker: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioLayout {
    Immersive,
    Reading,
}

pub(super) struct MergeManageScan {
    pub(super) id: u64,
    pub(super) target_id: String,
    pub(super) target_name: String,
    pub(super) group: String,
    pub(super) active_time: Option<f64>,
    pub(super) cancel: Cancel,
    pub(super) rx: mpsc::Receiver<
        std::result::Result<Vec<clarora_gpui::audio_tools::MergeMemberItem>, String>,
    >,
}

impl Drop for MergeManageScan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) struct AudioState {
    pub(super) library: audio_library::State,
    pub(super) discover: AudioDiscoverState,
    pub(super) short_merge_scan: Option<ShortMergeScan>,
    pub(super) short_merge_scan_seq: u64,
    pub(super) merge_manage_scan: Option<MergeManageScan>,
    pub(super) merge_manage_scan_seq: u64,
    pub(super) rename_subscription: Option<Subscription>,
    pub(super) library_scroll: ScrollHandle,
    pub(super) practices: Vec<Row>,
    pub(super) audios: Vec<Row>,
    pub(super) practice_id: String,
    pub(super) checked: std::collections::BTreeSet<String>,
    pub(super) current_id: String,
    pub(super) waveform: Option<Waveform>,
    pub(super) waveform_rx: Option<mpsc::Receiver<std::result::Result<Waveform, String>>>,
    pub(super) waveform_cancel: Option<Cancel>,
    pub(super) waveform_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub(super) waveform_drag: Option<bool>,
    pub(super) text_edge_drag: Option<bool>,
    pub(super) review: Option<AudioClipReview>,
    /// Review queue restricted to starred audio in the current practice group.
    pub(super) starred_review: bool,
    pub(super) cues: Vec<Cue>,
    pub(super) scroll: ListState,
    pub(super) center: subtitle_follow_ui::Follow,
    pub(super) active: Option<usize>,
    pub(super) follow: bool,
    pub(super) blind: blind_listening::State,
    pub(super) blind_chinese: bool,
    pub(super) copied_at: Option<(String, std::time::Instant)>,
    pub(super) original_subtitles_only: bool,
    pub(super) blind_pending: Option<(Instant, String, blind_listening::Revealed)>,
    pub(super) blind_settle_until: Option<Instant>,
    pub(super) clip_mode: bool,
    pub(super) clip_saved_repeat_mode: Option<PlaybackMode>,
    /// `(audio_id, a_ms, b_ms)` that `InputKey::Front`/`Back` were populated
    /// for, preventing stale text from another audio or flashcard from leaking
    /// into a newly saved audio clip.
    pub(super) clip_draft_source: Option<(String, u64, u64)>,
    pub(super) tools_open: bool,
    pub(super) note_open: bool,
    pub(super) note_preview: bool,
    pub(super) note_split: bool,
    pub(super) note_fullscreen: bool,
    pub(super) note_font_size: u8,
    pub(super) layout: AudioLayout,
    pub(super) show_current: bool,
    pub(super) current_scroll: ScrollHandle,
    pub(super) font_size: u8,
    pub(super) key_points: Vec<ai::KeyPoint>,
    pub(super) annotation_audio_id: String,
    pub(super) annotations: Vec<clarora_gpui::annotations::Annotation>,
    /// Non-empty notes of surviving flashcards cut from this audio.
    pub(super) linked_card_notes: Vec<clarora_gpui::annotations::LinkedCardNote>,
    /// Cue index → annotation underline ranges, refreshed when annotations or
    /// cues change so rendering reads one entry instead of rescanning per frame.
    pub(super) annotation_placements:
        std::collections::BTreeMap<usize, Vec<(std::ops::Range<usize>, usize)>>,
    pub(super) annotation_editor: Option<AnnotationEditor>,
    pub(super) annotation_bubble: Option<(String, Point<Pixels>)>,
    pub(super) annotation_cards: std::collections::BTreeSet<String>,
    pub(super) annotation_subscription: Option<Subscription>,
    pub(super) scene_art_audio_id: String,
    pub(super) scene_art: Option<(
        clarora_gpui::audio_scene_art::SceneArt,
        clarora_gpui::audio_scene_art::ParsedSvg,
    )>,
    pub(super) scene_art_open: bool,
    pub(super) repeat_mode: PlaybackMode,
    pub(super) repeat_lead_mode: Option<clarora_gpui::video_repeat::RepeatLeadMode>,
    pub(super) pending_repeat_pause: Option<bool>,
    pub(super) pending_repeat_position: Option<f64>,
    pub(super) sense: crate::audio_sense_groups_controller::SenseState,
}
impl AudioState {
    pub(super) fn new(lib: &Library) -> Self {
        Self {
            library: Default::default(),
            discover: Default::default(),
            short_merge_scan: None,
            short_merge_scan_seq: 0,
            merge_manage_scan: None,
            merge_manage_scan_seq: 0,
            rename_subscription: None,
            library_scroll: ScrollHandle::new(),
            practices: vec![],
            audios: vec![],
            practice_id: String::new(),
            checked: Default::default(),
            current_id: String::new(),
            waveform: None,
            waveform_rx: None,
            waveform_cancel: None,
            waveform_bounds: Default::default(),
            waveform_drag: None,
            text_edge_drag: None,
            review: None,
            starred_review: false,
            cues: vec![],
            scroll: ListState::new(0, ListAlignment::Top, px(120.)),
            center: Default::default(),
            active: None,
            follow: true,
            blind: blind_listening::State::default(),
            blind_chinese: false,
            blind_pending: None,
            blind_settle_until: None,
            clip_mode: false,
            clip_saved_repeat_mode: None,
            clip_draft_source: None,
            tools_open: false,
            note_open: false,
            note_preview: false,
            note_split: false,
            note_fullscreen: false,
            note_font_size: lib
                .setting("audio_note_font_size")
                .ok()
                .and_then(|v| v.parse::<u8>().ok())
                .map(|v| v.clamp(14, 24))
                .unwrap_or(17),
            copied_at: None,
            original_subtitles_only: false,
            layout: AudioLayout::Immersive,
            show_current: false,
            current_scroll: ScrollHandle::new(),
            font_size: 18,
            key_points: vec![],
            annotation_audio_id: String::new(),
            annotations: vec![],
            linked_card_notes: vec![],
            annotation_placements: Default::default(),
            annotation_editor: None,
            annotation_bubble: None,
            annotation_cards: Default::default(),
            annotation_subscription: None,
            scene_art_audio_id: String::new(),
            scene_art: None,
            scene_art_open: true,
            repeat_mode: lib
                .setting("audio_repeat_mode")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|n| [0, 1, 3, 4, 5, 6, 7, 8, 9, 10].contains(n))
                .map(PlaybackMode::from_index)
                .unwrap_or_default(),
            repeat_lead_mode: lib
                .setting("audio_repeat_lead_mode")
                .ok()
                .and_then(|v| clarora_gpui::video_repeat::RepeatLeadMode::parse(&v)),
            pending_repeat_pause: None,
            pending_repeat_position: None,
            sense: Default::default(),
        }
    }
}

pub(super) struct PendingVideoStart {
    pub(super) revision: u64,
    pub(super) path: PathBuf,
    pub(super) paused: bool,
    pub(super) from_end: bool,
    pub(super) seek_to: Option<f64>,
    pub(super) selected_time: Option<f64>,
    pub(super) within_sentence_seek: Option<f64>,
}
/// Parameters confirmed by the import dialog. Kept local so a failure or
/// cancellation can reopen the same link, part and target group.
#[derive(Clone, Debug)]
pub(super) struct VideoImportDraft {
    pub(super) raw: String,
    pub(super) normalized: Option<String>,
    pub(super) part: Option<usize>,
    pub(super) group: String,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoTextMode {
    Bilingual,
    Original,
    Blind,
}

pub(super) enum VideoDiscoverOutcome {
    Channel(std::result::Result<clarora_gpui::video_discover::ChannelFeed, String>),
    Search(std::result::Result<Vec<clarora_gpui::video_discover::VideoItem>, String>),
}

pub(super) struct VideoDiscoverWorker {
    pub(super) id: u64,
    pub(super) cancel: Cancel,
    pub(super) rx: mpsc::Receiver<VideoDiscoverOutcome>,
}

impl Drop for VideoDiscoverWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) struct VideoPreviewWorker {
    pub(super) id: u64,
    pub(super) watch_url: String,
    pub(super) channel: String,
    pub(super) cancel: Cancel,
    pub(super) rx:
        mpsc::Receiver<std::result::Result<clarora_gpui::video_discover::PreviewStream, String>>,
}

impl Drop for VideoPreviewWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub(super) struct VideoDiscoverState {
    pub(crate) home_filter: crate::ui::video_page::HomeFilter,
    pub(crate) home_expanded: bool,

    pub(super) category: clarora_gpui::video_discover::Category,
    pub(super) search_results: Option<Vec<clarora_gpui::video_discover::VideoItem>>,
    pub(super) active_channel: Option<clarora_gpui::video_discover::ChannelFeed>,
    pub(super) preview_loading_url: Option<String>,
    pub(super) preview_active: Option<(String, String, String)>,
    pub(super) preview_cues: Vec<Cue>,
    pub(super) preview_active_cue: Option<usize>,
    pub(super) loading_label: Option<String>,
    pub(super) error: Option<String>,
    pub(super) seq: u64,
    pub(super) worker: Option<VideoDiscoverWorker>,
    pub(super) preview_subtitles: Option<PreviewSubtitles>,
    pub(super) preview_seq: u64,
    pub(super) episodes_scroll: UniformListScrollHandle,
    pub(super) episodes_overlay: bool,
    pub(super) preview_scroll: ListState,
    pub(super) preview_center: subtitle_follow_ui::Follow,
    pub(super) preview_worker: Option<VideoPreviewWorker>,
    pub(super) channel_cache:
        std::collections::HashMap<String, clarora_gpui::video_discover::ChannelFeed>,
    pub(super) detected_subs:
        std::collections::HashMap<String, clarora_gpui::video_discover::DetectedSubtitles>,
}

impl Default for VideoDiscoverState {
    fn default() -> Self {
        Self {
            home_filter: Default::default(),
            home_expanded: false,

            category: clarora_gpui::video_discover::Category::All,
            search_results: None,
            active_channel: None,
            preview_loading_url: None,
            preview_active: None,
            preview_cues: Vec::new(),
            preview_active_cue: None,
            loading_label: None,
            error: None,
            seq: 0,
            worker: None,
            preview_seq: 0,
            preview_subtitles: None,
            preview_worker: None,
            episodes_scroll: UniformListScrollHandle::new(),
            episodes_overlay: false,
            preview_scroll: ListState::new(0, ListAlignment::Top, px(200.)),
            preview_center: Default::default(),
            channel_cache: Default::default(),
            detected_subs: Default::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum VideoSection {
    #[default]
    Study,
    Library,
    Discover,
}

pub(super) struct VideoState {
    pub(super) discover: VideoDiscoverState,
    pub(super) text_mode: VideoTextMode,
    pub(super) path: Option<PathBuf>,
    pub(super) series: Option<bilibili::Series>,
    pub(super) auto_next_part: bool,
    pub(super) cues: Vec<Cue>,
    /// Cached translation presence flags updated in `set_cues`, avoiding
    /// O(N) full-transcript scans on every render frame of long videos.
    pub(super) has_zh_translation: bool,
    pub(super) has_es_translation: bool,
    /// True when `cues` are ordered by non-decreasing `start` timestamp.
    pub(super) cues_sorted: bool,
    /// Timeline annotations of the current video MediaInstance.
    pub(super) annotations: Vec<clarora_gpui::annotations::Annotation>,
    /// Instance whose annotations are cached; empty when the video has none.
    pub(super) annotation_instance: String,
    /// Cue index → annotation underline ranges, refreshed with the cue list.
    pub(super) annotation_placements:
        std::collections::BTreeMap<usize, Vec<(std::ops::Range<usize>, usize)>>,
    /// Cue index → annotation indices for compact chips under that sentence.
    pub(super) annotation_cues: std::collections::BTreeMap<usize, Vec<usize>>,
    pub(super) annotation_editor: Option<AnnotationEditor>,
    /// Saves the sentence note on Enter while its input owns focus.
    pub(super) annotation_subscription: Option<Subscription>,
    pub(super) caption_source: VideoCaptionSource,
    pub(super) transcript: clarora_gpui::video_transcript::Transcript,
    pub(super) transcript_open: bool,
    pub(super) transcript_paragraphs: std::rc::Rc<Vec<SharedString>>,
    pub(super) transcript_revision: u64,
    pub(super) captions_enabled: bool,
    pub(super) captions_explicit: bool,
    pub(super) material: Option<video_qa::Material>,
    pub(super) material_error: String,
    pub(super) scroll: ListState,
    pub(super) center: subtitle_follow_ui::Follow,
    pub(super) tab: usize,
    pub(super) tools_open: bool,
    pub(super) star_only: bool,
    pub(super) side_by_side: bool,
    pub(super) stage_ratio: f32,
    pub(super) height_drag: Option<(Pixels, f32, f32)>,
    pub(super) panel_width: f32,
    pub(super) resize: Option<(Pixels, f32)>,
    pub(super) section: VideoSection,
    pub(super) discovery_scroll: gpui::ScrollHandle,
    pub(super) directory_open: bool,
    pub(super) directory_scroll: UniformListScrollHandle,
    pub(super) directory_anchor: Option<(Option<String>, String, bool, String)>,
    // Visible rows reuse the saved position until selection or filter changes.
    pub(super) directory_progress:
        std::cell::RefCell<std::collections::HashMap<String, Option<(bool, f64)>>>,
    pub(super) directory_batch: bool,
    pub(super) parts_scroll: UniformListScrollHandle,
    /// Series whose manual part-list position is currently installed in
    /// `parts_scroll`; avoids resetting the list when only the playing P changes.
    pub(super) parts_series_key: Option<String>,
    pub(super) active: Option<usize>,
    pub(super) sentence_repeat: Option<u32>,
    pub(super) repeat_lead_mode: Option<clarora_gpui::video_repeat::RepeatLeadMode>,
    /// Preserve a sentence-repeat mode while background subtitles replace cues.
    pub(super) repeat_resume: Option<Option<u32>>,
    pub(super) repeat_mode: PlaybackMode,
    pub(super) clip_saved_repeat_mode: Option<PlaybackMode>,
    pub(super) clip_saved_sentence_repeat: Option<Option<u32>>,
    pub(super) pending_start: Option<PendingVideoStart>,
    pub(super) part_confirmation: Option<video_controller::PartConfirmation>,
    pub(super) follow: bool,
    pub(super) fullscreen: bool,
    pub(super) fullscreen_owned: bool,
    pub(super) fullscreen_seen: bool,
    pub(super) picture_click: Option<PathBuf>,
    pub(super) precision: bool,
    pub(super) subtitle_size: u8,
    pub(super) repeat_tail_ms: u16,
    pub(super) seek_dragging: bool,
    pub(super) seek_drag_target: Option<(u64, f64)>,
    pub(super) volume_dragging: bool,
    pub(super) collection: video_library::Collection,
    /// In-memory mirror of `video_starred_v1` so rendering never opens SQLite.
    pub(super) starred_keys: std::collections::HashSet<String>,
    /// Short-lived TTL cache for `video.playable_path().is_some()` so rendering
    /// never runs per-video `fs::metadata` syscalls at 30-60 FPS.
    pub(super) playable_cache:
        std::cell::RefCell<(Instant, std::collections::HashMap<PathBuf, bool>)>,
    /// Last playback position that triggered a video-page UI redraw.
    pub(super) last_ui_position: f64,
    pub(super) youtube_browser: Option<process::YoutubeBrowser>,
    pub(super) group: String,
    pub(super) progress_key: Option<String>,
    pub(super) import_group: Option<String>,
    pub(super) relink: Option<String>,
    pub(super) reading_restore: Option<clarora_gpui::video_progress::Reading>,
    pub(super) transcript_scroll: ListState,
    /// Cross-paragraph selection in the English transcript.
    pub(super) transcript_selection: Option<TranscriptSelection>,
    pub(super) transcript_drag_anchor: Option<(usize, usize)>,
    pub(super) transcript_focus: FocusHandle,
    pub(super) completion_marked: bool,
    pub(super) import_draft: Option<VideoImportDraft>,
    pub(super) import_recovery: Option<VideoImportDraft>,
    pub(super) import_active: bool,
    pub(super) import_edit: Option<VideoImportDraft>,
    /// Group renames are name-based in storage; keep the old name resolvable
    /// for an import task that was confirmed before the rename.
    pub(super) group_aliases: crate::BTreeMap<String, String>,
}
impl VideoState {
    /// Snapshot the reader before a background subtitle update replaces the
    /// cue list. These callbacks do not pass through `open_with_item`, so the
    /// previous position must be carried forward explicitly.
    fn reading_for_cue_change(&self) -> clarora_gpui::video_progress::Reading {
        let cue_top = self.scroll.logical_scroll_top();
        let transcript_top = self.transcript_scroll.logical_scroll_top();
        let active_start = self
            .active
            .and_then(|index| self.cues.get(index))
            .or_else(|| self.cues.get(cue_top.item_ix))
            .map(|cue| cue.start);
        clarora_gpui::video_progress::Reading {
            tab: self.tab,
            transcript_open: self.transcript_open,
            follow: self.follow,
            cue_start: self.cues.get(cue_top.item_ix).map(|cue| cue.start),
            active_start,
            cue_offset: f32::from(cue_top.offset_in_item),
            transcript_item: Some(transcript_top.item_ix),
            transcript_cue_start: self
                .transcript
                .paragraph_cues
                .get(transcript_top.item_ix)
                .copied(),
            transcript_offset: f32::from(transcript_top.offset_in_item),
            transcript_revision: self.transcript.revision(),
        }
    }

    pub(super) fn set_cues(&mut self, cues: Vec<Cue>) {
        // Async subtitle loading may deliver the same list again after a
        // progress restore; keep the restored active cue instead of clearing it.
        if !cues.is_empty()
            && cues.len() == self.cues.len()
            && cues
                .iter()
                .zip(&self.cues)
                .all(|(a, b)| a.start == b.start && a.end == b.end && a.text == b.text)
        {
            return;
        }
        let preserve =
            (self.reading_restore.is_none() && !cues.is_empty() && !self.cues.is_empty())
                .then(|| self.reading_for_cue_change());
        self.part_confirmation = None;
        self.transcript = clarora_gpui::video_transcript::Transcript::from_cues(&cues);
        self.transcript_paragraphs = std::rc::Rc::new(
            self.transcript
                .paragraphs
                .iter()
                .cloned()
                .map(SharedString::from)
                .collect(),
        );
        self.transcript_revision = self.transcript_revision.wrapping_add(1);
        self.center.reset();
        self.scroll.reset(cues.len());
        self.transcript_scroll
            .reset(self.transcript.paragraphs.len());
        self.transcript_selection = None;
        self.transcript_drag_anchor = None;
        self.active = None;
        let empty = cues.is_empty();
        self.has_zh_translation =
            subtitles::has_translation(&cues, clarora_gpui::language::TargetLang::Zh);
        self.has_es_translation =
            subtitles::has_translation(&cues, clarora_gpui::language::TargetLang::Es);
        self.cues_sorted = cues.windows(2).all(|w| w[0].start <= w[1].start);
        self.cues = cues;
        self.rebuild_annotation_cues();
        // Subtitles are loaded in a second step after the player opens. Keep a
        // cue-bound snapshot until the real cue list arrives, otherwise the
        // empty reset consumes it and the sentence position is lost.
        let defer = self
            .reading_restore
            .as_ref()
            .is_some_and(|reading| empty && reading.cue_start.is_some());
        if !defer && let Some(reading) = self.reading_restore.take().or(preserve) {
            self.tab = reading.tab.min(3);
            self.transcript_open = reading.transcript_open;
            self.follow = reading.follow;
            if let Some(start) = reading.active_start.or(reading.cue_start)
                && let Some(index) = self
                    .cues
                    .iter()
                    .position(|cue| (cue.start - start).abs() < 0.05)
                    .or_else(|| self.cues.iter().position(|cue| cue.start > start))
                    .or_else(|| self.cues.len().checked_sub(1))
            {
                self.active = Some(index);
            }
            if let Some(start) = reading.cue_start
                && let Some(index) = self
                    .cues
                    .iter()
                    .position(|cue| (cue.start - start).abs() < 0.05)
                    .or_else(|| self.cues.iter().position(|cue| cue.start > start))
                    .or_else(|| self.cues.len().checked_sub(1))
            {
                self.scroll.scroll_to(ListOffset {
                    item_ix: index,
                    offset_in_item: px(reading.cue_offset),
                });
            }
            let revision_matches = reading.transcript_revision.is_empty()
                || reading.transcript_revision == self.transcript.revision();
            let exact_item = reading
                .transcript_item
                .filter(|item| *item < self.transcript.paragraphs.len());
            let anchored_item = if revision_matches {
                exact_item
            } else {
                // The English text changed. Re-locate the same reading content
                // by its cue time before considering the old paragraph index.
                reading
                    .transcript_cue_start
                    .map(|time| self.transcript.paragraph_for_time(time))
            };
            if let Some(item) = anchored_item {
                self.transcript_scroll.scroll_to(ListOffset {
                    item_ix: item,
                    offset_in_item: if revision_matches {
                        px(reading.transcript_offset)
                    } else {
                        px(0.)
                    },
                });
            } else if let Some(item) = exact_item {
                self.transcript_scroll.scroll_to(ListOffset {
                    item_ix: item,
                    offset_in_item: px(0.),
                });
            } else if !self.transcript.paragraphs.is_empty() {
                let item = self
                    .transcript
                    .paragraph_for_time(reading.active_start.unwrap_or(0.));
                self.transcript_scroll.scroll_to(ListOffset {
                    item_ix: item,
                    offset_in_item: px(0.),
                });
            }
        }
    }

    pub(super) fn has_translation(&self, target: clarora_gpui::language::TargetLang) -> bool {
        match target {
            clarora_gpui::language::TargetLang::Zh => self.has_zh_translation,
            clarora_gpui::language::TargetLang::Es => self.has_es_translation,
        }
    }

    /// Resolve the active cue index at `time`, using an O(1) fast path for
    /// sequential playback over sorted cues before falling back to `active()`.
    pub(super) fn active_at(&self, time: f64) -> Option<usize> {
        if self.cues_sorted
            && let Some(i) = self.active
            && let Some(cue) = self.cues.get(i)
        {
            if time >= cue.start
                && time < cue.end
                && self.cues.get(i + 1).is_none_or(|next| next.start > time)
            {
                return Some(i);
            }
            if let Some(next) = self.cues.get(i + 1)
                && time >= next.start
                && time < next.end
                && self.cues.get(i + 2).is_none_or(|n2| n2.start > time)
            {
                return Some(i + 1);
            }
        }
        video_subtitles::active(&self.cues, time)
    }

    pub(super) fn refresh_stars(&mut self, lib: &Library) {
        self.starred_keys = clarora_gpui::video_stars::load(lib);
    }

    pub(super) fn is_playable_cached(&self, video: &video_library::Video) -> bool {
        if video.series.is_some() {
            return true;
        }
        let mut cache = self.playable_cache.borrow_mut();
        if cache.0.elapsed() >= Duration::from_secs(2) {
            cache.0 = Instant::now();
            cache.1.clear();
        }
        if let Some(&playable) = cache.1.get(&video.path) {
            return playable;
        }
        let playable = video.playable_path().is_some();
        cache.1.insert(video.path.clone(), playable);
        playable
    }

    /// Rebuild the cue → annotation maps after cues or annotations change.
    pub(super) fn rebuild_annotation_cues(&mut self) {
        self.annotation_placements =
            clarora_gpui::annotations::placements(&self.annotations, &self.cues);
        let mut by_cue = std::collections::BTreeMap::new();
        for (index, annotation) in self.annotations.iter().enumerate() {
            if let Some(cue) = clarora_gpui::annotations::cue_index(annotation, &self.cues) {
                by_cue.entry(cue).or_insert_with(Vec::new).push(index);
            }
        }
        self.annotation_cues = by_cue;
    }

    pub(super) fn new(lib: &Library, cx: &mut Context<AppView>) -> Self {
        Self {
            discover: Default::default(),
            path: None,
            series: None,
            auto_next_part: true,
            cues: vec![],
            annotations: vec![],
            annotation_instance: String::new(),
            annotation_placements: Default::default(),
            annotation_cues: Default::default(),
            annotation_editor: None,
            annotation_subscription: None,
            caption_source: VideoCaptionSource::Transcript,
            transcript: Default::default(),
            has_zh_translation: false,
            has_es_translation: false,
            cues_sorted: true,
            transcript_open: false,
            transcript_paragraphs: std::rc::Rc::new(Vec::new()),
            transcript_revision: 0,
            captions_enabled: true,
            captions_explicit: false,
            text_mode: VideoTextMode::Bilingual,
            material: None,
            material_error: String::new(),
            scroll: ListState::new(0, ListAlignment::Top, px(200.)),
            center: Default::default(),
            tab: 0,
            tools_open: false,
            star_only: false,
            side_by_side: false,
            stage_ratio: 0.55,
            height_drag: None,
            panel_width: 360.,
            resize: None,
            section: VideoSection::Study,
            discovery_scroll: gpui::ScrollHandle::new(),
            directory_open: false,
            directory_progress: Default::default(),
            directory_batch: false,
            directory_anchor: None,
            directory_scroll: UniformListScrollHandle::new(),
            parts_scroll: UniformListScrollHandle::new(),
            parts_series_key: None,
            active: None,
            sentence_repeat: None,
            repeat_lead_mode: lib
                .setting("video_repeat_lead_mode")
                .ok()
                .and_then(|v| clarora_gpui::video_repeat::RepeatLeadMode::parse(&v)),
            repeat_resume: None,
            repeat_mode: PlaybackMode::Normal,
            clip_saved_repeat_mode: None,
            clip_saved_sentence_repeat: None,
            pending_start: None,
            part_confirmation: None,
            follow: true,
            fullscreen: false,
            fullscreen_owned: false,
            fullscreen_seen: false,
            picture_click: None,
            precision: false,
            subtitle_size: 16,
            repeat_tail_ms: 350,
            seek_dragging: false,
            seek_drag_target: None,
            volume_dragging: false,
            collection: Default::default(),
            starred_keys: clarora_gpui::video_stars::load(lib),
            playable_cache: std::cell::RefCell::new((
                Instant::now(),
                std::collections::HashMap::new(),
            )),
            last_ui_position: f64::NAN,
            youtube_browser: None,
            group: String::new(),
            progress_key: None,
            import_group: None,
            relink: None,
            reading_restore: None,
            transcript_scroll: ListState::new(0, ListAlignment::Top, px(400.)),
            transcript_selection: None,
            transcript_drag_anchor: None,
            transcript_focus: cx.focus_handle(),
            completion_marked: false,
            import_draft: None,
            import_recovery: None,
            import_active: false,
            import_edit: None,
            group_aliases: Default::default(),
        }
    }
}

/// Per-card playback progress and the pending bounded/infinite repeat.
#[derive(Default)]
pub(super) struct CardPlaybackState {
    pub(super) target: String,
    pub(super) mode: clarora_gpui::flashcard_play_mode::FlashcardPlayMode,
    pub(super) progress: clarora_gpui::flashcard_play_mode::FlashcardProgress,
    pub(super) repeat_pending: bool,
    pub(super) repeat_armed: bool,
    /// Optional click-to-play start inside the card media; None replays the
    /// whole saved clip range from `card.start`.
    pub(super) repeat_start: Option<f64>,
    /// Optional click-to-loop end inside the card media; None repeats to `card.end`.
    pub(super) repeat_end: Option<f64>,
    /// Active inclusive word index range `(lo, hi)` highlighted for local phrase loop.
    pub(super) focus_words: Option<(usize, usize)>,
    /// Clicked word index anchoring the active local phrase loop; clicking it
    /// again restores full-card playback.
    pub(super) focus_anchor: Option<usize>,
}
impl CardPlaybackState {
    pub(super) fn begin(
        &mut self,
        target: String,
        mode: clarora_gpui::flashcard_play_mode::FlashcardPlayMode,
    ) {
        self.target = target;
        self.mode = mode;
        self.progress = clarora_gpui::flashcard_play_mode::FlashcardProgress::start();
        self.repeat_pending = mode.repeats();
        self.repeat_armed = false;
        self.repeat_start = None;
        self.repeat_end = None;
        self.focus_words = None;
        self.focus_anchor = None;
    }
    /// Prepare a local contextual phrase loop around a clicked word.
    pub(super) fn prepare_word_loop(
        &mut self,
        target: &str,
        mode: clarora_gpui::flashcard_play_mode::FlashcardPlayMode,
        start: f64,
        end: f64,
        words: (usize, usize),
        anchor: usize,
    ) {
        if self.target != target {
            self.begin(target.to_string(), mode);
        } else {
            self.mode = mode;
        }
        self.repeat_pending = true;
        self.repeat_armed = false;
        self.repeat_start = Some(start);
        self.repeat_end = Some(end);
        self.focus_words = Some(words);
        self.focus_anchor = Some(anchor);
        self.progress.restart_passes();
    }
    /// Prepare a click-to-play seek without discarding a visible BlindThenReveal
    /// phase. Only Loop keeps repeating from the clicked position.
    pub(super) fn prepare_seek(
        &mut self,
        target: &str,
        mode: clarora_gpui::flashcard_play_mode::FlashcardPlayMode,
        position: f64,
    ) {
        if self.target != target {
            self.begin(target.to_string(), mode);
        } else {
            self.mode = mode;
        }
        self.repeat_end = None;
        self.focus_words = None;
        self.focus_anchor = None;
        match mode {
            clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Loop
            | clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirstLoop
            | clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirstPasses(_)
            | clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Passes(_) => {
                self.repeat_pending = true;
                self.repeat_armed = false;
                self.repeat_start = Some(position);
                self.progress.restart_passes();
            }
            clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal { .. } => {
                self.repeat_pending = false;
                self.repeat_armed = true;
                self.repeat_start = None;
            }
            clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Once
            | clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst => {
                self.repeat_pending = false;
                self.repeat_armed = false;
                self.repeat_start = None;
            }
        }
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
    pub(super) fn focus_words_for(&self, target: &str) -> Option<(usize, usize)> {
        if self.target == target {
            self.focus_words
        } else {
            None
        }
    }
    pub(super) fn progress_for(
        &self,
        target: &str,
    ) -> clarora_gpui::flashcard_play_mode::FlashcardProgress {
        if self.target == target {
            self.progress
        } else {
            clarora_gpui::flashcard_play_mode::FlashcardProgress::start()
        }
    }
}

pub(super) struct PlaybackState {
    pub(super) player: Player,
    pub(super) preloader: Player,
    pub(super) preloaded_index: Option<usize>,
    pub(super) snapshot: Playback,
    load_after: Option<u64>,
    preloaded_after: Option<u64>,
    pub(super) session: clarora_gpui::playback_session::Session,
    pub(super) rate: f64,
    pub(super) volume: f64,
    pub(super) sleep: sleep_timer::SleepTimer,
    pub(super) applied_sleep_volume: Option<f64>,
    pub(super) volume_before_mute: f64,
    pub(super) stats: clarora_gpui::media_stats::MediaStats,
    /// Audio owner for pending [MediaStats] seconds; empty for video/cards.
    pub(super) stats_owner: String,
    pub(super) card_bar_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PollDelta {
    Unchanged,
    PositionOnly,
    Full,
}

impl PlaybackState {
    pub(super) fn poll(&mut self) -> PollDelta {
        let snapshot = self.player.snapshot();
        let snapshot = if self.matches_snapshot(&snapshot) {
            snapshot
        } else {
            // Failed loads never publish FILE_LOADED. Keep errors visible while
            // withholding the previous material's position, EOF and video frame.
            Playback {
                error: if self.session.owner().is_some() {
                    snapshot.error
                } else {
                    String::new()
                },
                ..Playback::default()
            }
        };
        let non_position_changed = self.snapshot.initialized != snapshot.initialized
            || self.snapshot.duration != snapshot.duration
            || self.snapshot.paused != snapshot.paused
            || self.snapshot.eof != snapshot.eof
            || self.snapshot.path != snapshot.path
            || self.snapshot.subtitle != snapshot.subtitle
            || self.snapshot.subtitle_is_bitmap != snapshot.subtitle_is_bitmap
            || self.snapshot.primary_subtitles_visible != snapshot.primary_subtitles_visible
            || self.snapshot.secondary_subtitles_visible != snapshot.secondary_subtitles_visible
            || self.snapshot.tracks != snapshot.tracks
            || self.snapshot.sentence_repeat != snapshot.sentence_repeat
            || self.snapshot.error != snapshot.error;
        let position_changed = (self.snapshot.position - snapshot.position).abs() > 0.01;
        let delta = if non_position_changed {
            PollDelta::Full
        } else if position_changed {
            PollDelta::PositionOnly
        } else {
            PollDelta::Unchanged
        };
        self.snapshot = snapshot;
        delta
    }
    pub(super) fn matches_snapshot(&self, snapshot: &Playback) -> bool {
        self.matches_media(&snapshot.path, snapshot.load_revision)
    }
    pub(super) fn matches_media(&self, path: &str, load_revision: u64) -> bool {
        self.session.path.as_ref().is_some_and(|session_path| {
            clarora_gpui::video_progress::same_media_path(session_path, std::path::Path::new(path))
        }) && self
            .load_after
            .is_none_or(|revision| load_revision > revision)
    }
    pub(super) fn activate(&mut self, owner: PlaybackOwner, path: PathBuf, mode: PlaybackMode) {
        self.player.clear_sentence_repeat();
        self.player.set("loop-file", "no");
        self.sleep.hold = false;
        self.session.claim(owner, path, mode);
        self.load_after = None;
        self.snapshot = Playback::default();
    }
    pub(super) fn open(
        &mut self,
        owner: PlaybackOwner,
        path: PathBuf,
        start: f64,
        end: f64,
        paused: bool,
        mode: PlaybackMode,
    ) {
        self.open_range_requested(owner, path, start, end, paused, mode, 0);
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_range_requested(
        &mut self,
        owner: PlaybackOwner,
        path: PathBuf,
        start: f64,
        end: f64,
        paused: bool,
        mode: PlaybackMode,
        request_id: u64,
    ) {
        if !matches!(
            owner,
            PlaybackOwner::AudioPreview | PlaybackOwner::VideoPreview
        ) {
            self.player.set("http-proxy", "");
        }
        self.activate(owner, path.clone(), mode);
        self.load_after = Some(self.player.snapshot().load_revision);
        self.player
            .open_range_requested(&path, start, end, paused, request_id);
    }
    pub(super) fn open_video_preview(&mut self, path: PathBuf, bili: bool) {
        self.activate(
            PlaybackOwner::VideoPreview,
            path.clone(),
            PlaybackMode::Normal,
        );
        self.load_after = Some(self.player.snapshot().load_revision);
        self.player.open_preview(&path, bili);
    }

    pub(super) fn preload_card(&mut self, index: usize, path: &Path, start: f64, end: f64) {
        self.preloaded_index = Some(index);
        self.preloaded_after = Some(self.preloader.snapshot().load_revision);
        self.preloader.open_range(path, start, end, true);
    }
    pub(super) fn play_preloaded(&mut self, owner: PlaybackOwner, path: PathBuf, paused: bool) {
        self.activate(owner, path, PlaybackMode::Normal);
        std::mem::swap(&mut self.player, &mut self.preloader);
        self.load_after = self.preloaded_after.take();
        self.preloader.set_video_target(0, 0, false);
        self.preloader.set("pause", "yes");
        self.applied_sleep_volume = None;
        self.apply_playback_volume();
        self.player.set("speed", self.rate);
        self.player.set("pause", if paused { "yes" } else { "no" });
    }
    pub(super) fn release(&mut self) {
        self.player.set("http-proxy", "");
        self.player.clear_sentence_repeat();
        self.player.set("loop-file", "no");
        self.player.set("pause", "yes");
        self.preloader.set("pause", "yes");
        self.preloaded_index = None;
        self.preloaded_after = None;
        self.session.release();
        self.load_after = None;
        self.snapshot = Playback::default();
    }
    pub(super) fn new() -> Self {
        Self {
            player: Player::new(),
            preloader: Player::new(),
            preloaded_index: None,
            snapshot: Playback::default(),
            load_after: None,
            preloaded_after: None,
            session: Default::default(),
            rate: 1.,
            volume: 100.,
            sleep: Default::default(),
            applied_sleep_volume: None,
            volume_before_mute: 100.,
            stats: Default::default(),
            stats_owner: String::new(),
            card_bar_bounds: Default::default(),
        }
    }
}

pub(super) struct TasksState {
    pub(super) foreground: task_runtime::Lane<TaskUpdate, Outcome>,
    pub(super) cloud: task_runtime::Lane<TaskUpdate, Outcome>,
    /// Learning Skill extraction runs in its own lane so studying stays usable.
    pub(super) learning_skill: task_runtime::Lane<(), Outcome>,
    pub(super) skill_notice: Option<TaskNotice>,
    pub(super) chat_request: Option<clarora_gpui::chat_store::Request>,
    pub(super) models: model_controller::State,
    pub(super) audio_subtitles: audio_subtitles_controller::State,
    pub(super) audio_sense_groups: audio_sense_groups_controller::SenseTaskState,
    pub(super) backup_progress: Option<backup::UploadProgress>,
    #[cfg(feature = "probes")]
    pub(super) backup_fixture: Option<std::net::SocketAddr>,
    pub(super) video_download_progress: Option<process::VideoDownloadProgress>,
    pub(super) progress_label: String,
    pub(super) progress_elapsed: u64,
    pub(super) retry: Option<feedback_ui::Retry>,
    pub(super) notice: Option<TaskNotice>,
    pub(super) cloud_notice: Option<TaskNotice>,
    pub(super) collapsed: bool,
    pub(super) video_notice: Option<TaskNotice>,
    pub(super) video_job: Option<video_jobs::Job>,
    pub(super) video_error: String,
    pub(super) downloads: video_jobs::Downloads,
    pub(super) title_events: Option<mpsc::Receiver<(String, String)>>,
}
impl TasksState {
    pub(super) fn new() -> Self {
        Self {
            foreground: Default::default(),
            cloud: Default::default(),
            learning_skill: Default::default(),
            skill_notice: None,
            chat_request: None,
            models: Default::default(),
            audio_subtitles: Default::default(),
            audio_sense_groups: Default::default(),
            backup_progress: None,
            #[cfg(feature = "probes")]
            backup_fixture: None,
            video_download_progress: None,
            progress_label: String::new(),
            progress_elapsed: 0,
            retry: None,
            notice: None,
            cloud_notice: None,
            collapsed: false,
            video_notice: None,
            video_job: None,
            video_error: String::new(),
            downloads: Default::default(),
            title_events: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsTab {
    General,
    Ai,
    Dictionary,
    Transcription,
    Backup,
    System,
}

impl SettingsTab {
    pub(super) const ALL: [Self; 6] = [
        Self::General,
        Self::Ai,
        Self::Dictionary,
        Self::Transcription,
        Self::Backup,
        Self::System,
    ];

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Ai => "ai",
            Self::Dictionary => "dictionary",
            Self::Transcription => "transcription",
            Self::Backup => "backup",
            Self::System => "system",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsDisclosure {
    TranscriptionAdvanced,
    TranscriptionHelp,
    StorageForm,
    CloudRetention,
    BackupProtocol,
    RuntimeDetails,
}

pub(super) struct SettingsState {
    /// In-page settings section; view-only state and never persisted.
    pub(super) active_tab: SettingsTab,
    /// `None` follows the saved transcription configuration's default state.
    pub(super) transcription_advanced_open: Option<bool>,
    pub(super) transcription_help_open: bool,
    /// `None` expands the connection form only while no storage profile exists.
    pub(super) storage_form_open: Option<bool>,
    /// `None` expands retention while a cleanup preview exists.
    pub(super) cloud_retention_open: Option<bool>,
    pub(super) backup_protocol_open: bool,
    /// `None` expands runtime details while any required component is missing.
    pub(super) runtime_details_open: Option<bool>,
    pub(super) secure_credentials: bool,
    /// Cached translation target so rendering never reads SQLite per frame.
    pub(super) target_lang: clarora_gpui::language::TargetLang,
    pub(super) runtime: clarora_gpui::runtime::Report,
    pub(super) backup_scope: clarora_gpui::backup::BackupScope,
    /// Cached preview from an explicit estimate action; rendering must not
    /// collect the whole library or write migration state.
    pub(super) backup_estimate: Option<(
        clarora_gpui::backup::BackupEstimate,
        clarora_gpui::backup::BackupEstimate,
    )>,
    pub(super) backup_estimate_error: Option<String>,
    pub(super) backup_estimate_loading: bool,
    pub(super) media_release_preview: Option<clarora_gpui::local_cache::Preview>,
    pub(super) media_release_details: bool,
    pub(super) released_media: Vec<clarora_gpui::local_cache::Released>,
}
impl SettingsState {
    pub(super) fn new(lib: &Library) -> Self {
        Self {
            active_tab: SettingsTab::General,
            transcription_advanced_open: None,
            transcription_help_open: false,
            storage_form_open: None,
            cloud_retention_open: None,
            backup_protocol_open: false,
            runtime_details_open: None,
            secure_credentials: credentials::secure_mode(lib).unwrap_or(false),
            target_lang: clarora_gpui::language::TargetLang::from_library(lib),
            runtime: clarora_gpui::runtime::inspect(),
            backup_scope: match lib.setting("backup_scope_v1").ok().as_deref() {
                Some("full") => clarora_gpui::backup::BackupScope::Full,
                _ => clarora_gpui::backup::BackupScope::Light,
            },
            backup_estimate: None,
            backup_estimate_error: None,
            backup_estimate_loading: false,
            media_release_preview: None,
            media_release_details: false,
            released_media: clarora_gpui::local_cache::released(lib).unwrap_or_default(),
        }
    }
}
impl Drop for TasksState {
    fn drop(&mut self) {
        self.foreground.cancel();
        self.cloud.cancel();
        self.learning_skill.cancel();
        if let Some(job) = &self.video_job {
            job.cancel.store(true, Ordering::SeqCst);
        }
    }
}
impl Drop for AudioState {
    fn drop(&mut self) {
        if let Some(cancel) = &self.waveform_cancel {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

pub(super) struct TtsState {
    pub(super) voice: i32,
    pub(super) speed: f32,
    pub(super) last: Option<Row>,
}
impl TtsState {
    pub(super) fn new(lib: &Library) -> Self {
        Self {
            voice: lib
                .setting("tts_voice")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|v| (0..54).contains(v))
                .unwrap_or(0),
            speed: lib
                .setting("tts_speed")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| v.is_finite() && (0.5..=2.).contains(v))
                .unwrap_or(1.),
            last: None,
        }
    }
}

pub(super) struct StatsState {
    pub(super) range: u8,
    pub(super) trend: u8,
    /// Selected study day for the focus-period breakdown; empty means today.
    pub(super) day: String,
    pub(super) hour: Option<usize>,
    /// Columns in the Google Calendar style focus view: 7 or 14 days.
    pub(super) calendar_days: u8,
    /// Selected continuous focus block as `(study day, start_ms, end_ms)`.
    pub(super) focus_block: Option<(String, u64, u64)>,
    /// Collapsible secondary sections: heatmap, speaking, audio ranking, daily detail.
    pub(super) sections: [bool; 4],
    pub(super) calendar_scroll: ScrollHandle,
    pub(super) calendar_reveal_key: std::cell::RefCell<String>,
    pub(super) calendar_focus: Option<FocusHandle>,
    pub(super) calendar_record_focus: std::cell::RefCell<Vec<FocusHandle>>,
    pub(super) calendar_keyboard: Option<(usize, usize)>,
}
impl StatsState {
    pub(super) fn with_focus(focus: FocusHandle) -> Self {
        Self {
            calendar_focus: Some(focus.tab_index(0).tab_stop(true)),
            ..Self::default()
        }
    }
}
impl Default for StatsState {
    fn default() -> Self {
        Self {
            range: 0,
            trend: 0,
            day: String::new(),
            hour: None,
            calendar_days: 7,
            focus_block: None,
            sections: [false; 4],
            calendar_scroll: ScrollHandle::new(),
            calendar_reveal_key: Default::default(),
            calendar_focus: None,
            calendar_record_focus: Default::default(),
            calendar_keyboard: None,
        }
    }
}

pub(super) struct ReadingState {
    pub(super) pdf_path: Option<PathBuf>,
    pub(super) pdf_image: Option<std::sync::Arc<RenderImage>>,
    pub(super) pdf_page: u16,
    pub(super) pdf_pages: u16,
    pub(super) pdf_width: i32,
    pub(super) pdf_bookmarks: Vec<(String, u16)>,
    pub(super) ebook_reading: Option<ebook::Reading>,
    pub(super) ebook_anchors: Vec<std::rc::Rc<std::cell::Cell<Option<Pixels>>>>,
    pub(super) ebook_resume_page: Option<usize>,
    pub(super) toc_open: bool,
    pub(super) library_open: bool,
    pub(super) link_import_open: bool,
    pub(super) document_text: String,
}
impl Default for ReadingState {
    fn default() -> Self {
        Self {
            pdf_path: None,
            pdf_image: None,
            pdf_page: 0,
            pdf_pages: 0,
            pdf_width: 1000,
            pdf_bookmarks: vec![],
            ebook_reading: None,
            ebook_anchors: Vec::new(),
            ebook_resume_page: None,
            toc_open: false,
            library_open: false,
            link_import_open: false,
            document_text: String::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct OcrState {
    pub(super) text: String,
    pub(super) path: Option<PathBuf>,
}

#[derive(Default)]
pub(super) struct StudyPlanState {
    pub(super) map_open: bool,
    pub(super) loaded: bool,
    pub(super) plans: Vec<clarora_gpui::study_plan::StudyPlan>,
    pub(super) selected_id: Option<String>,
    pub(super) chapter_idx: usize,
    pub(super) station_idx: usize,
    pub(super) creating: bool,
    pub(super) draft: clarora_gpui::study_plan::PlanGoal,
    pub(super) notice: String,
    pub(super) just_completed_station: Option<String>,
    pub(super) edit_station: bool,
}

pub(super) struct MeditationState {
    pub(super) preset_secs: u64,
    pub(super) remaining_ms: u64,
    pub(super) elapsed_ms: u64,
    pub(super) running: bool,
    pub(super) completed: bool,
    pub(super) last_tick: Option<Instant>,
    pub(super) breathing_guide: bool,
    pub(super) bg_audio_path: Option<PathBuf>,
}

impl MeditationState {
    pub(super) fn new(bg_audio_path: Option<PathBuf>) -> Self {
        let preset_secs = 5 * 60;
        Self {
            preset_secs,
            remaining_ms: preset_secs * 1000,
            elapsed_ms: 0,
            running: false,
            completed: false,
            last_tick: None,
            breathing_guide: true,
            bg_audio_path,
        }
    }

    pub(super) fn set_preset(&mut self, secs: u64) {
        self.preset_secs = secs;
        self.remaining_ms = secs * 1000;
        self.elapsed_ms = 0;
        self.running = false;
        self.completed = false;
        self.last_tick = None;
    }

    pub(super) fn reset(&mut self) {
        self.remaining_ms = self.preset_secs * 1000;
        self.elapsed_ms = 0;
        self.running = false;
        self.completed = false;
        self.last_tick = None;
    }

    pub(super) fn is_mid_session(&self) -> bool {
        !self.running
            && !self.completed
            && self.remaining_ms > 0
            && self.remaining_ms < self.preset_secs * 1000
    }

    /// 4s inhale -> 4s hold -> 6s exhale (14s cycle).
    pub(super) fn breathing_phase(&self) -> (&'static str, &'static str, u64, f32) {
        let cycle_ms = self.elapsed_ms % 14_000;
        if cycle_ms < 4_000 {
            let left = (4_000 - cycle_ms).div_ceil(1000);
            let progress = cycle_ms as f32 / 4_000.0;
            ("吸气", "Inhala", left, progress)
        } else if cycle_ms < 8_000 {
            let left = (8_000 - cycle_ms).div_ceil(1000);
            ("屏息", "Mantén", left, 1.0)
        } else {
            let left = (14_000 - cycle_ms).div_ceil(1000);
            let progress = 1.0 - ((cycle_ms - 8_000) as f32 / 6_000.0);
            ("缓慢呼气", "Exhala despacio", left, progress)
        }
    }
}
