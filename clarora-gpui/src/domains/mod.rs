//! Typed application commands. Views use Action; domains own effects and execution.
use super::*;
mod assistant;
mod audio;
mod cards;
mod cloud;
mod dictionary;
mod focus;
mod library;
mod media;
mod reading;
mod sentences;
mod settings;
pub(super) use settings::{cache_in_use, media_idle};
mod shell;
pub(crate) use shell::navigate;
pub(super) mod skills;
mod speech;
mod study_plan;
mod tasks;
mod video;
#[derive(Clone)]
pub(super) enum Action {
    SleepTimer(sleep_timer_ui::Command),
    ChatGpt(chatgpt_ui::Command),
    Sentence(sentence_search_ui::Command),
    StudyPlan(study_plan_ui::Command),
    Skill(skills::Command),
    Page(String),
    NavigateBack,
    NavigateForward,
    Pick(String),
    Audio(String),
    AudioAdjacent(i8),
    Practice(String),
    AudioPractice(String),
    AudioBlind(bool),
    AudioBlindChinese(bool),
    AudioBlindReveal,
    AudioBlindRevealCue(String, Cue),
    AudioBlindHide,
    AudioBlindResume(bool),
    AudioBlindSentence(i8),
    AudioBlindRow(String, Cue, Option<usize>),
    AudioClipMode,
    AudioClipSelection,
    AudioReview,
    AudioReviewStep(i8),
    AudioReviewStop,
    AudioTools,
    AudioNote,
    AudioNoteSave,
    AudioNotePreview(bool),
    AudioNoteSplit,
    AudioNoteFullscreen,
    AudioNoteFontSize(i8),
    AudioNoteInsertTimestamp,
    AudioNoteInsertCue,
    AudioAnnotate,
    AudioAnnotationView(String, Point<Pixels>),
    AudioAnnotationEdit(String, Option<Point<Pixels>>),
    AudioAnnotationSave,
    AudioAnnotationCancel,
    AudioAnnotationDelete(String),
    AudioAnnotationFlashcard(String),
    AudioAnnotationsCopyMarkdown,
    AudioSceneArtGenerate,
    AudioSceneArtToggle,
    AudioSceneArtCopy,
    AudioSceneArtDelete,
    AudioLayout(crate::app_state::AudioLayout),
    AudioFont(u8),
    AudioCurrent,
    AudioFollow,
    AudioStar(String),
    AudioStarredReview,
    CopySelectedSubtitle,
    CopySelection(String),
    AudioCopySubtitle(String, Option<Cue>),
    SavedClips(Vec<clip_marks::Saved>),
    DictionaryLookup(String),
    DictionaryClose,
    DictionaryRemove,
    AudioRepeat(usize),
    AudioRepeatLeadMode(clarora_gpui::video_repeat::RepeatLeadMode),
    AudioSentence(i8),
    LibrarySelect {
        id: String,
        reveal: bool,
    },
    LibraryRenameAudio(String),
    LibraryCommitRename,
    LibraryCancelRename,
    LibraryTool(String),
    LibrarySaveName,
    LibraryFilter(u8),
    LibrarySort(u8),
    LibraryBatch,
    LibraryShowSources,
    LibraryStar(String),
    LibraryStudyStarred,
    LibrarySelectAll,
    LibraryReset,
    LibraryMove(String),
    LibraryDelete(Vec<String>),
    LibraryConfirmDelete(String),
    LibraryDeleteGroup,
    LibraryStudy(bool),
    Flip,
    ReplayCard,
    CardRevealText,
    CardPlayMode(clarora_gpui::flashcard_play_mode::FlashcardPlayMode),
    CardCaptions,
    CardVideoPicture,
    CardVideoMask,
    CardPlayWord(usize),
    Next,
    Previous,
    Grade(String),
    UndoGrade,
    EndReviewSession,
    WeakCardsPractice,
    CloseReviewSummary,
    ReviewMode(bool),
    ReviewLoop(bool),
    ReviewAll,
    Saved(bool),
    Filter(String),
    SaveSentence,
    EditCard,
    Composer,
    SaveEditedCard,
    CardNoteToggle,
    CardNoteEdit,
    CardNoteSave,
    CardNoteDelete,
    CardNoteCopy,
    CardAnnotationAdd,
    CardAnnotationFromSelection(String),
    CardAnnotationEdit(String),
    CardAnnotationCancel,
    CardAnnotationSave,
    CardAnnotationDelete(String),
    CardDeletePrompt,
    CardDeleteCancel,
    CardDeleteConfirm,
    JumpCardSource,
    Play,
    Seek(f64),
    SeekTo(f64),
    VideoTimelineSeek(f64),
    Boundary(f64, bool),
    Word(f64, f64, String, bool),
    Score,
    Assistant,
    Navigation,
    Rate(f64),
    Volume(f64),
    Mark(bool),
    #[cfg(feature = "probes")]
    Repeat,
    VideoFullscreen,
    VideoExitFullscreen,
    VideoPrecision,
    VideoSubtitleSize(u8),
    VideoRepeatTail(u16),
    VideoCaptions,
    VideoTranslate,
    VideoClearLoop,
    VideoRepeatCue,
    VideoSentenceRepeat(Option<usize>, Option<u32>),
    VideoRepeatLeadMode(clarora_gpui::video_repeat::RepeatLeadMode),
    VideoStopSentenceRepeat,
    VideoSentence(bool),
    VideoArrow(bool, bool),
    VideoCancelPart,
    VideoPlayCue(usize),
    VideoCopySubtitle(Option<usize>),
    AudioSaveCue(usize),
    VideoSaveCue(usize),
    LoopMode(usize),
    Mute,
    Subtitle(i64, bool),
    VideoImport,
    VideoImportRetry,
    VideoImportEdit,
    DismissVideoImport,
    ReadParts,
    SelectPart(usize),
    SelectPartAtEnd(usize),
    AutoNextPart,
    Cancel,
    CancelCloud,
    DismissCloudNotice,
    DismissTaskNotice,
    ToggleTasksCollapsed,
    CancelModel,
    CancelAudioSubtitles,
    DismissAudioSubtitles,
    DismissModelNotice,
    DismissFeedback(bool),
    RetryFeedback,
    Clip,
    Chat,
    AssistantQuote(clarora_gpui::assistant::Reference),
    AssistantQuoteContext(clarora_gpui::assistant::Reference),
    AssistantCurrent,
    AssistantRemove(usize),
    AssistantClearReferences,
    AssistantReferenceDetails,
    AssistantTurnReference(usize),
    AssistantSessions,
    AssistantFullscreen,
    AssistantLegacy,
    AssistantCompareToggle,
    AssistantCompareTarget(clarora_gpui::assistant::ComparisonSide, String),
    AssistantComparisonReasoning(usize, clarora_gpui::assistant::ComparisonSide),
    AssistantComparisonPrimary(usize, clarora_gpui::assistant::ComparisonSide),
    AssistantCopy(String),
    /// Kept for compatibility with existing action routing/tests; new
    /// template buttons dispatch `AssistantTemplateApply` instead.
    #[allow(dead_code)]
    AssistantPrompt(String),
    AssistantTemplatesToggle,
    AssistantTemplatesOpen,
    AssistantTemplateApply(String),
    AssistantTemplateStartNew,
    AssistantTemplateStartEdit(String),
    AssistantTemplateCancelEdit,
    AssistantTemplateSave,
    AssistantTemplateSetDefault(Option<String>),
    AssistantTemplateMove(String, bool),
    AssistantTemplateDelete(String),
    AssistantTemplateRestoreDefaults,
    AssistantTemplateInsertVar,
    SaveAnswer,
    SaveComparisonAnswer(usize, clarora_gpui::assistant::ComparisonSide),
    ChatSession(String),
    ToggleReasoning,
    PdfOpen(PathBuf),
    OpenDocumentLinkImport,
    ImportDocumentUrl(String),
    ImportDocumentClipboard,
    Favorite,
    Transcribe,
    TranscribeStronger,
    VideoTranscribe,
    VideoTranscribeAll,
    VideoTranscribeStronger,
    VideoTranslateAll,
    CancelVideoSubtitles,
    DismissVideoSubtitles,
    VideoAsk(video_qa::Scope),
    VideoText(crate::app_state::VideoTextMode),
    VideoFollow,
    VideoSideBySide(bool),
    VideoPanel(usize),
    VideoTools,
    VideoTranscriptMode(bool),
    VideoCopyTranscript,
    VideoAskTranscript,
    VideoAnnotate(usize),
    VideoAnnotationEdit(String),
    VideoAnnotationSave,
    VideoAnnotationCancel,
    VideoAnnotationDelete(String),
    VideoSelect(String),
    VideoSelectFromStart(String),
    VideoRelink(String),
    VideoEpisodes(String),
    VideoSubtitleExport,
    VideoGroupFilter(String),
    VideoStar(String),
    VideoStarFilter,
    VideoGroupNew,
    VideoGroupRename,
    VideoGroupDelete,
    VideoSetGroup(String, String),
    Translate,
    Record,
    StopRecord,
    PasteOcrImage,
    OcrDelete(String),
    Timer(u64),
    TimerPause,
    TimerReset,
    StatsRange(u8),
    StatsTrend(u8),
    StatsDay(String),
    StatsSection(u8),
    BrowserUsageEnabled(bool),
    BrowserUsageClear,
    FocusStart(u64),
    FocusResume,
    FocusEmergency,
    FocusKeep,
    FocusFinish,
    FocusDistraction,
    FocusReview(String, Option<u8>),
    FocusNoteToggle,
    FocusNoteEdit(String),
    FocusNoteEditCancel,
    FocusNoteSave,
    FocusNoteDelete(String),
    FocusNotePasteImage,
    FocusNoteRemoveImage(usize),
    FocusNotePreview(String),
    FocusNotePreviewClose,
    FocusNoteCopyImage(String),
    FocusNotesAll,
    Shortcuts,
    SettingsTab(app_state::SettingsTab),
    TelemetryEnabled(bool),
    TelemetryPreview,
    TelemetryReset,
    SettingsToggle(app_state::SettingsDisclosure),
    SaveAi,
    SaveAiProfile,
    ToggleSaveAiProfile(bool),
    SaveTranscription,
    SaveDailyLimit,
    SaveSkillPromptConstraints,
    ResetSkillPromptConstraints,
    TranslationLang(String),
    UiLanguage(String),
    SelectAiProfile(String),
    SelectAiProvider(String),
    AiReasoningEffort(String),
    CredentialMode(bool),
    ImportLegacyCredentials,
    SaveStorage,
    TestStorage,
    SaveStorageProfile,
    RenameStorageProfile,
    DeleteStorageProfile(String),
    SelectStorageProfile(String),
    Models(String),
    SelectModel(String),
    CloudList,
    CloudBackup,
    BackupScope(bool),
    BackupEstimate,
    PreviewMediaRelease,
    PreviewUnreferencedVideoCache,
    ConfirmMediaRelease,
    CancelMediaRelease,
    MediaReleaseDetails,
    RestoreReleasedMedia(clarora_gpui::local_cache::Released),
    CloudRestore(String),
    CloudSync,
    CloudAutoSync,
    CloudRetention(u8, usize),
    CloudCleanupPreview,
    CloudCleanup,
    PdfPage(i32),
    PdfZoom(i32),
    DocumentCopy,
    Theme,
    Highlight,
    ClearHighlights,
    TtsDownload,
    TtsGenerate,
    TtsVoice(i32),
    TtsSpeed(f32),
    TtsPlay,
    SpeakingGroupCheck,
    SpeakingDelete,
    MergeAudios,
    CheckAudio(String),
    ScanShortAudioMerge,
    ToggleShortAudioCandidate(String),
    SelectAllShortAudioCandidates(bool),
    DismissShortAudioMerge,
    ConfirmShortAudioMerge,
    OpenMergeManage(String),
    CloseMergeManage,
    SetMergeMemberDecision {
        id: String,
        decision: clarora_gpui::audio_tools::MergeMemberDecision,
    },
    PreviewMergeMember(String),
    AudioDiscoverOpen,
    AudioDiscoverToggle,
    DiscoverCategory(clarora_gpui::audio_discover::Category),
    DiscoverSearch,
    DiscoverClearSearch,
    DiscoverOpenFeed(String),
    DiscoverBackToShows,
    DiscoverToggleTargetGroup,
    DiscoverPreview {
        show_title: String,
        episode: Box<clarora_gpui::audio_discover::PodcastEpisode>,
    },
    DiscoverStopPreview,
    DiscoverImportEpisode {
        show_title: String,
        episode: Box<clarora_gpui::audio_discover::PodcastEpisode>,
    },
    DiscoverStudyImported,
    VideoDiscoverCategory(clarora_gpui::video_discover::Category),
    VideoDiscoverSearch,
    VideoDiscoverClearSearch,
    VideoDiscoverOpenChannel(clarora_gpui::video_discover::VideoChannel),
    VideoDiscoverBackToChannels,
    VideoDiscoverPreview {
        watch_url: String,
        title: String,
        channel: String,
    },
    VideoDiscoverStopPreview,
    VideoDiscoverDownload {
        watch_url: String,
        channel: String,
    },
    Suspend(bool),
    AudioGroupSubtitles(clarora_gpui::audio_batch::Mode),
    AudioSenseGroupsOpen,
    AudioSenseGroupsGenerate(clarora_gpui::audio_sense_groups::Source),
    AudioSenseGroupsCancel(String),
    AudioSenseGroupsStep(i8),
    AudioSenseGroupsExit,
    AudioSenseGroupsSelect(usize),
    AudioSenseGroupsPolicy(clarora_gpui::audio_sense_groups::Policy),
    AudioSenseGroupsRegenerate,
    AudioSenseGroupsDelete,
    AudioSenseGroupsDismissTask,
    FloatingWindow,
    Refresh,
    ManageLocalMedia(local_media_ui::ManageTarget),
}

