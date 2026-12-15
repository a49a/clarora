//! App-wide sidecar: explicit references, readable transcript and a fixed composer.
use super::*;
use clarora_gpui::assistant::{self, ColumnWidth, Reference, ReferenceKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SelectionSource {
    #[default]
    Other,
    Transcript,
    Assistant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mount {
    Column,
    Page,
}

pub(super) struct State {
    #[cfg(debug_assertions)]
    pub debug_history_builds: std::rc::Rc<std::cell::Cell<u64>>,
    pub enabled: bool,
    pub legacy: bool,
    pub references: Vec<Reference>,
    /// The current transcript background was attached automatically for the
    /// active material, not chosen by the user. It may be refreshed or dropped
    /// when the learning page or material changes.
    pub(crate) auto_background: bool,
    /// A page/material change dropped or invalidated the automatic background
    /// before the new subtitles were ready. Attach the new background as soon
    /// as those subtitles arrive.
    pub(crate) pending_auto_background: bool,
    pub pending: Option<(String, Vec<Reference>)>,
    pub draft_initialized: bool,
    pub error: String,
    pub failed_output: String,
    pub expanded: bool,
    pub expanded_turn: Option<usize>,
    pub sessions_open: bool,
    pub width_mode: ColumnWidth,
    pub scroll: ScrollHandle,
    pub conversation_list: ListState,
    pub(super) history_view: Option<Entity<super::assistant_history_ui::HistoryView>>,
    pub press: Option<Point<Pixels>>,
    /// Last mouse-down position, used when a keyboard shortcut quotes the
    /// currently focused selection after the press has been released.
    pub last_press: Option<Point<Pixels>>,
    pub last_source: SelectionSource,
    pub dragging: bool,
    pub offer: Option<(Reference, Point<Pixels>)>,
    /// English transcript frozen when the quote overlay was created.
    pub offer_transcript: Option<String>,
    pub return_focus: Option<FocusHandle>,
    /// Slide-in/out motion for the whole assistant panel. `None` at rest, so an
    /// open or closed window never schedules animation frames.
    pub slide: Option<Slide>,
    /// Progress the panel last presented. Retargeting starts from here.
    pub slide_position: f32,
    /// Sends on Cmd/Ctrl+Enter from the question composer.
    pub(super) question_subscription: Option<Subscription>,
}
/// A single smoothstep segment for the whole assistant panel. A new segment is
/// created unarmed (`started: None`) so the frame that mounts the Markdown and
/// history at the previous position cannot advance the clock. The next frame
/// anchors the clock and holds the origin once more; only later frames move.
/// At rest `slide` is `None`, so an open or closed window never schedules
/// animation frames.
#[derive(Clone, Copy)]
pub(super) struct Slide {
    started: Option<Instant>,
    from: f32,
    target: f32,
    duration: Duration,
}
impl Slide {
    const OPEN: Duration = Duration::from_millis(260);
    const CLOSE: Duration = Duration::from_millis(200);
    /// Even a short retarget keeps enough time to read as motion.
    const FLOOR: Duration = Duration::from_millis(65);
    fn new(from: f32, target: f32) -> Self {
        let travel = (target - from).abs().clamp(0., 1.);
        let base = if target > from {
            Self::OPEN
        } else {
            Self::CLOSE
        };
        let duration = Duration::from_secs_f32(base.as_secs_f32() * travel).max(Self::FLOOR);
        Self {
            started: None,
            from,
            target,
            duration,
        }
    }
    fn smoothstep(t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
    fn progress(&self, now: Instant) -> f32 {
        let Some(started) = self.started else {
            return self.from;
        };
        let total = self.duration.as_secs_f32().max(f32::EPSILON);
        let elapsed = (now.saturating_duration_since(started).as_secs_f32() / total).clamp(0., 1.);
        self.from + (self.target - self.from) * Self::smoothstep(elapsed)
    }
    fn done(&self, now: Instant) -> bool {
        self.started
            .is_some_and(|started| now.saturating_duration_since(started) >= self.duration)
    }
}
impl State {
    /// Jump straight to the resting state. Startup restores `assistant_open`
    /// from settings and must not replay the opening animation.
    pub(super) fn settle_slide(&mut self, open: bool) {
        self.slide = None;
        self.slide_position = if open { 1. } else { 0. };
    }
    /// Advance the slide for one frame. `assistant_open` stays the only source
    /// of truth: a change retargets from the last presented position without a
    /// jump, even when a long frame stall delayed the previous segment.
    pub(super) fn slide_progress(&mut self, open: bool, now: Instant) -> f32 {
        let target = if open { 1. } else { 0. };
        if let Some(mut slide) = self.slide {
            // Retarget first, from the position the last frame presented. This
            // also covers a reversal before the segment has ever moved.
            if slide.target != target {
                let from = self.slide_position;
                if from == target {
                    self.settle_slide(open);
                } else {
                    self.slide = Some(Slide::new(from, target));
                }
                return from;
            }
            if slide.started.is_none() {
                // The previous frame only mounted and laid out the panel at
                // `from`. Anchor the clock now and hold the origin for this
                // frame too, so mounting cost is never mistaken for elapsed
                // animation time and there is no synthetic first step.
                slide.started = Some(now);
                self.slide_position = slide.from;
                self.slide = Some(slide);
                return slide.from;
            }
            if slide.done(now) {
                self.slide = None;
                self.slide_position = target;
                return target;
            }
            let progress = slide.progress(now);
            self.slide_position = progress;
            self.slide = Some(slide);
            return progress;
        }
        if self.slide_position != target {
            // Mount the new segment logically at the previous position. It is
            // unarmed until the next frame so the expensive first layout does
            // not consume any of the travel.
            let from = self.slide_position;
            self.slide = Some(Slide::new(from, target));
            return from;
        }
        target
    }
}
impl Default for State {
    fn default() -> Self {
        Self {
            #[cfg(debug_assertions)]
            debug_history_builds: Default::default(),
            enabled: false,
            legacy: false,
            references: vec![],
            auto_background: false,
            pending_auto_background: false,
            pending: None,
            draft_initialized: false,
            error: String::new(),
            failed_output: String::new(),
            expanded: false,
            expanded_turn: None,
            sessions_open: false,
            width_mode: ColumnWidth::default(),
            scroll: ScrollHandle::new(),
            conversation_list: ListState::new(0, ListAlignment::Bottom, px(360.)),
            history_view: None,
            press: None,
            last_press: None,
            last_source: SelectionSource::default(),
            dragging: false,
            offer: None,
            offer_transcript: None,
            return_focus: None,
            slide: None,
            slide_position: 0.,
            question_subscription: None,
        }
    }
}
impl AppView {
    // Synchronize at action/tick boundaries, before drawing. Notifying a cached
    // child from inside parent Render can leave it stale until another event.
    pub(super) fn sync_assistant_history(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.assistant.history_view {
            view.update(cx, |history, cx| history.sync(self, cx));
        }
    }
    /// Keep assistant actions visibly distinct from selectable learning text.
    fn assistant_button(
        &self,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: Action,
        cx: &Context<Self>,
    ) -> Button {
        let icon = match &action {
            Action::AssistantSessions => Some("history"),
            Action::ChatSession(id) if id.is_empty() => Some("plus"),
            Action::AssistantWide => Some(match self.assistant.width_mode {
                ColumnWidth::Wide => "fullscreen-exit",
                ColumnWidth::Default => "fullscreen",
            }),
            Action::Assistant => Some("assistant-close"),
            Action::AssistantRemove(_) => Some("close"),
            Action::AssistantClearReferences => Some("close"),
            Action::AssistantCopy(_) | Action::CopySelection(_) => Some("copy"),
            Action::SaveAnswer => Some("bookmark"),
            Action::Chat => Some("send"),
            Action::Cancel => Some("close"),
            _ => None,
        };
        let selected = match &action {
            Action::AssistantSessions => self.assistant.sessions_open,
            Action::ChatSession(id) => !id.is_empty() && *id == self.chat.id,
            _ => false,
        };
        self.button(key, label, action, cx)
            .with_size(gpui_component::Size::Medium)
            .px_3()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().muted)
                    .foreground(cx.theme().foreground)
                    .hover(cx.theme().accent)
                    .active(cx.theme().primary.opacity(0.2)),
            )
            // Preserve the button shape even when its action is disabled.
            .border_color(cx.theme().primary.opacity(0.3))
            .selected(selected)
            .when_some(icon, |button, icon| {
                button.icon(Icon::default().path(format!("ui/{icon}.svg")))
            })
    }
    pub(super) fn persist_assistant_references(&self) -> Result<()> {
        self.lib.set_setting(
            "assistant_reference_draft",
            &serde_json::to_string(&self.assistant.references)?,
        )?;
        self.lib.set_setting(
            "assistant_draft_initialized",
            if self.assistant.draft_initialized {
                "true"
            } else {
                "false"
            },
        )
    }
    /// A transcript background belongs to the page that produced it. The
    /// prefixes mirror `subtitle_source`: audio IDs for listening and the two
    /// video identity forms (library entry or local file) for video.
    pub(super) fn background_matches_page(reference: &Reference, page: &str) -> bool {
        let Some(source) = reference.source.as_deref() else {
            return false;
        };
        match page {
            "listening" => source.starts_with("audio:"),
            "video" => source.starts_with("video:") || source.starts_with("video-file:"),
            _ => false,
        }
    }

    /// True when the draft holds only full-text backgrounds (no user-selected
    /// subtitle or plain quote).
    fn only_transcript_backgrounds(&self) -> bool {
        !self.assistant.references.is_empty()
            && self
                .assistant
                .references
                .iter()
                .all(|reference| reference.kind == ReferenceKind::TranscriptBackground)
    }

    /// True when the draft still carries only full-text backgrounds produced by
    /// a different page, so switching pages must not send the old transcript.
    fn has_cross_page_transcript_background(&self) -> bool {
        self.only_transcript_backgrounds()
            && self
                .assistant
                .references
                .iter()
                .any(|reference| !Self::background_matches_page(reference, &self.page))
    }

    /// True when the automatic background no longer describes the active
    /// material. Missing cues count as stale so a material switch can clear the
    /// old text before the new subtitles arrive.
    pub(super) fn auto_background_is_stale(&self) -> bool {
        if !self.assistant.auto_background {
            return false;
        }
        let Some((source, revision)) = self.subtitle_source() else {
            return true;
        };
        !self.assistant.references.iter().any(|reference| {
            reference.kind == ReferenceKind::TranscriptBackground
                && reference.source.as_deref() == Some(source.as_str())
                && reference.revision.as_deref() == Some(revision.as_str())
        })
    }

    /// Clear a background that belonged to the previous page. Only automatic
    /// backgrounds or drafts made purely of transcript backgrounds are touched;
    /// user selections and non-empty question drafts stay intact.
    pub(super) fn refresh_auto_background_after_navigation(&mut self, cx: &App) -> Result<()> {
        if !self.value(crate::InputKey::Question, cx).trim().is_empty() {
            return Ok(());
        }
        let material_page = matches!(self.page.as_str(), "listening" | "video");
        let stale_cross_page = self.has_cross_page_transcript_background();
        if !self.assistant.auto_background && !stale_cross_page {
            return Ok(());
        }
        self.assistant.references.clear();
        self.assistant.expanded = false;
        self.assistant.auto_background = false;
        self.assistant.pending_auto_background = false;
        self.persist_assistant_references()?;
        if !self.assistant_open || !material_page {
            return Ok(());
        }
        // Blind listening must not attach the hidden transcript. Wait for the
        // user to reveal a sentence instead.
        if self.page == "listening" && self.audio.blind.enabled {
            return Ok(());
        }
        if self.subtitle_source().is_some()
            && !self.current_material_text(cx, false).trim().is_empty()
        {
            let attached =
                self.attach_current_background(cx).is_ok() && !self.assistant.references.is_empty();
            self.assistant.auto_background = attached;
            self.assistant.pending_auto_background = !attached;
            if attached {
                self.persist_assistant_references()?;
            }
        } else {
            // The new page's subtitles are still loading; attach them once they
            // reach `accept_data`.
            self.assistant.pending_auto_background = true;
        }
        Ok(())
    }

    /// Replace the automatic background after switching audio/video material or
    /// receiving the new cues. Explicit user references and unsent question
    /// drafts are never overwritten.
    pub(super) fn refresh_auto_background(&mut self, cx: &App) -> Result<()> {
        if !matches!(self.page.as_str(), "listening" | "video") {
            return Ok(());
        }
        if self.page == "listening" && self.audio.blind.enabled {
            return Ok(());
        }
        if !self.value(crate::InputKey::Question, cx).trim().is_empty() {
            return Ok(());
        }
        let stale_open = self.assistant_open
            && self.assistant.auto_background
            && self.auto_background_is_stale();
        if !self.assistant.pending_auto_background && !stale_open {
            return Ok(());
        }
        if self.subtitle_source().is_none()
            || self.current_material_text(cx, false).trim().is_empty()
        {
            if self.assistant.auto_background && self.auto_background_is_stale() {
                self.assistant.references.clear();
                self.assistant.expanded = false;
                self.assistant.auto_background = false;
                self.persist_assistant_references()?;
            }
            self.assistant.pending_auto_background = true;
            return Ok(());
        }
        self.assistant.references.clear();
        self.assistant.expanded = false;
        let attached =
            self.attach_current_background(cx).is_ok() && !self.assistant.references.is_empty();
        self.assistant.auto_background = attached;
        self.assistant.pending_auto_background = !attached;
        if attached {
            self.persist_assistant_references()?;
        }
        Ok(())
    }
    pub(super) fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.assistant_open {
            self.assistant.return_focus = window.focused(cx);
        }
        self.assistant.enabled = true;
        self.assistant_open = true;
        if let Err(error) = self.lib.set_setting("assistant_open", "true") {
            self.report_status(FeedbackKind::Error, format!("助手状态保存失败：{error:#}"));
        }
        self.sync_chat(window, cx);
    }
    /// Attach the current material as the single full-text background. It is
    /// local-only until the user sends; blind modes keep their hidden text out.
    pub(super) fn attach_current_background(&mut self, cx: &App) -> Result<()> {
        self.attach_current_background_with(cx, false)
    }

    /// Blind listening exposes exactly the sentence the user explicitly
    /// revealed. Never attach the hidden full transcript or fall back to the
    /// active playback line, which may not have been revealed.
    pub(super) fn attach_blind_revealed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let text = self
            .audio
            .blind
            .revealed
            .as_ref()
            .map(|_| self.audio.blind.reference_for(self.audio.blind_chinese))
            .unwrap_or_default();
        ensure!(
            !text.trim().is_empty(),
            "盲听时请先点「看刚才一句」，再引用原文"
        );
        let (source, revision) = self
            .subtitle_source_with(true)
            .map(|(source, revision)| (Some(source), Some(revision)))
            .unwrap_or((None, None));
        self.add_assistant_references(
            Reference {
                text,
                kind: ReferenceKind::SelectedSubtitle,
                source: source.clone(),
                revision: revision.clone(),
            },
            None,
            source,
            revision,
            window,
            cx,
        )
    }

    fn attach_current_background_with(&mut self, cx: &App, include_hidden: bool) -> Result<()> {
        let text = self.current_material_text(cx, include_hidden);
        if text.trim().is_empty() {
            return Ok(());
        }
        let (source, revision) = self
            .subtitle_source_with(include_hidden)
            .map(|(source, revision)| (Some(source), Some(revision)))
            .unwrap_or((None, None));
        let next = match assistant::with_transcript_background(
            self.assistant.references.clone(),
            text.clone(),
            source.as_deref(),
            revision.as_deref(),
        ) {
            Ok(next) => next,
            Err(error) => {
                // Long books/transcripts can exceed the reference budget. Keep
                // the assistant useful by falling back to the current sentence
                // or page instead of failing the whole attachment.
                let fallback = self.current_material_excerpt(cx, include_hidden);
                if fallback.trim().is_empty() || fallback == text {
                    return Err(error);
                }
                let next = assistant::with_transcript_background(
                    self.assistant.references.clone(),
                    fallback,
                    source.as_deref(),
                    revision.as_deref(),
                )?;
                self.report_status(
                    FeedbackKind::Info,
                    "当前材料过长，已改为引用当前句或当前页".into(),
                );
                next
            }
        };
        if next != self.assistant.references {
            let was_empty = self.assistant.references.is_empty();
            self.assistant.references = next;
            self.assistant.draft_initialized = true;
            self.persist_assistant_references()?;
            // A fresh attachment stays collapsed: the status strip says the
            // original is quoted, and the text itself is opt-in.
            if was_empty {
                self.assistant.expanded = false;
            }
            self.assistant.error.clear();
        }
        Ok(())
    }

    pub(super) fn subtitle_source(&self) -> Option<(String, String)> {
        self.subtitle_source_with(false)
    }

    fn subtitle_source_with(&self, include_hidden: bool) -> Option<(String, String)> {
        let cues = match self.page.as_str() {
            "video" => &self.video.cues,
            "listening" if include_hidden || !self.audio.blind.enabled => &self.audio.cues,
            _ => return None,
        };
        if cues.is_empty() {
            return None;
        }
        let revision = clarora_gpui::assistant::subtitle_revision(cues);
        let source = if self.page == "video" {
            self.video
                .collection
                .active()
                .map(|video| {
                    let part = video
                        .series
                        .as_ref()
                        .and_then(|series| series.current)
                        .map_or(0, |index| index + 1);
                    format!("video:{}:{part}", video.id)
                })
                .unwrap_or_else(|| {
                    format!(
                        "video-file:{}",
                        self.video
                            .path
                            .as_ref()
                            .map(|path| path.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    )
                })
        } else {
            format!("audio:{}", self.audio.current_id)
        };
        Some((source, revision))
    }
    pub(super) fn add_material_background(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (source, revision) = self.subtitle_source().unzip();
        self.add_assistant_reference(
            Reference {
                text,
                kind: ReferenceKind::TranscriptBackground,
                source,
                revision,
            },
            window,
            cx,
        )
    }

    /// Supply video context for free-form questions without a transcript
    /// background. A background already included in the draft can belong to
    /// a different video and must stay the only automatic context on send.
    pub(super) fn ensure_video_question_context(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.page != "video" || self.video.cues.is_empty() {
            return Ok(());
        }
        if self
            .assistant
            .references
            .iter()
            .any(|reference| reference.kind == ReferenceKind::TranscriptBackground)
        {
            return Ok(());
        }
        let Some((source, revision)) = self.subtitle_source() else {
            return Ok(());
        };
        let transcript = if self.video.transcript.text.trim().is_empty() {
            self.video
                .cues
                .iter()
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            self.video.transcript.text.clone()
        };
        if transcript.trim().is_empty() {
            return Ok(());
        }
        self.add_assistant_reference(
            Reference {
                text: transcript,
                kind: ReferenceKind::TranscriptBackground,
                source: Some(source),
                revision: Some(revision),
            },
            window,
            cx,
        )
    }

    fn current_material_excerpt(&self, cx: &App, include_hidden: bool) -> String {
        match self.page.as_str() {
            "listening" | "video" => {
                let cues = if self.page == "listening" {
                    &self.audio.cues
                } else {
                    &self.video.cues
                };
                if self.page == "listening" && self.audio.blind.enabled && !include_hidden {
                    return String::new();
                }
                clarora_gpui::video_subtitles::active(cues, self.media.snapshot.position)
                    .and_then(|index| cues.get(index))
                    .map(|cue| cue.text.clone())
                    .unwrap_or_default()
            }
            _ => self.reference(cx),
        }
    }

    fn current_material_text(&self, cx: &App, include_hidden: bool) -> String {
        match self.page.as_str() {
            "listening" if include_hidden || !self.audio.blind.enabled => self
                .audio
                .cues
                .iter()
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join(
                    "
",
                ),
            "video" if !self.video_repeat_blind() && !self.video.cues.is_empty() => self
                .video
                .cues
                .iter()
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join(
                    "
",
                ),
            "speaking" => {
                let question = self.value(crate::InputKey::Reference, cx);
                let draft = self.value(crate::InputKey::SpeakingAnswerDraft, cx);
                if question.trim().is_empty() && draft.trim().is_empty() {
                    String::new()
                } else {
                    format!(
                        "题目：
{question}

我的作答：
{draft}"
                    )
                }
            }
            "listening" | "video" => String::new(),
            _ => self.reference(cx),
        }
    }

    pub(super) fn add_assistant_reference(
        &mut self,
        reference: Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.add_assistant_references(reference, None, None, None, window, cx)
    }
    pub(super) fn add_subtitle_question(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let cues = match self.page.as_str() {
            "video" => &self.video.cues,
            "listening" if !self.audio.blind.enabled => &self.audio.cues,
            _ => anyhow::bail!("请在音视频字幕中选择要提问的文字"),
        };
        let transcript = cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        self.add_subtitle_question_with(text, Some(transcript), window, cx)
    }

    /// Quote a selection from the English transcript view. The full background
    /// is the deduplicated English paragraphs, not the bilingual cue text.
    pub(super) fn add_transcript_question(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.video.transcript.text.trim().is_empty(),
            "当前没有可引用的全文"
        );
        self.add_subtitle_question_with(text, Some(self.video.transcript.text.clone()), window, cx)
    }

    pub(super) fn add_transcript_question_frozen(
        &mut self,
        text: String,
        transcript: Option<String>,
        source: Option<String>,
        revision: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let transcript = transcript
            .or_else(|| {
                (!self.video.transcript.text.is_empty()).then(|| self.video.transcript.text.clone())
            })
            .context("没有可引用的英文全文")?;
        self.add_assistant_references(
            Reference {
                text,
                kind: ReferenceKind::SelectedSubtitle,
                source: source.clone(),
                revision: revision.clone(),
            },
            Some(transcript),
            source,
            revision,
            window,
            cx,
        )
    }

    fn add_subtitle_question_with(
        &mut self,
        text: String,
        transcript: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let (source, revision) = self
            .subtitle_source()
            .map(|(source, revision)| (Some(source), Some(revision)))
            .unwrap_or((None, None));
        self.add_assistant_references(
            Reference {
                text,
                kind: ReferenceKind::SelectedSubtitle,
                source: source.clone(),
                revision: revision.clone(),
            },
            transcript,
            source,
            revision,
            window,
            cx,
        )
    }
    fn add_assistant_references(
        &mut self,
        reference: Reference,
        transcript: Option<String>,
        source: Option<String>,
        revision: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!reference.text.trim().is_empty(), "请先用鼠标选取文字");
        let selected_text = reference.text.clone();
        let mut next = self.assistant.references.clone();
        if !next.contains(&reference) {
            next.push(reference);
        }
        assistant::validate(&next)?;
        let mut notice = None;
        if let Some(text) = transcript {
            if text.trim().is_empty() {
                notice = Some("已添加选中字幕。生成或导入完整字幕后可附上全文背景。".into());
            } else {
                let background = Reference {
                    text,
                    kind: ReferenceKind::TranscriptBackground,
                    source: source.clone(),
                    revision: revision.clone(),
                };
                if background.text != selected_text && !next.contains(&background) {
                    next.push(background);
                    if let Err(error) = assistant::validate(&next) {
                        next.pop();
                        notice = Some(format!("已添加选中字幕，全文背景未加入。{error}"));
                    }
                }
            }
        }
        let was_empty = self.assistant.references.is_empty();
        self.lib
            .set_setting("assistant_reference_draft", &serde_json::to_string(&next)?)?;
        self.assistant.references = next;
        // Any explicit quote owns the draft: page/material changes must not
        // silently replace it with the current background.
        self.assistant.auto_background = false;
        self.assistant.pending_auto_background = false;
        // Quoting never unfolds the original by default. Keep an already
        // expanded list open while the user adds more material to it.
        if was_empty {
            self.assistant.expanded = false;
        }
        self.assistant.error.clear();
        self.assistant.offer = None;
        self.open_assistant(window, cx);
        self.inputs
            .textarea(crate::InputKey::Question)
            .update(cx, |state, cx| state.focus(window, cx));
        if let Some(notice) = notice {
            self.report_status(FeedbackKind::Info, notice);
        }
        Ok(())
    }
    /// Called after an actual mouse drag, before another click can clear TextView's
    /// native selection. Copy targets the original focused element, then restores
    /// the clipboard. No stale clipboard contents can become an offered reference.
    pub(super) fn offer_assistant_selection(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page == "settings"
            || self.page == "meditation"
            || (self.page == "listening" && self.audio.blind.enabled)
        {
            return;
        }
        let press = self.assistant.press.or(self.assistant.last_press);
        let assistant_input_focused = self
            .inputs
            .textarea(crate::InputKey::Question)
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let source = if self.assistant.press.is_none() && assistant_input_focused {
            // Keyboard focus moved to the composer; stale video selections must
            // not be used for a shortcut quote.
            SelectionSource::Other
        } else {
            self.assistant.last_source
        };
        let in_assistant = source == SelectionSource::Assistant;
        let from_transcript = self.page == "video"
            && self.video.transcript_open
            && source == SelectionSource::Transcript;
        if from_transcript && let Some(text) = self.transcript_selection_text() {
            let (source, revision) = self
                .subtitle_source()
                .map(|(source, revision)| (Some(source), Some(revision)))
                .unwrap_or((None, None));
            self.assistant.offer_transcript = Some(self.video.transcript.text.clone());
            self.assistant.offer = Some((
                Reference {
                    text,
                    kind: ReferenceKind::SelectedSubtitle,
                    source,
                    revision,
                },
                position,
            ));
            cx.notify();
            return;
        }
        let selected = if !in_assistant
            && !assistant_input_focused
            && (self.subtitle_text.borrow().selection_from_press(press)
                || (press.is_none() && self.subtitle_text.borrow().focus.is_focused(window)))
        {
            self.subtitle_text.borrow().selection_text()
        } else {
            String::new()
        };
        if matches!(self.page.as_str(), "video" | "listening" | "flashcard") && !selected.is_empty()
        {
            self.assistant.offer_transcript = None;
            self.assistant.offer = Some((
                Reference {
                    text: selected,
                    kind: ReferenceKind::SelectedSubtitle,
                    ..Default::default()
                },
                position,
            ));
            cx.notify();
            return;
        }
        let view = cx.entity().downgrade();
        let focus = window.focused(cx);
        let page = self.page.clone();
        let handle = window.window_handle();
        // Finish the input callback before rendering the final selection. Drawing
        // while AppView is leased would recurse; requesting animation here would
        // access GPUI's paint-only stack. This also works in hidden/minimized windows.
        cx.defer(move |cx| {
            let _ = handle.update(cx, move |_, window, cx| {
                window.draw(cx).clear(cx);
                if !focus.as_ref().is_some_and(|focus| focus.is_focused(window)) {
                    return;
                }
                let previous = cx.read_from_clipboard();
                let sentinel = format!("clarora-no-selection-{}", id());
                cx.write_to_clipboard(ClipboardItem::new_string(sentinel.clone()));
                window.dispatch_action(Box::new(gpui_component::input::Copy), cx);
                cx.defer(move |cx| {
                    let selected = cx
                        .read_from_clipboard()
                        .and_then(|item| item.text())
                        .unwrap_or_default();
                    cx.write_to_clipboard(
                        previous.unwrap_or_else(|| ClipboardItem::new_string(String::new())),
                    );
                    if selected != sentinel
                        && !selected.trim().is_empty()
                        && selected.chars().count() <= 120_000
                    {
                        let _ = view.update(cx, |this, cx| {
                            if this.page == page {
                                let (kind, source, revision) = if from_transcript {
                                    let (source, revision) = this
                                        .subtitle_source()
                                        .map(|(source, revision)| (Some(source), Some(revision)))
                                        .unwrap_or((None, None));
                                    (ReferenceKind::SelectedSubtitle, source, revision)
                                } else {
                                    (ReferenceKind::Plain, None, None)
                                };
                                this.assistant.offer_transcript = None;
                                this.assistant.offer = Some((
                                    Reference {
                                        text: selected,
                                        kind,
                                        source,
                                        revision,
                                    },
                                    position,
                                ));
                                cx.notify();
                            }
                        });
                    }
                });
            });
        });
        cx.notify();
    }
    pub(super) fn selection_offer(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let ui = self.ui_lang;
        let (reference, position) = self.assistant.offer.as_ref()?;
        let annotate_action = match self.page.as_str() {
            "listening" => Some(Action::AudioAnnotate),
            "video" => self
                .subtitle_text
                .borrow()
                .annotation_selection_video()
                .map(|(index, ..)| Action::VideoAnnotate(index)),
            "flashcard" => self
                .current_card()
                .is_some_and(|card| !self.card_blind_active_for(&card))
                .then(|| Action::CardAnnotationFromSelection(reference.text.clone())),
            _ => None,
        };
        let width = if annotate_action.is_some() {
            340.
        } else {
            232.
        };
        Some(
            div()
                .absolute()
                .left(
                    position
                        .x
                        .min(window.viewport_size().width - px(width + 8.))
                        .max(px(8.)),
                )
                .top(
                    (position.y + px(12.))
                        .min(window.viewport_size().height - px(52.))
                        .max(px(8.)),
                )
                .p_1()
                .w(px(width))
                .h(px(44.))
                .occlude()
                .flex()
                .items_center()
                .gap_1()
                .rounded_lg()
                .shadow_lg()
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    self.assistant_button(
                        "selection-copy",
                        ui.text("复制", "Copiar"),
                        Action::CopySelection(reference.text.clone()),
                        cx,
                    )
                    .flex_1(),
                )
                .child(
                    self.assistant_button(
                        "selection-ask-ai",
                        ui.text("问 AI", "Preguntar a la IA"),
                        Action::AssistantQuote(reference.clone()),
                        cx,
                    )
                    .primary()
                    .flex_1(),
                )
                .when_some(annotate_action, |v, action| {
                    v.child(
                        self.assistant_button(
                            "selection-annotate",
                            ui.text("批注", "Anotar"),
                            action,
                            cx,
                        )
                        .flex_1(),
                    )
                })
                .into_any_element(),
        )
    }
    /// A single always-visible strip that answers the outbound question:
    /// does this turn quote the original? Both states share one structure so
    /// they read as the same control, while the solid badge on the left and
    /// the 4px accent rule make the answer obvious at a glance in light and
    /// dark themes, even next to the surrounding buttons.
    fn assistant_reference_status(
        &self,
        refs: &[Reference],
        ui: UiLang,
        cx: &Context<Self>,
    ) -> AnyElement {
        let cited = !refs.is_empty();
        let accent = if cited {
            cx.theme().primary
        } else {
            design::annotation_accent(cx)
        };
        // The amber accent is mid-luminance in both themes, so neither white
        // nor a pale foreground stays sharp on the solid badge. A warm
        // near-black ink keeps about 7:1 in the dark theme and 4.6:1 in the
        // light theme instead of greying out.
        let badge_foreground: Hsla = if cited {
            cx.theme().primary_foreground
        } else {
            rgb(0x140f08).into()
        };
        let badge = if cited {
            ui.text("✓ 已引用原文", "✓ Con original")
        } else {
            ui.text("! 未引用原文", "! Sin original")
        };
        let summary = if !cited {
            ui.text("仅发送问题", "Solo tu pregunta").to_string()
        } else if refs.len() == 1 {
            let chars = refs[0].text.chars().count();
            match ui {
                UiLang::Zh => match refs[0].kind {
                    ReferenceKind::TranscriptBackground => format!("全文背景 · {chars} 字"),
                    ReferenceKind::SelectedSubtitle | ReferenceKind::Plain => {
                        format!("选区片段 · {chars} 字")
                    }
                },
                UiLang::Es => match refs[0].kind {
                    ReferenceKind::TranscriptBackground => format!("Contexto · {chars} car."),
                    ReferenceKind::SelectedSubtitle | ReferenceKind::Plain => {
                        format!("Fragmento · {chars} car.")
                    }
                },
            }
        } else {
            let chars: usize = refs
                .iter()
                .map(|reference| reference.text.chars().count())
                .sum();
            match ui {
                UiLang::Zh => format!("共 {} 份 · {chars} 字", refs.len()),
                UiLang::Es => format!("{} fragmentos · {chars} car.", refs.len()),
            }
        };
        let actions = if cited {
            let mut actions = div().flex().items_center().gap_1().flex_shrink_0().child(
                self.assistant_button(
                    "expand-reference",
                    if self.assistant.expanded {
                        ui.text("收起 ▴", "Ocultar ▴")
                    } else {
                        ui.text("查看原文 ▾", "Ver original ▾")
                    },
                    Action::AssistantReferenceDetails,
                    cx,
                )
                .px_2()
                .xsmall(),
            );
            actions = actions.child(if refs.len() == 1 {
                self.assistant_button(
                    "clear-reference",
                    ui.text("移除", "Quitar"),
                    Action::AssistantRemove(0),
                    cx,
                )
                .px_2()
                .xsmall()
            } else {
                self.assistant_button(
                    "clear-reference",
                    ui.text("清空", "Quitar todo"),
                    Action::AssistantClearReferences,
                    cx,
                )
                .px_2()
                .xsmall()
            });
            actions
        } else {
            div().flex().items_center().flex_shrink_0().child(
                self.assistant_button(
                    "assistant-reference-current",
                    ui.text("+ 引用原文", "+ Citar"),
                    Action::AssistantCurrent,
                    cx,
                )
                .px_2()
                .xsmall()
                .primary()
                .disabled(self.chat.running),
            )
        };
        div()
            .id("assistant-reference-status")
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_lg()
            .border_1()
            .border_l_4()
            .border_color(accent.opacity(if cited { 0.6 } else { 0.75 }))
            .bg(accent.opacity(if cited { 0.14 } else { 0.16 }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("assistant-reference-badge")
                            .flex_shrink_0()
                            .rounded_full()
                            .px_2()
                            .py_0p5()
                            .bg(accent)
                            .text_color(badge_foreground)
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child(badge),
                    )
                    .child(
                        div()
                            .id("assistant-reference-summary")
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(summary),
                    ),
            )
            .child(actions)
            .into_any_element()
    }
    fn assistant_quote_view(
        &self,
        key: String,
        reference: &Reference,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .p_3()
            .rounded_lg()
            .bg(cx.theme().muted)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                TextView::html(
                    SharedString::from(key),
                    format!(
                        "<p>{}</p>",
                        reference
                            .text
                            .replace('&', "&amp;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;")
                            .replace('\n', "<br/>")
                    ),
                )
                .selectable(true),
            )
            .into_any_element()
    }
    pub(super) fn assistant_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        mount: Mount,
        column_width: f32,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let target = self.settings.target_lang;
        let history_view = if let Some(view) = &self.assistant.history_view {
            view.clone()
        } else {
            let owner = cx.entity().downgrade();
            let view = cx.new(|_| super::assistant_history_ui::HistoryView::new(owner, self));
            self.assistant.history_view = Some(view.clone());
            view
        };
        let history = AnyView::from(history_view)
            .cached(StyleRefinement::default().flex_1().min_h_0().min_w_0());
        let mut composer = div()
            .id("assistant-composer-content")
            .flex_shrink_0()
            .p_4()
            .border_t_1()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap_3();
        let refs = &self.assistant.references;
        let has_background = refs
            .iter()
            .any(|reference| reference.kind == ReferenceKind::TranscriptBackground);
        // Quick prompts only make sense once material is quoted, and they stay
        // above the model picker so the status strip is the last thing read
        // before the question box.
        if !refs.is_empty() {
            composer = composer.child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.assistant_button(
                            "prompt-explain",
                            ui.text("解释用法", "Explicar el uso"),
                            Action::AssistantPrompt(
                                ui.text(
                                    "请解释选中的文字，说明重点词语和用法。",
                                    "Explica el texto seleccionado, sus palabras clave y su uso.",
                                )
                                .into(),
                            ),
                            cx,
                        )
                        .disabled(self.chat.running || self.chat.is_loading()),
                    )
                    .child(
                        self.assistant_button(
                            "prompt-translate",
                            if target == clarora_gpui::language::TargetLang::Es {
                                ui.text("翻译成西班牙语", "Traducir al español")
                            } else {
                                ui.text("翻译成中文", "Traducir al chino")
                            },
                            Action::AssistantPrompt(target.selection_translation_prompt().into()),
                            cx,
                        )
                        .disabled(self.chat.running || self.chat.is_loading()),
                    )
                    .child(
                        self.assistant_button(
                            "prompt-examples",
                            ui.text("举个例子", "Dar un ejemplo"),
                            Action::AssistantPrompt(
                                ui.text(
                                    "请解释选中的表达，并给出两个使用例句。",
                                    "Explica la expresión seleccionada y da dos ejemplos de uso.",
                                )
                                .into(),
                            ),
                            cx,
                        )
                        .disabled(self.chat.running || self.chat.is_loading()),
                    ),
            );
        }
        composer = composer
            .child(self.assistant_button(
                "assistant-ai-settings",
                if self.chatgpt.snapshot.enabled {
                    self.chatgpt
                        .snapshot
                        .current()
                        .map(|p| {
                            let model = if p.model.is_empty() {
                                ui.text("请选择模型", "Selecciona un modelo")
                            } else {
                                p.model.as_str()
                            };
                            let effort = if p.reasoning_effort.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    " · {}",
                                    crate::chatgpt_ui::reasoning_label(ui, &p.reasoning_effort)
                                )
                            };
                            match ui {
                                UiLang::Zh => format!("ChatGPT · {model}{effort} · 设置"),
                                UiLang::Es => format!("ChatGPT · {model}{effort} · Ajustes"),
                            }
                        })
                        .unwrap_or_else(|| {
                            ui.text(
                                "ChatGPT · 请登录 · 设置",
                                "ChatGPT · Inicia sesión · Ajustes",
                            )
                            .into()
                        })
                } else {
                    self.data
                        .saved_ai
                        .as_ref()
                        .map(|config| match ui {
                            UiLang::Zh => format!(
                                "{} · {} · 设置",
                                ai::provider_label(&config.provider),
                                if config.model.trim().is_empty() {
                                    "请选择模型"
                                } else {
                                    config.model.as_str()
                                }
                            ),
                            UiLang::Es => format!(
                                "{} · {} · Ajustes",
                                ai::provider_label(&config.provider),
                                if config.model.trim().is_empty() {
                                    "请选择模型"
                                } else {
                                    config.model.as_str()
                                }
                            ),
                        })
                        .unwrap_or_else(|| {
                            ui.text(
                                "自定义 AI 服务 · 请选择模型 · 设置",
                                "Servicio de IA personalizado · Selecciona un modelo · Ajustes",
                            )
                            .into()
                        })
                },
                Action::Page("settings".into()),
                cx,
            ))
            // The last confirmation before send: does this turn quote the
            // original? It sits directly above the question box, so the answer
            // is in view while the user is typing.
            .child(self.assistant_reference_status(refs, ui, cx));
        if !refs.is_empty() && self.assistant.expanded {
            let groups = assistant::group_indices(refs);
            let mut attachments = div()
                .id("assistant-draft-references")
                .max_h(px(220.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2();
            for (i, reference) in refs.iter().enumerate() {
                let row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().text_xs().child(match ui {
                        UiLang::Zh => format!(
                            "材料 {} · {} · {} 字符",
                            groups.get(i).copied().unwrap_or(0) + 1,
                            reference.kind.label(),
                            reference.text.chars().count()
                        ),
                        UiLang::Es => format!(
                            "Material {} · {} · {} caracteres",
                            groups.get(i).copied().unwrap_or(0) + 1,
                            reference.kind.label(),
                            reference.text.chars().count()
                        ),
                    }))
                    .child(self.assistant_button(
                        format!("remove-ref-{i}"),
                        ui.text("移除", "Quitar"),
                        Action::AssistantRemove(i),
                        cx,
                    ));
                attachments = attachments.child(row);
                attachments = attachments.child(self.assistant_quote_view(
                    format!("draft-ref-{i}"),
                    reference,
                    window,
                    cx,
                ));
            }
            composer = composer.child(attachments);
        }
        composer = composer
            .child(
                div()
                    .id("assistant-question-click-target")
                    .flex_shrink_0()
                    .child(
                        Textarea::new(self.inputs.textarea(crate::InputKey::Question))
                            .large()
                            .disabled(self.chat.running || self.chat.is_loading()),
                    )
                    .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        // Preserve macOS Ctrl+Enter fallback in the question box while keeping
                        // IME composition checks and isolating CardNote/other inputs.
                        if cfg!(target_os = "macos")
                            && event.keystroke.key == "enter"
                            && event.keystroke.modifiers == Modifiers::control()
                        {
                            let composing = this
                                .inputs
                                .textarea(crate::InputKey::Question)
                                .update(cx, |state, cx| {
                                    state.marked_text_range(window, cx).is_some()
                                });
                            if !composing {
                                cx.stop_propagation();
                                if !this.assistant.enabled {
                                    this.open_assistant(window, cx);
                                }
                                this.handle(Action::Chat, window, cx);
                            }
                        }
                    }))
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        let ClickEvent::Mouse(click) = event else {
                            return;
                        };
                        // Leave ordinary caret placement and drag selection to the editor.
                        if click.up.button != MouseButton::Left
                            || click.up.click_count != 2
                            || (click.up.position - click.down.position).magnitude() > 4.
                            || this.chat.running
                            || this.chat.is_loading()
                        {
                            return;
                        }
                        let selectable = this.inputs.textarea(crate::InputKey::Question).update(
                            cx,
                            |state, cx| {
                                if state.marked_text_range(window, cx).is_some() {
                                    return false;
                                }
                                state.focus(window, cx);
                                true
                            },
                        );
                        if selectable {
                            window.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
                        }
                    })),
            )
            // Citing the current material lives in the status strip. Only a
            // draft that already quotes something keeps a second, lighter
            // entry point here, so the footer never accumulates duplicates.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .when(!refs.is_empty() && !has_background, |row| {
                        row.child(
                            self.assistant_button(
                                "assistant-reference-append",
                                ui.text("+ 追加当前材料", "+ Añadir material"),
                                Action::AssistantCurrent,
                                cx,
                            )
                            .xsmall()
                            .disabled(self.chat.running),
                        )
                    })
                    .child(
                        div().flex_1().min_w_0().flex().justify_end().child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(if cfg!(target_os = "macos") {
                                    ui.text(
                                        "Enter 换行 · ⌘ Enter 发送",
                                        "Intro para otra línea · ⌘ Intro para enviar",
                                    )
                                } else {
                                    ui.text(
                                        "Enter 换行 · Ctrl Enter 发送",
                                        "Intro para otra línea · Ctrl Intro para enviar",
                                    )
                                }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.assistant_button(
                            "ask",
                            ui.text("发送问题", "Enviar pregunta"),
                            Action::Chat,
                            cx,
                        )
                        .primary()
                        .disabled(self.tasks.foreground.is_running() || self.chat.is_loading()),
                    )
                    .child(
                        self.assistant_button(
                            "cancel-ai",
                            ui.text("停止回答", "Detener respuesta"),
                            Action::Cancel,
                            cx,
                        )
                        .disabled(!self.chat.running),
                    )
                    .child(
                        self.assistant_button(
                            "save-answer",
                            ui.text("存为问答卡", "Guardar como tarjeta de preguntas"),
                            Action::SaveAnswer,
                            cx,
                        )
                        .disabled(
                            self.chat.running
                                || self.chat.is_loading()
                                || self.chat.history.is_empty()
                                || !self.assistant.error.is_empty(),
                        ),
                    ),
            );
        let composer = div()
            .id("assistant-composer-scroll")
            .flex_shrink_0()
            .max_h(px(
                (f32::from(window.viewport_size().height) * 0.62).max(150.)
            ))
            .overflow_y_scroll()
            .child(composer);
        let mut header = div()
            .flex_shrink_0()
            .p_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("✦ 学习助手", "✦ Asistente de estudio")),
                    )
                    .child(self.assistant_button(
                        "close-assistant",
                        if mount == Mount::Column {
                            ui.text("收起", "Ocultar")
                        } else if matches!(self.page.as_str(), "video" | "listening") {
                            ui.text("返回字幕", "Volver a los subtítulos")
                        } else {
                            ui.text("返回学习", "Volver al estudio")
                        },
                        Action::Assistant,
                        cx,
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.assistant.legacy {
                        ui.text("当前材料的历史会话", "Conversaciones sobre este material")
                    } else {
                        ui.text(
                            "全局对话 · 切换栏目继续聊",
                            "Conversación general · Continúa desde cualquier pantalla",
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.assistant_button(
                        "chat-history",
                        ui.text("历史", "Historial"),
                        Action::AssistantSessions,
                        cx,
                    ))
                    .child(
                        self.assistant_button(
                            "chat-new",
                            ui.text("新对话", "Nueva conversación"),
                            Action::ChatSession(String::new()),
                            cx,
                        )
                        .disabled(self.chat.running || self.chat.is_loading()),
                    )
                    .child(self.assistant_button(
                        "assistant-wide",
                        match self.assistant.width_mode {
                            ColumnWidth::Default => ui.text("加宽", "Ampliar"),
                            ColumnWidth::Wide => ui.text("紧凑", "Reducir"),
                        },
                        Action::AssistantWide,
                        cx,
                    )),
            );
        if self.assistant.sessions_open {
            let mut sessions = div()
                .id("assistant-sessions")
                .max_h(px(160.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.assistant_button(
                    "assistant-scope",
                    if self.assistant.legacy {
                        ui.text("返回全局会话", "Volver a la conversación general")
                    } else {
                        ui.text(
                            "查看当前材料的旧会话",
                            "Ver conversaciones anteriores sobre este material",
                        )
                    },
                    Action::AssistantLegacy,
                    cx,
                ));
            for (i, session) in self.chat.sessions.iter().enumerate() {
                sessions = sessions.child(
                    self.assistant_button(
                        format!("session-{i}"),
                        session.title.clone(),
                        Action::ChatSession(session.id.clone()),
                        cx,
                    )
                    .disabled(self.chat.running),
                );
            }
            header = header.child(sessions);
        }
        let error = if !self.assistant.error.is_empty() {
            self.assistant.error.clone()
        } else {
            self.chat.error.clone()
        };
        let width = column_width
            .max(assistant::MIN_COLUMN)
            .min(f32::from(window.viewport_size().width) - 16.);
        let mut root = div().id("global-assistant").h_full().flex();
        root = match mount {
            Mount::Column => root.w(px(width)).flex_shrink_0(),
            Mount::Page => root.w_full().min_w_0().flex_1(),
        };
        root.flex_col()
            .bg(cx.theme().background)
            .border_l_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .overflow_hidden()
            // The sidebar overlays selectable content with independent mouse hitboxes.
            // While closing, a fading panel must not activate its old buttons.
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if !this.assistant_open {
                    cx.stop_propagation();
                    return;
                }
                this.assistant.last_source = SelectionSource::Assistant;
            }))
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if !this.assistant_open {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("assistant-header-scroll")
                    .flex_shrink_0()
                    .max_h(px((f32::from(window.viewport_size().height) * 0.3).max(72.)))
                    .overflow_y_scroll()
                    .child(header),
            )
            .child(history)
            .when(!error.is_empty(), |v| {
                v.child(
                    div()
                        .px_4()
                        .py_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(error.split("\n诊断：").next().unwrap_or("").to_string()),
                        )
                        .child(
                            div().child(
                                self.assistant_button(
                                    "assistant-copy-error",
                                    ui.text("复制错误详情", "Copiar detalles del error"),
                                    Action::CopySelection(error.clone()),
                                    cx,
                                )
                                .outline()
                                .h(px(32.)),
                            ),
                        ),
                )
            })
            .when(self.chat.is_loading(), |v| {
                v.child(
                    div()
                        .px_4()
                        .text_xs()
                        .child(ui.text("正在恢复会话…", "Restaurando conversación…")),
                )
            })
            .child(composer)
            .into_any_element()
    }
}
