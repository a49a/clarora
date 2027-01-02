#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
extern crate gpui_kit as gpui;
use gpui_kit::component as gpui_component;
mod action_router;
mod app_render;
mod app_state;
mod assistant_history_ui;
mod assistant_ui;
mod audio_annotation_ui;
mod audio_controller;
mod audio_current_ui;
mod audio_directory_ui;
mod audio_discover_home;
mod audio_discover_ui;
mod audio_group_ui;
mod audio_player_ui;
mod audio_remove_ui;
mod audio_repeat_controller;
mod audio_sense_groups_controller;
mod audio_sense_groups_ui;
mod audio_subtitle_ui;
mod audio_subtitles_controller;
mod chat_controller_ui;
mod chatgpt_ui;
mod clip_selection_ui;
mod cloud_ui;
mod data_controller;
mod design;
mod diagnostics;
mod dictionary_ui;
mod discovery_layout;
#[cfg(feature = "probes")]
mod probes;
#[cfg(feature = "probes")]
use probes::*;
mod domains;
mod feedback_ui;
mod floating_ui;
mod focus_mode_ui;
mod focus_ui;
mod input_keys;
mod knowledge_ui;
mod learning_skill_generation_ui;
mod learning_skill_ui;
mod library_ui;
use input_keys::{AppInputs, InputKey};
mod local_media_ui;
mod model_controller;
mod orphan_cache_ui;
mod pages_ui;
mod pixel_art;
mod playback_controller;
mod reading_ui;
mod saved_clip_ui;
mod sentence_search_ui;
mod settings_ui;
mod shortcuts_ui;
mod sleep_timer;
mod sleep_timer_ui;
mod speaking_ui;
mod stats_ui;
mod study_plan_ui;
mod subtitle_follow_ui;
mod subtitle_text_ui;
mod task_controller;
mod task_status;
mod task_ui;
mod telemetry_ui;
mod ui;
mod video_controller;
mod video_discover_ui;
mod video_import_ui;
mod video_job_ui;
mod video_library_ui;
mod video_player_ui;
mod video_progress_controller;
mod video_transcript_ui;
mod writing_clipboard;
mod writing_ui;
use anyhow::{Context as _, Result, ensure};
use clarora_gpui::playback_session::{Mode as PlaybackMode, Owner as PlaybackOwner};
use clarora_gpui::task_runtime::{self, Scope as TaskScope};
use clarora_gpui::{
    ai, audio_library, backup, bilibili, blind_listening, browser_usage, clip_marks, credentials,
    data::{Card, Library, Row, id, now, text},
    documents, ebook, flashcard_resume, focus_notes, focus_timer,
    media::{Playback, Player},
    model_download::Progress as ModelProgress,
    process::{self, Cancel},
    recording::Recorder,
    subtitles::{self, Cue},
    timer_chimes, tts,
    ui_language::UiLang,
    video_jobs, video_library, video_progress, video_qa, video_subtitles,
    waveform::{self, Waveform},
};
use feedback_ui::FeedbackKind;
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Root, Selectable, Sizable, Theme, ThemeMode,
    WindowExt,
    button::*,
    dialog::DialogButtonProps,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    popover::Popover,
    progress::Progress,
    scroll::Scrollbar,
    switch::Switch,
    text::TextView,
    tooltip::Tooltip,
};
use gpui_kit::base::ScrollbarMode;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};
use subtitle_follow_ui::centered_list;
use task_status::{TaskNotice, TaskState};
actions!(
    clarora_gpui_actions,
    [
        Quit,
        CopySubtitleSelection,
        CopyTranscriptSelection,
        ClearSubtitleSelection,
        OpenFile,
        ToggleAssistant,
        QuoteSelectedText,
        ToggleFloatingWindow,
        ToggleNavigation,
        AskAi,
        NewChat,
        ToggleBlindListening,
        RevealBlindSentence,
        ResumeBlindListening,
        RestartBlindListening,
        ViewAudioTranscript,
        Forward,
        Backward,
        ReadingPageUp,
        ReadingPageDown,
        PdfZoomIn,
        PdfZoomOut,
        ToggleAppearance,
        ComposeSentence,
        TranscribeVideo,
        NextVideoPart,
        PreviousVideoPart,
        ReadVideoParts,
        DownloadLocalModel,
        CancelTask,
        OpenSettings,
        Shortcuts,
        ToggleVideoFullscreen,
        ExitVideoFullscreen,
        FullscreenPlayPause,
        ToggleVideoPrecision,
        MarkVideoA,
        MarkVideoB,
        ClearVideoLoop,
        RepeatVideoCue,
        PreviousVideoSentence,
        NextVideoSentence,
        AskVideoCurrent,
        AskVideoAll
    ]
);
const PAGES: &[(&str, &str, &str)] = &[
    ("discover", "随便学学", "打开就开始"),
    ("flashcard", "闪卡复习", "温习与计划"),
    ("listening", "音频学习", "逐句听懂"),
    ("video", "视频学习", "精听与片段"),
    ("speaking", "口语练习", "题库、草稿与录音"),
    ("writing", "写作练习", "保存草稿与 AI 批改"),
    ("library", "音频管理", "整理练习组"),
    ("pdf", "文档阅读", "PDF / EPUB / TXT"),
    ("ocr", "图转文字", "从图片提取"),
    ("saved", "闪卡列表", "全部复习卡片"),
    ("stats", "学习统计", "记录每一点进步"),
    ("meditation", "冥想放松", "给专注留白"),
    ("settings", "设置", "AI 与存储"),
    ("sentences", "句型搜索", "搜遍音视频，逐句对照听"),
    ("plan", "学习路线", "每日一站，按真实资料推进"),
    ("skills", "知识库", "Skill、批注与笔记"),
];
/// Display order only; Cmd/Ctrl+number keeps the PAGES order above.
const NAV_ORDER: &[&str] = &[
    "listening",
    "video",
    "speaking",
    "writing",
    "library",
    "pdf",
    "sentences",
    "skills",
    "plan",
    "meditation",
    "settings",
    "discover",
    "flashcard",
    "ocr",
    "saved",
];
use domains::Action;

use task_controller::{Outcome, TaskUpdate};
#[derive(Clone, Copy, PartialEq, Eq)]
enum VideoCaptionSource {
    Transcript,
    Track,
    Hidden,
}
struct AppView {
    #[cfg(feature = "probes")]
    diagnostic: Option<diagnostics::Active>,
    lib: Library,
    telemetry: clarora_gpui::telemetry::Client,
    telemetry_ui: telemetry_ui::State,
    browser_usage: browser_usage::Tracker,
    browser_usage_activity: browser_usage::AppNapGuard,
    ui_lang: UiLang,
    data: clarora_gpui::view_data::State,
    loads: data_controller::Loads,
    settings: app_state::SettingsState,
    chatgpt: chatgpt_ui::State,
    cloud: cloud_ui::State,
    chat: clarora_gpui::chat_controller::Controller,
    assistant: assistant_ui::State,
    dictionary: dictionary_ui::State,
    chat_requested_context: String,
    chat_closing: Option<chat_controller_ui::Closing>,
    tasks: app_state::TasksState,
    media: app_state::PlaybackState,
    card_playback: app_state::CardPlaybackState,
    card_play_mode: clarora_gpui::flashcard_play_mode::FlashcardPlayMode,
    card_captions_enabled: bool,
    card_video_hidden: bool,
    card_video_mask_subtitles: bool,
    grade_undo: Option<app_state::GradeUndoState>,
    review_session: app_state::ReviewSessionState,
    position_checkpoint: Instant,
    video: app_state::VideoState,
    video_progress: video_progress::Progress,
    audio: app_state::AudioState,
    card_notes: app_state::CardNotesState,
    card_context: app_state::CardContextState,
    card_delete_confirm: bool,
    sentences: sentence_search_ui::State,
    writing: Option<Entity<writing_ui::WritingView>>,
    tts: app_state::TtsState,
    page: String,
    /// Last sub-tab shown under the merged plan/stats sidebar entry.
    plan_stats_tab: String,
    nav_history: Vec<app_state::NavHistoryEntry>,
    nav_forward: Vec<app_state::NavHistoryEntry>,
    navigation_open: bool,
    navigation_motion: Option<(Instant, f32)>,
    inputs: AppInputs,
    status: String,
    feedback: feedback_ui::FeedbackState,
    cards: Vec<Card>,
    /// Queue totals loaded with the flashcard snapshot; never queried in render.
    card_summary: Option<clarora_gpui::library_controller::CardQueueSummary>,
    subtitle_text: std::rc::Rc<std::cell::RefCell<subtitle_text_ui::State>>,
    clip_catalog: clip_marks::Catalog,
    audio_saved: Vec<clip_marks::Range>,
    video_saved: Vec<clip_marks::Range>,
    index: usize,
    revealed: bool,
    editing: Option<Card>,
    composer_open: bool,
    pending_card_focus: Option<String>,
    /// Set while entering the flashcard page so the accepted snapshot can
    /// restore the saved card before playback starts.
    restore_flashcard_position: bool,
    page_scroll: ScrollHandle,
    due: bool,
    card_filter: String,
    saved_only: bool,
    review_loop: bool,
    history: Vec<usize>,
    output: String,
    backups: Vec<String>,
    recording: Option<Recorder>,
    recorded: Option<PathBuf>,
    speaking: speaking_ui::SpeakingLibrary,
    timer_chimes: timer_chimes::Chimes,
    rendered_images: clarora_gpui::render_images::RenderedImages,
    video_frame_surface: Entity<video_player_ui::VideoFrameSurface>,
    video_study_panel: Entity<ui::video_page::VideoStudyPanel>,
    /// Tick-driven position/time redraws keep the cached study panel intact;
    /// other AppView notifications refresh it via its observer.
    suppress_video_study_panel_refresh: std::cell::Cell<bool>,
    last_synced_video_frame_id: Option<gpui::ImageId>,
    timer: focus_timer::Timer,
    timer_seconds: u64,
    timer_retry: Option<Instant>,
    meditation: app_state::MeditationState,
    focus_mode: focus_mode_ui::Mode,
    stats: app_state::StatsState,
    focus_notes: Vec<focus_notes::Note>,
    focus_note_images: Vec<app_state::FocusNoteDraftImage>,
    focus_note_edit_images: Vec<app_state::FocusNoteDraftImage>,
    focus_note_editing: Option<String>,
    focus_note_thumbs:
        std::cell::RefCell<std::collections::BTreeMap<String, Option<std::sync::Arc<RenderImage>>>>,
    focus_note_preview: Option<app_state::FocusNotePreview>,
    focus_note_open: bool,
    focus_note_close_saved: Option<String>,
    reading: app_state::ReadingState,
    ocr: app_state::OcrState,
    study_plan: app_state::StudyPlanState,
    learning_skills: learning_skill_ui::State,
    knowledge: knowledge_ui::State,
    learning_skill_generation: learning_skill_generation_ui::State,
    dark: bool,
    focus: FocusHandle,
    /// Focus target for the open playback-speed popover so arrow keys adjust
    /// speed without leaking into playback seek shortcuts.
    speed_menu_focus: FocusHandle,
    assistant_open: bool,
    assistant_embedded: bool,
    assistant_page_mode: bool,
    assistant_columns: u8,
    assistant_width: f32,
    floating_window: Option<AnyWindowHandle>,
    floating_window_generation: u64,
    floating_window_opening: bool,
}