enum Routed {
    Assistant(assistant::Command),
    Audio(audio::Command),
    Cards(cards::Command),
    Cloud(cloud::Command),
    Dictionary(dictionary::Command),
    Focus(focus::Command),
    Library(library::Command),
    Media(media::Command),
    Reading(reading::Command),
    Sentences(sentences::Command),
    Settings(settings::Command),
    Shell(shell::Command),
    Skills(skills::Command),
    Speech(speech::Command),
    StudyPlan(study_plan::Command),
    Tasks(tasks::Command),
    Video(video::Command),
}
pub(super) struct Command(Routed);
impl From<Action> for Command {
    fn from(action: Action) -> Self {
        Self(match action {
            Action::ChatGpt(v0) => Routed::Settings(settings::Command::ChatGpt(v0)),
            Action::Sentence(v0) => Routed::Sentences(sentences::Command::Sentence(v0)),
            Action::StudyPlan(v0) => Routed::StudyPlan(study_plan::Command::Ui(v0)),
            Action::Skill(v0) => Routed::Skills(v0),
            Action::Page(v0) => Routed::Shell(shell::Command::Page(v0)),
            Action::NavigateBack => Routed::Shell(shell::Command::NavigateBack),
            Action::NavigateForward => Routed::Shell(shell::Command::NavigateForward),
            Action::Pick(v0) => Routed::Shell(shell::Command::Pick(v0)),
            Action::Audio(v0) => Routed::Audio(audio::Command::Audio(v0)),
            Action::AudioAdjacent(v0) => Routed::Audio(audio::Command::AudioAdjacent(v0)),
            Action::Practice(v0) => Routed::Library(library::Command::Practice(v0)),
            Action::AudioPractice(v0) => Routed::Audio(audio::Command::AudioPractice(v0)),
            Action::AudioBlind(v0) => Routed::Audio(audio::Command::AudioBlind(v0)),
            Action::AudioBlindChinese(v0) => Routed::Audio(audio::Command::AudioBlindChinese(v0)),
            Action::AudioBlindReveal => Routed::Audio(audio::Command::AudioBlindReveal),
            Action::AudioBlindRevealCue(v0, v1) => {
                Routed::Audio(audio::Command::AudioBlindRevealCue(v0, v1))
            }
            Action::AudioBlindHide => Routed::Audio(audio::Command::AudioBlindHide),
            Action::AudioBlindResume(v0) => Routed::Audio(audio::Command::AudioBlindResume(v0)),
            Action::AudioBlindSentence(v0) => Routed::Audio(audio::Command::AudioBlindSentence(v0)),
            Action::AudioBlindRow(v0, v1, v2) => {
                Routed::Audio(audio::Command::AudioBlindRow(v0, v1, v2))
            }
            Action::AudioClipMode => Routed::Audio(audio::Command::AudioClipMode),
            Action::AudioClipSelection => Routed::Audio(audio::Command::AudioClipSelection),
            Action::AudioReview => Routed::Audio(audio::Command::AudioReview),
            Action::AudioReviewStep(v0) => Routed::Audio(audio::Command::AudioReviewStep(v0)),
            Action::AudioReviewStop => Routed::Audio(audio::Command::AudioReviewStop),
            Action::AudioTools => Routed::Audio(audio::Command::AudioTools),
            Action::AudioNote => Routed::Audio(audio::Command::AudioNote),
            Action::AudioNoteSave => Routed::Audio(audio::Command::AudioNoteSave),
            Action::AudioNotePreview(preview) => {
                Routed::Audio(audio::Command::AudioNotePreview(preview))
            }
            Action::AudioNoteSplit => Routed::Audio(audio::Command::AudioNoteSplit),
            Action::AudioNoteFullscreen => Routed::Audio(audio::Command::AudioNoteFullscreen),
            Action::AudioNoteFontSize(delta) => {
                Routed::Audio(audio::Command::AudioNoteFontSize(delta))
            }
            Action::AudioNoteInsertTimestamp => {
                Routed::Audio(audio::Command::AudioNoteInsertTimestamp)
            }
            Action::AudioNoteInsertCue => Routed::Audio(audio::Command::AudioNoteInsertCue),
            Action::AudioAnnotate => Routed::Audio(audio::Command::AudioAnnotate),
            Action::AudioAnnotationView(v0, v1) => {
                Routed::Audio(audio::Command::AudioAnnotationView(v0, v1))
            }
            Action::AudioAnnotationEdit(v0, v1) => {
                Routed::Audio(audio::Command::AudioAnnotationEdit(v0, v1))
            }
            Action::AudioAnnotationSave => Routed::Audio(audio::Command::AudioAnnotationSave),
            Action::AudioAnnotationCancel => Routed::Audio(audio::Command::AudioAnnotationCancel),
            Action::AudioAnnotationDelete(v0) => {
                Routed::Audio(audio::Command::AudioAnnotationDelete(v0))
            }
            Action::AudioAnnotationFlashcard(v0) => {
                Routed::Audio(audio::Command::AudioAnnotationFlashcard(v0))
            }
            Action::AudioAnnotationsCopyMarkdown => {
                Routed::Audio(audio::Command::AudioAnnotationsCopyMarkdown)
            }
            Action::AudioSceneArtGenerate => Routed::Audio(audio::Command::AudioSceneArtGenerate),
            Action::AudioSceneArtToggle => Routed::Audio(audio::Command::AudioSceneArtToggle),
            Action::AudioSceneArtCopy => Routed::Audio(audio::Command::AudioSceneArtCopy),
            Action::AudioSceneArtDelete => Routed::Audio(audio::Command::AudioSceneArtDelete),
            Action::AudioLayout(layout) => Routed::Audio(audio::Command::AudioLayout(layout)),
            Action::AudioFont(v0) => Routed::Audio(audio::Command::AudioFont(v0)),
            Action::AudioCurrent => Routed::Audio(audio::Command::AudioCurrent),
            Action::AudioFollow => Routed::Audio(audio::Command::AudioFollow),
            Action::AudioStar(v0) => Routed::Audio(audio::Command::AudioStar(v0)),
            Action::AudioStarredReview => Routed::Audio(audio::Command::AudioStarredReview),
            Action::CopySelectedSubtitle => Routed::Media(media::Command::CopySelectedSubtitle),
            Action::CopySelection(v0) => Routed::Media(media::Command::CopySelection(v0)),
            Action::AudioCopySubtitle(v0, v1) => {
                Routed::Audio(audio::Command::AudioCopySubtitle(v0, v1))
            }
            Action::SavedClips(v0) => Routed::Media(media::Command::SavedClips(v0)),
            Action::DictionaryLookup(v0) => Routed::Dictionary(dictionary::Command::Lookup(v0)),
            Action::DictionaryClose => Routed::Dictionary(dictionary::Command::Close),
            Action::DictionaryRemove => Routed::Dictionary(dictionary::Command::Remove),
            Action::AudioRepeat(v0) => Routed::Audio(audio::Command::AudioRepeat(v0)),
            Action::AudioRepeatLeadMode(v0) => {
                Routed::Audio(audio::Command::AudioRepeatLeadMode(v0))
            }
            Action::AudioSentence(v0) => Routed::Audio(audio::Command::AudioSentence(v0)),
            Action::LibrarySelect { id, reveal } => {
                Routed::Library(library::Command::LibrarySelect { id, reveal })
            }
            Action::LibraryRenameAudio(v0) => {
                Routed::Library(library::Command::LibraryRenameAudio(v0))
            }
            Action::LibraryCommitRename => Routed::Library(library::Command::LibraryCommitRename),
            Action::LibraryCancelRename => Routed::Library(library::Command::LibraryCancelRename),
            Action::LibraryTool(v0) => Routed::Library(library::Command::LibraryTool(v0)),
            Action::LibrarySaveName => Routed::Library(library::Command::LibrarySaveName),
            Action::LibraryFilter(v0) => Routed::Library(library::Command::LibraryFilter(v0)),
            Action::LibrarySort(v0) => Routed::Library(library::Command::LibrarySort(v0)),
            Action::LibraryBatch => Routed::Library(library::Command::LibraryBatch),
            Action::LibraryShowSources => Routed::Library(library::Command::LibraryShowSources),
            Action::LibraryStar(v0) => Routed::Library(library::Command::LibraryStar(v0)),
            Action::LibraryStudyStarred => Routed::Library(library::Command::LibraryStudyStarred),
            Action::LibrarySelectAll => Routed::Library(library::Command::LibrarySelectAll),
            Action::LibraryReset => Routed::Library(library::Command::LibraryReset),
            Action::LibraryMove(v0) => Routed::Library(library::Command::LibraryMove(v0)),
            Action::LibraryDelete(v0) => Routed::Library(library::Command::LibraryDelete(v0)),
            Action::LibraryConfirmDelete(v0) => {
                Routed::Library(library::Command::LibraryConfirmDelete(v0))
            }
            Action::LibraryDeleteGroup => Routed::Library(library::Command::LibraryDeleteGroup),
            Action::LibraryStudy(v0) => Routed::Library(library::Command::LibraryStudy(v0)),
            Action::Flip => Routed::Cards(cards::Command::Flip),
            Action::ReplayCard => Routed::Cards(cards::Command::ReplayCard),
            Action::CardRevealText => Routed::Cards(cards::Command::CardRevealText),
            Action::CardPlayMode(mode) => Routed::Cards(cards::Command::CardPlayMode(mode)),
            Action::CardCaptions => Routed::Cards(cards::Command::CardCaptions),
            Action::CardVideoPicture => Routed::Cards(cards::Command::CardVideoPicture),
            Action::CardVideoMask => Routed::Cards(cards::Command::CardVideoMask),
            Action::CardPlayWord(index) => Routed::Cards(cards::Command::CardPlayWord(index)),
            Action::Next => Routed::Cards(cards::Command::Next),
            Action::Previous => Routed::Cards(cards::Command::Previous),
            Action::Grade(v0) => Routed::Cards(cards::Command::Grade(v0)),
            Action::UndoGrade => Routed::Cards(cards::Command::UndoGrade),
            Action::EndReviewSession => Routed::Cards(cards::Command::EndReviewSession),
            Action::WeakCardsPractice => Routed::Cards(cards::Command::WeakCardsPractice),
            Action::CloseReviewSummary => Routed::Cards(cards::Command::CloseReviewSummary),
            Action::ReviewMode(v0) => Routed::Cards(cards::Command::ReviewMode(v0)),
            Action::ReviewLoop(v0) => Routed::Cards(cards::Command::ReviewLoop(v0)),
            Action::ReviewAll => Routed::Cards(cards::Command::ReviewAll),
            Action::Saved(v0) => Routed::Cards(cards::Command::Saved(v0)),
            Action::Filter(v0) => Routed::Cards(cards::Command::Filter(v0)),
            Action::SaveSentence => Routed::Cards(cards::Command::SaveSentence),
            Action::EditCard => Routed::Cards(cards::Command::EditCard),
            Action::Composer => Routed::Cards(cards::Command::Composer),
            Action::SaveEditedCard => Routed::Cards(cards::Command::SaveEditedCard),
            Action::CardNoteToggle => Routed::Cards(cards::Command::CardNoteToggle),
            Action::CardNoteEdit => Routed::Cards(cards::Command::CardNoteEdit),
            Action::CardNoteSave => Routed::Cards(cards::Command::CardNoteSave),
            Action::CardNoteDelete => Routed::Cards(cards::Command::CardNoteDelete),
            Action::CardNoteCopy => Routed::Cards(cards::Command::CardNoteCopy),
            Action::CardAnnotationAdd => Routed::Cards(cards::Command::CardAnnotationAdd),
            Action::CardAnnotationFromSelection(v0) => {
                Routed::Cards(cards::Command::CardAnnotationFromSelection(v0))
            }
            Action::CardAnnotationEdit(v0) => Routed::Cards(cards::Command::CardAnnotationEdit(v0)),
            Action::CardAnnotationCancel => Routed::Cards(cards::Command::CardAnnotationCancel),
            Action::CardAnnotationSave => Routed::Cards(cards::Command::CardAnnotationSave),
            Action::CardAnnotationDelete(v0) => {
                Routed::Cards(cards::Command::CardAnnotationDelete(v0))
            }
            Action::CardDeletePrompt => Routed::Cards(cards::Command::CardDeletePrompt),
            Action::CardDeleteCancel => Routed::Cards(cards::Command::CardDeleteCancel),
            Action::CardDeleteConfirm => Routed::Cards(cards::Command::CardDeleteConfirm),
            Action::JumpCardSource => Routed::Cards(cards::Command::JumpCardSource),
            Action::Play => Routed::Media(media::Command::Play),
            Action::Seek(v0) => Routed::Media(media::Command::Seek(v0)),
            Action::SeekTo(v0) => Routed::Media(media::Command::SeekTo(v0)),
            Action::VideoTimelineSeek(v0) => Routed::Video(video::Command::VideoTimelineSeek(v0)),
            Action::Boundary(v0, v1) => Routed::Media(media::Command::Boundary(v0, v1)),
            Action::Word(v0, v1, v2, v3) => Routed::Media(media::Command::Word(v0, v1, v2, v3)),
            Action::Score => Routed::Speech(speech::Command::Score),
            Action::Assistant => Routed::Assistant(assistant::Command::Assistant),
            Action::Navigation => Routed::Shell(shell::Command::Navigation),
            Action::Rate(v0) => Routed::Media(media::Command::Rate(v0)),
            Action::SleepTimer(command) => Routed::Media(media::Command::SleepTimer(command)),
            Action::Volume(v0) => Routed::Media(media::Command::Volume(v0)),
            Action::Mark(v0) => Routed::Media(media::Command::Mark(v0)),
            #[cfg(feature = "probes")]
            Action::Repeat => Routed::Media(media::Command::Repeat),
            Action::VideoFullscreen => Routed::Video(video::Command::VideoFullscreen),
            Action::VideoExitFullscreen => Routed::Video(video::Command::VideoExitFullscreen),
            Action::VideoPrecision => Routed::Video(video::Command::VideoPrecision),
            Action::VideoSubtitleSize(v0) => Routed::Video(video::Command::VideoSubtitleSize(v0)),
            Action::VideoRepeatTail(v0) => Routed::Video(video::Command::VideoRepeatTail(v0)),
            Action::VideoCaptions => Routed::Video(video::Command::VideoCaptions),
            Action::VideoTranslate => Routed::Video(video::Command::VideoTranslate),
            Action::VideoClearLoop => Routed::Video(video::Command::VideoClearLoop),
            Action::VideoRepeatCue => Routed::Video(video::Command::VideoRepeatCue),
            Action::VideoSentenceRepeat(v0, v1) => {
                Routed::Video(video::Command::VideoSentenceRepeat(v0, v1))
            }
            Action::VideoRepeatLeadMode(v0) => {
                Routed::Video(video::Command::VideoRepeatLeadMode(v0))
            }
            Action::VideoStopSentenceRepeat => {
                Routed::Video(video::Command::VideoStopSentenceRepeat)
            }
            Action::VideoSentence(v0) => Routed::Video(video::Command::VideoSentence(v0)),
            Action::VideoArrow(v0, v1) => Routed::Video(video::Command::VideoArrow(v0, v1)),
            Action::VideoCancelPart => Routed::Video(video::Command::VideoCancelPart),
            Action::VideoPlayCue(v0) => Routed::Video(video::Command::VideoPlayCue(v0)),
            Action::VideoCopySubtitle(v0) => Routed::Video(video::Command::VideoCopySubtitle(v0)),
            Action::AudioSaveCue(i) => Routed::Media(media::Command::AudioSaveCue(i)),
            Action::VideoSaveCue(v0) => Routed::Media(media::Command::VideoSaveCue(v0)),
            Action::LoopMode(v0) => Routed::Media(media::Command::LoopMode(v0)),
            Action::Mute => Routed::Media(media::Command::Mute),
            Action::Subtitle(v0, v1) => Routed::Media(media::Command::Subtitle(v0, v1)),
            Action::VideoImport => Routed::Video(video::Command::VideoImport),
            Action::VideoImportRetry => Routed::Video(video::Command::VideoImportRetry),
            Action::VideoImportEdit => Routed::Video(video::Command::VideoImportEdit),
            Action::DismissVideoImport => Routed::Video(video::Command::DismissVideoImport),
            Action::ReadParts => Routed::Video(video::Command::ReadParts),
            Action::SelectPart(v0) => Routed::Video(video::Command::SelectPart(v0)),
            Action::SelectPartAtEnd(v0) => Routed::Video(video::Command::SelectPartAtEnd(v0)),
            Action::AutoNextPart => Routed::Video(video::Command::AutoNextPart),
            Action::Cancel => Routed::Tasks(tasks::Command::Cancel),
            Action::CancelCloud => Routed::Tasks(tasks::Command::CancelCloud),
            Action::DismissCloudNotice => Routed::Tasks(tasks::Command::DismissCloudNotice),
            Action::DismissTaskNotice => Routed::Tasks(tasks::Command::DismissTaskNotice),
            Action::ToggleTasksCollapsed => Routed::Tasks(tasks::Command::ToggleTasksCollapsed),
            Action::CancelModel => Routed::Tasks(tasks::Command::CancelModel),
            Action::CancelAudioSubtitles => Routed::Tasks(tasks::Command::CancelAudioSubtitles),
            Action::DismissAudioSubtitles => Routed::Tasks(tasks::Command::DismissAudioSubtitles),
            Action::DismissModelNotice => Routed::Tasks(tasks::Command::DismissModelNotice),
            Action::DismissFeedback(_) | Action::RetryFeedback => {
                Routed::Tasks(tasks::Command::FeedbackHandled)
            }
            Action::Clip => Routed::Media(media::Command::Clip),
            Action::Chat => Routed::Assistant(assistant::Command::Chat),
            Action::AssistantQuote(v0) => Routed::Assistant(assistant::Command::AssistantQuote(v0)),
            Action::AssistantQuoteContext(v0) => {
                Routed::Assistant(assistant::Command::AssistantQuoteContext(v0))
            }
            Action::AssistantCurrent => Routed::Assistant(assistant::Command::AssistantCurrent),
            Action::AssistantRemove(v0) => {
                Routed::Assistant(assistant::Command::AssistantRemove(v0))
            }
            Action::AssistantClearReferences => {
                Routed::Assistant(assistant::Command::AssistantClearReferences)
            }
            Action::AssistantReferenceDetails => {
                Routed::Assistant(assistant::Command::AssistantReferenceDetails)
            }
            Action::AssistantTurnReference(v0) => {
                Routed::Assistant(assistant::Command::AssistantTurnReference(v0))
            }
            Action::AssistantSessions => Routed::Assistant(assistant::Command::AssistantSessions),
            Action::AssistantFullscreen => {
                Routed::Assistant(assistant::Command::AssistantFullscreen)
            }
            Action::AssistantLegacy => Routed::Assistant(assistant::Command::AssistantLegacy),
            Action::AssistantCompareToggle => {
                Routed::Assistant(assistant::Command::AssistantCompareToggle)
            }
            Action::AssistantCompareTarget(side, id) => {
                Routed::Assistant(assistant::Command::AssistantCompareTarget(side, id))
            }
            Action::AssistantComparisonReasoning(index, side) => Routed::Assistant(
                assistant::Command::AssistantComparisonReasoning(index, side),
            ),
            Action::AssistantComparisonPrimary(index, side) => {
                Routed::Assistant(assistant::Command::AssistantComparisonPrimary(index, side))
            }
            Action::AssistantCopy(v0) => Routed::Assistant(assistant::Command::AssistantCopy(v0)),
            Action::AssistantPrompt(v0) => {
                Routed::Assistant(assistant::Command::AssistantPrompt(v0))
            }
            Action::AssistantTemplatesToggle => {
                Routed::Assistant(assistant::Command::AssistantTemplatesToggle)
            }
            Action::AssistantTemplatesOpen => {
                Routed::Assistant(assistant::Command::AssistantTemplatesOpen)
            }
            Action::AssistantTemplateApply(v0) => {
                Routed::Assistant(assistant::Command::AssistantTemplateApply(v0))
            }
            Action::AssistantTemplateStartNew => {
                Routed::Assistant(assistant::Command::AssistantTemplateStartNew)
            }
            Action::AssistantTemplateStartEdit(v0) => {
                Routed::Assistant(assistant::Command::AssistantTemplateStartEdit(v0))
            }
            Action::AssistantTemplateCancelEdit => {
                Routed::Assistant(assistant::Command::AssistantTemplateCancelEdit)
            }
            Action::AssistantTemplateSave => {
                Routed::Assistant(assistant::Command::AssistantTemplateSave)
            }
            Action::AssistantTemplateSetDefault(v0) => {
                Routed::Assistant(assistant::Command::AssistantTemplateSetDefault(v0))
            }
            Action::AssistantTemplateMove(v0, v1) => {
                Routed::Assistant(assistant::Command::AssistantTemplateMove(v0, v1))
            }
            Action::AssistantTemplateDelete(v0) => {
                Routed::Assistant(assistant::Command::AssistantTemplateDelete(v0))
            }
            Action::AssistantTemplateRestoreDefaults => {
                Routed::Assistant(assistant::Command::AssistantTemplateRestoreDefaults)
            }
            Action::AssistantTemplateInsertVar => {
                Routed::Assistant(assistant::Command::AssistantTemplateInsertVar)
            }
            Action::SaveAnswer => Routed::Assistant(assistant::Command::SaveAnswer),
            Action::SaveComparisonAnswer(index, side) => {
                Routed::Assistant(assistant::Command::SaveComparisonAnswer(index, side))
            }
            Action::ChatSession(v0) => Routed::Assistant(assistant::Command::ChatSession(v0)),
            Action::ToggleReasoning => Routed::Assistant(assistant::Command::ToggleReasoning),
            Action::PdfOpen(v0) => Routed::Reading(reading::Command::PdfOpen(v0)),
            Action::OpenDocumentLinkImport => {
                Routed::Reading(reading::Command::OpenDocumentLinkImport)
            }
            Action::ImportDocumentUrl(v0) => {
                Routed::Reading(reading::Command::ImportDocumentUrl(v0))
            }
            Action::ImportDocumentClipboard => {
                Routed::Reading(reading::Command::ImportDocumentClipboard)
            }
            Action::Favorite => Routed::Cards(cards::Command::Favorite),
            Action::Transcribe => Routed::Audio(audio::Command::Transcribe),
            Action::TranscribeStronger => Routed::Audio(audio::Command::TranscribeStronger),
            Action::VideoTranscribe => Routed::Video(video::Command::VideoTranscribe),
            Action::VideoTranscribeAll => Routed::Video(video::Command::VideoTranscribeAll),
            Action::VideoTranscribeStronger => {
                Routed::Video(video::Command::VideoTranscribeStronger)
            }
            Action::VideoTranslateAll => Routed::Video(video::Command::VideoTranslateAll),
            Action::CancelVideoSubtitles => Routed::Video(video::Command::CancelVideoSubtitles),
            Action::DismissVideoSubtitles => Routed::Video(video::Command::DismissVideoSubtitles),
            Action::VideoAsk(v0) => Routed::Video(video::Command::VideoAsk(v0)),
            Action::VideoText(mode) => Routed::Video(video::Command::VideoText(mode)),
            Action::VideoFollow => Routed::Video(video::Command::VideoFollow),
            Action::VideoSideBySide(side) => Routed::Video(video::Command::VideoSideBySide(side)),
            Action::VideoPanel(v0) => Routed::Video(video::Command::VideoPanel(v0)),
            Action::VideoTools => Routed::Video(video::Command::VideoTools),
            Action::VideoTranscriptMode(v0) => {
                Routed::Video(video::Command::VideoTranscriptMode(v0))
            }
            Action::VideoCopyTranscript => Routed::Video(video::Command::VideoCopyTranscript),
            Action::VideoAskTranscript => Routed::Video(video::Command::VideoAskTranscript),
            Action::VideoAnnotate(v0) => Routed::Video(video::Command::VideoAnnotate(v0)),
            Action::VideoAnnotationEdit(v0) => {
                Routed::Video(video::Command::VideoAnnotationEdit(v0))
            }
            Action::VideoAnnotationSave => Routed::Video(video::Command::VideoAnnotationSave),
            Action::VideoAnnotationCancel => Routed::Video(video::Command::VideoAnnotationCancel),
            Action::VideoAnnotationDelete(v0) => {
                Routed::Video(video::Command::VideoAnnotationDelete(v0))
            }
            Action::VideoSelect(v0) => Routed::Video(video::Command::VideoSelect(v0)),
            Action::VideoRelink(v0) => Routed::Video(video::Command::VideoRelink(v0)),
            Action::VideoSelectFromStart(v0) => {
                Routed::Video(video::Command::VideoSelectFromStart(v0))
            }
            Action::VideoEpisodes(v0) => Routed::Video(video::Command::VideoEpisodes(v0)),
            Action::VideoSubtitleExport => Routed::Video(video::Command::VideoSubtitleExport),
            Action::VideoGroupFilter(v0) => Routed::Video(video::Command::VideoGroupFilter(v0)),
            Action::VideoStar(v0) => Routed::Video(video::Command::VideoStar(v0)),
            Action::VideoStarFilter => Routed::Video(video::Command::VideoStarFilter),
            Action::VideoGroupNew => Routed::Video(video::Command::VideoGroupNew),
            Action::VideoGroupRename => Routed::Video(video::Command::VideoGroupRename),
            Action::VideoGroupDelete => Routed::Video(video::Command::VideoGroupDelete),
            Action::VideoSetGroup(v0, v1) => Routed::Video(video::Command::VideoSetGroup(v0, v1)),
            Action::Translate => Routed::Audio(audio::Command::Translate),
            Action::Record => Routed::Speech(speech::Command::Record),
            Action::StopRecord => Routed::Speech(speech::Command::StopRecord),
            Action::PasteOcrImage => Routed::Speech(speech::Command::PasteOcrImage),
            Action::OcrDelete(v0) => Routed::Speech(speech::Command::OcrDelete(v0)),
            Action::Timer(v0) => Routed::Focus(focus::Command::Timer(v0)),
            Action::TimerPause => Routed::Focus(focus::Command::TimerPause),
            Action::TimerReset => Routed::Focus(focus::Command::TimerReset),
            Action::StatsRange(v0) => Routed::Shell(shell::Command::StatsRange(v0)),
            Action::StatsTrend(v0) => Routed::Shell(shell::Command::StatsTrend(v0)),
            Action::StatsDay(v0) => Routed::Shell(shell::Command::StatsDay(v0)),
            Action::StatsSection(v0) => Routed::Shell(shell::Command::StatsSection(v0)),
            Action::BrowserUsageEnabled(v0) => {
                Routed::Shell(shell::Command::BrowserUsageEnabled(v0))
            }
            Action::BrowserUsageClear => Routed::Shell(shell::Command::BrowserUsageClear),
            Action::FocusStart(v0) => Routed::Focus(focus::Command::FocusStart(v0)),
            Action::FocusResume => Routed::Focus(focus::Command::FocusResume),
            Action::FocusEmergency => Routed::Focus(focus::Command::FocusEmergency),
            Action::FocusKeep => Routed::Focus(focus::Command::FocusKeep),
            Action::FocusFinish => Routed::Focus(focus::Command::FocusFinish),
            Action::FocusDistraction => Routed::Focus(focus::Command::FocusDistraction),
            Action::FocusReview(id, fatigue) => {
                Routed::Focus(focus::Command::FocusReview(id, fatigue))
            }
            Action::FocusNoteToggle => Routed::Focus(focus::Command::FocusNoteToggle),
            Action::FocusNoteEdit(id) => Routed::Focus(focus::Command::FocusNoteEdit(id)),
            Action::FocusNoteEditCancel => Routed::Focus(focus::Command::FocusNoteEditCancel),
            Action::FocusNoteSave => Routed::Focus(focus::Command::FocusNoteSave),
            Action::FocusNoteDelete(id) => Routed::Focus(focus::Command::FocusNoteDelete(id)),
            Action::FocusNotePasteImage => Routed::Focus(focus::Command::FocusNotePasteImage),
            Action::FocusNoteRemoveImage(index) => {
                Routed::Focus(focus::Command::FocusNoteRemoveImage(index))
            }
            Action::FocusNotePreview(path) => Routed::Focus(focus::Command::FocusNotePreview(path)),
            Action::FocusNotePreviewClose => Routed::Focus(focus::Command::FocusNotePreviewClose),
            Action::FocusNoteCopyImage(path) => {
                Routed::Focus(focus::Command::FocusNoteCopyImage(path))
            }
            Action::FocusNotesAll => Routed::Shell(shell::Command::FocusNotesAll),
            Action::Shortcuts => Routed::Shell(shell::Command::Shortcuts),
            Action::TelemetryEnabled(enabled) => {
                Routed::Settings(settings::Command::TelemetryEnabled(enabled))
            }
            Action::TelemetryPreview => Routed::Settings(settings::Command::TelemetryPreview),
            Action::TelemetryReset => Routed::Settings(settings::Command::TelemetryReset),
            Action::SettingsTab(tab) => Routed::Settings(settings::Command::SelectTab(tab)),
            Action::SettingsToggle(disclosure) => {
                Routed::Settings(settings::Command::ToggleDisclosure(disclosure))
            }
            Action::SaveAi => Routed::Settings(settings::Command::SaveAi),
            Action::SaveTranscription => Routed::Settings(settings::Command::SaveTranscription),
            Action::SaveDailyLimit => Routed::Settings(settings::Command::SaveDailyLimit),
            Action::SaveSkillPromptConstraints => {
                Routed::Settings(settings::Command::SaveSkillPromptConstraints)
            }
            Action::ResetSkillPromptConstraints => {
                Routed::Settings(settings::Command::ResetSkillPromptConstraints)
            }
            Action::TranslationLang(v0) => Routed::Settings(settings::Command::TranslationLang(v0)),
            Action::UiLanguage(v0) => Routed::Settings(settings::Command::UiLanguage(v0)),
            Action::SaveAiProfile => Routed::Settings(settings::Command::SaveAiProfile),
            Action::ToggleSaveAiProfile(v0) => {
                Routed::Settings(settings::Command::ToggleSaveAiProfile(v0))
            }
            Action::SelectAiProfile(v0) => Routed::Settings(settings::Command::SelectAiProfile(v0)),
            Action::SelectAiProvider(v0) => {
                Routed::Settings(settings::Command::SelectAiProvider(v0))
            }
            Action::AiReasoningEffort(v0) => {
                Routed::Settings(settings::Command::SelectAiReasoningEffort(v0))
            }
            Action::CredentialMode(v0) => Routed::Settings(settings::Command::CredentialMode(v0)),
            Action::ImportLegacyCredentials => {
                Routed::Settings(settings::Command::ImportLegacyCredentials)
            }
            Action::SaveStorage => Routed::Settings(settings::Command::SaveStorage),
            Action::TestStorage => Routed::Cloud(cloud::Command::TestStorage),
            Action::SaveStorageProfile => Routed::Settings(settings::Command::SaveStorageProfile),
            Action::RenameStorageProfile => {
                Routed::Settings(settings::Command::RenameStorageProfile)
            }
            Action::DeleteStorageProfile(v0) => {
                Routed::Settings(settings::Command::DeleteStorageProfile(v0))
            }
            Action::SelectStorageProfile(v0) => {
                Routed::Settings(settings::Command::SelectStorageProfile(v0))
            }
            Action::Models(v0) => Routed::Settings(settings::Command::Models(v0)),
            Action::SelectModel(v0) => Routed::Settings(settings::Command::SelectModel(v0)),
            Action::CloudList => Routed::Cloud(cloud::Command::List),
            Action::CloudBackup => Routed::Cloud(cloud::Command::Backup),
            Action::BackupScope(v0) => Routed::Settings(settings::Command::BackupScope(v0)),
            Action::BackupEstimate => Routed::Settings(settings::Command::EstimateBackup),
            Action::PreviewMediaRelease => Routed::Settings(settings::Command::PreviewMediaRelease),
            Action::PreviewUnreferencedVideoCache => {
                Routed::Settings(settings::Command::PreviewUnreferencedVideoCache)
            }
            Action::ConfirmMediaRelease => Routed::Settings(settings::Command::ConfirmMediaRelease),
            Action::CancelMediaRelease => Routed::Settings(settings::Command::CancelMediaRelease),
            Action::MediaReleaseDetails => Routed::Settings(settings::Command::MediaReleaseDetails),
            Action::RestoreReleasedMedia(item) => {
                Routed::Settings(settings::Command::RestoreReleasedMedia(item))
            }
            Action::CloudRestore(v0) => Routed::Cloud(cloud::Command::Restore(v0)),
            Action::CloudSync => Routed::Cloud(cloud::Command::Sync),
            Action::CloudAutoSync => Routed::Cloud(cloud::Command::AutoSync),
            Action::CloudRetention(v0, v1) => Routed::Cloud(cloud::Command::Retention(v0, v1)),
            Action::CloudCleanupPreview => Routed::Cloud(cloud::Command::CleanupPreview),
            Action::CloudCleanup => Routed::Cloud(cloud::Command::Cleanup),
            Action::PdfPage(v0) => Routed::Reading(reading::Command::PdfPage(v0)),
            Action::PdfZoom(v0) => Routed::Reading(reading::Command::PdfZoom(v0)),
            Action::DocumentCopy => Routed::Reading(reading::Command::DocumentCopy),
            Action::Theme => Routed::Settings(settings::Command::Theme),
            Action::Highlight => Routed::Audio(audio::Command::Highlight),
            Action::ClearHighlights => Routed::Audio(audio::Command::ClearHighlights),
            Action::TtsDownload => Routed::Speech(speech::Command::TtsDownload),
            Action::TtsGenerate => Routed::Speech(speech::Command::TtsGenerate),
            Action::TtsVoice(v0) => Routed::Speech(speech::Command::TtsVoice(v0)),
            Action::TtsSpeed(v0) => Routed::Speech(speech::Command::TtsSpeed(v0)),
            Action::TtsPlay => Routed::Speech(speech::Command::TtsPlay),
            Action::SpeakingGroupCheck => Routed::Speech(speech::Command::GroupCheck),
            Action::SpeakingDelete => Routed::Speech(speech::Command::Delete),
            Action::MergeAudios => Routed::Library(library::Command::MergeAudios),
            Action::CheckAudio(v0) => Routed::Library(library::Command::CheckAudio(v0)),
            Action::ScanShortAudioMerge => Routed::Library(library::Command::ScanShortAudioMerge),
            Action::ToggleShortAudioCandidate(v0) => {
                Routed::Library(library::Command::ToggleShortAudioCandidate(v0))
            }
            Action::SelectAllShortAudioCandidates(v0) => {
                Routed::Library(library::Command::SelectAllShortAudioCandidates(v0))
            }
            Action::DismissShortAudioMerge => {
                Routed::Library(library::Command::DismissShortAudioMerge)
            }
            Action::ConfirmShortAudioMerge => {
                Routed::Library(library::Command::ConfirmShortAudioMerge)
            }
            Action::OpenMergeManage(v0) => Routed::Library(library::Command::OpenMergeManage(v0)),
            Action::CloseMergeManage => Routed::Library(library::Command::CloseMergeManage),
            Action::SetMergeMemberDecision { id, decision } => {
                Routed::Library(library::Command::SetMergeMemberDecision { id, decision })
            }
            Action::PreviewMergeMember(v0) => {
                Routed::Library(library::Command::PreviewMergeMember(v0))
            }
            Action::AudioDiscoverOpen => Routed::Library(library::Command::AudioDiscoverOpen),
            Action::AudioDiscoverToggle => Routed::Library(library::Command::AudioDiscoverToggle),
            Action::DiscoverCategory(v0) => Routed::Library(library::Command::DiscoverCategory(v0)),
            Action::DiscoverSearch => Routed::Library(library::Command::DiscoverSearch),
            Action::DiscoverClearSearch => Routed::Library(library::Command::DiscoverClearSearch),
            Action::DiscoverOpenFeed(v0) => Routed::Library(library::Command::DiscoverOpenFeed(v0)),
            Action::DiscoverBackToShows => Routed::Library(library::Command::DiscoverBackToShows),
            Action::DiscoverToggleTargetGroup => {
                Routed::Library(library::Command::DiscoverToggleTargetGroup)
            }
            Action::DiscoverPreview {
                show_title,
                episode,
            } => Routed::Library(library::Command::DiscoverPreview {
                show_title,
                episode,
            }),
            Action::DiscoverStopPreview => Routed::Library(library::Command::DiscoverStopPreview),
            Action::DiscoverImportEpisode {
                show_title,
                episode,
            } => Routed::Library(library::Command::DiscoverImportEpisode {
                show_title,
                episode,
            }),
            Action::DiscoverStudyImported => {
                Routed::Library(library::Command::DiscoverStudyImported)
            }
            Action::VideoDiscoverCategory(v0) => {
                Routed::Video(video::Command::VideoDiscoverCategory(v0))
            }
            Action::VideoDiscoverSearch => Routed::Video(video::Command::VideoDiscoverSearch),
            Action::VideoDiscoverClearSearch => {
                Routed::Video(video::Command::VideoDiscoverClearSearch)
            }
            Action::VideoDiscoverOpenChannel(v0) => {
                Routed::Video(video::Command::VideoDiscoverOpenChannel(v0))
            }
            Action::VideoDiscoverBackToChannels => {
                Routed::Video(video::Command::VideoDiscoverBackToChannels)
            }
            Action::VideoDiscoverPreview {
                watch_url,
                title,
                channel,
            } => Routed::Video(video::Command::VideoDiscoverPreview {
                watch_url,
                title,
                channel,
            }),
            Action::VideoDiscoverStopPreview => {
                Routed::Video(video::Command::VideoDiscoverStopPreview)
            }
            Action::VideoDiscoverDownload { watch_url, channel } => {
                Routed::Video(video::Command::VideoDiscoverDownload { watch_url, channel })
            }
            Action::Suspend(v0) => Routed::Cards(cards::Command::Suspend(v0)),
            Action::AudioGroupSubtitles(v0) => {
                Routed::Audio(audio::Command::AudioGroupSubtitles(v0))
            }
            Action::AudioSenseGroupsOpen => Routed::Audio(audio::Command::AudioSenseGroupsOpen),
            Action::AudioSenseGroupsGenerate(v0) => {
                Routed::Audio(audio::Command::AudioSenseGroupsGenerate(v0))
            }
            Action::AudioSenseGroupsCancel(v0) => {
                Routed::Audio(audio::Command::AudioSenseGroupsCancel(v0))
            }
            Action::AudioSenseGroupsStep(v0) => {
                Routed::Audio(audio::Command::AudioSenseGroupsStep(v0))
            }
            Action::AudioSenseGroupsExit => Routed::Audio(audio::Command::AudioSenseGroupsExit),
            Action::AudioSenseGroupsSelect(v0) => {
                Routed::Audio(audio::Command::AudioSenseGroupsSelect(v0))
            }
            Action::AudioSenseGroupsPolicy(v0) => {
                Routed::Audio(audio::Command::AudioSenseGroupsPolicy(v0))
            }
            Action::AudioSenseGroupsRegenerate => {
                Routed::Audio(audio::Command::AudioSenseGroupsRegenerate)
            }
            Action::AudioSenseGroupsDelete => Routed::Audio(audio::Command::AudioSenseGroupsDelete),
            Action::AudioSenseGroupsDismissTask => {
                Routed::Audio(audio::Command::AudioSenseGroupsDismissTask)
            }
            Action::FloatingWindow => Routed::Shell(shell::Command::FloatingWindow),
            Action::Refresh => Routed::Shell(shell::Command::Refresh),
            Action::ManageLocalMedia(target) => {
                Routed::Shell(shell::Command::ManageLocalMedia(target))
            }
        })
    }
}
impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
        match &self.0 {
            Routed::Assistant(command) => command.effects(app),
            Routed::Audio(command) => command.effects(app),
            Routed::Cards(command) => command.effects(app),
            Routed::Cloud(command) => command.effects(app),
            Routed::Dictionary(command) => command.effects(app),
            Routed::Focus(command) => command.effects(app),
            Routed::Library(command) => command.effects(app),
            Routed::Media(command) => command.effects(app),
            Routed::Reading(command) => command.effects(app),
            Routed::Sentences(command) => command.effects(app),
            Routed::Settings(command) => command.effects(app),
            Routed::Shell(command) => command.effects(app),
            Routed::Skills(command) => command.effects(app),
            Routed::Speech(command) => command.effects(app),
            Routed::StudyPlan(command) => command.effects(app),
            Routed::Tasks(command) => command.effects(app),
            Routed::Video(command) => command.effects(app),
        }
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self.0 {
            Routed::Assistant(command) => command.execute(app, window, cx),
            Routed::Audio(command) => command.execute(app, window, cx),
            Routed::Cards(command) => command.execute(app, window, cx),
            Routed::Cloud(command) => command.execute(app, window, cx),
            Routed::Dictionary(command) => command.execute(app, window, cx),
            Routed::Focus(command) => command.execute(app, window, cx),
            Routed::Library(command) => command.execute(app, window, cx),
            Routed::Media(command) => command.execute(app, window, cx),
            Routed::Reading(command) => command.execute(app, window, cx),
            Routed::Sentences(command) => command.execute(app, window, cx),
            Routed::Settings(command) => command.execute(app, window, cx),
            Routed::Shell(command) => command.execute(app, window, cx),
            Routed::Skills(command) => command.execute(app, window, cx),
            Routed::Speech(command) => command.execute(app, window, cx),
            Routed::StudyPlan(command) => command.execute(app, window, cx),
            Routed::Tasks(command) => command.execute(app, window, cx),
            Routed::Video(command) => command.execute(app, window, cx),
        }
    }
}
#[derive(Default)]
pub(super) struct Effects {
    restore_focus: bool,
    sync_audio_mode: bool,
    leave_video_sentence: bool,
    refresh_data: bool,
    refresh_chat: bool,
}
impl Effects {
    pub(super) fn before(&self, app: &mut AppView) {
        if self.refresh_chat {
            app.chat_requested_context.clear();
        }
        if self.leave_video_sentence
            && app.page == "video"
            && (app.media.session.video_sentence().is_some()
                || app.video.sentence_repeat.is_some()
                || app.video.pending_start.is_some())
        {
            app.clear_video_sentence_repeat();
        }
    }
    pub(super) fn after(
        &self,
        app: &mut AppView,
        success: bool,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) {
        if self.sync_audio_mode && success && app.media.session.is_audio(&app.audio.current_id) {
            app.audio.repeat_mode = app.media.session.mode;
        }
        if success && app.page == "video" && app.media.session.is_video() {
            // File-bound A/B is never a page preference.
            app.video.repeat_mode = match app.media.session.mode {
                PlaybackMode::Track | PlaybackMode::Group | PlaybackMode::AcrossGroups => {
                    app.media.session.mode
                }
                _ => PlaybackMode::Normal,
            };
        }
        if self.refresh_data {
            app.refresh_view_data();
        }
        if self.restore_focus
            && !window.has_active_dialog(cx)
            && !app.subtitle_text.borrow().focus.is_focused(window)
            && !app.speed_menu_focus.contains_focused(window, cx)
        {
            window.focus(&app.focus, cx);
        }
        if self.refresh_chat
            && let Err(error) = app.chat.refresh()
        {
            app.report_status(FeedbackKind::Error, format!("刷新会话失败：{error:#}"));
        }
        app.sync_assistant(window, cx);
    }
}

