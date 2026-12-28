//! Debug-only native diagnostic probes consolidated under a single module root.

pub(crate) mod assistant_compare_probe;
pub(crate) mod assistant_latency_probe;
pub(crate) mod assistant_selection_probe;
pub(crate) mod audio_boundary_probe;
pub(crate) mod audio_remove_probe;
pub(crate) mod audio_repeat_probe;
pub(crate) mod audio_selection_probe;
pub(crate) mod audio_sense_groups_probe;
pub(crate) mod audio_subtitles_probe;
pub(crate) mod backup_progress_probe;
pub(crate) mod flashcard_resume_probe;
pub(crate) mod flashcard_shortcut_probe;
pub(crate) mod focus_mode_probe;
pub(crate) mod model_navigation_probe;
pub(crate) mod native_probe_input;
pub(crate) mod playback_session_probe;
pub(crate) mod sentence_search_probe;
pub(crate) mod skill_ui_probe;
pub(crate) mod subtitle_workbench_probe;
pub(crate) mod task_lifecycle_probe;
pub(crate) mod ui_controller_probe;
pub(crate) mod ui_smoke_probe;
pub(crate) mod video_resume_probe;