fn subtitle_import(kind: &str, lib: &Library) -> subtitles::Import {
    let lang = clarora_gpui::language::TargetLang::from_library(lib);
    match kind {
        "subtitle-zh" | "video-subtitle-translation" => subtitles::Import::Translation(lang),
        "subtitle-bilingual" | "video-subtitle-bilingual" => subtitles::Import::Bilingual(lang),
        _ => subtitles::Import::English,
    }
}

fn read_timed_subtitle(path: &std::path::Path, ui: UiLang) -> Result<Vec<Cue>> {
    let body = fs::read_to_string(path)?;
    ensure!(
        body.contains("-->"),
        "{}",
        ui.text(
            "请选择带时间轴的 UTF-8 SRT / VTT 字幕",
            "Selecciona un archivo SRT o VTT en UTF-8 con marcas de tiempo."
        )
    );
    Ok(subtitles::parse(&body))
}

type MenuOption = (String, Action, bool, bool);
type MenuGroup = (String, Vec<MenuOption>);

impl AppView {
    fn set_ui_language(&mut self, ui: UiLang, window: &mut Window, cx: &mut Context<Self>) {
        self.ui_lang = ui;
        self.inputs.update_placeholders(ui, window, cx);
        cx.notify();
    }

    fn new(
        lib: Library,
        telemetry: clarora_gpui::telemetry::Client,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this: &mut Self, cx| {
            if let Err(error) = this.flush_browser_usage() {
                eprintln!("释放前 Chrome 使用时长保存失败：{error:#}");
            }
            this.flush_audio_sense_progress_on_release();
            let _ = this.exit_audio_sense_groups(false);
            this.save_media_position();
            this.save_video_progress();
            // Leaving the app while a flashcard is open must keep the place.
            let _ = this.save_flashcard_position();
            this.rendered_images.clear(cx);
            this.last_synced_video_frame_id = None;
            this.video_frame_surface.update(cx, |surface, cx| {
                surface.clear(cx);
            });
        })
        .detach();
        let ui_lang = UiLang::from_library(&lib);
        let (loaded_browser_usage, browser_usage_error) =
            browser_usage::Tracker::load_or_disabled(&lib);
        if let Some(error) = browser_usage_error {
            eprintln!("读取 Chrome 使用时长失败，已暂停记录：{error:#}");
        }
        let browser_usage_activity =
            browser_usage::AppNapGuard::new(loaded_browser_usage.enabled());
        let browser_usage = loaded_browser_usage;
        let inputs = AppInputs::new(ui_lang, window, cx);
        let (timer, timer_warning, timer_completed) =
            match focus_timer::Timer::load(&lib, focus_timer::now_ms()) {
                Ok(loaded) => (loaded.timer, loaded.warning, loaded.completed),
                Err(e) => (
                    focus_timer::Timer::default(),
                    Some(format!("无法读取专注计时：{e:#}")),
                    None,
                ),
            };
        let focus_notes = focus_notes::list(&lib, 100).unwrap_or_default();
        let (assistant_templates, assistant_templates_warning) =
            match clarora_gpui::prompt_templates::load(&lib) {
                Ok(store) => (store, false),
                Err(_) => (
                    clarora_gpui::prompt_templates::TemplateStore::default(),
                    true,
                ),
            };
        let learning_skills = learning_skill_ui::State::new(&lib);
        let knowledge = knowledge_ui::State::new(&lib);
        let video_progress = video_progress::Progress::load(&lib);
        let card_filter = lib
            .setting("flashcard_filter")
            .ok()
            .filter(|value| {
                matches!(
                    value.as_str(),
                    "all" | "word" | "sentence" | "clip" | "video" | "ai"
                )
            })
            .unwrap_or_else(|| "all".into());
        let due = lib
            .setting("flashcard_due")
            .map(|value| value != "false")
            .unwrap_or(true);
        let card_play_mode = lib
            .setting("flashcard_play_mode")
            .ok()
            .map(|value| clarora_gpui::flashcard_play_mode::FlashcardPlayMode::parse(&value))
            .unwrap_or_default();
        let card_captions_enabled = lib
            .setting("flashcard_captions_enabled")
            .map(|value| value != "false")
            .unwrap_or(true);
        let card_video_hidden = lib
            .setting("flashcard_video_hidden")
            .map(|value| value == "true")
            .unwrap_or(false);
        let card_video_mask_subtitles = lib
            .setting("flashcard_video_mask_subtitles")
            .map(|value| value == "true")
            .unwrap_or(false);
        let mut this = Self {
            #[cfg(feature = "probes")]
            diagnostic: None,
            telemetry,
            telemetry_ui: Default::default(),
            browser_usage,
            browser_usage_activity,
            data: Default::default(),
            loads: Default::default(),
            settings: app_state::SettingsState::new(&lib),
            chatgpt: chatgpt_ui::State::new(&lib),
            cloud: cloud_ui::State::new(&lib),
            chat: clarora_gpui::chat_controller::Controller::new(lib.clone()),
            assistant: Default::default(),
            dictionary: dictionary_ui::State::new(&lib),
            chat_requested_context: String::new(),
            chat_closing: None,
            tasks: app_state::TasksState::new(),
            media: app_state::PlaybackState::new(),
            card_playback: Default::default(),
            card_play_mode,
            card_captions_enabled,
            card_video_hidden,
            card_video_mask_subtitles,
            grade_undo: None,
            review_session: app_state::ReviewSessionState::default(),
            position_checkpoint: Instant::now(),
            video: app_state::VideoState::new(&lib, cx),
            video_progress,
            audio: app_state::AudioState::new(&lib),
            card_notes: app_state::CardNotesState::default(),
            card_context: app_state::CardContextState::default(),
            card_delete_confirm: false,
            sentences: Default::default(),
            timer_chimes: timer_chimes::Chimes::new(lib.root.join("cache/timer-chimes")),
            rendered_images: Default::default(),
            video_frame_surface: cx.new(|_| video_player_ui::VideoFrameSurface::new()),
            video_study_panel: {
                let app = cx.entity().downgrade();
                cx.new(|cx| ui::video_page::VideoStudyPanel::new(app, cx))
            },
            suppress_video_study_panel_refresh: std::cell::Cell::new(false),
            last_synced_video_frame_id: None,
            tts: app_state::TtsState::new(&lib),
            review_loop: lib
                .setting("review_loop")
                .map(|value| value != "false")
                .unwrap_or(true),
            meditation: app_state::MeditationState::new(
                lib.setting("meditation_bg_audio")
                    .ok()
                    .filter(|value| !value.trim().is_empty())
                    .map(PathBuf::from)
                    .filter(|path| path.is_file()),
            ),
            ui_lang,
            lib,
            writing: None,
            page: "flashcard".into(),
            plan_stats_tab: "plan".into(),
            nav_history: Vec::new(),
            nav_forward: Vec::new(),
            navigation_open: true,
            navigation_motion: None,
            inputs,
            status: String::new(),
            feedback: Default::default(),
            cards: vec![],
            card_summary: None,
            subtitle_text: std::rc::Rc::new(std::cell::RefCell::new(subtitle_text_ui::State::new(
                cx,
            ))),
            clip_catalog: Default::default(),
            audio_saved: vec![],
            video_saved: vec![],
            index: 0,
            revealed: false,
            editing: None,
            composer_open: false,
            pending_card_focus: None,
            restore_flashcard_position: false,
            page_scroll: ScrollHandle::new(),
            due,
            card_filter,
            saved_only: false,
            history: vec![],
            output: String::new(),
            backups: vec![],
            recording: None,
            recorded: None,
            speaking: Default::default(),
            timer_seconds: timer.display_seconds(focus_timer::now_ms()),
            timer,
            timer_retry: None,
            focus_mode: focus_mode_ui::Mode::default(),
            stats: app_state::StatsState::with_focus(cx.focus_handle()),
            focus_notes,
            focus_note_images: Vec::new(),
            focus_note_edit_images: Vec::new(),
            focus_note_editing: None,
            focus_note_thumbs: Default::default(),
            focus_note_preview: None,
            focus_note_open: false,
            focus_note_close_saved: None,
            reading: app_state::ReadingState::default(),
            ocr: app_state::OcrState::default(),
            study_plan: app_state::StudyPlanState::default(),
            learning_skills,
            knowledge,
            learning_skill_generation: learning_skill_generation_ui::State::new(),
            dark: cx.theme().is_dark(),
            focus: cx.focus_handle(),
            speed_menu_focus: cx.focus_handle(),
            assistant_open: false,
            assistant_embedded: false,
            assistant_page_mode: false,
            assistant_columns: 0,
            assistant_width: 0.,
            floating_window: None,
            floating_window_generation: 0,
            floating_window_opening: false,
        };
        this.assistant.templates = assistant_templates;
        this.assistant.compare = clarora_gpui::assistant::load_compare_preference(&this.lib);
        this.reload_learning_skills();
        if assistant_templates_warning {
            this.report_status(
                FeedbackKind::Info,
                ui_lang
                    .text(
                        "未读取自定义提问模板，已临时使用默认模板",
                        "No se pudo leer la plantilla personalizada; se usa la plantilla predeterminada temporalmente",
                    )
                    .into(),
            );
        }
        if let Some(warning) = timer_warning {
            this.report_status(FeedbackKind::Error, warning);
        }
        if let Some(focused) = timer_completed {
            this.focus_phase_completed(focused);
        }
        // Video is enabled by the actual picture's measured layout, never by an audio preload.
        this.media.player.set_video_target(0, 0, false);
        this.media.preloader.set_video_target(0, 0, false);
        for player in [&this.media.player, &this.media.preloader] {
            let frames = player.frame_events();
            let source = player.state.clone();
            cx.spawn_in(window, async move |this, cx| {
                let mut revision = frames.revision();
                loop {
                    revision = frames.changed(revision).await;
                    if this
                        .update_in(cx, |this, _, cx| {
                            // Audio preloading swaps these two players; follow identity, not a slot.
                            if !std::sync::Arc::ptr_eq(&source, &this.media.player.state) {
                                return;
                            }
                            let snapshot = this.media.player.frame_snapshot();
                            if !this
                                .media
                                .matches_media(&snapshot.path, snapshot.load_revision)
                            {
                                return;
                            }
                            let had_frame = this.media.snapshot.frame.is_some();
                            let has_frame = snapshot.frame.is_some();
                            this.media.snapshot.frame = snapshot.frame;
                            this.media.snapshot.frame_revision = snapshot.frame_revision;
                            this.media.snapshot.frame_width = snapshot.frame_width;
                            this.media.snapshot.frame_height = snapshot.frame_height;
                            this.media.snapshot.render_stats = snapshot.render_stats;
                            if this.video_frame_path().is_some() {
                                let next_frame = this.media.snapshot.frame.clone();
                                this.last_synced_video_frame_id =
                                    next_frame.as_ref().map(|frame| frame.id);
                                this.video_frame_surface.update(cx, |surface, cx| {
                                    surface.set_frame(next_frame, true, cx);
                                });
                                if had_frame != has_frame {
                                    cx.notify();
                                }
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        this.audio.rename_subscription = Some(cx.subscribe_in(
            &this.inputs[crate::InputKey::LibraryAudioName],
            window,
            |this, input, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        ..
                    }
                ) && this.page == "library"
                    && this.audio.library.renaming.is_some()
                    && !input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_some()
                    })
                {
                    this.handle(Action::LibraryCommitRename, window, cx);
                }
            },
        ));
        this.audio.annotation_subscription = Some(cx.subscribe_in(
            &this.inputs[crate::InputKey::AudioAnnotation],
            window,
            |this, input, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        ..
                    }
                ) && this.audio.annotation_editor.is_some()
                    && !input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_some()
                    })
                {
                    this.handle(Action::AudioAnnotationSave, window, cx);
                }
            },
        ));
        this.video.annotation_subscription = Some(cx.subscribe_in(
            &this.inputs[crate::InputKey::VideoAnnotation],
            window,
            |this, input, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        ..
                    }
                ) && this.video.annotation_editor.is_some()
                    && !input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_some()
                    })
                {
                    this.handle(Action::VideoAnnotationSave, window, cx);
                }
            },
        ));
        this.card_notes.subscription = Some(cx.subscribe_in(
            this.inputs.textarea(crate::InputKey::CardNote),
            window,
            |this, input, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: true,
                        ..
                    }
                ) && this.card_notes.open
                    && this.current_card().is_some()
                    && !input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_some()
                    })
                {
                    this.handle(Action::CardNoteSave, window, cx);
                }
            },
        ));
        this.assistant.question_subscription = Some(cx.subscribe_in(
            this.inputs.textarea(crate::InputKey::Question),
            window,
            |this, input, event, window, cx| {
                // Keep the active-template highlight in sync as the question
                // draft is cleared, edited, or replaced.
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
                // Cmd/Ctrl+Enter stays "send question"; AskAi is now scoped to
                // the Clarora context so inputs can own secondary-enter.
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: true,
                        ..
                    }
                ) && !input.update(cx, |state, cx| {
                    state.marked_text_range(window, cx).is_some()
                }) {
                    if !this.assistant.enabled {
                        this.open_assistant(window, cx);
                    }
                    this.handle(Action::Chat, window, cx);
                }
            },
        ));
        cx.subscribe(
            this.inputs.textarea(crate::InputKey::AudioNote),
            |this, _, event, cx| {
                if matches!(event, InputEvent::Change) && this.audio.note_open {
                    cx.notify();
                }
            },
        )
        .detach();
        this.sentences.subscription = Some(cx.subscribe_in(
            &this.inputs[crate::InputKey::SentenceQuery],
            window,
            |this, input, event, window, cx| {
                if this.page == "sentences"
                    && matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            ..
                        }
                    )
                    && !input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_some()
                    })
                {
                    this.handle(
                        Action::Sentence(sentence_search_ui::Command::Search),
                        window,
                        cx,
                    );
                }
            },
        ));
        this.video.series = bilibili::Series::load(&this.lib).unwrap_or(None);
        if let Some(series) = &this.video.series {
            let key = clarora_gpui::video_model::parts_key_for_series_lib(
                &this.lib,
                &this.video.collection,
                series,
            )
            .ok()
            .flatten()
            .unwrap_or_else(|| video_progress::series_key(series));
            this.video.parts_series_key = Some(key.clone());
            this.restore_parts_anchor(Some(&key));
        }
        let preference = this.lib.setting("video_captions_enabled").ok();
        this.video.captions_explicit = matches!(preference.as_deref(), Some("true" | "false"));
        this.video.captions_enabled = preference.as_deref() != Some("false");
        this.media
            .player
            .set_subtitles_visible(this.video.captions_enabled);
        this.video.side_by_side =
            this.lib.setting("video_study_layout").ok().as_deref() == Some("side");
        this.video.stage_ratio = this
            .lib
            .setting("video_stage_ratio")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|ratio| (0.34..=0.70).contains(ratio))
            .unwrap_or(0.55);
        this.video.subtitle_size = this
            .lib
            .setting("video_subtitle_size")
            .ok()
            .and_then(|value| value.parse::<u8>().ok())
            .filter(|size| [14, 16, 20, 24, 28, 32].contains(size))
            .unwrap_or(16);
        this.video.repeat_tail_ms = this
            .lib
            .setting("video_repeat_tail_ms")
            .ok()
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|ms| [200, 350, 500, 650].contains(ms))
            .unwrap_or(350);
        this.audio.layout = match this.lib.setting("audio_subtitle_layout").ok().as_deref() {
            Some("reading") => app_state::AudioLayout::Reading,
            _ => app_state::AudioLayout::Immersive,
        };
        this.audio.font_size = this
            .lib
            .setting("subtitle_font_size")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|n| [14, 16, 18, 20, 24, 28, 32].contains(n))
            .unwrap_or(18);
        this.audio.blind_chinese =
            this.lib.setting("blind_chinese_hint").ok().as_deref() == Some("true");
        this.media.sleep.minutes = this
            .lib
            .setting("sleep_timer_minutes")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|minutes| (1..=480).contains(minutes))
            .unwrap_or(30);
        this.media.sleep.fade =
            this.lib.setting("sleep_timer_fade").ok().as_deref() != Some("false");
        this.media.sleep.continuous =
            this.lib.setting("sleep_timer_continuous").ok().as_deref() != Some("false");
        this.video.directory_open = match this.lib.setting("video_directory_open").ok().as_deref() {
            Some("true") => true,
            Some("false") => false,
            _ => f32::from(window.viewport_size().width) >= 1120.,
        };
        this.video.auto_next_part =
            this.lib.setting("video_auto_next").ok().as_deref() != Some("false");
        this.video.youtube_browser = this
            .lib
            .setting("youtube_cookie_browser")
            .ok()
            .and_then(|value| process::YoutubeBrowser::from_id(&value));
        match video_library::Collection::load(&this.lib) {
            Ok(videos) => {
                let filter = this.lib.setting("video_group_filter").unwrap_or_default();
                this.video.group = if filter.is_empty()
                    || filter == video_library::UNGROUPED
                    || videos.has_group(&filter)
                {
                    filter
                } else {
                    String::new()
                };
                this.video.collection = videos;
            }
            Err(e) => this.report_status(FeedbackKind::Error, format!("{e:#}")),
        }
        let sources: Vec<_> = this
            .video
            .collection
            .items
            .iter()
            .filter_map(|v| v.series.as_ref())
            .filter(|s| s.title.trim().is_empty())
            .map(|s| s.base.clone())
            .collect();
        if !sources.is_empty() {
            let (tx, rx) = mpsc::channel();
            this.tasks.title_events = Some(rx);
            std::thread::spawn(move || {
                for base in sources {
                    if let Ok(series) = bilibili::fetch(&base, &process::cancel_token())
                        && tx.send((base, series.title)).is_err()
                    {
                        break;
                    }
                }
            });
        }
        this.page = this
            .lib
            .setting("last_page")
            .ok()
            .filter(|p| PAGES.iter().any(|(k, _, _)| k == p))
            .unwrap_or("flashcard".into());
        if this.page == "discover" {
            // Discover has its own candidate rules; do not carry the saved
            // flashcard category filter into a cold-start discover load.
            this.card_filter = "all".into();
        }
        if matches!(this.page.as_str(), "plan" | "stats") {
            this.plan_stats_tab = this.page.clone();
        }
        // Cold start on the flashcard page resumes the last studied card after
        // the first matching snapshot arrives instead of playing card zero.
        this.restore_flashcard_position = this.page == "flashcard";
        this.navigation_open = this.lib.setting("navigation_open").ok().as_deref() != Some("false");
        this.telemetry_start(window);
        for key in [
            InputKey::Reference,
            InputKey::SpeakingTitle,
            InputKey::SpeakingAudioSearch,
            InputKey::SkillSearch,
            InputKey::Provider,
        ] {
            this.inputs
                .subscribe(key, cx, |_, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
        }
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload_learning_skills();
                cx.notify();
            }
        })
        .detach();
        this.learning_skills.draft_subscription = Some(cx.subscribe(
            this.inputs.textarea(crate::InputKey::SkillPatterns),
            |this, input, event, cx| {
                if matches!(event, InputEvent::Change)
                    && this.page == "skills"
                    && this.learning_skills.editing
                {
                    let value = input.read(cx).value().to_string();
                    this.learning_skill_draft_input_changed(&value, cx);
                }
            },
        ));
        for key in [crate::InputKey::FocusNote, crate::InputKey::FocusNoteEdit] {
            let mut last_non_empty = false;
            let mut last_over_limit = false;
            let mut last_notify: Option<Instant> = None;
            cx.subscribe(this.inputs.textarea(key), move |this, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    if key == crate::InputKey::FocusNote {
                        this.focus_note_close_saved = None;
                    }
                    let value = input.read(cx).value();
                    let non_empty = !value.trim().is_empty();
                    let over_limit = value.chars().count() > focus_notes::MAX_CHARS;
                    let state_flipped =
                        non_empty != last_non_empty || over_limit != last_over_limit;
                    if state_flipped
                        || last_notify.is_none_or(|at| at.elapsed() >= Duration::from_millis(180))
                    {
                        last_non_empty = non_empty;
                        last_over_limit = over_limit;
                        last_notify = Some(Instant::now());
                        cx.notify();
                    }
                }
            })
            .detach();
        }
        for key in [InputKey::SpeakingAnswerDraft, InputKey::SpeakingTargetWords] {
            this.inputs
                .subscribe(key, cx, |this, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.schedule_speaking_draft_save(cx);
                    }
                })
                .detach();
        }
        cx.subscribe_in(
            &this.inputs[InputKey::SpeakingGroup],
            window,
            |this, input, event, window, cx| {
                if this.page == "speaking"
                    && matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            ..
                        }
                    )
                    && !input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_some()
                    })
                {
                    this.submit_speaking_group(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &this.inputs[InputKey::AudioDiscoverSearch],
            window,
            |this, input, event, window, cx| {
                if this.page == "listening"
                    && (this.audio.discover.open || this.audio.current_id.is_empty())
                    && matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            ..
                        }
                    )
                    && !input.update(cx, |input, cx| {
                        input.marked_text_range(window, cx).is_some()
                    })
                {
                    this.handle(Action::DiscoverSearch, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe(
            &this.inputs[InputKey::VideoDirectorySearch],
            |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &this.inputs[InputKey::VideoDiscoverSearch],
            window,
            |this, input, event, window, cx| {
                if this.page == "video"
                    && this.video_home_visible()
                    && matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            ..
                        }
                    )
                    && !input.update(cx, |input, cx| {
                        input.marked_text_range(window, cx).is_some()
                    })
                {
                    this.handle(Action::VideoDiscoverSearch, window, cx);
                }
            },
        )
        .detach();
        if this.page == "speaking"
            && let Err(error) = this.reload_speaking_questions(window, cx)
        {
            this.report_status(FeedbackKind::Error, format!("读取口语题库失败：{error:#}"));
        }
        let owner = cx.entity().downgrade();
        this.writing = Some(cx.new(|cx| {
            writing_ui::WritingView::new(
                this.lib.clone(),
                this.page_scroll.clone(),
                owner,
                window,
                cx,
            )
        }));
        this.audio.practice_id = this.lib.setting("library_group").unwrap_or_default();
        this.refresh();
        if this.lib.setting("floating_window_open").ok().as_deref() == Some("true") {
            cx.defer_in(window, |this, window, cx| {
                this.toggle_floating_window(window, cx)
            });
        }
        match this
            .lib
            .setting("assistant_reference_draft")
            .and_then(|raw| {
                if raw.is_empty() {
                    return Ok(Vec::new());
                }
                let references: Vec<clarora_gpui::assistant::Reference> =
                    serde_json::from_str(&raw)?;
                clarora_gpui::assistant::validate(&references)?;
                Ok(references)
            }) {
            Ok(references) => {
                this.assistant.draft_initialized = !references.is_empty();
                this.assistant.references = references;
                // A draft restored from another page must not smuggle that
                // page's old full-text background into this startup page. Keep
                // explicit selections, plain quotes and non-empty drafts.
                let only_backgrounds = !this.assistant.references.is_empty()
                    && this.assistant.references.iter().all(|reference| {
                        reference.kind
                            == clarora_gpui::assistant::ReferenceKind::TranscriptBackground
                    });
                let cross_page =
                    only_backgrounds
                        && this.assistant.references.iter().any(|reference| {
                            !AppView::background_matches_page(reference, &this.page)
                        });
                if cross_page && this.value(crate::InputKey::Question, cx).trim().is_empty() {
                    this.assistant.references.clear();
                    this.assistant.expanded = false;
                    this.assistant.auto_background = false;
                    this.assistant.pending_auto_background = false;
                    this.assistant.draft_initialized = false;
                    let _ = this.persist_assistant_references();
                }
            }
            Err(error) => this.assistant.error = format!("未恢复引用草稿：{error:#}"),
        }
        if this
            .lib
            .setting("assistant_draft_initialized")
            .ok()
            .as_deref()
            == Some("true")
        {
            this.assistant.draft_initialized = true;
        }
        if this.lib.setting("assistant_open").ok().as_deref() == Some("true") {
            this.assistant.enabled = true;
            this.assistant_open = true;
            // Restoring an already-open panel must not replay the slide.
            this.assistant.settle_slide(true);
            this.sync_chat(window, cx);
        }
        let skill_constraints = clarora_gpui::learning_skill_extract::load_constraints(&this.lib);
        this.set(
            InputKey::SkillPromptConstraints,
            skill_constraints,
            window,
            cx,
        );
        let ai_result = ai::load_config(&this.lib);
        match ai_result {
            Ok(c) => this.apply_ai_config(&c, window, cx),
            Err(e) => this.report_status(FeedbackKind::Error, e.to_string()),
        }
        if let Ok(c) = serde_json::from_str::<backup::StorageConfig>(
            &this.lib.setting("storage_config").unwrap_or_default(),
        ) {
            this.apply_storage_config(&c.normalized(), None, window, cx);
        }
        if let Ok((profiles, active)) = backup::profiles(&this.lib)
            && let Some(profile) = profiles.iter().find(|profile| profile.id == active)
        {
            this.set(
                crate::InputKey::StorageProfileName,
                profile.name.clone(),
                window,
                cx,
            );
        }
        let daily_limit = this
            .lib
            .setting("daily_limit")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| this.lib.setting("new_cards_per_day").ok())
            .unwrap_or_else(|| "20".into());
        for (setting_key, input_key, default) in [
            ("provider", InputKey::Provider, "s3"),
            ("prefix", InputKey::Prefix, "clarora"),
            ("path_style", InputKey::PathStyle, "false"),
            ("daily_limit", InputKey::DailyLimit, daily_limit.as_str()),
        ] {
            let value = this
                .lib
                .setting(setting_key)
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or(default.into());
            if this.value(input_key, cx).is_empty() {
                this.set(input_key, value, window, cx);
            }
        }
        let view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            view.update(cx, |this, cx| this.prepare_close(cx))
                .unwrap_or(true)
        });
        cx.on_app_quit(|this, cx| {
            if let Err(error) = this.flush_browser_usage() {
                eprintln!("退出前 Chrome 使用时长保存失败：{error:#}");
            }
            this.telemetry_shutdown();
            this.close_floating_window(false, cx);
            if !this
                .tasks
                .audio_subtitles
                .cancel_and_wait(Duration::from_secs(5))
            {
                eprintln!("退出前等待音频字幕任务结束超时");
            }
            this.flush_audio_sense_progress_on_release();
            if let Some(target) = this.tasks.audio_sense_groups.target.as_ref() {
                let token = target.job_token.clone();
                this.cancel_audio_sense_groups(&token);
            }
            this.tasks.models.cancel();
            if let Err(error) = this.flush_speaking_draft(cx) {
                eprintln!("退出前口语草稿保存失败：{error:#}");
            }
            if let Err(error) = this.flush_writing(cx) {
                eprintln!("退出前写作草稿保存失败：{error:#}");
            }
            let editor = this.value(crate::InputKey::Question, cx);
            this.chat.observe_draft(&editor);
            let draft_saved = this.chat.flush_async();
            let done = this.tasks.video_job.as_ref().map(|j| {
                j.cancel.store(true, Ordering::SeqCst);
                j.done.clone()
            });
            let background = cx.background_executor().clone();
            async move {
                // GPUI 0.3 bounds shutdown observers to 200ms. Normal Quit actions
                // use prepare_close and finish persistence before removing the window.
                for _ in 0..18 {
                    match draft_saved.try_recv() {
                        Ok(Ok(())) => break,
                        Ok(Err(error)) => {
                            eprintln!("退出前问题草稿保存失败：{error}");
                            break;
                        }
                        Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(mpsc::TryRecvError::Empty) => {
                            background.timer(Duration::from_millis(5)).await;
                        }
                    }
                }
                if let Some(done) = done {
                    for _ in 0..30 {
                        if done.load(Ordering::SeqCst) {
                            break;
                        }
                        background.timer(Duration::from_millis(50)).await;
                    }
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| this.tick(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        if let Some(video) = this.video.collection.active().cloned() {
            if let Some(path) = video.resume_path() {
                this.video.series = video.series;
                if let Some(series) = &mut this.video.series {
                    series.current = series
                        .parts
                        .iter()
                        .position(|p| p.path.as_ref() == Some(&path));
                }
                if this.page == "video" {
                    let _ = this.open_continue(path, false);
                } else {
                    this.video.path = Some(path.clone());
                    this.load_video_subtitles(&path);
                    this.video.tab = 0;
                }
            } else {
                this.video.series = None;
                this.video.path = None;
            }
        } else {
            this.video.series = None;
        }
        if this.page == "listening" {
            this.restore_listening();
        }
        if this.chatgpt.snapshot.enabled {
            this.maybe_refresh_chatgpt_models();
        }
        if let Ok(saved) = this.lib.setting("pdf_current")
            && let Ok(value) = serde_json::from_str::<Value>(&saved)
        {
            let path = PathBuf::from(value["path"].as_str().unwrap_or(""));
            if path.is_file() {
                this.reading.pdf_path = Some(path);
                this.reading.pdf_page =
                    value["page"].as_u64().unwrap_or(0).min(u16::MAX as u64) as u16;
                this.reading.pdf_width = value["width"].as_i64().unwrap_or(1000) as i32;
                if this.page == "pdf" {
                    this.render_pdf();
                }
            }
        }
        this.learning_skill_page_entered(cx);
        this
    }
    fn flush_writing(&mut self, cx: &mut Context<Self>) -> Result<()> {
        if let Some(view) = &self.writing {
            view.update(cx, |view, cx| view.flush(cx))?;
        }
        Ok(())
    }
    fn value(&self, key: InputKey, cx: &App) -> String {
        self.inputs.value(key, cx)
    }
    fn set(
        &self,
        key: InputKey,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inputs.set(key, value.into(), window, cx);
    }
    fn apply_ai_config(&self, config: &ai::Config, window: &mut Window, cx: &mut Context<Self>) {
        let (config, _) = ai::shared_settings(config.clone(), String::new(), String::new());
        for (k, v) in [
            (
                InputKey::AiProvider,
                if config.provider.is_empty() {
                    ai::PROVIDER_CUSTOM.to_string()
                } else {
                    config.provider
                },
            ),
            (InputKey::BaseUrl, config.base_url),
            (InputKey::Model, config.model),
            (InputKey::VisionModel, config.vision_model),
            (InputKey::AiReasoningEffort, config.reasoning_effort),
            (InputKey::LocalModel, config.local_model),
            (InputKey::Engine, config.engine),
        ] {
            self.set(k, v, window, cx);
        }
    }
    /// Populate the storage form without ever reading a secret into an input.
    fn apply_storage_config(
        &self,
        config: &backup::StorageConfig,
        profile_name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (k, v) in [
            (
                InputKey::Provider,
                if config.provider.is_empty() {
                    "s3".to_string()
                } else {
                    config.provider.clone()
                },
            ),
            (InputKey::Endpoint, config.endpoint.clone()),
            (InputKey::Region, config.region.clone()),
            (InputKey::Bucket, config.bucket.clone()),
            (InputKey::AccessKey, config.access_key_id.clone()),
            (InputKey::Prefix, config.prefix.clone()),
            (InputKey::PathStyle, config.path_style.to_string()),
            (InputKey::SecretKey, String::new()),
            (InputKey::SessionToken, String::new()),
        ] {
            self.set(k, v, window, cx);
        }
        if let Some(name) = profile_name {
            self.set(
                crate::InputKey::StorageProfileName,
                name.to_string(),
                window,
                cx,
            );
        }
    }
    fn focus_phase_completed(&mut self, event: focus_timer::Event) {
        let (cue, message) = match event {
            focus_timer::Event::GoalReached => (
                timer_chimes::Cue::Start,
                "已达到最低专注目标，可以继续学习，准备好时结束本轮",
            ),
            focus_timer::Event::BreakEnded => {
                (timer_chimes::Cue::End, "休息已结束，准备好后开始下一轮")
            }
        };
        self.play_timer_chime(cue);
        self.report_status(FeedbackKind::Info, message.into());
    }
    fn play_timer_chime(&mut self, cue: timer_chimes::Cue) {
        if let Err(error) = self.timer_chimes.play(cue) {
            self.report_status(
                FeedbackKind::Error,
                format!("计时提示音播放失败：{error:#}"),
            );
        }
    }
    fn save_media_position(&self) {
        if self.page == "listening" && self.media.session.is_audio(&self.audio.current_id) {
            let position = self
                .audio
                .sense
                .practice
                .as_ref()
                .map(|practice| practice.anchor_position)
                .unwrap_or_else(|| self.audio_saved_position());
            let _ = self.lib.set_setting(
                "last_listening_position",
                &json!({"id":self.audio.current_id,"position":position}).to_string(),
            );
        } else if self.page == "video"
            && let Some(path) = &self.video.path
        {
            let playback = self.media.player.snapshot();
            // A page switch can happen before the UI's next clock poll,
            // or while the player still reports the previous audio/card.
            if self.media.session.is_video()
                && self.media.session.path.as_ref() == Some(path)
                && self.media.matches_snapshot(&playback)
                && playback.path == path.to_string_lossy()
                && playback.duration > 0.
                && playback.position.is_finite()
                && playback.position >= 0.
            {
                // A page return rebuilds triple repeat from play one. Save
                // the validated sentence start so loadfile's start cannot
                // later overwrite its seek with a mid-sentence bookmark.
                let position = self
                    .media
                    .session
                    .video_sentence()
                    .filter(|session| {
                        let (a, b) = session.range;
                        session.total.is_some()
                            && a.is_finite()
                            && b.is_finite()
                            && a >= 0.
                            && a < b
                            && b <= playback.duration
                            && self.video.cues.get(session.index).is_some_and(|cue| {
                                (cue.start - a).abs() < 0.001
                                    && (cue.end.min(playback.duration) - b).abs() < 0.001
                            })
                    })
                    .map(|session| session.range.0)
                    .unwrap_or(playback.position);
                let _ = self.lib.set_setting(
                    "last_video_position",
                    &json!({"path":path,"position":position}).to_string(),
                );
            }
        }
    }
    pub(crate) fn outbound_chat_history(&self) -> Vec<Value> {
        if self.audio.blind.enabled {
            clarora_gpui::assistant::strip_hidden_references(&self.chat.history)
        } else {
            self.chat.history.clone()
        }
    }
    fn current_card(&self) -> Option<Card> {
        self.cards.get(self.index).cloned()
    }
    fn play_card(&mut self) {
        self.play_card_with_autoplay(false);
    }
    /// Manual Play/Replay is an explicit hint and must start the clip even in
    /// ChineseFirst while the answer is still hidden.
    pub(crate) fn play_card_manual(&mut self) {
        self.play_card_with_autoplay(true);
    }
    fn play_card_with_autoplay(&mut self, force_play: bool) {
        self.learning_skills.open_word_popover = None;
        if self.defer_card_play() {
            return;
        }
        self.media.apply_playback_volume();
        self.media.player.set("speed", self.media.rate);
        self.media.player.set("pause", "yes");
        if let Some(card) = self.current_card().filter(|card| !card.media.is_empty()) {
            // ChineseFirst hides the English first: entering/advancing must not
            // auto-play the clip and spoil the answer. Before reveal, a manual
            // listen hint plays exactly once even when loop/passes are selected;
            // flipping applies the configured playback mode.
            let zh_hidden = self.card_play_mode.is_chinese_first()
                && !self.revealed
                && !card.back.trim().is_empty();
            let autoplay = force_play || !zh_hidden;
            let effective_mode = if zh_hidden {
                clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirst
            } else {
                self.card_play_mode
            };
            self.card_playback.begin(
                clarora_gpui::flashcard_play_mode::target_key(&card.kind, &card.id),
                effective_mode,
            );
            let owner = PlaybackOwner::Card {
                kind: card.kind,
                id: card.id,
            };
            let path = PathBuf::from(card.media);
            if self.media.preloaded_index == Some(self.index) {
                self.media.play_preloaded(owner, path, !autoplay);
            } else {
                self.media.open(
                    owner,
                    path,
                    card.start,
                    card.end,
                    !autoplay,
                    PlaybackMode::Normal,
                );
            }
        } else {
            self.card_playback.clear();
            self.media.release();
        }
        self.media.preloaded_index = None;
        if self.page == "discover" && !self.cards.is_empty() {
            let due = &self.loads.discover_due;
            let favorites = &self.loads.discover_favorites;
            if let Some(index) =
                clarora_gpui::discover::next(&self.cards, &self.history, self.index, due, favorites)
            {
                let next = &self.cards[index];
                if !next.media.is_empty() {
                    self.media.preload_card(
                        index,
                        &PathBuf::from(&next.media),
                        next.start,
                        next.end,
                    );
                } else {
                    self.media.preloader.set("pause", "yes");
                }
            }
        }
    }
    fn pick(&self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        let kind = kind.to_string();
        let directory = kind == "directory" || kind == "audio-directory" || kind == "dictionary";
        let audio_group = self.audio.practice_id.clone();
        let audio_id = self.audio.current_id.clone();
        let video_path = self.media.session.path.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: kind == "audio"
                || kind == "merge"
                || kind == "video"
                || kind == "focus-note-image",
            prompt: kind.ends_with("-bilingual").then(|| self.ui_lang.text(
                "请选择双语 SRT / VTT。英西字幕先写英文，再写西语。多行英文与西语之间用单独一行 --- 分隔。",
                "Selecciona un SRT o VTT bilingüe. En inglés y español, pon primero el inglés. Si el inglés ocupa varias líneas, separa los idiomas con una línea que contenga ---.",
            ).into()),
        });
        cx.spawn_in(window, async move |this, window| {
            let paths = match picker.await {
                Ok(Ok(Some(paths))) => Some(paths),
                _ => None,
            };
            let _ = this.update_in(window, |this, window, cx| {
                if let Some(paths) = paths {
                    this.video.import_edit = None;
                    if kind == "audio" && this.audio.practice_id != audio_group {
                        this.report_status(
                            FeedbackKind::Error,
                            "选择文件期间练习组已切换，请在目标组重新导入".into(),
                        );
                    } else if (kind.starts_with("subtitle-") && this.audio.current_id != audio_id)
                        || (kind.starts_with("video-subtitle") && this.media.session.path != video_path)
                    {
                        this.report_status(
                            FeedbackKind::Error,
                            this.ui_lang.text("所选媒体已切换，请重新导入字幕", "El medio seleccionado cambió. Vuelve a importar los subtítulos.").into(),
                        );
                    } else if kind == "audio-directory" {
                        if let Some(path) = paths.into_iter().next()
                            && let Err(error) =
                                this.open_audio_directory_import_dialog(path, window, cx)
                        {
                            this.report_status(
                                FeedbackKind::Error,
                                format!("无法打开文件夹导入确认：{error:#}"),
                            );
                        }
                    } else if kind == "dictionary" {
                        if let Some(path) = paths.into_iter().next() {
                            this.dictionary_import_picked(path, cx);
                        }
                    } else {
                        this.picked(&kind, paths);
                        if kind == "video" {
                            this.video.import_group = None;
                        }
                    }
                } else if kind == "video-relink" {
                    this.video.relink = None;
                } else if kind == "video" {
                    this.video.import_group = None;
                    this.video.relink = None;
                    if this.video.import_edit.is_some()
                        && let Err(error) = this.open_video_import_dialog(window, cx)
                    {
                        this.report_status(
                            FeedbackKind::Error,
                            format!("无法返回视频导入弹框：{error:#}"),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn picked(&mut self, kind: &str, paths: Vec<PathBuf>) {
        if kind == "focus-note-image" {
            let mut added = 0;
            let mut issues = Vec::new();
            for path in &paths {
                if self.focus_note_editor_images().len() >= focus_notes::MAX_IMAGES {
                    issues.push("最多附加 4 张图片".to_string());
                    break;
                }
                let result = focus_notes::PreparedImage::from_path(path)
                    .and_then(|image| self.add_focus_note_image(image));
                match result {
                    Ok(()) => added += 1,
                    Err(error) => issues.push(format!(
                        "{}：{error:#}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )),
                }
            }
            if !issues.is_empty() {
                self.report_status(
                    FeedbackKind::Error,
                    format!(
                        "已添加 {added} 张图片；{}",
                        issues.into_iter().take(3).collect::<Vec<_>>().join("；")
                    ),
                );
            } else if added > 0 {
                self.report_status(FeedbackKind::Info, format!("已添加 {added} 张图片"));
            }
            return;
        }
        let Some(path) = paths.first().cloned() else {
            return;
        };
        match kind {
            "video" => {
                let result = (|| -> Result<()> {
                    ensure!(
                        !self.tasks.foreground.is_running(),
                        "请完成或取消当前任务后再导入视频"
                    );
                    self.save_video_progress();
                    let mut videos = video_library::Collection::load(&self.lib)?;
                    let group = self
                        .video
                        .import_group
                        .take()
                        .unwrap_or_else(|| self.video.group.clone());
                    let ids = videos.add_in_group(&paths, None, &group)?;
                    videos.save(&self.lib)?;
                    let first = videos.select(&ids[0])?;
                    self.video.collection = videos;
                    self.save_media_position();
                    ensure!(self.open(first.path), "{}", self.status);
                    self.video.tab = 3;
                    self.video.tools_open = false;
                    self.report_status(
                        FeedbackKind::Info,
                        format!("已收藏 {} 个视频，可在“我的视频”切换或移除", ids.len()),
                    );
                    Ok(())
                })();
                if let Err(e) = result {
                    self.report_status(FeedbackKind::Error, format!("视频导入失败：{e:#}"));
                }
            }
            "video-relink" => {
                let result = (|| -> Result<()> {
                    let key = self
                        .video
                        .relink
                        .clone()
                        .context("请重新选择要关联的视频")?;
                    self.save_media_position();
                    self.save_video_progress();
                    let mut videos = video_library::Collection::load(&self.lib)?;
                    let index = videos
                        .items
                        .iter()
                        .position(|video| video.id == key)
                        .context("该视频已移出收藏")?;
                    let path = path.canonicalize().unwrap_or(path);
                    ensure!(
                        path.is_file() && std::fs::metadata(&path)?.len() > 0,
                        "视频文件不存在或为空"
                    );
                    ensure!(
                        !videos
                            .items
                            .iter()
                            .any(|other| other.id != key && other.contains(&path)),
                        "该文件已属于另一条视频收藏"
                    );
                    let old_path = videos.items[index].path.clone();
                    let old_key = video_progress::item_key(&videos, &old_path);
                    let had_series = videos.items[index].series.is_some();
                    {
                        let video = &mut videos.items[index];
                        video.path = path.clone();
                        // A manually linked file may be the only copy available
                        // when the online source is unavailable.
                        video.keep_local = true;
                        // A manual relink is user-association evidence, not a
                        // download proof. keep_local preserves the file without
                        // writing a forged download sidecar.
                        if let Some(series) = &mut video.series {
                            let current = series.current.unwrap_or(series.requested);
                            if let Some(part) = series.parts.get_mut(current) {
                                part.path = Some(path.clone());
                            }
                            series.current = Some(current);
                        }
                    }
                    clarora_gpui::clip_marks::relocate_video_source(&self.lib, &old_path, &path)?;
                    videos.save(&self.lib)?;
                    if had_series && let Some(series) = videos.items[index].series.as_ref() {
                        series.save(&self.lib)?;
                    }
                    let new_key = video_progress::item_key(&videos, &path);
                    let mut progress = video_progress::Progress::load(&self.lib);
                    let mut progress_changed = progress.rekey(&old_key, &new_key);
                    progress_changed |= progress.remap_path(&old_path, &path);
                    if progress_changed {
                        progress.save(&self.lib)?;
                    }
                    self.video.collection = videos;
                    self.video.relink = None;
                    ensure!(self.open_continue(path, true), "{}", self.status);
                    self.video.tools_open = false;
                    self.report_status(
                        FeedbackKind::Info,
                        "已关联本地视频，学习资料已接回；轻量备份会保留该文件".into(),
                    );
                    Ok(())
                })();
                if let Err(error) = result {
                    self.report_status(FeedbackKind::Error, format!("关联本地视频失败：{error:#}"));
                }
            }

            "video-subtitle" | "video-subtitle-translation" | "video-subtitle-bilingual" => {
                let ui = self.ui_lang;
                let result = (|| -> Result<()> {
                    ensure!(
                        self.tasks.video_job.is_none(),
                        "{}",
                        ui.text(
                            "请先完成或取消后台字幕任务后再导入字幕",
                            "Termina o cancela la tarea de subtítulos antes de importar."
                        )
                    );
                    let video = self
                        .media
                        .session
                        .path
                        .as_ref()
                        .context(ui.text("请先打开视频", "Abre un vídeo primero."))?;
                    let incoming = read_timed_subtitle(&path, ui)?;
                    let existing = video_subtitles::load(&self.lib, video)?;
                    let cues = subtitles::merge_import(
                        &existing,
                        &incoming,
                        subtitle_import(kind, &self.lib),
                    )?;
                    let saved =
                        video_subtitles::save(&self.lib, video, &cues, &process::cancel_token())?;
                    self.media
                        .player
                        .command(["sub-add".into(), saved, "select".into()]);
                    self.load_video_subtitles(video.clone().as_path());
                    Ok(())
                })();
                match result {
                    Ok(()) => self.report_status(
                        FeedbackKind::Info,
                        ui.text("已导入字幕", "Subtítulos importados").into(),
                    ),
                    Err(error) => self.report_status(FeedbackKind::Error, error.to_string()),
                }
            }
            "words" => self.begin("正在导入词条…", move |lib, _, _| {
                Ok(Outcome::Message(format!(
                    "已导入 {} 条",
                    lib.import_words(&fs::read_to_string(path)?, "manual", false)?
                )))
            }),
            "directory" => self.begin("正在导入目录…", move |lib, _, _| {
                Ok(Outcome::Message(format!(
                    "已导入 {} 条",
                    lib.import_directory(&path)?
                )))
            }),
            "anki" => self.begin("正在读取 Anki…", move |lib, _, _| {
                Ok(Outcome::Message(format!(
                    "已导入 {} 张卡片",
                    documents::import_anki(&lib, &path)?
                )))
            }),
            "audio" => {
                let group = self.audio.practice_id.clone();
                self.begin("正在导入音频…", move |lib, _, _| {
                    ensure!(!group.is_empty(), "请先创建练习组");
                    let mut errors = vec![];
                    let mut count = 0;
                    for p in paths {
                        match lib.import_audio(&group, &p) {
                            Ok(_) => count += 1,
                            Err(e) => errors.push(e.to_string()),
                        }
                    }
                    if errors.is_empty() {
                        Ok(Outcome::Message(format!("已导入 {count} 条音频")))
                    } else {
                        Ok(Outcome::Issue(format!(
                            "已导入 {count} 条；其余导入失败：{}",
                            errors.join("；")
                        )))
                    }
                });
            }
            "subtitle-en" | "subtitle-zh" | "subtitle-bilingual" => {
                let ui = self.ui_lang;
                let import = subtitle_import(kind, &self.lib);
                let row = self.selected();
                self.begin(ui.text("正在合并字幕…", "Combinando subtítulos…"), move |lib, cancel, _| {
                    let row = row.context(ui.text("请先选择音频", "Selecciona un audio primero."))?;
                    let audio_id = text(&row, "id");
                    let existing_uri = text(&row, "subtitle_uri");
                    let incoming = read_timed_subtitle(&path, ui)?;
                    let existing = match fs::read_to_string(&existing_uri) {
                        Ok(body) => subtitles::parse_saved(&body, &existing_uri),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                        Err(error) => return Err(error.into()),
                    };
                    let merged = subtitles::merge_import(&existing, &incoming, import)?;
                    let marker = merged.iter().find_map(Cue::translation_language).map(|lang| lang.code()).unwrap_or("en");
                    let target = lib.root.join("media").join(format!("{}-{marker}.srt", id()));
                    fs::write(&target, subtitles::srt(&merged))?;
                    let saved = (|| -> Result<()> {
                        ensure!(!cancel.load(std::sync::atomic::Ordering::SeqCst), "{}", ui.text("已取消", "Cancelado"));
                        ensure!(lib.db()?.execute(
                            "UPDATE listening_audios SET subtitle_uri=? WHERE id=? AND subtitle_uri IS ?",
                            rusqlite::params![target.to_string_lossy(), audio_id, existing_uri],
                        )? == 1, "{}", ui.text("字幕已更改，请重新导入", "Los subtítulos cambiaron. Vuelve a importarlos."));
                        Ok(())
                    })();
                    if let Err(error) = saved {
                        let _ = fs::remove_file(&target);
                        return Err(error);
                    }
                    Ok(Outcome::Message(ui.text("字幕已导入", "Subtítulos importados").into()))
                });
            }
            "ocr" => {
                self.ocr.path = Some(path.clone());
                self.begin("正在识别图片…", move |lib, cancel, _| {
                    Ok(Outcome::Ocr(ai::ocr(&lib, &path, &cancel)?))
                });
            }
            "pdf" => {
                if self.tasks.foreground.is_running() {
                    self.report_status(
                        FeedbackKind::Error,
                        "已有任务正在执行，请完成或取消后重试".into(),
                    );
                    return;
                }
                if ebook::is_ebook(&path) {
                    self.begin("正在导入电子书…", move |lib, cancel, _| {
                        Ok(Outcome::Ebook(ebook::open(&lib, &path, true, &cancel)?))
                    });
                } else if ebook::supported(&path) {
                    match self.lib.copy_media(&path, "pdf") {
                        Ok(p) => {
                            self.load_pdf(p, 0, self.reading.pdf_width);
                        }
                        Err(e) => self.report_status(FeedbackKind::Error, e.to_string()),
                    }
                } else {
                    self.report_status(
                        FeedbackKind::Error,
                        "请选择 PDF、EPUB 或 TXT 文件；MOBI/AZW3 暂不支持".into(),
                    );
                }
            }
            "rn-library" => {
                let _ = self.exit_audio_sense_groups(false);
                self.invalidate_audio_sense_groups_for_library_reload();
                self.begin("正在读取原版资料快照…", move |lib, _, _| {
                    Ok(Outcome::Message(format!(
                        "已从快照合并 {} 条，原库保持只读",
                        backup::import_sqlite(&lib, &path)?
                    )))
                });
            }
            "restore" => {
                let _ = self.exit_audio_sense_groups(false);
                self.invalidate_audio_sense_groups_for_library_reload();
                self.save_media_position();
                self.save_video_progress();
                self.begin("正在合并资料备份…", move |lib, cancel, _| {
                    let count = backup::import_local_cancellable(&lib, &path, &cancel)?;
                    let videos = video_library::Collection::load(&lib)
                        .context("资料已恢复，但重新载入视频库失败，请刷新")?;
                    Ok(Outcome::LibraryRestored(count, videos))
                })
            }
            "recording" => {
                self.recorded = Some(path);
                self.report_status(FeedbackKind::Info, "已选择录音".into());
            }
            "background" => {
                let _ = self
                    .lib
                    .set_setting("meditation_bg_audio", &path.to_string_lossy());
                self.meditation.bg_audio_path = Some(path.clone());
                self.media.open(
                    PlaybackOwner::Background,
                    path,
                    0.,
                    0.,
                    false,
                    PlaybackMode::Track,
                );
                self.media.player.set("loop-file", "inf");
            }
            _ => {}
        }
    }
    fn load_pdf(&mut self, path: PathBuf, page: u16, width: i32) {
        self.begin("正在读取 PDF…", move |lib, cancel, _| {
            ensure!(!cancel.load(Ordering::SeqCst), "已取消");
            let loaded = documents::load_pdf_page(&lib, &path, page, width)?;
            Ok(Outcome::Pdf(path, width, loaded))
        });
    }
    fn render_pdf(&mut self) {
        if self.tasks.foreground.is_running() {
            self.report_status(
                FeedbackKind::Error,
                "已有任务正在执行，请完成或取消后重试".into(),
            );
            return;
        }
        if let Some(path) = self.reading.pdf_path.clone() {
            if ebook::is_ebook(&path) {
                self.begin("正在读取电子书…", move |lib, cancel, _| {
                    Ok(Outcome::Ebook(ebook::open(&lib, &path, false, &cancel)?))
                });
            } else {
                self.load_pdf(path, self.reading.pdf_page, self.reading.pdf_width);
            }
        }
    }
    fn reference(&self, cx: &App) -> String {
        match self.page.as_str() {
            "flashcard" | "discover" => self
                .current_card()
                .filter(|_| self.cards_ready())
                .map(|c| {
                    if self.card_play_mode.is_chinese_first()
                        && !self.revealed
                        && !c.back.trim().is_empty()
                    {
                        c.back.trim().to_string()
                    } else {
                        format!("{}\n{}", c.front, c.back)
                    }
                })
                .unwrap_or_default(),
            "listening" if self.audio.blind.enabled => {
                self.audio.blind.reference_for(self.audio.blind_chinese)
            }
            "listening"
                if self.media.session.loop_a.is_some() && self.media.session.loop_b.is_some() =>
            {
                let (front, back) = subtitles::excerpt(
                    &self.audio.cues,
                    self.media.session.loop_a.unwrap(),
                    self.media.session.loop_b.unwrap(),
                );
                format!("选中内容：{front}\n翻译：{back}")
            }
            "listening" => self
                .audio
                .cues
                .iter()
                .map(|c| c.text.clone())
                .collect::<Vec<_>>()
                .join("\n"),
            "pdf" => self.reading.document_text.clone(),
            "ocr" => self.ocr.text.clone(),
            "speaking" => self.value(crate::InputKey::Reference, cx),
            "writing" => self
                .writing
                .as_ref()
                .map(|view| view.read(cx).reference(cx))
                .unwrap_or_default(),
            "video" => self
                .video
                .material
                .as_ref()
                .map(|m| m.text.clone())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }
    fn button(
        &self,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        let selected = match &action {
            Action::Filter(kind) => *kind == self.card_filter,
            Action::ReviewMode(due) => *due == self.due,
            Action::Saved(saved) => *saved == self.saved_only,
            Action::VideoGroupFilter(group) => *group == self.video.group,
            _ => false,
        };
        Button::new(ElementId::Name(key.into()))
            .selected(selected)
            .label(label)
            .small()
            .on_click(cx.listener(move |this, _, window, cx| {
                if matches!(
                    action,
                    Action::ManageLocalMedia(_)
                        | Action::VideoSelect(_)
                        | Action::VideoEpisodes(_)
                        | Action::CheckAudio(_)
                        | Action::VideoAsk(_)
                        | Action::VideoCopySubtitle(_)
                        | Action::VideoSentenceRepeat(..)
                        | Action::AudioCopySubtitle(..)
                        | Action::AudioBlindRevealCue(..)
                        | Action::AudioBlindHide
                        | Action::CardNoteToggle
                        | Action::CardNoteEdit
                ) {
                    cx.stop_propagation();
                }
                this.handle(action.clone(), window, cx)
            }))
    }
    fn field(&self, key: InputKey, label: &str) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_sm().child(label.to_string()))
            .child(self.inputs.render(key))
    }
    fn transport_button(
        &self,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        let button = self.button(key, label, action, cx);
        if self.page == "video" {
            button.custom(
                ButtonCustomVariant::new(cx)
                    .foreground(rgb(0xe8f0eb).into())
                    .hover(rgb(0x29483c).into())
                    .active(rgb(0x345b4b).into()),
            )
        } else {
            button
        }
    }
    fn player_icon(
        &self,
        key: &'static str,
        icon: &str,
        tip: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(key)
            .icon(Icon::new(IconName::ChevronDown).path(format!("ui/{icon}.svg")))
            .tooltip(tip)
            .small()
            .w(px(32.))
            .h(px(32.))
            .custom(
                ButtonCustomVariant::new(cx)
                    .foreground(if self.page != "video" {
                        cx.theme().foreground
                    } else {
                        rgb(0xe8f0eb).into()
                    })
                    .hover(if self.page != "video" {
                        cx.theme().accent
                    } else {
                        rgb(0x303c38).into()
                    })
                    .active(if self.page != "video" {
                        cx.theme().accent
                    } else {
                        rgb(0x41554b).into()
                    }),
            )
            .on_click(
                cx.listener(move |this, _, window, cx| this.handle(action.clone(), window, cx)),
            )
    }
    fn player_menu(
        &self,
        key: impl Into<SharedString>,
        label: String,
        options: Vec<MenuOption>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.menu_control(key, label, vec![(String::new(), options)], false, cx)
    }
    fn player_grouped_menu(
        &self,
        key: impl Into<SharedString>,
        label: String,
        groups: Vec<MenuGroup>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.menu_control(key, label, groups, false, cx)
    }
    fn surface_menu(
        &self,
        key: impl Into<SharedString>,
        label: String,
        options: Vec<MenuOption>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.menu_control(key, label, vec![(String::new(), options)], true, cx)
    }
    fn menu_control(
        &self,
        key: impl Into<SharedString>,
        label: String,
        groups: Vec<MenuGroup>,
        surface: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let focus = self.focus.clone();
        let theme_colors = matches!(self.page.as_str(), "listening" | "library");
        let variant = ButtonCustomVariant::new(cx)
            .foreground(if theme_colors {
                cx.theme().foreground
            } else {
                rgb(0xe8f0eb).into()
            })
            .hover(if theme_colors {
                cx.theme().accent
            } else {
                rgb(0x303c38).into()
            })
            .active(if theme_colors {
                cx.theme().accent
            } else {
                rgb(0x41554b).into()
            });
        let button = Button::new(key.into())
            .label(label)
            .small()
            .when(surface, |button| button.h(px(32.)).px_3());
        let button = if surface {
            button.outline()
        } else {
            button.custom(variant)
        };
        button.dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
            menu = menu.action_context(focus.clone());
            for (group_index, (heading, options)) in groups.clone().into_iter().enumerate() {
                if group_index > 0 {
                    menu = menu.separator();
                }
                if !heading.is_empty() {
                    menu = menu.item(PopupMenuItem::label(heading));
                }
                for (label, action, checked, disabled) in options {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(checked)
                            .disabled(disabled)
                            .on_click(move |_, window, cx| {
                                let view = view.clone();
                                let action = action.clone();
                                let handle = window.window_handle();
                                // Dismiss restores the menu's action context.
                                // Run afterward so actions opening an input or
                                // dialog retain their newly assigned focus.
                                cx.defer(move |cx| {
                                    let _ = handle.update(cx, move |_, window, cx| {
                                        let _ = view
                                            .update(cx, |this, cx| this.handle(action, window, cx));
                                    });
                                });
                            }),
                    );
                }
            }
            menu
        })
    }
    /// Dropdown button using the same base style as ordinary action buttons.
    fn button_menu(
        &self,
        key: impl Into<SharedString>,
        label: String,
        options: Vec<(String, Action, bool, bool)>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.selection_menu(
            Button::new(ElementId::Name(key.into()))
                .label(label)
                .small(),
            options,
            None,
            cx,
        )
    }
    fn selection_menu(
        &self,
        button: Button,
        options: Vec<MenuOption>,
        selector_width: Option<f32>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let focus = self.focus.clone();
        let anchor = if selector_width.is_some() {
            Anchor::TopLeft
        } else {
            Anchor::BottomRight
        };
        button.dropdown_menu_with_anchor(anchor, move |mut menu, window, _| {
            if let Some(width) = selector_width {
                menu = menu
                    .min_w(px(width))
                    .max_w((window.viewport_size().width - px(24.)).min(px(540.)))
                    .scrollable(true);
            }
            menu = menu.action_context(focus.clone());
            for (label, action, checked, disabled) in options.clone() {
                let view = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .checked(checked)
                        .disabled(disabled)
                        .on_click(move |_, window, cx| {
                            let view = view.clone();
                            let action = action.clone();
                            let handle = window.window_handle();
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, move |_, window, cx| {
                                    let _ =
                                        view.update(cx, |this, cx| this.handle(action, window, cx));
                                });
                            });
                        }),
                );
            }
            menu
        })
    }
    fn group_menu(
        &self,
        key: impl Into<SharedString>,
        label: String,
        options: Vec<(String, Action, bool, bool)>,
        tooltip: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let button = Button::new(ElementId::Name(key.into()))
            .label(label)
            .h(px(36.))
            .px_3()
            .min_w(px(150.))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .tooltip(tooltip)
            .border_1()
            .border_color(cx.theme().primary.opacity(0.5))
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().accent)
                    .foreground(cx.theme().primary)
                    .hover(cx.theme().primary.opacity(0.14))
                    .active(cx.theme().primary.opacity(0.22)),
            );
        self.selection_menu(button, options, None, cx)
    }

    fn player_volume(&self, cx: &Context<Self>) -> impl IntoElement {
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let paint_bounds = bounds.clone();
        let drag_bounds = bounds.clone();
        let volume = self.media.volume as f32 / 100.;
        div()
            .id("player-volume-slider")
            .w(px(64.))
            .h(px(28.))
            .cursor_pointer()
            .child(
                canvas(
                    move |area, _, _| paint_bounds.set(area),
                    move |area, _, window, _| {
                        let y = area.top() + px(12.);
                        window.paint_quad(fill(
                            Bounds::new(point(area.left(), y), size(area.size.width, px(3.))),
                            rgb(0x485750),
                        ));
                        window.paint_quad(fill(
                            Bounds::new(
                                point(area.left(), y),
                                size(area.size.width * volume, px(3.)),
                            ),
                            rgb(0xc5d9d0),
                        ));
                        window.paint_quad(fill(
                            Bounds::new(
                                point(
                                    area.left() + (area.size.width - px(6.)) * volume,
                                    y - px(2.),
                                ),
                                size(px(6.), px(7.)),
                            ),
                            rgb(0xffffff),
                        ));
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let area = bounds.get();
                    if area.size.width > px(0.) {
                        this.video.volume_dragging = true;
                        this.handle(
                            Action::Volume(
                                ((event.position.x - area.left()) / area.size.width).clamp(0., 1.)
                                    as f64
                                    * 100.,
                            ),
                            window,
                            cx,
                        );
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                    let area = drag_bounds.get();
                    if this.video.volume_dragging && event.dragging() && area.size.width > px(0.) {
                        this.handle(
                            Action::Volume(
                                ((event.position.x - area.left()) / area.size.width).clamp(0., 1.)
                                    as f64
                                    * 100.,
                            ),
                            window,
                            cx,
                        );
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.video.volume_dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.video.volume_dragging = false),
            )
    }
    fn navigation_progress(&self) -> f32 {
        let target = if self.navigation_open { 1. } else { 0. };
        let Some((started, from)) = self.navigation_motion else {
            return target;
        };
        let elapsed = (started.elapsed().as_secs_f32() / 0.24).clamp(0., 1.);
        let eased = 1. - (1. - elapsed).powi(3);
        from + (target - from) * eased
    }
}
fn clip_clock(s: f64) -> String {
    let tenths = (s.max(0.) * 10.).round() as u64;
    format!("{}.{:01}", clock(tenths as f64 / 10.), tenths % 10)
}
fn clock(s: f64) -> String {
    let n = s.max(0.) as u64;
    format!("{:02}:{:02}", n / 60, n % 60)
}
impl AppView {}
fn panel(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .rounded_2xl()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
}
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let startup = diagnostics::Startup::parse(&args)?;
    if let Some(path) = &startup.catalogue {
        fs::write(
            path,
            serde_json::to_vec_pretty(&diagnostics::Startup::catalogue())?,
        )?;
        return Ok(());
    }
    if let Some(path) = &startup.runtime {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Diagnostics::Debug::{
                GetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
            };
            // The diagnostic runs in a separate process. Return loader errors
            // as component failures even when an executable or DLL is corrupt.
            SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        }
        let report = clarora_gpui::runtime::check(path)?;
        ensure!(report.passed, "运行环境检查失败，详情见 {}", path.display());
        return Ok(());
    }
    #[cfg(windows)]
    let _instance = match acquire_single_instance() {
        Ok(Some(guard)) => guard,
        Ok(None) => return Ok(()),
        Err(error) => {
            report_startup_error(&error);
            return Err(error);
        }
    };
    let root = match startup.data_dir {
        Some(path) => path,
        None => dirs::data_local_dir()
            .context("找不到本机数据目录")?
            .join("Clarora-GPUI"),
    };
    #[cfg(not(windows))]
    let _instance = if cfg!(feature = "probes") && startup.diagnostic.is_some() {
        None
    } else {
        match acquire_single_instance(&root) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => return Ok(()),
            Err(error) => {
                report_startup_error(&error);
                return Err(error);
            }
        }
    };
    #[cfg(feature = "probes")]
    let library = if let Some(launch) = &startup.diagnostic {
        launch.prepare()?
    } else {
        Library::open(root)?
    };
    #[cfg(not(feature = "probes"))]
    let library = Library::open(root)?;
    if let Err(error) = clarora_gpui::local_cache::cleanup_orphan_transcription_temp(&library) {
        eprintln!("启动清理残留转写临时文件失败：{error:#}");
    }
    let interactive = startup.diagnostic.is_none();
    let panic_path = library.root.join("last-panic.log");
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&panic_path)
        {
            let _ = writeln!(
                file,
                "{info}\n{}",
                std::backtrace::Backtrace::force_capture()
            );
        }
    }));
    gpui_kit::application()
        .with_assets(design::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            design::apply(cx);
            cx.bind_keys([
                KeyBinding::new("f11", ToggleVideoFullscreen, None),
                KeyBinding::new("space", FullscreenPlayPause, Some("VideoFullscreen")),
                KeyBinding::new("escape", ExitVideoFullscreen, Some("VideoFullscreen")),
                KeyBinding::new("f1", Shortcuts, None),
                KeyBinding::new("cmd-,", OpenSettings, None),
                KeyBinding::new("ctrl-,", OpenSettings, None),
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("ctrl-q", Quit, None),
                KeyBinding::new("cmd-shift-l", ToggleAppearance, None),
                KeyBinding::new("ctrl-shift-l", ToggleAppearance, None),
                KeyBinding::new("cmd-shift-n", ComposeSentence, None),
                KeyBinding::new("ctrl-shift-n", ComposeSentence, None),
                KeyBinding::new("cmd-shift-right", NextVideoPart, None),
                KeyBinding::new("ctrl-shift-right", NextVideoPart, None),
                KeyBinding::new("cmd-shift-left", PreviousVideoPart, None),
                KeyBinding::new("ctrl-shift-left", PreviousVideoPart, None),
                KeyBinding::new("cmd-shift-t", TranscribeVideo, None),
                KeyBinding::new("ctrl-shift-t", TranscribeVideo, None),
                KeyBinding::new("cmd-c", CopySubtitleSelection, Some("SubtitleText")),
                KeyBinding::new("ctrl-c", CopySubtitleSelection, Some("SubtitleText")),
                KeyBinding::new("cmd-c", CopyTranscriptSelection, Some("Clarora")),
                KeyBinding::new("ctrl-c", CopyTranscriptSelection, Some("Clarora")),
                KeyBinding::new("escape", ClearSubtitleSelection, Some("SubtitleText")),
                KeyBinding::new("cmd-o", OpenFile, None),
                KeyBinding::new("ctrl-o", OpenFile, None),
                KeyBinding::new("cmd-b", ToggleNavigation, None),
                KeyBinding::new("ctrl-b", ToggleNavigation, None),
                KeyBinding::new("cmd-j", ToggleAssistant, None),
                KeyBinding::new("ctrl-j", ToggleAssistant, None),
                KeyBinding::new("cmd-shift-u", QuoteSelectedText, None),
                KeyBinding::new("ctrl-shift-u", QuoteSelectedText, None),
                KeyBinding::new("cmd-shift-i", ToggleFloatingWindow, None),
                KeyBinding::new("ctrl-shift-i", ToggleFloatingWindow, None),
                KeyBinding::new("cmd-enter", AskAi, Some("Clarora && !Input")),
                KeyBinding::new("ctrl-enter", AskAi, Some("Clarora && !Input")),
                KeyBinding::new("cmd-n", NewChat, None),
                KeyBinding::new("ctrl-n", NewChat, None),
                KeyBinding::new("cmd-right", Forward, None),
                KeyBinding::new("ctrl-right", Forward, None),
                KeyBinding::new("cmd-left", Backward, None),
                KeyBinding::new("pageup", ReadingPageUp, None),
                KeyBinding::new("pagedown", ReadingPageDown, None),
                KeyBinding::new("ctrl-left", Backward, None),
                KeyBinding::new("cmd-=", PdfZoomIn, None),
                KeyBinding::new("ctrl-=", PdfZoomIn, None),
                KeyBinding::new("cmd--", PdfZoomOut, None),
                KeyBinding::new("ctrl--", PdfZoomOut, None),
            ]);
            cx.set_menus(vec![
                Menu {
                    name: "Clarora".into(),
                    disabled: false,
                    items: vec![
                        MenuItem::action("键盘快捷键", Shortcuts),
                        MenuItem::action("设置…", OpenSettings),
                        MenuItem::action("显示或隐藏左侧导航", ToggleNavigation),
                        MenuItem::action("切换浅色 / 深色", ToggleAppearance),
                        MenuItem::action("取消当前任务", CancelTask),
                        MenuItem::action("退出 Clarora", Quit),
                    ],
                },
                Menu {
                    name: "文件".into(),
                    disabled: false,
                    items: vec![
                        MenuItem::action("打开或导入…", OpenFile),
                        MenuItem::action("新建句子卡", ComposeSentence),
                        MenuItem::action("生成视频字幕", TranscribeVideo),
                        MenuItem::action("视频全屏 / 退出全屏", ToggleVideoFullscreen),
                        MenuItem::action("展开或收起 A–B 精听", ToggleVideoPrecision),
                        MenuItem::action("设置视频 A 起点", MarkVideoA),
                        MenuItem::action("设置视频 B 终点", MarkVideoB),
                        MenuItem::action("清除视频 A/B", ClearVideoLoop),
                        MenuItem::action("重听当前视频字幕句", RepeatVideoCue),
                        MenuItem::action("上一句视频字幕", PreviousVideoSentence),
                        MenuItem::action("下一句视频字幕", NextVideoSentence),
                        MenuItem::action("读取 bilibili 分P列表", ReadVideoParts),
                        MenuItem::action("上一P", PreviousVideoPart),
                        MenuItem::action("下一P", NextVideoPart),
                        MenuItem::action("上一项", Backward),
                        MenuItem::action("下一项", Forward),
                        MenuItem::action("放大文档 / 字号", PdfZoomIn),
                        MenuItem::action("缩小文档 / 字号", PdfZoomOut),
                    ],
                },
                Menu {
                    name: "听力".into(),
                    disabled: false,
                    items: vec![
                        MenuItem::action("切换字幕 / 盲听", ToggleBlindListening),
                        MenuItem::action("看刚才一句", RevealBlindSentence),
                        MenuItem::action("继续盲听", ResumeBlindListening),
                        MenuItem::action("从头再听", RestartBlindListening),
                        MenuItem::action("查看全文（暂停）", ViewAudioTranscript),
                    ],
                },
                Menu {
                    name: "AI".into(),
                    disabled: false,
                    items: vec![
                        MenuItem::action("下载当前表单的本地语音模型", DownloadLocalModel),
                        MenuItem::action("显示或隐藏助手", ToggleAssistant),
                        MenuItem::action("显示或隐藏悬浮窗", ToggleFloatingWindow),
                        MenuItem::action("向当前视频字幕提问", AskVideoCurrent),
                        MenuItem::action("向当前视频的英文全文提问", AskVideoAll),
                        MenuItem::action("新会话", NewChat),
                        MenuItem::action("发送问题", AskAi),
                    ],
                },
            ]);
            let bounds = Bounds::centered(None, size(px(1240.), px(860.)), cx);
            let quit_view: std::rc::Rc<std::cell::RefCell<Option<WeakEntity<AppView>>>> =
                std::rc::Rc::new(std::cell::RefCell::new(None));
            let quit_slot = quit_view.clone();
            let main_slot: std::rc::Rc<std::cell::RefCell<Option<WindowId>>> =
                std::rc::Rc::new(std::cell::RefCell::new(None));
            let closed_slot = main_slot.clone();
            let ctor_main_slot = main_slot.clone();
            cx.on_action(move |_: &Quit, cx| {
                if let Some(view) = quit_slot.borrow().as_ref() {
                    let _ = view.update(cx, |this, cx| this.prepare_close(cx));
                }
            });
            cx.on_window_closed(move |cx, closed| {
                if let Some(main_id) = *closed_slot.borrow()
                    && (closed == main_id || !cx.windows().iter().any(|w| w.window_id() == main_id))
                {
                    cx.quit();
                }
            })
            .detach();
            #[cfg(feature = "probes")]
            let diagnostic = startup.diagnostic;
            let main_task = cx.open_window(
                WindowOptions {
                    show: interactive,
                    focus: interactive,
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Clarora".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    *ctor_main_slot.borrow_mut() = Some(window.window_handle().window_id());
                    let view = cx.new(|cx| {
                        #[allow(unused_mut)]
                        let mut view = AppView::new(
                            library,
                            if interactive {
                                Default::default()
                            } else {
                                clarora_gpui::telemetry::Client::disabled()
                            },
                            window,
                            cx,
                        );
                        #[cfg(feature = "probes")]
                        if let Some(launch) = &diagnostic {
                            view.diagnostic = Some(launch.start());
                        }
                        view
                    });
                    *quit_view.borrow_mut() = Some(view.downgrade());
                    let focus = view.read(cx).focus.clone();
                    focus.focus(window, cx);
                    cx.new(|cx| Root::new(view, window, cx))
                },
            );
            cx.spawn(async move |cx| match main_task.await {
                Ok(main) => {
                    let main_id = main.window_id();
                    *main_slot.borrow_mut() = Some(main_id);
                    if interactive {
                        cx.update(|cx| {
                            if cx.windows().iter().any(|w| w.window_id() == main_id) {
                                cx.activate(true);
                            }
                        });
                    }
                }
                Err(error) => {
                    report_startup_error(&error);
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    Ok(())
}

#[cfg(not(windows))]
struct SingleInstance {
    _file: std::fs::File,
}

#[cfg(not(windows))]
fn acquire_single_instance(root: &Path) -> Result<Option<SingleInstance>> {
    use fs2::FileExt;
    fs::create_dir_all(root)?;
    let path = root.join(".instance.lock");
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .with_context(|| format!("无法打开单实例锁 {}", path.display()))?;
    match file.try_lock_exclusive() {
        Ok(()) => Ok(Some(SingleInstance { _file: file })),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            #[cfg(target_os = "macos")]
            activate_existing_app();
            Ok(None)
        }
        Err(error) => Err(error).with_context(|| format!("无法锁定 {}", path.display())),
    }
}

#[cfg(target_os = "macos")]
fn activate_existing_app() {
    use std::process::{Command, Stdio};
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(bundle) = exe.ancestors().find(|path| {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
    }) else {
        return;
    };
    let _ = Command::new("/usr/bin/open")
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
struct SingleInstance(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn acquire_single_instance() -> Result<Option<SingleInstance>> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, MB_ICONINFORMATION, MB_OK, MessageBoxW, SW_RESTORE, SetForegroundWindow,
        ShowWindow,
    };
    let name = wide("Clarora-GPUI-SingleInstance");
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    ensure!(!handle.is_null(), "无法创建单实例互斥量");
    if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) {
        unsafe { CloseHandle(handle) };
        let title = wide("Clarora");
        let window = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if window.is_null() {
            let text = wide("Clarora 已在运行，请从任务栏切换。");
            let caption = wide("Clarora");
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    text.as_ptr(),
                    caption.as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        } else {
            unsafe {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
        }
        return Ok(None);
    }
    Ok(Some(SingleInstance(handle)))
}

fn report_startup_error(error: &anyhow::Error) {
    let message = format!("{error:#}");
    if let Some(root) = dirs::data_local_dir() {
        let path = root.join("Clarora-GPUI").join("startup-error.log");
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&path, &message);
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let text = wide(&format!(
            "Clarora 无法打开窗口。\n\n{message}\n\n日志：%LOCALAPPDATA%\\Clarora-GPUI\\startup-error.log"
        ));
        let caption = wide("Clarora 启动失败");
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
}

impl Drop for AppView {
    fn drop(&mut self) {
        self.telemetry_shutdown();
        if let Some(cancel) = self.tasks.foreground.cancel_token() {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Some(cancel) = &self.audio.waveform_cancel {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Err(error) = self.flush_browser_usage() {
            eprintln!("退出时 Chrome 使用时长保存失败：{error:#}");
        }
        self.save_media_position();
        self.flush_media_stats();
    }
}