/// Dispatch-only context; domains own whether a completed commit overrides cancel.
pub(super) struct Completion {
    pub(super) cancelled: bool,
    pub(super) chat: bool,
}
pub(super) fn complete(
    outcome: Outcome,
    app: &mut AppView,
    context: &mut Completion,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    match outcome {
        Outcome::CredentialMode(v0) => {
            settings::Completed::CredentialMode(v0).apply(app, context, window, cx)
        }
        Outcome::AiSaved(v0, v1) => {
            settings::Completed::AiSaved(v0, v1).apply(app, context, window, cx)
        }
        Outcome::LibraryRestored(v0, v1) => {
            cloud::Completed::LibraryRestored(v0, v1).apply(app, context, window, cx)
        }
        Outcome::Message(v0) => tasks::Completed::Message(v0).apply(app, context, window, cx),
        Outcome::StudyPlanCreated(v0) => {
            study_plan::Completed::Created(v0).apply(app, context, window, cx)
        }
        Outcome::AudioSceneArt(v0) => {
            audio::Completed::AudioSceneArt(v0).apply(app, context, window, cx)
        }
        Outcome::ClipSaved(export) => {
            audio::Completed::ClipSaved(export).apply(app, context, window, cx)
        }
        Outcome::AudioDirectoryImported(v0) => {
            audio::Completed::AudioDirectoryImported(v0).apply(app, context, window, cx)
        }
        Outcome::PodcastEpisodeImported(v0) => {
            audio::Completed::PodcastEpisodeImported(v0).apply(app, context, window, cx)
        }
        Outcome::VideoClipSaved(export) => {
            video::Completed::ClipSaved(export).apply(app, context, window, cx)
        }
        Outcome::Issue(v0) => tasks::Completed::Issue(v0).apply(app, context, window, cx),
        Outcome::Parts(v0) => video::Completed::Parts(v0).apply(app, context, window, cx),
        Outcome::PartVideo {
            series,
            index,
            path,
            target,
            origin,
            from_end,
            resume,
            group,
        } => video::Completed::PartVideo {
            series,
            index,
            path,
            target,
            origin,
            from_end,
            resume,
            group,
        }
        .apply(app, context, window, cx),
        Outcome::Output(v0) => assistant::Completed::Output(v0).apply(app, context, window, cx),
        Outcome::DailyDownloaded(path, origin, group) => {
            video::Completed::VideoDownloaded(path, None, origin, group, "中国日报")
                .apply(app, context, window, cx)
        }
        Outcome::VideoDownloaded(path, video_origin, origin, group, source) => {
            video::Completed::VideoDownloaded(path, video_origin, origin, group, source.label())
                .apply(app, context, window, cx)
        }
        Outcome::VideoAuthRequired(url, origin, group, source) => {
            video::Completed::VideoAuthRequired(url, origin, group, source)
                .apply(app, context, window, cx)
        }
        Outcome::VideoSourceReady {
            key,
            path,
            play,
            from_start,
        } => video::Completed::VideoSourceReady {
            key,
            path,
            play,
            from_start,
        }
        .apply(app, context, window, cx),
        Outcome::VideoBatch {
            pending,
            videos,
            failed,
            group,
            origin,
        } => video::Completed::VideoBatch {
            pending,
            videos,
            failed,
            group,
            origin,
        }
        .apply(app, context, window, cx),
        Outcome::Pdf(v0, v1, v2) => {
            reading::Completed::Pdf(v0, v1, v2).apply(app, context, window, cx)
        }
        Outcome::Ebook(v0) => reading::Completed::Ebook(v0).apply(app, context, window, cx),
        Outcome::Ocr(v0) => speech::Completed::Ocr(v0).apply(app, context, window, cx),
        Outcome::KeyPoints(v0, v1) => {
            audio::Completed::KeyPoints(v0, v1).apply(app, context, window, cx)
        }
        Outcome::BackupCreated(v0, v1) => {
            cloud::Completed::BackupCreated(v0, v1).apply(app, context, window, cx)
        }
        Outcome::BackupFailed(v0) => {
            cloud::Completed::BackupFailed(v0).apply(app, context, window, cx)
        }
        Outcome::BackupEstimated(v0, v1) => {
            settings::Completed::BackupEstimated(v0, v1).apply(app, context, window, cx)
        }
        Outcome::BackupEstimateFailed(v0) => {
            settings::Completed::BackupEstimateFailed(v0).apply(app, context, window, cx)
        }
        Outcome::UnreferencedVideoCache(entries) => {
            if !context.cancelled {
                app.show_unreferenced_video_cache(entries, window, cx);
            }
        }
        Outcome::UnreferencedVideoCacheCleaned(summary) => {
            app.settings.media_release_preview = None;
            let bytes = clarora_gpui::local_cache::format_bytes(summary.bytes);
            let message = match app.ui_lang {
                UiLang::Zh => format!(
                    "已清理 {} 个缓存，释放 {bytes}，跳过 {} 个已变化、正在使用或无法删除的文件",
                    summary.files, summary.skipped
                ),
                UiLang::Es => format!(
                    "{} archivos eliminados, {bytes} liberados, {} omitidos por cambio, uso o error",
                    summary.files, summary.skipped
                ),
            };
            let kind = if summary.files == 0 {
                FeedbackKind::Error
            } else {
                FeedbackKind::Info
            };
            app.report_status(kind, message);
        }
        Outcome::MediaReleasePreview(plan, released) => {
            if !context.cancelled {
                app.settings.media_release_preview = Some(plan);
                app.settings.released_media = released;
                app.report_status(
                    FeedbackKind::Info,
                    app.ui_lang.text("检查完成", "Comprobación completa").into(),
                );
            }
        }
        Outcome::MediaRestored(name, released) => {
            context.cancelled = false;
            app.settings.released_media = released;
            let message = match app.ui_lang {
                UiLang::Zh => format!("已恢复「{name}」的本机副本"),
                UiLang::Es => format!("Copia local recuperada: {name}"),
            };
            app.report_status(FeedbackKind::Info, message);
        }
        Outcome::MediaReleaseVerified(verified) => {
            if !context.cancelled {
                settings::finish_media_release(app, verified);
            }
        }
        Outcome::CloudVersions(v0) => {
            cloud::Completed::CloudVersions(v0).apply(app, context, window, cx)
        }
        Outcome::CloudCleanupPlan(v0) => {
            cloud::Completed::CloudCleanupPlan(v0).apply(app, context, window, cx)
        }
        Outcome::CloudCleaned(v0, v1) => {
            cloud::Completed::CloudCleaned(v0, v1).apply(app, context, window, cx)
        }
        Outcome::CloudSynced(v0, v1) => {
            cloud::Completed::CloudSynced(v0, v1).apply(app, context, window, cx)
        }
        Outcome::Recording(v0) => speech::Completed::Recording(v0).apply(app, context, window, cx),
        Outcome::TtsReady(v0) => audio::Completed::TtsReady(v0).apply(app, context, window, cx),
        Outcome::SpeakingTextReady(id, result) => {
            app.finish_speaking_text(id, result, context.cancelled, window, cx)
        }
        Outcome::SpeakingGroupTagsReady(group_id, tags) => {
            app.finish_speaking_group_tags(&group_id, &tags, context.cancelled)
        }
        Outcome::SpeakingReviewed(id, review) => {
            context.cancelled = false;
            app.finish_speaking_review(&id, review);
        }
        Outcome::SpeakingDraftAudio(path) => app.finish_speaking_draft_audio(path, cx),
        Outcome::AudioMerged(v0) => {
            audio::Completed::AudioMerged(v0).apply(app, context, window, cx)
        }
        Outcome::AudioMergeRecomposed(v0) => {
            audio::Completed::AudioMergeRecomposed(v0).apply(app, context, window, cx)
        }
        Outcome::LearningSkillSources {
            request_id,
            root,
            result,
        } => app.finish_learning_skill_sources(request_id, root, context.cancelled, result),
        Outcome::LearningSkillDrafts {
            request_id,
            root,
            result,
        } => app.finish_learning_skill_drafts(request_id, root, context.cancelled, result),
    }
}
