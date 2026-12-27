//! Audio sense-group background jobs, persistence and native range playback state.
use super::*;
use clarora_gpui::audio_sense_groups as sense;
use clarora_gpui::audio_sense_groups_ai as sense_ai;
use clarora_gpui::playback_session::Lease;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Preparing,
    ReadingCues,
    Segmenting { current: u32, total: u32 },
    Aligning,
    Saving,
}
impl Stage {
    fn from_progress(progress: sense_ai::GenerationProgress) -> Self {
        match progress {
            sense_ai::GenerationProgress::Preparing => Self::Preparing,
            sense_ai::GenerationProgress::ReadingCues => Self::ReadingCues,
            sense_ai::GenerationProgress::Segmenting { current, total } => {
                Self::Segmenting { current, total }
            }
            sense_ai::GenerationProgress::Aligning => Self::Aligning,
        }
    }
    pub(super) fn detail(self, ui: UiLang) -> String {
        match self {
            Self::Preparing => ui.text("正在准备音频…", "Preparando el audio…").into(),
            Self::ReadingCues => ui.text("正在读取字幕…", "Leyendo los subtítulos…").into(),
            Self::Segmenting { current, total } => match ui {
                UiLang::Zh => format!("正在分段 {current}/{total}…"),
                UiLang::Es => format!("Segmentando {current} de {total}…"),
            },
            Self::Aligning => ui.text("正在对齐…", "Alineando…").into(),
            Self::Saving => ui.text("正在保存…", "Guardando…").into(),
        }
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(super) struct JobTarget {
    pub(super) audio_id: String,
    pub(super) job_token: String,
    pub(super) source: sense::Source,
    pub(super) provider_label: String,
    pub(super) model: String,
    pub(super) provider_revision: String,
    pub(super) library_generation: u64,
}

pub(super) enum WorkerOutcome {
    Ready(Box<sense_ai::GeneratedDraft>),
    Empty,
}

#[derive(Default)]
pub(super) struct SenseTaskState {
    pub(super) lane: task_runtime::Lane<Stage, WorkerOutcome>,
    pub(super) notice: Option<TaskNotice>,
    pub(super) target: Option<JobTarget>,
    pub(super) pending_delete: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PracticePhase {
    Loading,
    Paused,
    Playing,
    Ended,
}

#[derive(Clone)]
pub(super) struct Practice {
    pub(super) audio_id: String,
    pub(super) set: sense::SavedSet,
    pub(super) revision: String,
    pub(super) segment_index: usize,
    pub(super) policy: sense::Policy,
    pub(super) lease: Option<Lease>,
    pub(super) next_request_id: u64,
    pub(super) expected_request_id: u64,
    pub(super) phase: PracticePhase,
    pub(super) loaded: bool,
    pub(super) end_handled: bool,
    pub(super) position_ms: u64,
    pub(super) pending_play: Option<bool>,
    pub(super) anchor_position: f64,
    pub(super) saved_repeat_mode: PlaybackMode,
    pub(super) saved_loop: Option<(f64, f64)>,
    pub(super) opened_at: Instant,
}

impl Practice {
    pub(super) fn segments(&self) -> &[sense::Segment] {
        &self.set.payload.segments
    }
    pub(super) fn current_segment(&self) -> Option<&sense::Segment> {
        self.set.payload.segments.get(self.segment_index)
    }
}

pub(super) struct SenseState {
    pub(super) loaded_audio: String,
    pub(super) saved: Option<sense::SavedSet>,
    pub(super) set_incompatible: bool,
    pub(super) progress: Option<sense::Progress>,
    pub(super) job: Option<sense::JobMarker>,
    pub(super) practice: Option<Practice>,
    pub(super) stale_revision: Option<String>,
    pub(super) last_saved: Option<(String, usize, u64, sense::Policy)>,
    pub(super) last_save_at: Option<Instant>,
    pub(super) next_request_id: u64,
    pub(super) library_generation: u64,
    pub(super) scroll: UniformListScrollHandle,
}
impl Default for SenseState {
    fn default() -> Self {
        Self {
            loaded_audio: String::new(),
            saved: None,
            set_incompatible: false,
            progress: None,
            job: None,
            practice: None,
            stale_revision: None,
            last_saved: None,
            last_save_at: None,
            next_request_id: 1,
            library_generation: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }
}

fn sense_error_text(code: &str, ui: UiLang) -> String {
    match code {
        "cancelled" => ui.text("已取消生成。", "Se canceló la generación.").into(),
        "auth" => ui
            .text(
                "连接未授权，请检查凭证或模型权限。",
                "La conexión no está autorizada. Revisa las credenciales o los permisos del modelo.",
            )
            .into(),
        "unsupported_audio" => ui
            .text(
                "此模型不支持音频输入。",
                "Este modelo no admite la entrada de audio.",
            )
            .into(),
        "too_short" => ui
            .text(
                "音频不到 5 秒，可继续整篇播放。",
                "El audio dura menos de 5 segundos. Puedes reproducirlo completo.",
            )
            .into(),
        "too_long" => ui
            .text(
                "音频超过 60 分钟，请选择较短的音频。",
                "El audio supera los 60 minutos. Elige uno más corto.",
            )
            .into(),
        "no_speech" => ui
            .text(
                "未找到可用于分段的语音。",
                "No se ha encontrado voz que se pueda segmentar.",
            )
            .into(),
        "no_source_cues" => ui
            .text(
                "需要带时间戳的原文字幕。",
                "Se necesitan subtítulos originales sincronizados.",
            )
            .into(),
        "no_breaks" | "no_alignment" | "invalid_response" => ui
            .text(
                "未获得可对齐的分段结果。",
                "No se han obtenido segmentos que se puedan alinear.",
            )
            .into(),
        "too_dense" | "too_large" => ui
            .text(
                "字幕块过密，无法按当前模型的输入限制处理。",
                "Los subtítulos son demasiado densos para los límites de entrada del modelo.",
            )
            .into(),
        "limit" => ui
            .text(
                "已超出本次任务的处理上限。",
                "Se ha alcanzado el límite de procesamiento de esta tarea.",
            )
            .into(),
        "stale" => ui
            .text(
                "音频或原文字幕已变更，请重新生成。",
                "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
            )
            .into(),
        "busy" | "unavailable" | "retryable" => ui
            .text(
                "服务暂时繁忙，请稍后重试。",
                "El servicio está ocupado. Vuelve a intentarlo más tarde.",
            )
            .into(),
        _ => ui
            .text(
                "生成失败。",
                "No se han podido generar los grupos.",
            )
            .into(),
    }
}

fn stage_detail_for_ui(ui: UiLang, detail: &str) -> String {
    let zh = [
        ("正在准备音频…", Stage::Preparing),
        ("正在读取字幕…", Stage::ReadingCues),
        ("正在对齐…", Stage::Aligning),
    ];
    for (label, stage) in zh {
        if detail == label {
            return stage.detail(ui);
        }
    }
    if detail.starts_with("正在分段 ")
        && ui == UiLang::Es
        && let Some(rest) = detail.strip_prefix("正在分段 ")
        && let Some((current, total)) = rest.trim_end_matches('…').split_once('/')
    {
        return format!("Segmentando {current} de {total}…");
    }
    detail.to_string()
}

impl AppView {
    pub(super) fn sense_active(&self) -> bool {
        self.audio.sense.practice.is_some()
    }

    pub(super) fn sense_current_set(&self) -> Option<&sense::SavedSet> {
        self.audio
            .sense
            .practice
            .as_ref()
            .map(|practice| &practice.set)
            .or(self.audio.sense.saved.as_ref())
    }

    pub(super) fn sense_current_practice(&self) -> Option<&Practice> {
        self.audio.sense.practice.as_ref()
    }

    pub(super) fn sense_task_working_for(&self, audio_id: &str) -> bool {
        self.tasks.audio_sense_groups.lane.is_running()
            && self
                .tasks
                .audio_sense_groups
                .target
                .as_ref()
                .is_some_and(|target| target.audio_id == audio_id)
    }

    pub(super) fn sync_audio_sense_groups(&mut self) {
        let audio_id = self.audio.current_id.clone();
        if self.audio.sense.loaded_audio == audio_id {
            return;
        }
        if self
            .audio
            .sense
            .practice
            .as_ref()
            .is_some_and(|practice| practice.audio_id != audio_id)
        {
            let _ = self.exit_audio_sense_groups(false);
        }
        self.audio.sense.loaded_audio = audio_id.clone();
        self.audio.sense.saved = None;
        self.audio.sense.set_incompatible = false;
        self.audio.sense.progress = None;
        self.audio.sense.job = None;
        self.audio.sense.stale_revision = None;
        self.audio.sense.last_saved = None;
        self.audio.sense.last_save_at = None;
        if audio_id.is_empty() {
            return;
        }
        match sense::load_set(&self.lib, &audio_id) {
            Ok(sense::SetLoad::Ready(set)) => {
                self.audio.sense.progress =
                    sense::load_progress(&self.lib, &audio_id, &set.revision)
                        .ok()
                        .flatten();
                self.audio.sense.last_saved = self
                    .audio
                    .sense
                    .progress
                    .as_ref()
                    .map(|p| (p.revision.clone(), p.segment_index, p.position_ms, p.policy));
                self.audio.sense.saved = Some(set);
            }
            Ok(sense::SetLoad::Incompatible) => {
                self.audio.sense.set_incompatible = true;
            }
            Ok(sense::SetLoad::None) => {}
            Err(_) => {
                self.audio.sense.set_incompatible = true;
            }
        }
        self.audio.sense.job = sense::load_job(&self.lib, &audio_id).ok().flatten();
    }

    pub(super) fn reload_audio_sense_groups_current(&mut self) {
        self.audio.sense.loaded_audio.clear();
        self.sync_audio_sense_groups();
    }

    /// Freshness verification for entering practice; hashing runs here once
    /// the user explicitly chooses the saved result.
    pub(super) fn verify_sense_set_fresh(&self, set: &sense::SavedSet) -> bool {
        if set.audio_id != self.audio.current_id {
            return false;
        }
        let Some(row) = self.selected() else {
            return false;
        };
        let path = PathBuf::from(text(&row, "audio_uri"));
        if !path.is_file() {
            return false;
        }
        let Ok((sha, _)) = sense::sha256_file(&path) else {
            return false;
        };
        if sha != set.media_sha256 {
            return false;
        }
        match set.source {
            sense::Source::NativeAudio => true,
            sense::Source::TimedCues => {
                if set.original_cue_sha256.as_deref().is_none() {
                    return false;
                }
                let current = sense::cues_sha256(&self.audio.cues);
                set.original_cue_sha256.as_deref() == Some(current.as_str())
            }
        }
    }

    pub(super) fn sense_probe_duration_ms(&self) -> Option<u64> {
        if self.media.session.is_audio(&self.audio.current_id)
            && self.media.snapshot.duration.is_finite()
            && self.media.snapshot.duration > 0.
        {
            return Some((self.media.snapshot.duration * 1000.).round() as u64);
        }
        None
    }

    pub(super) fn open_audio_sense_groups_entry(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(self.page == "listening", "请先进入音频学习");
        ensure!(!self.audio.current_id.is_empty(), "请先选择音频");
        ensure!(
            !self.audio.blind.enabled && !self.audio.clip_mode && self.audio.review.is_none(),
            "{}",
            self.ui_lang.text(
                "请先退出当前练习模式。",
                "Sal primero del modo de práctica actual."
            )
        );
        if self.sense_active() {
            return Ok(());
        }
        if self.sense_task_working_for(&self.audio.current_id) {
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text(
                        "已有意群生成任务。",
                        "Ya se están generando grupos de sentido.",
                    )
                    .into(),
            );
            return Ok(());
        }
        if self.audio.sense.set_incompatible {
            self.report_status(
                FeedbackKind::Error,
                self.ui_lang
                    .text(
                        "当前版本无法读取这些意群。",
                        "Esta versión no puede leer estos grupos de sentido.",
                    )
                    .into(),
            );
            return Ok(());
        }
        if let Some(set) = self.audio.sense.saved.clone() {
            if self.verify_sense_set_fresh(&set) {
                self.audio.sense.stale_revision = None;
                return self.enter_audio_sense_groups(None, window, cx);
            }
            self.audio.sense.stale_revision = Some(set.revision.clone());
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text(
                        "音频或原文字幕已变更，请重新生成。",
                        "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                    )
                    .into(),
            );
            return self.open_audio_sense_groups_dialog(Some(set.source), true, window, cx);
        }
        let interrupted = self
            .audio
            .sense
            .job
            .as_ref()
            .is_some_and(|job| job.state == sense::JobState::Interrupted);
        if interrupted {
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text("上次生成已中断。", "La generación anterior se interrumpió.")
                    .into(),
            );
        }
        self.open_audio_sense_groups_dialog(None, false, window, cx)
    }

    pub(super) fn start_audio_sense_groups_generation(
        &mut self,
        source: sense::Source,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let ui = self.ui_lang;
        ensure!(self.page == "listening", "请先进入音频学习");
        ensure!(!self.audio.current_id.is_empty(), "请先选择音频");
        if self.tasks.audio_sense_groups.lane.is_running() {
            self.report_status(
                FeedbackKind::Info,
                ui.text(
                    "已有意群生成任务。",
                    "Ya se están generando grupos de sentido.",
                )
                .into(),
            );
            return Ok(());
        }
        if self
            .tasks
            .audio_subtitles
            .working_audio(&self.audio.current_id)
        {
            self.report_status(
                FeedbackKind::Error,
                ui.text(
                    "正在处理此音频的字幕，完成后可生成意群。",
                    "Se están procesando los subtítulos de este audio. Después podrás generar los grupos.",
                )
                .into(),
            );
            return Ok(());
        }
        let caps = sense_ai::capabilities(&self.lib);
        let Some(provider) = caps.provider.clone() else {
            self.report_status(
                FeedbackKind::Error,
                ui.text("请先配置 AI 模型。", "Configura primero un modelo de IA.")
                    .into(),
            );
            return Ok(());
        };
        if !caps.configured {
            self.report_status(
                FeedbackKind::Error,
                ui.text("请先配置 AI 模型。", "Configura primero un modelo de IA.")
                    .into(),
            );
            return Ok(());
        }
        if source == sense::Source::NativeAudio && !caps.can_audio {
            let message = if caps.audio_unsupported {
                ui.text(
                    "此模型不支持音频输入。",
                    "Este modelo no admite la entrada de audio.",
                )
            } else {
                ui.text(
                    "此配置暂未验证音频输入，可使用带时间戳字幕。",
                    "La entrada de audio aún no está verificada para esta configuración. Puedes usar subtítulos sincronizados.",
                )
            };
            self.report_status(FeedbackKind::Error, message.into());
            return Ok(());
        }
        if source == sense::Source::TimedCues {
            if !caps.can_text {
                self.report_status(
                    FeedbackKind::Error,
                    ui.text(
                        "此配置暂未验证音频输入，可使用带时间戳字幕。",
                        "La entrada de audio aún no está verificada para esta configuración. Puedes usar subtítulos sincronizados.",
                    )
                    .into(),
                );
                return Ok(());
            }
            if sense::prepare_timed_cues(&self.audio.cues, u64::MAX / 2).is_empty() {
                self.report_status(
                    FeedbackKind::Error,
                    ui.text(
                        "需要带时间戳的原文字幕。",
                        "Se necesitan subtítulos originales sincronizados.",
                    )
                    .into(),
                );
                return Ok(());
            }
        }
        let audio_id = self.audio.current_id.clone();
        let row = self.selected().context("音频不存在")?;
        ensure!(text(&row, "id") == audio_id, "音频已不存在，请重新选择");
        let job_token = id();
        sense::create_job(&self.lib, &audio_id, &job_token)?;
        let target = JobTarget {
            audio_id: audio_id.clone(),
            job_token: job_token.clone(),
            source,
            provider_label: provider.label.clone(),
            model: provider.model.clone(),
            provider_revision: provider.revision.clone(),
            library_generation: self.audio.sense.library_generation,
        };
        let request = sense_ai::GenerationRequest {
            audio_id: audio_id.clone(),
            job_token: job_token.clone(),
            source,
            provider: provider.clone(),
        };
        let lib = self.lib.clone();
        if let Err(error) = self.tasks.audio_sense_groups.lane.spawn(
            TaskScope::Application,
            move |cancel, report| {
                let outcome = sense_ai::run_generation(&lib, request, &cancel, |progress| {
                    let _ = report.send(Stage::from_progress(progress));
                });
                match outcome {
                    Ok(sense_ai::GenerationResult::Ready(draft)) => Ok(WorkerOutcome::Ready(draft)),
                    Ok(sense_ai::GenerationResult::Empty) => Ok(WorkerOutcome::Empty),
                    Err(error) => Err(error.code().to_string()),
                }
            },
        ) {
            let _ = sense::delete_job(&self.lib, &audio_id, &job_token);
            return Err(anyhow::anyhow!("无法启动意群任务：{error:#}"));
        }
        self.tasks.audio_sense_groups.target = Some(target);
        self.tasks.audio_sense_groups.pending_delete = None;
        self.audio.sense.stale_revision = None;
        self.audio.sense.job = sense::load_job(&self.lib, &audio_id).ok().flatten();
        let notice = TaskNotice::new(
            match ui {
                UiLang::Zh => "生成意群",
                UiLang::Es => "Generar grupos de sentido",
            },
            &Stage::Preparing.detail(ui),
        )
        .with_model(format!("{} · {}", provider.label, provider.model));
        self.tasks.audio_sense_groups.notice = Some(notice);
        self.report_status(FeedbackKind::Progress, "正在生成意群…".into());
        cx.notify();
        Ok(())
    }

    pub(super) fn cancel_audio_sense_groups(&mut self, token: &str) {
        let matches = self
            .tasks
            .audio_sense_groups
            .target
            .as_ref()
            .is_some_and(|target| target.job_token == token);
        if !matches {
            return;
        }
        if self.tasks.audio_sense_groups.lane.is_running() {
            self.tasks.audio_sense_groups.lane.cancel();
            if let Some(notice) = self
                .tasks
                .audio_sense_groups
                .notice
                .as_mut()
                .filter(|n| n.state == TaskState::Running)
            {
                notice.state = TaskState::Cancelling;
                notice.detail = self.ui_lang.text("正在取消…", "Cancelando…").into();
            }
            self.report_status(FeedbackKind::Progress, "正在取消…".into());
        }
    }

    pub(super) fn dismiss_audio_sense_groups_notice(&mut self) {
        if !self.tasks.audio_sense_groups.lane.is_running()
            && self
                .tasks
                .audio_sense_groups
                .notice
                .as_ref()
                .is_some_and(|n| !n.active())
        {
            self.tasks.audio_sense_groups.notice = None;
        }
    }

    pub(super) fn enter_audio_sense_groups(
        &mut self,
        preferred_index: Option<usize>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(self.page == "listening", "请先进入音频学习");
        ensure!(!self.audio.current_id.is_empty(), "请先选择音频");
        ensure!(
            !self.audio.blind.enabled && !self.audio.clip_mode && self.audio.review.is_none(),
            "{}",
            self.ui_lang.text(
                "请先退出当前练习模式。",
                "Sal primero del modo de práctica actual."
            )
        );
        let Some(set) = self.audio.sense.saved.clone() else {
            return Err(anyhow::anyhow!("还没有生成意群。"));
        };
        ensure!(set.audio_id == self.audio.current_id, "音频已切换");
        if !self.verify_sense_set_fresh(&set) {
            self.audio.sense.stale_revision = Some(set.revision.clone());
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text(
                        "音频或原文字幕已变更，请重新生成。",
                        "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                    )
                    .into(),
            );
            return Err(anyhow::anyhow!(
                "{}",
                self.ui_lang
                    .text("音频或原文字幕已变更，请重新生成。", "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.")
            ));
        }
        let Some(row) = self.selected() else {
            return Err(anyhow::anyhow!("音频不存在"));
        };
        let path = PathBuf::from(text(&row, "audio_uri"));
        ensure!(path.is_file(), "无法读取音频文件");
        let anchor_position = if self.media.session.is_audio(&self.audio.current_id) {
            self.media.snapshot.position.max(0.)
        } else {
            0.
        };
        let saved_repeat_mode = self.audio.repeat_mode;
        let saved_loop = self
            .media
            .session
            .loop_a
            .zip(self.media.session.loop_b)
            .filter(|(a, b)| a.is_finite() && b.is_finite() && *a >= 0. && b > a)
            .filter(|_| self.media.session.is_audio(&self.audio.current_id));
        self.reset_audio_sentence_request();
        self.invalidate_blind();
        self.subtitle_text.borrow_mut().clear();
        self.audio.review = None;
        self.audio.clip_mode = false;
        self.audio.tools_open = false;
        self.audio.repeat_mode = PlaybackMode::Normal;
        self.media.session.mode = PlaybackMode::Normal;
        self.media.session.loop_a = None;
        self.media.session.loop_b = None;
        self.media.session.end_handled = false;
        let progress = self
            .audio
            .sense
            .progress
            .clone()
            .filter(|p| p.revision == set.revision)
            .filter(|p| p.segment_index < set.payload.segments.len());
        let (segment_index, position_ms, policy) = if let Some(index) = preferred_index {
            let index = index.min(set.payload.segments.len().saturating_sub(1));
            let seg = &set.payload.segments[index];
            (
                index,
                seg.start_ms,
                progress
                    .as_ref()
                    .map(|p| p.policy)
                    .unwrap_or(sense::Policy::Stop),
            )
        } else if let Some(progress) = progress {
            (
                progress.segment_index,
                progress.position_ms,
                progress.policy,
            )
        } else {
            let anchor_ms = (anchor_position * 1000.).round().max(0.) as u64;
            let index = set
                .payload
                .segments
                .iter()
                .position(|seg| anchor_ms >= seg.start_ms && anchor_ms < seg.end_ms)
                .or_else(|| {
                    set.payload
                        .segments
                        .iter()
                        .position(|seg| seg.end_ms > anchor_ms)
                })
                .unwrap_or(set.payload.segments.len().saturating_sub(1));
            let seg = &set.payload.segments[index];
            let pos = anchor_ms.clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
            (index, pos, sense::Policy::Stop)
        };
        let seg = &set.payload.segments[segment_index];
        let position_ms = position_ms.clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
        let end_sec = seg.end_ms as f64 / 1000.;
        let revision = set.revision.clone();
        let mut practice = Practice {
            audio_id: set.audio_id.clone(),
            set,
            revision,
            segment_index,
            policy,
            lease: None,
            next_request_id: self.audio.sense.next_request_id,
            expected_request_id: 0,
            phase: PracticePhase::Loading,
            loaded: false,
            end_handled: false,
            position_ms,
            pending_play: Some(false),
            anchor_position,
            saved_repeat_mode,
            saved_loop,
            opened_at: Instant::now(),
        };
        let request_id = self.audio.sense.next_request_id.max(1);
        self.audio.sense.next_request_id = request_id.wrapping_add(1).max(1);
        practice.next_request_id = request_id.wrapping_add(1).max(1);
        let start_sec = position_ms as f64 / 1000.;
        self.media.open_range_requested(
            PlaybackOwner::Audio(practice.audio_id.clone()),
            path,
            start_sec,
            end_sec,
            true,
            PlaybackMode::Normal,
            request_id,
        );
        practice.lease = self.media.session.lease();
        practice.expected_request_id = request_id;
        self.audio.sense.last_saved = None;
        self.audio.sense.last_save_at = None;
        self.audio.sense.practice = Some(practice);
        self.audio
            .sense
            .scroll
            .scroll_to_item(segment_index, ScrollStrategy::Center);
        self.persist_sense_progress(true);
        Ok(())
    }

    pub(super) fn exit_audio_sense_groups(&mut self, restore_audio: bool) -> Result<()> {
        if self.audio.sense.practice.is_none() {
            return Ok(());
        }
        self.persist_sense_progress(true);
        let Some(practice) = self.audio.sense.practice.clone() else {
            return Ok(());
        };
        self.audio.sense.practice = None;
        self.audio.sense.last_saved = None;
        self.audio.sense.last_save_at = None;
        self.subtitle_text.borrow_mut().clear();
        self.invalidate_blind();
        self.audio.repeat_mode = practice.saved_repeat_mode;
        if restore_audio && self.page == "listening" && practice.audio_id == self.audio.current_id {
            let segment = practice.current_segment();
            let position_ms = practice.position_ms.min(
                segment
                    .map(|s| s.end_ms.saturating_sub(1))
                    .unwrap_or(practice.position_ms),
            );
            let position = position_ms as f64 / 1000.;
            if let Some(row) = self.selected() {
                let path = PathBuf::from(text(&row, "audio_uri"));
                if path.is_file() {
                    self.media.open(
                        PlaybackOwner::Audio(practice.audio_id.clone()),
                        path,
                        position,
                        0.,
                        true,
                        PlaybackMode::Normal,
                    );
                    self.media.session.mode = practice.saved_repeat_mode;
                    if practice.saved_repeat_mode == PlaybackMode::Ab {
                        if let Some((a, b)) = practice.saved_loop {
                            self.media.session.loop_a = Some(a);
                            self.media.session.loop_b = Some(b);
                            self.media.session.mode = PlaybackMode::Ab;
                        } else {
                            self.media.session.mode = PlaybackMode::Normal;
                            self.audio.repeat_mode = PlaybackMode::Normal;
                        }
                    } else if practice.saved_repeat_mode.is_sentence() {
                        self.audio.pending_repeat_pause = Some(true);
                        self.audio.pending_repeat_position = Some(position);
                        self.media.session.mode = practice.saved_repeat_mode;
                    }
                    self.media.session.end_handled = false;
                    if let Err(error) = self.lib.set_setting(
                        "last_listening_position",
                        &json!({"id": practice.audio_id, "position": position}).to_string(),
                    ) {
                        self.report_status(
                            FeedbackKind::Error,
                            format!("保存播放位置失败：{error:#}"),
                        );
                    }
                }
            }
        } else {
            if self.media.session.is_audio(&practice.audio_id) {
                self.media.session.mode = practice.saved_repeat_mode;
                self.media.session.loop_a = practice.saved_loop.map(|(a, _)| a);
                self.media.session.loop_b = practice.saved_loop.map(|(_, b)| b);
                if practice.saved_repeat_mode.is_sentence() {
                    self.media.session.mode = PlaybackMode::Normal;
                }
            }
        }
        if restore_audio {
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text("已返回字幕模式。", "De vuelta a los subtítulos.")
                    .into(),
            );
        }
        Ok(())
    }

    pub(super) fn persist_sense_progress(&mut self, force: bool) {
        let Some(practice) = self.audio.sense.practice.as_ref() else {
            return;
        };
        let Some(seg) = practice.current_segment() else {
            return;
        };
        let now = Instant::now();
        if !force
            && self
                .audio
                .sense
                .last_save_at
                .is_some_and(|at| now.duration_since(at) < Duration::from_secs(5))
        {
            return;
        }
        let pos = practice
            .position_ms
            .clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
        let key = (
            practice.revision.clone(),
            practice.segment_index,
            pos,
            practice.policy,
        );
        if self.audio.sense.last_saved.as_ref() == Some(&key) {
            return;
        }
        let audio_id = practice.audio_id.clone();
        let revision = practice.revision.clone();
        let index = practice.segment_index;
        let policy = practice.policy;
        if sense::save_progress(&self.lib, &audio_id, &revision, index, pos, policy)
            .unwrap_or(false)
        {
            self.audio.sense.last_saved = Some(key);
            self.audio.sense.progress = Some(sense::Progress {
                audio_id: audio_id.clone(),
                revision: revision.clone(),
                segment_index: index,
                position_ms: pos,
                policy,
                updated_at_ms: sense::now_ms(),
            });
        }
        self.audio.sense.last_save_at = Some(now);
        if let Some(practice) = self.audio.sense.practice.as_mut() {
            practice.position_ms = pos;
        }
    }

    fn open_sense_segment(&mut self, index: usize, position_ms: u64, paused: bool) -> Result<()> {
        let ui = self.ui_lang;
        let Some(practice) = self.audio.sense.practice.as_ref() else {
            return Ok(());
        };
        let segs = &practice.set.payload.segments;
        let Some(seg) = segs.get(index) else {
            return Err(anyhow::anyhow!("意群段不存在"));
        };
        let audio_id = practice.audio_id.clone();
        let seg_start = seg.start_ms;
        let seg_end = seg.end_ms;
        let Some(row) = self
            .audio
            .audios
            .iter()
            .find(|row| text(row, "id") == audio_id)
            .cloned()
        else {
            self.report_status(
                FeedbackKind::Error,
                ui.text("音频已删除。", "El audio se ha eliminado.").into(),
            );
            let _ = self.exit_audio_sense_groups(false);
            return Ok(());
        };
        let path = PathBuf::from(text(&row, "audio_uri"));
        let position_ms = position_ms.clamp(seg_start, seg_end.saturating_sub(1));
        let request_id = self.audio.sense.next_request_id.max(1);
        self.audio.sense.next_request_id = request_id.wrapping_add(1).max(1);
        self.media.open_range_requested(
            PlaybackOwner::Audio(audio_id),
            path,
            position_ms as f64 / 1000.,
            seg_end as f64 / 1000.,
            paused,
            PlaybackMode::Normal,
            request_id,
        );
        let lease = self.media.session.lease();
        if let Some(practice) = self.audio.sense.practice.as_mut() {
            practice.next_request_id = request_id.wrapping_add(1).max(1);
            practice.expected_request_id = request_id;
            practice.lease = lease;
            practice.segment_index = index;
            practice.phase = PracticePhase::Loading;
            practice.loaded = false;
            practice.end_handled = false;
            practice.position_ms = position_ms;
            practice.pending_play = Some(!paused);
            practice.opened_at = Instant::now();
        }
        self.audio.sense.last_saved = None;
        self.audio.sense.last_save_at = None;
        self.audio
            .sense
            .scroll
            .scroll_to_item(index, ScrollStrategy::Center);
        self.persist_sense_progress(true);
        Ok(())
    }

    pub(super) fn select_audio_sense_group(&mut self, index: usize) -> Result<()> {
        let Some(practice) = self.audio.sense.practice.clone() else {
            return Ok(());
        };
        let Some(seg) = practice.segments().get(index) else {
            return Ok(());
        };
        let paused = match practice.phase {
            PracticePhase::Playing => false,
            PracticePhase::Paused | PracticePhase::Ended => true,
            PracticePhase::Loading => practice.pending_play.map(|p| !p).unwrap_or(true),
        };
        self.open_sense_segment(index, seg.start_ms, paused)
    }

    pub(super) fn step_audio_sense_group(&mut self, direction: i8) -> Result<()> {
        let Some(practice) = self.audio.sense.practice.clone() else {
            return Ok(());
        };
        if direction == 0 {
            return Ok(());
        }
        let total = practice.segments().len();
        let current = practice.segment_index;
        let next = if direction < 0 {
            current.checked_sub(1)
        } else {
            (current + 1 < total).then_some(current + 1)
        };
        let Some(next) = next else {
            self.report_status(
                FeedbackKind::Info,
                if direction < 0 {
                    self.ui_lang
                        .text("已经是第一段", "Ya es el primer segmento")
                        .to_string()
                } else {
                    self.ui_lang
                        .text("已经是最后一段", "Ya es el último segmento")
                        .to_string()
                },
            );
            return Ok(());
        };
        let paused = match practice.phase {
            PracticePhase::Playing => false,
            PracticePhase::Paused | PracticePhase::Ended => true,
            PracticePhase::Loading => practice.pending_play.map(|p| !p).unwrap_or(true),
        };
        let start = practice.segments()[next].start_ms;
        self.open_sense_segment(next, start, paused)
    }

    pub(super) fn set_audio_sense_group_policy(&mut self, policy: sense::Policy) -> Result<()> {
        let Some(practice) = self.audio.sense.practice.as_mut() else {
            return Ok(());
        };
        if practice.policy != policy {
            practice.policy = policy;
            self.persist_sense_progress(true);
        }
        Ok(())
    }

    pub(super) fn handle_audio_sense_play(&mut self) -> Result<bool> {
        if self.page != "listening" || self.audio.sense.practice.is_none() {
            return Ok(false);
        }
        let snapshot = self.media.snapshot.clone();
        let Some(practice) = self.audio.sense.practice.as_mut() else {
            return Ok(false);
        };
        if practice.phase == PracticePhase::Loading {
            let desired = !practice.pending_play.unwrap_or(false);
            practice.pending_play = Some(desired);
            return Ok(true);
        }
        if snapshot.eof || practice.phase == PracticePhase::Ended {
            let index = practice.segment_index;
            let start = practice
                .current_segment()
                .map(|seg| seg.start_ms)
                .unwrap_or(0);
            self.open_sense_segment(index, start, false)?;
            return Ok(true);
        }
        let playing = !snapshot.paused;
        if playing {
            self.media.player.set("pause", "yes");
            practice.phase = PracticePhase::Paused;
            if let Some(seg) = practice.current_segment() {
                let pos = ((snapshot.position * 1000.).round().max(0.) as u64)
                    .clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
                practice.position_ms = pos;
            }
            self.persist_sense_progress(true);
        } else {
            self.media.player.set("pause", "no");
            practice.phase = PracticePhase::Playing;
            practice.end_handled = false;
        }
        Ok(true)
    }

    pub(super) fn handle_audio_sense_seek_relative(&mut self, delta: f64) -> Result<bool> {
        if self.page != "listening" || self.audio.sense.practice.is_none() {
            return Ok(false);
        }
        ensure!(delta.is_finite(), "播放位置无效");
        let snapshot = self.media.snapshot.clone();
        let Some(practice) = self.audio.sense.practice.as_mut() else {
            return Ok(false);
        };
        let Some(seg) = practice.current_segment().cloned() else {
            return Ok(false);
        };
        let current = if practice.loaded {
            snapshot.position
        } else {
            practice.position_ms as f64 / 1000.
        };
        let target = ((current + delta) * 1000.)
            .round()
            .clamp(seg.start_ms as f64, seg.end_ms.saturating_sub(1) as f64)
            as u64;
        if practice.phase == PracticePhase::Loading && !practice.loaded {
            let index = practice.segment_index;
            let paused = practice.pending_play.map(|play| !play).unwrap_or(true);
            self.open_sense_segment(index, target, paused)?;
            return Ok(true);
        }
        self.media.player.command([
            "seek".into(),
            (target as f64 / 1000.).to_string(),
            "absolute+exact".into(),
        ]);
        practice.position_ms = target;
        if practice.phase == PracticePhase::Ended || snapshot.eof {
            practice.phase = PracticePhase::Paused;
        } else if !snapshot.eof {
            practice.end_handled = false;
        }
        self.persist_sense_progress(true);
        Ok(true)
    }

    pub(super) fn handle_audio_sense_seek_to(&mut self, time: f64) -> Result<bool> {
        if self.page != "listening" || self.audio.sense.practice.is_none() {
            return Ok(false);
        }
        ensure!(time.is_finite(), "播放位置无效");
        let snapshot = self.media.snapshot.clone();
        let Some(practice_clone) = self.audio.sense.practice.clone() else {
            return Ok(false);
        };
        let duration_ms = practice_clone.set.duration_ms;
        let target_ms = ((time.max(0.) * 1000.).round() as u64).min(duration_ms.saturating_sub(1));
        // Find containing segment or nearest legal boundary (tie goes to later).
        let segments = practice_clone.segments();
        let mut target: Option<(usize, u64)> = None;
        for (index, seg) in segments.iter().enumerate() {
            if target_ms >= seg.start_ms && target_ms < seg.end_ms {
                target = Some((index, target_ms));
                break;
            }
        }
        if target.is_none() {
            let mut best: Option<(u64, usize, u64)> = None;
            for (index, seg) in segments.iter().enumerate() {
                for (candidate_index, pos) in
                    [(index, seg.start_ms), (index, seg.end_ms.saturating_sub(1))]
                {
                    let dist = target_ms.abs_diff(pos);
                    let better = match best {
                        None => true,
                        Some((best_dist, best_index, _)) => {
                            dist < best_dist || (dist == best_dist && candidate_index >= best_index)
                        }
                    };
                    if better {
                        best = Some((dist, candidate_index, pos));
                    }
                }
            }
            if let Some((_, index, pos)) = best {
                target = Some((index, pos));
            }
        }
        let Some((index, position_ms)) = target else {
            return Ok(true);
        };
        let paused = (match practice_clone.phase {
            PracticePhase::Playing => false,
            PracticePhase::Paused | PracticePhase::Ended => true,
            PracticePhase::Loading => practice_clone
                .pending_play
                .map(|play| !play)
                .unwrap_or(true),
        }) || (snapshot.paused && practice_clone.phase != PracticePhase::Loading);
        if index == practice_clone.segment_index && practice_clone.loaded {
            let Some(seg) = practice_clone.current_segment().cloned() else {
                return Ok(false);
            };
            let position_ms = position_ms.clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
            self.media.player.command([
                "seek".into(),
                (position_ms as f64 / 1000.).to_string(),
                "absolute+exact".into(),
            ]);
            if let Some(practice) = self.audio.sense.practice.as_mut() {
                practice.position_ms = position_ms;
                if practice.phase == PracticePhase::Ended || snapshot.eof {
                    practice.phase = PracticePhase::Paused;
                } else {
                    practice.end_handled = false;
                }
            }
            self.persist_sense_progress(true);
        } else {
            self.open_sense_segment(index, position_ms, paused)?;
        }
        Ok(true)
    }

    fn handle_sense_group_end(&mut self, practice: Practice) -> bool {
        let index = practice.segment_index;
        let segments = practice.segments();
        let Some(seg) = segments.get(index).cloned() else {
            let _ = self.exit_audio_sense_groups(false);
            return true;
        };
        match practice.policy {
            sense::Policy::Stop => {
                self.media.player.set("pause", "yes");
                if let Some(practice) = self.audio.sense.practice.as_mut() {
                    practice.phase = PracticePhase::Ended;
                    practice.position_ms = seg.start_ms;
                    practice.end_handled = true;
                }
                self.persist_sense_progress(true);
                true
            }
            sense::Policy::Loop => {
                if let Err(error) = self.open_sense_segment(index, seg.start_ms, false) {
                    self.report_status(FeedbackKind::Error, format!("循环本段失败：{error:#}"));
                }
                true
            }
            sense::Policy::Advance => {
                if index + 1 < segments.len() {
                    let next = index + 1;
                    let start = segments[next].start_ms;
                    if let Err(error) = self.open_sense_segment(next, start, false) {
                        self.report_status(
                            FeedbackKind::Error,
                            format!("切换下一段失败：{error:#}"),
                        );
                    }
                } else {
                    self.media.player.set("pause", "yes");
                    if let Some(practice) = self.audio.sense.practice.as_mut() {
                        practice.phase = PracticePhase::Ended;
                        practice.position_ms = seg.start_ms;
                        practice.end_handled = true;
                    }
                    self.persist_sense_progress(true);
                }
                true
            }
        }
    }

    fn poll_sense_practice(&mut self) -> bool {
        let Some(practice) = self.audio.sense.practice.clone() else {
            return false;
        };
        if self.page != "listening" || practice.audio_id != self.audio.current_id {
            let _ = self.exit_audio_sense_groups(false);
            return true;
        }
        let Some(seg) = practice.current_segment().cloned() else {
            let _ = self.exit_audio_sense_groups(false);
            return true;
        };
        let Some(row) = self.selected() else {
            let _ = self.exit_audio_sense_groups(false);
            return true;
        };
        let path = PathBuf::from(text(&row, "audio_uri"));
        let snapshot = self.media.snapshot.clone();
        let media_owned = self.media.session.is_audio(&practice.audio_id)
            && self.media.session.lease() == practice.lease
            && self
                .media
                .session
                .path
                .as_deref()
                .is_some_and(|session_path| {
                    clarora_gpui::video_progress::same_media_path(session_path, &path)
                });
        let loaded_now = media_owned
            && snapshot.range_request_id == practice.expected_request_id
            && !snapshot.path.is_empty()
            && clarora_gpui::video_progress::same_media_path(&path, Path::new(&snapshot.path));
        if !loaded_now {
            if practice.phase == PracticePhase::Loading {
                if practice.opened_at.elapsed() >= Duration::from_millis(800)
                    && !self.media.snapshot.error.is_empty()
                {
                    let message = self.media.snapshot.error.clone();
                    let ui = self.ui_lang;
                    let _ = self.exit_audio_sense_groups(false);
                    self.report_status(
                        FeedbackKind::Error,
                        format!(
                            "{} {message}",
                            ui.text(
                                "无法读取音频或对齐原始时间轴。",
                                "No se puede leer el audio o alinear su línea de tiempo."
                            )
                        ),
                    );
                    return true;
                }
                return false;
            }
            if !media_owned && self.media.session.owner().is_some() {
                let _ = self.exit_audio_sense_groups(false);
                return true;
            }
            return false;
        }
        if practice.phase == PracticePhase::Loading {
            let duration_ok = ((snapshot.duration * 1000.).round() as i64
                - practice.set.duration_ms as i64)
                .abs()
                <= 250;
            if !duration_ok {
                let _ = self.exit_audio_sense_groups(false);
                self.audio.sense.stale_revision = Some(practice.revision.clone());
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text(
                            "音频或原文字幕已变更，请重新生成。",
                            "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                        )
                        .into(),
                );
                return true;
            }
            let pending = practice.pending_play;
            if let Some(play) = pending {
                self.media
                    .player
                    .set("pause", if play { "no" } else { "yes" });
            }
            let playing = match pending {
                Some(play) => play,
                None => !snapshot.paused,
            };
            let pos = ((snapshot.position * 1000.).round().max(0.) as u64)
                .clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
            if let Some(practice) = self.audio.sense.practice.as_mut() {
                practice.loaded = true;
                practice.phase = if playing {
                    PracticePhase::Playing
                } else {
                    PracticePhase::Paused
                };
                practice.position_ms = pos;
                practice.pending_play = None;
                practice.end_handled = false;
            }
            self.persist_sense_progress(true);
            return true;
        }
        if !practice.loaded {
            return false;
        }
        if snapshot.eof && practice.end_handled {
            return false;
        }
        let mut changed = false;
        if snapshot.eof && !practice.end_handled {
            if let Some(practice_state) = self.audio.sense.practice.as_mut() {
                practice_state.end_handled = true;
                practice_state.position_ms = seg.start_ms;
            }
            changed |= self.handle_sense_group_end(practice);
            return changed;
        }
        if !snapshot.eof && practice.end_handled {
            if let Some(practice_state) = self.audio.sense.practice.as_mut() {
                practice_state.end_handled = false;
            }
            changed = true;
        }
        let pos = ((snapshot.position * 1000.).round().max(0.) as u64)
            .clamp(seg.start_ms, seg.end_ms.saturating_sub(1));
        let new_phase = if snapshot.paused {
            PracticePhase::Paused
        } else {
            PracticePhase::Playing
        };
        if let Some(practice_state) = self.audio.sense.practice.as_mut() {
            practice_state.position_ms = pos;
            if practice_state.phase != new_phase {
                let was_playing = practice_state.phase == PracticePhase::Playing;
                practice_state.phase = new_phase;
                changed = true;
                if was_playing && new_phase != PracticePhase::Playing {
                    self.persist_sense_progress(true);
                }
            }
        }
        if new_phase == PracticePhase::Playing {
            self.persist_sense_progress(false);
        }
        changed
    }

    pub(super) fn poll_audio_sense_groups(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let ui = self.ui_lang;
        if let Some(notice) = self.tasks.audio_sense_groups.notice.as_mut() {
            if notice.state == TaskState::Running
                && self
                    .tasks
                    .audio_sense_groups
                    .lane
                    .cancel_token()
                    .is_some_and(|token| token.load(Ordering::SeqCst))
            {
                notice.state = TaskState::Cancelling;
                notice.detail = ui.text("正在取消…", "Cancelando…").into();
                changed = true;
            }
            if notice.detail.contains("正在分段")
                || notice.detail.contains("Segmentando")
                || notice.detail == "正在准备音频…"
                || notice.detail == "Preparando el audio…"
                || notice.detail == "正在读取字幕…"
                || notice.detail == "Leyendo los subtítulos…"
                || notice.detail == "正在对齐…"
                || notice.detail == "Alineando…"
            {
                let next = stage_detail_for_ui(ui, &notice.detail);
                if next != notice.detail {
                    notice.detail = next;
                    changed = true;
                }
            }
            changed |= notice.tick();
        }
        let mut events = Vec::new();
        while let Some(event) = self.tasks.audio_sense_groups.lane.poll() {
            events.push(event);
        }
        for event in events {
            match event {
                task_runtime::Event::Progress { value, .. } => {
                    changed = true;
                    if let Some(notice) = self
                        .tasks
                        .audio_sense_groups
                        .notice
                        .as_mut()
                        .filter(|notice| notice.state == TaskState::Running)
                    {
                        let detail = value.detail(ui);
                        if notice.detail != detail {
                            notice.detail = detail;
                        }
                    }
                }
                task_runtime::Event::Completed(done) => {
                    changed = true;
                    let target = self.tasks.audio_sense_groups.target.take();
                    let result = done.result;
                    let cancelled = done.cancelled;
                    if target.is_none() && cancelled {
                        continue;
                    }
                    if let Some(notice) = self.tasks.audio_sense_groups.notice.as_mut() {
                        notice.elapsed = notice.started.elapsed().as_secs();
                        notice.detail = Stage::Saving.detail(ui);
                    }
                    let mut terminal: Option<(TaskState, String)> = None;
                    let mut status_kind = FeedbackKind::Info;
                    let mut status_message = String::new();
                    match result {
                        Err(code) => {
                            if let Some(target) = &target {
                                let _ = sense::delete_job(
                                    &self.lib,
                                    &target.audio_id,
                                    &target.job_token,
                                );
                                if self.audio.current_id == target.audio_id {
                                    self.audio.sense.job =
                                        sense::load_job(&self.lib, &target.audio_id).ok().flatten();
                                }
                            }
                            if cancelled || code == "cancelled" {
                                terminal = Some((
                                    TaskState::Cancelled,
                                    ui.text("已取消生成。", "Se canceló la generación.").into(),
                                ));
                                status_message =
                                    ui.text("已取消生成。", "Se canceló la generación.").into();
                            } else {
                                let detail = sense_error_text(&code, ui);
                                terminal = Some((TaskState::Failed, detail.clone()));
                                status_kind = FeedbackKind::Error;
                                status_message = detail;
                            }
                        }
                        Ok(WorkerOutcome::Empty) => {
                            if let Some(target) = &target {
                                let _ = sense::delete_job(
                                    &self.lib,
                                    &target.audio_id,
                                    &target.job_token,
                                );
                                if self.audio.current_id == target.audio_id {
                                    self.audio.sense.job =
                                        sense::load_job(&self.lib, &target.audio_id).ok().flatten();
                                }
                            }
                            let detail = ui
                                .text(
                                    "未找到可用于分段的语音。",
                                    "No se ha encontrado voz que se pueda segmentar.",
                                )
                                .to_string();
                            terminal = Some((TaskState::Succeeded, detail.clone()));
                            status_message = detail;
                        }
                        Ok(WorkerOutcome::Ready(draft)) => {
                            let pending_delete = target.as_ref().is_some_and(|target| {
                                self.tasks.audio_sense_groups.pending_delete.as_deref()
                                    == Some(target.audio_id.as_str())
                            });
                            let stale_target = target.as_ref().is_none_or(|target| {
                                target.library_generation != self.audio.sense.library_generation
                            });
                            if cancelled || pending_delete || stale_target {
                                if let Some(target) = &target {
                                    let _ = sense::delete_job(
                                        &self.lib,
                                        &target.audio_id,
                                        &target.job_token,
                                    );
                                }
                                if pending_delete {
                                    if let Some(target) = &target {
                                        self.finish_pending_sense_delete(&target.audio_id);
                                    }
                                    terminal = Some((
                                        TaskState::Cancelled,
                                        ui.text("已取消生成。", "Se canceló la generación.").into(),
                                    ));
                                    status_message =
                                        ui.text("已取消生成。", "Se canceló la generación.").into();
                                } else if cancelled {
                                    terminal = Some((
                                        TaskState::Cancelled,
                                        ui.text("已取消生成。", "Se canceló la generación.").into(),
                                    ));
                                    status_message =
                                        ui.text("已取消生成。", "Se canceló la generación.").into();
                                } else {
                                    terminal = Some((
                                        TaskState::Failed,
                                        ui.text(
                                            "音频或原文字幕已变更，请重新生成。",
                                            "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                                        )
                                        .into(),
                                    ));
                                    status_kind = FeedbackKind::Error;
                                    status_message = ui
                                        .text(
                                            "音频或原文字幕已变更，请重新生成。",
                                            "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                                        )
                                        .into();
                                }
                            } else if let Some(target) = target {
                                if let Some(notice) = self.tasks.audio_sense_groups.notice.as_mut()
                                {
                                    notice.detail = Stage::Saving.detail(ui);
                                }
                                let spec = sense::CommitSpec {
                                    audio_id: target.audio_id.clone(),
                                    job_token: target.job_token.clone(),
                                    source: draft.source,
                                    media_sha256: draft.media_sha256.clone(),
                                    duration_ms: draft.duration_ms,
                                    original_cue_sha256: draft.original_cue_sha256.clone(),
                                    provider_label: draft.provider_label.clone(),
                                    model: draft.model.clone(),
                                    payload: draft.payload.clone(),
                                    media_path: draft.media_path.clone(),
                                    media_stamp: draft.media_stamp,
                                    subtitle_path: draft.subtitle_path.clone(),
                                    subtitle_stamp: draft.subtitle_stamp,
                                };
                                match sense::commit_set(&self.lib, &spec) {
                                    Ok(saved) => {
                                        let message = match ui {
                                            UiLang::Zh => format!(
                                                "已生成 {} 个意群。",
                                                saved.payload.segments.len()
                                            ),
                                            UiLang::Es => format!(
                                                "Se han generado {} grupos de sentido.",
                                                saved.payload.segments.len()
                                            ),
                                        };
                                        terminal = Some((TaskState::Succeeded, message.clone()));
                                        status_message = message;
                                        if self.audio.current_id == target.audio_id {
                                            self.audio.sense.saved = Some(saved.clone());
                                            self.audio.sense.set_incompatible = false;
                                            self.audio.sense.stale_revision = None;
                                            self.audio.sense.progress = sense::load_progress(
                                                &self.lib,
                                                &target.audio_id,
                                                &saved.revision,
                                            )
                                            .ok()
                                            .flatten();
                                            self.audio.sense.job =
                                                sense::load_job(&self.lib, &target.audio_id)
                                                    .ok()
                                                    .flatten();
                                            if !self.sense_active() {
                                                self.audio.sense.last_saved =
                                                    self.audio.sense.progress.as_ref().map(|p| {
                                                        (
                                                            p.revision.clone(),
                                                            p.segment_index,
                                                            p.position_ms,
                                                            p.policy,
                                                        )
                                                    });
                                            }
                                        }
                                    }
                                    Err(error) => {
                                        let _ = sense::delete_job(
                                            &self.lib,
                                            &target.audio_id,
                                            &target.job_token,
                                        );
                                        if self.audio.current_id == target.audio_id {
                                            self.audio.sense.job =
                                                sense::load_job(&self.lib, &target.audio_id)
                                                    .ok()
                                                    .flatten();
                                        }
                                        if error.to_string().contains("变更")
                                            && let Some(saved) = self.audio.sense.saved.as_ref()
                                        {
                                            self.audio.sense.stale_revision =
                                                Some(saved.revision.clone());
                                        }
                                        let message = if error.to_string().contains("变更") {
                                            ui.text(
                                                "音频或原文字幕已变更，请重新生成。",
                                                "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                                            )
                                            .to_string()
                                        } else {
                                            ui.text(
                                                "生成失败。",
                                                "No se han podido generar los grupos.",
                                            )
                                            .to_string()
                                        };
                                        terminal = Some((TaskState::Failed, message.clone()));
                                        status_kind = FeedbackKind::Error;
                                        status_message = message;
                                    }
                                }
                            }
                        }
                    }
                    if let Some((state, detail)) = terminal
                        && let Some(notice) = self.tasks.audio_sense_groups.notice.as_mut()
                    {
                        notice.state = state;
                        notice.detail = detail;
                        notice.elapsed = notice.started.elapsed().as_secs();
                    }
                    if !status_message.is_empty() {
                        self.report_status(status_kind, status_message);
                    }
                    let pending = self.tasks.audio_sense_groups.pending_delete.clone();
                    if let Some(audio_id) = pending
                        && !self.tasks.audio_sense_groups.lane.is_running()
                    {
                        self.finish_pending_sense_delete(&audio_id);
                    }
                }
            }
        }
        changed |= !self.media.sleep.hold && self.poll_sense_practice();
        if changed {
            cx.notify();
        }
        changed
    }

    fn finish_pending_sense_delete(&mut self, audio_id: &str) {
        if self.tasks.audio_sense_groups.pending_delete.as_deref() == Some(audio_id)
            && !self.tasks.audio_sense_groups.lane.is_running()
        {
            self.tasks.audio_sense_groups.pending_delete = None;
            if self
                .audio
                .sense
                .practice
                .as_ref()
                .is_some_and(|practice| practice.audio_id == audio_id)
            {
                let _ = self.exit_audio_sense_groups(true);
            }
            let _ = sense::delete_set(&self.lib, audio_id);
            if self.audio.current_id == audio_id {
                self.reload_audio_sense_groups_current();
            }
            self.report_status(
                FeedbackKind::Info,
                self.ui_lang
                    .text("已删除意群。", "Grupos de sentido eliminados.")
                    .into(),
            );
        }
    }

    pub(super) fn delete_audio_sense_groups_now(&mut self, audio_id: &str) -> Result<()> {
        if self.sense_task_working_for(audio_id) {
            self.tasks.audio_sense_groups.pending_delete = Some(audio_id.to_string());
            let token = self
                .tasks
                .audio_sense_groups
                .target
                .as_ref()
                .map(|target| target.job_token.clone())
                .unwrap_or_default();
            self.cancel_audio_sense_groups(&token);
            self.report_status(
                FeedbackKind::Progress,
                self.ui_lang
                    .text(
                        "正在取消生成并删除意群…",
                        "Cancelando y eliminando los grupos…",
                    )
                    .into(),
            );
            return Ok(());
        }
        if self
            .audio
            .sense
            .practice
            .as_ref()
            .is_some_and(|practice| practice.audio_id == audio_id)
        {
            let _ = self.exit_audio_sense_groups(true);
        }
        sense::delete_set(&self.lib, audio_id)?;
        if self.audio.current_id == audio_id {
            self.audio.sense.saved = None;
            self.audio.sense.progress = None;
            self.audio.sense.job = None;
            self.audio.sense.set_incompatible = false;
            self.audio.sense.stale_revision = None;
            self.audio.sense.last_saved = None;
        }
        self.report_status(
            FeedbackKind::Info,
            self.ui_lang
                .text("已删除意群。", "Grupos de sentido eliminados.")
                .into(),
        );
        Ok(())
    }

    pub(super) fn invalidate_audio_sense_groups_for_library_reload(&mut self) {
        if self.tasks.audio_sense_groups.lane.is_running() {
            self.tasks.audio_sense_groups.lane.cancel();
        }
        if let Some(target) = self.tasks.audio_sense_groups.target.take() {
            let _ = sense::delete_job(&self.lib, &target.audio_id, &target.job_token);
        }
        self.tasks.audio_sense_groups.pending_delete = None;
        self.tasks.audio_sense_groups.notice = None;
        self.audio.sense.library_generation = self.audio.sense.library_generation.wrapping_add(1);
        self.audio.sense.practice = None;
        self.audio.sense.saved = None;
        self.audio.sense.progress = None;
        self.audio.sense.job = None;
        self.audio.sense.stale_revision = None;
        self.audio.sense.set_incompatible = false;
        self.audio.sense.loaded_audio.clear();
        self.audio.sense.last_saved = None;
        self.audio.sense.last_save_at = None;
    }

    pub(super) fn flush_audio_sense_progress_on_release(&mut self) {
        if self.audio.sense.practice.is_some() {
            self.persist_sense_progress(true);
            if let Some(practice) = self.audio.sense.practice.clone() {
                let anchor = practice.anchor_position.max(0.);
                let _ = self.lib.set_setting(
                    "last_listening_position",
                    &json!({"id": practice.audio_id, "position": anchor}).to_string(),
                );
            }
        }
    }

    pub(super) fn check_audio_sense_groups_after_cues_change(&mut self) {
        if self.audio.sense.loaded_audio != self.audio.current_id {
            return;
        }
        if let Some(practice) = self.audio.sense.practice.as_ref() {
            let uses_cues = practice.set.source == sense::Source::TimedCues
                || practice.set.original_cue_sha256.is_some();
            if uses_cues
                && practice.set.original_cue_sha256.as_deref()
                    != Some(sense::cues_sha256(&self.audio.cues).as_str())
            {
                self.audio.sense.stale_revision = Some(practice.revision.clone());
                let _ = self.exit_audio_sense_groups(true);
                self.report_status(
                    FeedbackKind::Info,
                    self.ui_lang
                        .text(
                            "音频或原文字幕已变更，请重新生成。",
                            "El audio o los subtítulos originales han cambiado. Vuelve a generar los grupos.",
                        )
                        .into(),
                );
            }
        } else if let Some(saved) = self.audio.sense.saved.as_ref()
            && (saved.source == sense::Source::TimedCues || saved.original_cue_sha256.is_some())
            && saved.original_cue_sha256.as_deref()
                != Some(sense::cues_sha256(&self.audio.cues).as_str())
        {
            self.audio.sense.stale_revision = Some(saved.revision.clone());
        } else if let Some(saved) = self.audio.sense.saved.as_ref()
            && saved.original_cue_sha256.is_none()
        {
            // Native audio sets are not bound to subtitle text.
        }
    }
}
