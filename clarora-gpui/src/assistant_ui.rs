//! App-wide sidecar: explicit references, readable transcript and a fixed composer.
use super::*;
use clarora_gpui::assistant::{self, ColumnWidth, ComparisonSide, Reference, ReferenceKind};
use clarora_gpui::prompt_templates::{self, TemplateStore};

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum TemplateEditorMode {
    #[default]
    Closed,
    New,
    Edit(String),
}

pub(super) struct State {
    #[cfg(feature = "probes")]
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
    /// A request has completed successfully and its committed user turn is
    /// waiting to be reconciled by `poll_chat`. Failed/cancelled requests and
    /// draft edits keep this false so the unsent question and references are
    /// never mistaken for a committed turn.
    pub pending_committed: bool,
    pub draft_initialized: bool,
    pub error: String,
    pub failed_output: String,
    pub failed_comparison: Option<clarora_gpui::assistant::ComparisonRun>,
    pub compare: clarora_gpui::assistant::ComparePreference,
    pub comparison_reasoning:
        std::collections::BTreeSet<(usize, clarora_gpui::assistant::ComparisonSide)>,
    pub expanded: bool,
    pub expanded_turn: Option<usize>,
    pub sessions_open: bool,
    /// Persistent selection question templates, loaded from app settings.
    pub templates: TemplateStore,
    pub templates_open: bool,
    pub template_editor: TemplateEditorMode,
    pub template_form_error: String,
    /// Question text last written by the default selection template. A quote
    /// may replace it until the user edits the question box.
    pub auto_applied_template: Option<String>,
    /// Prompt template currently applied to the question box, highlighted in
    /// both the quick bar and template management list while it still matches
    /// non-empty question text.
    pub active_template_id: Option<String>,
    /// Deferred default-template application while the assistant context loads.
    pub pending_auto_template: Option<(String, prompt_templates::RenderedTemplate)>,
    pub width_mode: ColumnWidth,
    /// Full-page reading mode inside the workspace so long assistant answers
    /// can be read comfortably without being squeezed into the right column.
    pub fullscreen: bool,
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
    /// Whether the current offer was made from inside the assistant (reply or
    /// composer), so quoting it must not attach page material as background.
    pub offer_from_assistant: bool,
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
            #[cfg(feature = "probes")]
            debug_history_builds: Default::default(),
            enabled: false,
            legacy: false,
            references: vec![],
            auto_background: false,
            pending_auto_background: false,
            pending: None,
            pending_committed: false,
            draft_initialized: false,
            error: String::new(),
            failed_output: String::new(),
            failed_comparison: None,
            compare: clarora_gpui::assistant::ComparePreference::default(),
            comparison_reasoning: Default::default(),
            expanded: false,
            expanded_turn: None,
            sessions_open: false,
            templates: TemplateStore::default(),
            templates_open: false,
            template_editor: TemplateEditorMode::Closed,
            template_form_error: String::new(),
            auto_applied_template: None,
            active_template_id: None,
            pending_auto_template: None,
            width_mode: ColumnWidth::default(),
            fullscreen: false,
            scroll: ScrollHandle::new(),
            conversation_list: ListState::new(0, ListAlignment::Bottom, px(360.)),
            history_view: None,
            press: None,
            last_press: None,
            last_source: SelectionSource::default(),
            dragging: false,
            offer: None,
            offer_from_assistant: false,
            offer_transcript: None,
            return_focus: None,
            slide: None,
            slide_position: 0.,
            question_subscription: None,
        }
    }
}
/// Width of the floating selection action bar for `count` equal-width buttons.
pub(crate) fn selection_offer_width(count: usize) -> f32 {
    16. + count as f32 * 104. + count.saturating_sub(1) as f32 * 4.
}

impl AppView {
    /// Widen the assistant only while comparison mode is explicitly enabled.
    /// Viewing saved comparison history with the toggle off keeps the original
    /// single-model panel width, even though the messages still render A/B.
    pub(super) fn assistant_compare_layout_active(&self) -> bool {
        self.assistant.enabled && !self.assistant.legacy && self.assistant.compare.enabled
    }
    /// Available comparison targets: saved API profiles plus every connected,
    /// membership-authorized ChatGPT account/model. Constructing targets never
    /// reads a secret and never changes the active single-model service.
    pub(super) fn assistant_model_targets(&self) -> Vec<clarora_gpui::ai::ModelTarget> {
        let mut targets = self
            .data
            .ai_profiles
            .iter()
            .map(clarora_gpui::ai::ModelTarget::from_profile)
            .collect::<Vec<_>>();
        for profile in &self.chatgpt.snapshot.profiles {
            if !profile.connected || !profile.sharing {
                continue;
            }
            if profile.models.is_empty() {
                if profile.model.is_empty() {
                    continue;
                }
                let model = clarora_gpui::chatgpt::Model {
                    slug: profile.model.clone(),
                    display_name: profile.model.clone(),
                    ..Default::default()
                };
                targets.push(clarora_gpui::ai::ModelTarget::from_chatgpt(profile, &model));
            } else {
                for model in &profile.models {
                    targets.push(clarora_gpui::ai::ModelTarget::from_chatgpt(profile, model));
                }
            }
        }
        targets
    }
    pub(super) fn assistant_compare_targets(
        &self,
    ) -> Result<(clarora_gpui::ai::ModelTarget, clarora_gpui::ai::ModelTarget)> {
        let targets = self.assistant_model_targets();
        ensure!(
            targets.len() >= 2,
            "双模型对比需要至少两个可用模型配置，请先在设置中配置第二个模型"
        );
        let find = |id: &str| targets.iter().find(|target| target.id == id).cloned();
        let active = if self.chatgpt.snapshot.enabled
            && let Some(profile) = self.chatgpt.snapshot.current()
            && profile.connected
            && profile.sharing
            && !profile.model.is_empty()
        {
            format!("chatgpt:{}:{}", profile.id, profile.model)
        } else {
            format!("api:{}", self.data.active_ai_profile)
        };
        let a = find(&self.assistant.compare.a)
            .or_else(|| find(&active))
            .or_else(|| targets.first().cloned())
            .context("没有可用的模型配置")?;
        let b = find(&self.assistant.compare.b)
            .filter(|target| target.id != a.id)
            .or_else(|| targets.iter().find(|target| target.id != a.id).cloned())
            .context("双模型对比至少需要两个不同的模型配置")?;
        Ok((a, b))
    }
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
            Action::AssistantFullscreen => Some(if self.assistant.fullscreen {
                "fullscreen-exit"
            } else {
                "fullscreen"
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
            Action::AssistantTemplatesToggle => self.assistant.templates_open,
            Action::AssistantCompareToggle => self.assistant.compare.enabled,
            Action::AssistantFullscreen => self.assistant.fullscreen,
            Action::ChatSession(id) => !id.is_empty() && *id == self.chat.id,
            _ => false,
        };
        let send = matches!(action, Action::Chat);
        self.button(key, label, action, cx)
            .with_size(gpui_component::Size::Medium)
            .px_3()
            .h(px(32.))
            .when(!send, |b| {
                b.outline()
                    .border_1()
                    .border_color(cx.theme().primary.opacity(0.45))
                    .bg(cx.theme().primary.opacity(0.08))
            })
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
    fn assistant_dropdown(
        &self,
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        disabled: bool,
        options: Vec<(String, Action, bool, bool)>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let focus = self.focus.clone();
        Button::new(ElementId::Name(key.into()))
            .label(label)
            .xsmall()
            .px_2()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(cx.theme().background.opacity(0.7))
                    .foreground(cx.theme().foreground)
                    .hover(cx.theme().accent)
                    .active(cx.theme().primary.opacity(0.2)),
            )
            .border_color(cx.theme().border)
            .disabled(disabled)
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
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
                                        let _ = view
                                            .update(cx, |this, cx| this.handle(action, window, cx));
                                    });
                                });
                            }),
                    );
                }
                menu
            })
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
            self.telemetry_track(
                clarora_gpui::telemetry::Name::UiAction,
                serde_json::json!({"action": "assistant.open"}),
            );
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
                sentence: None,
            },
            None,
            source,
            revision,
            false,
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
            self.clear_failed_assistant_turn();
        }
        Ok(())
    }

    /// Dismiss a failed/cancelled assistant turn after the draft changes so the
    /// history view does not keep showing its stale pending references or a
    /// ghost saving turn. Successful commits are reconciled only by `poll_chat`
    /// through `pending_committed`.
    pub(super) fn clear_failed_assistant_turn(&mut self) {
        if self.chat.running || self.assistant.error.is_empty() {
            return;
        }
        self.assistant.pending = None;
        self.assistant.pending_committed = false;
        self.assistant.failed_output.clear();
        self.assistant.failed_comparison = None;
        self.assistant.error.clear();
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
                sentence: None,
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
                sentence: None,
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
            "video" if !self.video_repeat_masks_english() && !self.video.cues.is_empty() => self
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
                match (question.trim().is_empty(), draft.trim().is_empty()) {
                    (true, true) => String::new(),
                    (false, true) => question,
                    (true, false) => draft,
                    (false, false) => format!(
                        "题目：
{question}

我的作答：
{draft}"
                    ),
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
        self.add_assistant_references(reference, None, None, None, false, window, cx)
    }
    pub(super) fn add_assistant_reference_with_template(
        &mut self,
        reference: Reference,
        apply_template: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.add_assistant_references(reference, None, None, None, apply_template, window, cx)
    }
    pub(super) fn add_subtitle_question(
        &mut self,
        text: String,
        sentence: Option<String>,
        apply_template: bool,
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
        self.add_subtitle_question_with(
            text,
            sentence,
            Some(transcript),
            apply_template,
            window,
            cx,
        )
    }

    /// Quote a selection from the English transcript view. The full background
    /// is the deduplicated English paragraphs, not the bilingual cue text.
    pub(super) fn add_transcript_question(
        &mut self,
        text: String,
        sentence: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.video.transcript.text.trim().is_empty(),
            "当前没有可引用的全文"
        );
        self.add_subtitle_question_with(
            text,
            sentence,
            Some(self.video.transcript.text.clone()),
            true,
            window,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_transcript_question_frozen(
        &mut self,
        text: String,
        sentence: Option<String>,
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
                sentence,
            },
            Some(transcript),
            source,
            revision,
            true,
            window,
            cx,
        )
    }

    fn add_subtitle_question_with(
        &mut self,
        text: String,
        sentence: Option<String>,
        transcript: Option<String>,
        apply_template: bool,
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
                sentence,
            },
            transcript,
            source,
            revision,
            apply_template,
            window,
            cx,
        )
    }

    /// Resolve the local identity of the current reading document so a quote
    /// and its page/book text share one reference group.
    fn current_document_source(&self) -> Option<String> {
        if self.page != "pdf" {
            return None;
        }
        if let Some(reading) = &self.reading.ebook_reading {
            return Some(format!(
                "document:ebook:{}:{}",
                reading.book.path.to_string_lossy(),
                reading.page
            ));
        }
        self.reading.pdf_path.as_ref().map(|path| {
            format!(
                "document:pdf:{}:{}",
                path.to_string_lossy(),
                self.reading.pdf_page
            )
        })
    }

    /// Add a plain quote together with the page's full material background.
    /// Selections inside the assistant and hidden blind material never attach
    /// unrelated page text.
    pub(super) fn add_plain_quote_with_background(
        &mut self,
        mut reference: Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let offered_from_assistant = self
            .assistant
            .offer
            .as_ref()
            .is_some_and(|(offered, _)| *offered == reference)
            && self.assistant.offer_from_assistant;
        if offered_from_assistant {
            return self.add_assistant_reference_with_template(reference, true, window, cx);
        }
        let mut background = None;
        let mut source = reference.source.clone();
        let mut revision = reference.revision.clone();
        match self.page.as_str() {
            "pdf" => {
                if let Some(document_source) = self.current_document_source() {
                    source = Some(document_source);
                    revision = None;
                    reference.source = source.clone();
                    reference.revision = revision.clone();
                }
                background = Some(self.current_material_text(cx, false));
            }
            "listening" | "video" => {
                if let Some((subtitle_source, subtitle_revision)) = self.subtitle_source() {
                    source = Some(subtitle_source);
                    revision = Some(subtitle_revision);
                    reference.source = source.clone();
                    reference.revision = revision.clone();
                }
                background = Some(self.current_material_text(cx, false));
            }
            "flashcard" | "discover" => {
                if let Some(card) = self.current_card()
                    && self.revealed
                    && !self.card_blind_active_for(&card)
                {
                    source = Some(format!("card:{}:{}", card.kind, card.id));
                    revision = None;
                    reference.source = source.clone();
                    reference.revision = None;
                    background = Some(self.current_material_text(cx, false));
                }
            }
            "speaking" | "writing" => {
                background = Some(self.current_material_text(cx, false));
            }
            _ => {}
        }
        let background = background.filter(|text| !text.trim().is_empty());
        self.add_assistant_references(reference, background, source, revision, true, window, cx)
    }
    #[allow(clippy::too_many_arguments)]
    fn add_assistant_references(
        &mut self,
        reference: Reference,
        transcript: Option<String>,
        source: Option<String>,
        revision: Option<String>,
        apply_template: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!reference.text.trim().is_empty(), "请先用鼠标选取文字");
        let selected_text = reference.text.clone();
        let mut replace_failed_quote = false;
        if !self.chat.running
            && self.assistant.pending.is_some()
            && !self.assistant.error.is_empty()
        {
            let failed_refs = self
                .assistant
                .pending
                .as_ref()
                .map(|(_, references)| references.clone());
            self.clear_failed_assistant_turn();
            if failed_refs.as_ref() == Some(&self.assistant.references)
                && !self.assistant.references.contains(&reference)
            {
                // Moving on to a different word replaces the stale failed
                // quote; re-quoting the same word keeps the existing draft
                // (word, sentence and background) intact.
                replace_failed_quote = true;
            }
        }
        let mut next = if replace_failed_quote {
            Vec::new()
        } else {
            self.assistant.references.clone()
        };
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
                    sentence: None,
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
        self.clear_failed_assistant_turn();
        self.assistant.offer = None;
        self.open_assistant(window, cx);
        let template_notice = if apply_template {
            self.apply_quote_template(&selected_text, window, cx)
        } else {
            None
        };
        self.inputs
            .textarea(crate::InputKey::Question)
            .update(cx, |state, cx| state.focus(window, cx));
        if let Some(notice) = template_notice.or(notice) {
            self.report_status(FeedbackKind::Info, notice);
        }
        Ok(())
    }

    /// Last explicit selection/plain quote suitable for `{selection}` in manual
    /// quick-template clicks. Full transcript backgrounds are skipped.
    pub(super) fn assistant_template_selection(&self) -> Option<String> {
        self.assistant
            .references
            .iter()
            .rev()
            .find(|reference| {
                matches!(
                    reference.kind,
                    ReferenceKind::SelectedSubtitle | ReferenceKind::Plain
                )
            })
            .map(|reference| reference.text.clone())
    }

    /// Apply the configured default template to a fresh quote. When the
    /// assistant context is still loading, defer until the restored draft is
    /// known so a persisted user draft is never overwritten blindly.
    fn apply_quote_template(
        &mut self,
        selected_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let ui = self.ui_lang;
        let target = self.settings.target_lang;
        self.assistant.pending_auto_template = None;
        let template = prompt_templates::default_template(&self.assistant.templates, ui, target)?;
        let template_id = template.id.clone();
        let rendered =
            prompt_templates::render_template(template, Some(selected_text), ui, target)?;
        if !self.chat.is_loading() && self.chat.context == self.chat_context_key(cx) {
            self.apply_rendered_default_template(template_id, rendered, window, cx)
        } else {
            self.assistant.pending_auto_template = Some((template_id, rendered));
            None
        }
    }

    pub(super) fn apply_rendered_default_template(
        &mut self,
        template_id: String,
        rendered: prompt_templates::RenderedTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let ui = self.ui_lang;
        let current = self.value(crate::InputKey::Question, cx);
        let replace = current.trim().is_empty()
            || self.assistant.auto_applied_template.as_deref() == Some(current.as_str());
        if !replace {
            return Some(
                ui.text(
                    "已添加引用（保留当前未发送的问题草稿）",
                    "Referencia añadida (se conserva tu borrador actual)",
                )
                .into(),
            );
        }
        self.set(crate::InputKey::Question, rendered.text.clone(), window, cx);
        self.assistant.auto_applied_template = Some(rendered.text);
        self.assistant.active_template_id = Some(template_id);
        rendered.selection_truncated.then(|| {
            ui.text(
                "选中文字较长，模板内仅展示前 500 字，完整原文已附在下方引用",
                "Selección larga: la plantilla muestra los primeros 500 car.; el texto completo sigue citado",
            )
            .to_string()
        })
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
        let in_assistant = self.assistant.last_source == SelectionSource::Assistant;
        if !in_assistant
            && (self.page == "settings"
                || self.page == "meditation"
                || (self.page == "listening" && self.audio.blind.enabled))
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
        let from_assistant = in_assistant || assistant_input_focused;
        let from_transcript = self.page == "video"
            && self.video.transcript_open
            && source == SelectionSource::Transcript;
        if from_transcript && let Some(text) = self.transcript_selection_text() {
            let (source, revision) = self
                .subtitle_source()
                .map(|(source, revision)| (Some(source), Some(revision)))
                .unwrap_or((None, None));
            self.assistant.offer_transcript = Some(self.video.transcript.text.clone());
            self.assistant.offer_from_assistant = false;
            self.assistant.offer = Some((
                Reference {
                    text,
                    kind: ReferenceKind::SelectedSubtitle,
                    source,
                    revision,
                    sentence: self.transcript_selection_sentence(),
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
        if matches!(self.page.as_str(), "flashcard" | "discover") && !selected.is_empty() {
            let source = self
                .current_card()
                .map(|card| format!("card:{}:{}", card.kind, card.id));
            let sentence = self.subtitle_text.borrow().selection_sentence();
            self.assistant.offer_transcript = None;
            self.assistant.offer_from_assistant = false;
            self.assistant.offer = Some((
                Reference {
                    text: selected,
                    kind: ReferenceKind::Plain,
                    source,
                    revision: None,
                    sentence,
                },
                position,
            ));
            cx.notify();
            return;
        }
        if matches!(self.page.as_str(), "video" | "listening") && !selected.is_empty() {
            let sentence = self.subtitle_text.borrow().selection_sentence();
            self.assistant.offer_transcript = None;
            self.assistant.offer_from_assistant = false;
            self.assistant.offer = Some((
                Reference {
                    text: selected,
                    kind: ReferenceKind::SelectedSubtitle,
                    sentence,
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
                let selection_context =
                    gpui_kit::base::TextSelection::selected_text_with_context(window, cx);
                let tv_selected = selection_context
                    .as_ref()
                    .map(|context| context.selected.clone())
                    .unwrap_or_else(|| gpui_kit::base::TextSelection::selected_text(window, cx));
                if !tv_selected.trim().is_empty() && tv_selected.chars().count() <= 120_000 {
                    let tv_sentence = selection_context.as_ref().and_then(|context| {
                        clarora_gpui::assistant::extract_enclosing_sentence(
                            &context.block_text,
                            context.selected_range.clone(),
                        )
                    });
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
                            let sentence = if from_transcript {
                                this.transcript_selection_sentence()
                            } else {
                                tv_sentence
                            };
                            this.assistant.offer_transcript = None;
                            this.assistant.offer_from_assistant = from_assistant;
                            this.assistant.offer = Some((
                                Reference {
                                    text: tv_selected,
                                    kind,
                                    source,
                                    revision,
                                    sentence,
                                },
                                position,
                            ));
                            cx.notify();
                        }
                    });
                    return;
                }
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
                                let sentence = if from_transcript {
                                    this.transcript_selection_sentence()
                                } else if from_assistant {
                                    None
                                } else {
                                    let material = this.current_material_text(cx, false);
                                    clarora_gpui::assistant::extract_unique_sentence(
                                        &material, &selected,
                                    )
                                };
                                this.assistant.offer_transcript = None;
                                this.assistant.offer_from_assistant = from_assistant;
                                this.assistant.offer = Some((
                                    Reference {
                                        text: selected,
                                        kind,
                                        source,
                                        revision,
                                        sentence,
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
            "listening" => self
                .selected_annotation_anchor()
                .is_some()
                .then_some(Action::AudioAnnotate),
            "video" => self
                .subtitle_text
                .borrow()
                .annotation_selection_video()
                .map(|(index, ..)| Action::VideoAnnotate(index)),
            "flashcard" | "discover" => (self.revealed
                && self.current_card().is_some_and(|card| {
                    !self.card_blind_active_for(&card)
                        && clarora_gpui::annotations::quote_byte_range(
                            &card.front,
                            reference.text.trim(),
                        )
                        .is_some()
                }))
            .then(|| Action::CardAnnotationFromSelection(reference.text.clone())),
            _ => None,
        };
        let dictionary_action = reference
            .text
            .chars()
            .any(|ch| ch.is_ascii_alphabetic())
            .then(|| Action::DictionaryLookup(reference.text.clone()));
        let skill_action = (matches!(self.page.as_str(), "speaking" | "writing")
            && !reference.text.trim().is_empty()
            && reference.text.chars().count() <= 2_000)
            .then(|| {
                let source = match self.page.as_str() {
                    "speaking" => self
                        .speaking_current_label()
                        .map(|label| format!("口语草稿 · {label}"))
                        .unwrap_or_else(|| "口语草稿".into()),
                    _ => "写作练习".into(),
                };
                Action::Skill(crate::domains::skills::Command::NewPrefilled(
                    crate::writing_ui::skill_prefill_from_selection(&reference.text, source),
                ))
            });
        let clip_action = (self.page == "listening"
            && !self.audio.blind.enabled
            && self
                .subtitle_text
                .borrow()
                .selection_clip_range(&self.audio.cues)
                .is_some())
        .then_some(Action::AudioClipSelection);
        let count = 3
            + usize::from(annotate_action.is_some())
            + usize::from(dictionary_action.is_some())
            + usize::from(skill_action.is_some())
            + usize::from(clip_action.is_some());
        let width = selection_offer_width(count)
            .min(f32::from(window.viewport_size().width) - 16.)
            .max(200.);
        let viewport = window.viewport_size();
        let columns = if width < count as f32 * 90. {
            ((width - 8.) / 100.).floor().max(1.) as usize
        } else {
            count
        };
        let height = 44. + 36. * (count.div_ceil(columns) - 1) as f32;
        let button = |key: &'static str, label: &'static str, action: Action, primary: bool| {
            let mut button = self
                .button(key, label, action, cx)
                .h(px(32.))
                .px_2()
                .when(columns == count, |b| b.flex_1())
                .when(columns < count, |b| {
                    b.w(px((width - 14.) / columns as f32 - 4.))
                });
            if primary {
                button = button.primary();
            }
            button
        };
        Some(
            div()
                .id("selection-offer")
                .absolute()
                .left(position.x.min(viewport.width - px(width + 8.)).max(px(8.)))
                .top(
                    (position.y + px(12.))
                        .min(viewport.height - px(height + 8.))
                        .max(px(8.)),
                )
                .p_1()
                .w(px(width))
                .h(px(height))
                .flex_wrap()
                .occlude()
                .flex()
                .items_center()
                .gap_1()
                .rounded_lg()
                .shadow_lg()
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .when_some(dictionary_action, |bar, action| {
                    bar.child(
                        button(
                            "selection-dictionary",
                            ui.text("查词典", "Diccionario"),
                            action,
                            false,
                        )
                        .into_any_element(),
                    )
                })
                .child(
                    button(
                        "selection-copy",
                        ui.text("复制", "Copiar"),
                        Action::CopySelection(reference.text.clone()),
                        false,
                    )
                    .into_any_element(),
                )
                .child(
                    button(
                        "selection-ask-ai",
                        ui.text("问 AI", "Preguntar IA"),
                        Action::AssistantQuote(reference.clone()),
                        true,
                    )
                    .into_any_element(),
                )
                .child(
                    button(
                        "selection-extract-skill",
                        ui.text("提炼 Skill", "Extraer Skill"),
                        Action::Skill(crate::domains::skills::Command::ExtractSelection(
                            reference.text.clone(),
                        )),
                        false,
                    )
                    .outline()
                    .border_color(cx.theme().primary)
                    .text_color(cx.theme().primary)
                    .tooltip(ui.text(
                        "用 AI 从所选文字直接生成 Skill 草稿",
                        "Crear un borrador de Skill con IA a partir de la selección",
                    )),
                )
                .when_some(skill_action, |bar, action| {
                    bar.child(
                        button(
                            "selection-save-skill",
                            ui.text("存为 Skill", "Guardar Skill"),
                            action,
                            false,
                        )
                        .into_any_element(),
                    )
                })
                .when_some(annotate_action, |bar, action| {
                    bar.child(
                        button(
                            "selection-annotate",
                            ui.text("批注", "Anotar"),
                            action,
                            false,
                        )
                        .into_any_element(),
                    )
                })
                .when_some(clip_action, |bar, action| {
                    bar.child(
                        button(
                            "selection-clip",
                            ui.text("截取片段", "Fragmento"),
                            action,
                            false,
                        )
                        .into_any_element(),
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
            let chars = refs[0].text.chars().count()
                + refs[0]
                    .sentence
                    .as_deref()
                    .map_or(0, |sentence| sentence.chars().count());
            let has_sentence = refs[0]
                .sentence
                .as_deref()
                .is_some_and(|sentence| !sentence.trim().is_empty());
            match ui {
                UiLang::Zh => match (refs[0].kind, has_sentence) {
                    (ReferenceKind::TranscriptBackground, _) => {
                        format!("全文背景 · {chars} 字")
                    }
                    (ReferenceKind::SelectedSubtitle | ReferenceKind::Plain, true) => {
                        format!("选区 + 原句 · {chars} 字")
                    }
                    (ReferenceKind::SelectedSubtitle | ReferenceKind::Plain, false) => {
                        format!("选区片段 · {chars} 字")
                    }
                },
                UiLang::Es => match (refs[0].kind, has_sentence) {
                    (ReferenceKind::TranscriptBackground, _) => {
                        format!("Contexto · {chars} car.")
                    }
                    (ReferenceKind::SelectedSubtitle | ReferenceKind::Plain, true) => {
                        format!("Selección + frase · {chars} car.")
                    }
                    (ReferenceKind::SelectedSubtitle | ReferenceKind::Plain, false) => {
                        format!("Fragmento · {chars} car.")
                    }
                },
            }
        } else {
            let chars: usize = refs
                .iter()
                .map(|reference| {
                    reference.text.chars().count()
                        + reference
                            .sentence
                            .as_deref()
                            .map_or(0, |sentence| sentence.chars().count())
                })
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
        let quote_html = |text: &str| {
            format!(
                "<p>{}</p>",
                text.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('\n', "<br/>")
            )
        };
        let mut card = div()
            .p_3()
            .rounded_lg()
            .bg(cx.theme().muted)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                TextView::html(SharedString::from(key.clone()), quote_html(&reference.text))
                    .selectable(true),
            );
        if let Some(sentence) = reference
            .sentence
            .as_deref()
            .filter(|sentence| !sentence.trim().is_empty())
        {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(self.ui_lang.text("所在原句", "Frase original")),
                    )
                    .child(
                        TextView::html(
                            SharedString::from(format!("{key}-sentence")),
                            quote_html(sentence),
                        )
                        .selectable(true),
                    ),
            );
        }
        card.into_any_element()
    }
    fn assistant_templates_panel(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let target = self.settings.target_lang;
        let muted = cx.theme().muted_foreground;
        let question_nonempty = !self.value(crate::InputKey::Question, cx).trim().is_empty();
        let mut panel = div()
            .id("assistant-templates-panel")
            .flex_shrink_0()
            .max_h(px(340.))
            .overflow_y_scroll()
            .p_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("提示词模板", "Plantillas de instrucciones")),
                    )
                    .child(
                        self.assistant_button(
                            "assistant-templates-close",
                            ui.text("收起", "Ocultar"),
                            Action::AssistantTemplatesToggle,
                            cx,
                        )
                        .px_2()
                        .xsmall(),
                    ),
            );
        let default = prompt_templates::default_template(&self.assistant.templates, ui, target);
        let mut status = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .p_2()
            .rounded_lg()
            .text_xs();
        if let Some(template) = default {
            let name = template.effective_name(ui, target);
            status = status
                .bg(cx.theme().primary.opacity(0.14))
                .text_color(cx.theme().primary)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(match ui {
                            UiLang::Zh => {
                                format!("划词点「问 AI」自动填入：{name}（确认后发送）")
                            }
                            UiLang::Es => {
                                format!(
                                    "Al preguntar con selección se rellena: {name} (envío manual)"
                                )
                            }
                        }),
                )
                .child(
                    self.assistant_button(
                        "assistant-template-clear-default",
                        ui.text("取消默认", "Quitar defecto"),
                        Action::AssistantTemplateSetDefault(None),
                        cx,
                    )
                    .px_2()
                    .xsmall(),
                );
        } else {
            status = status.text_color(muted).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .child(ui.text(
                        "未设置划词默认：划词点「问 AI」将保持空白问题框，你也可以随时点下方快捷模板。",
                        "Sin plantilla predeterminada: al preguntar con selección el cuadro queda vacío; puedes usar las plantillas rápidas de abajo.",
                    )),
            );
        }
        panel = panel.child(status);
        match &self.assistant.template_editor {
            TemplateEditorMode::Closed => {
                if self.assistant.templates.templates.is_empty() {
                    panel = panel.child(div().text_xs().text_color(muted).child(ui.text(
                        "还没有提问模板。新建一条自定义模板，或恢复 3 条内置模板。",
                        "Aún no hay plantillas. Crea una o restaura las 3 predefinidas.",
                    )));
                } else {
                    let mut list = div().flex().flex_col().gap_2().min_w_0();
                    let default_id = default.map(|template| template.id.as_str());
                    let count = self.assistant.templates.templates.len();
                    for (index, template) in self.assistant.templates.templates.iter().enumerate() {
                        let is_default = default_id == Some(template.id.as_str());
                        let is_active = question_nonempty
                            && self.assistant.active_template_id.as_deref()
                                == Some(template.id.as_str());
                        let name = template.effective_name(ui, target);
                        let preview = prompt_templates::preview_text(template, ui, target);
                        let mut row = div()
                            .p_2()
                            .rounded_md()
                            .border_2()
                            .border_color(if is_active {
                                cx.theme().primary
                            } else if is_default {
                                cx.theme().primary.opacity(0.65)
                            } else {
                                cx.theme().border
                            })
                            .when(is_active, |v| v.bg(cx.theme().primary.opacity(0.08)))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(name),
                                    )
                                    .when(is_active, |v| {
                                        v.child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(cx.theme().primary.opacity(0.14))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().primary)
                                                .child(ui.text("当前使用", "En uso")),
                                        )
                                    })
                                    .when(is_default, |v| {
                                        v.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().primary)
                                                .child(ui.text("划词默认", "Predeterminada")),
                                        )
                                    })
                                    .when(template.is_unmodified_builtin(), |v| {
                                        v.child(
                                            div()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(ui.text("内置", "Predefinida")),
                                        )
                                    }),
                            )
                            .child(div().text_xs().text_color(muted).truncate().child(preview))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_wrap()
                                    .child(
                                        self.assistant_button(
                                            format!("assistant-template-use-{}", template.id),
                                            ui.text("使用模板", "Usar plantilla"),
                                            Action::AssistantTemplateApply(template.id.clone()),
                                            cx,
                                        )
                                        .px_2()
                                        .xsmall(),
                                    )
                                    .child(
                                        self.assistant_button(
                                            format!("assistant-template-default-{}", template.id),
                                            if is_default {
                                                ui.text("取消默认", "Quitar defecto")
                                            } else {
                                                ui.text("设为默认", "Usar por defecto")
                                            },
                                            Action::AssistantTemplateSetDefault(if is_default {
                                                None
                                            } else {
                                                Some(template.id.clone())
                                            }),
                                            cx,
                                        )
                                        .px_2()
                                        .xsmall(),
                                    )
                                    .child(
                                        self.assistant_button(
                                            format!("assistant-template-edit-{}", template.id),
                                            ui.text("编辑", "Editar"),
                                            Action::AssistantTemplateStartEdit(template.id.clone()),
                                            cx,
                                        )
                                        .px_2()
                                        .xsmall(),
                                    )
                                    .child(
                                        self.assistant_button(
                                            format!("assistant-template-up-{}", template.id),
                                            "↑",
                                            Action::AssistantTemplateMove(
                                                template.id.clone(),
                                                true,
                                            ),
                                            cx,
                                        )
                                        .px_2()
                                        .xsmall()
                                        .disabled(index == 0),
                                    )
                                    .child(
                                        self.assistant_button(
                                            format!("assistant-template-down-{}", template.id),
                                            "↓",
                                            Action::AssistantTemplateMove(
                                                template.id.clone(),
                                                false,
                                            ),
                                            cx,
                                        )
                                        .px_2()
                                        .xsmall()
                                        .disabled(index + 1 >= count),
                                    )
                                    .child(
                                        self.assistant_button(
                                            format!("assistant-template-delete-{}", template.id),
                                            ui.text("删除", "Eliminar"),
                                            Action::AssistantTemplateDelete(template.id.clone()),
                                            cx,
                                        )
                                        .px_2()
                                        .xsmall(),
                                    ),
                            );
                        row = row.w_full();
                        list = list.child(row);
                    }
                    panel = panel.child(list);
                }
                let at_limit =
                    self.assistant.templates.templates.len() >= prompt_templates::MAX_TEMPLATES;
                let mut footer = div().flex().items_center().gap_2().flex_wrap().child(
                    self.assistant_button(
                        "assistant-template-new",
                        ui.text("+ 新建模板", "+ Nueva plantilla"),
                        Action::AssistantTemplateStartNew,
                        cx,
                    )
                    .primary()
                    .px_2()
                    .xsmall()
                    .disabled(at_limit),
                );
                if self.assistant.templates.needs_builtin_restore() {
                    footer = footer.child(
                        self.assistant_button(
                            "assistant-template-restore",
                            ui.text("恢复内置模板", "Restaurar predefinidas"),
                            Action::AssistantTemplateRestoreDefaults,
                            cx,
                        )
                        .px_2()
                        .xsmall(),
                    );
                }
                if at_limit {
                    footer = footer.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(ui.text("最多保存 12 条模板", "Máximo 12 plantillas")),
                    );
                }
                panel = panel.child(footer);
            }
            mode @ (TemplateEditorMode::New | TemplateEditorMode::Edit(_)) => {
                let title = match mode {
                    TemplateEditorMode::New => ui.text("新建模板", "Nueva plantilla"),
                    TemplateEditorMode::Edit(_) => ui.text("编辑模板", "Editar plantilla"),
                    TemplateEditorMode::Closed => "",
                };
                let mut form = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted.opacity(0.35))
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(self.field(
                        crate::InputKey::TemplateName,
                        ui.text("模板名称", "Nombre de la plantilla"),
                    ))
                    .child(self.field(
                        crate::InputKey::TemplateBody,
                        ui.text("提问内容", "Pregunta"),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(ui.text(
                                        "可选：插入 {selection} 代表划取的词句；不写时选区原文仍会自动附在引用中。",
                                        "Opcional: usa {selection} para el texto elegido; el original siempre se adjunta.",
                                    )),
                            )
                            .child(
                                self.assistant_button(
                                    "assistant-template-insert-var",
                                    ui.text("+ 插入 {selection}", "+ Insertar {selection}"),
                                    Action::AssistantTemplateInsertVar,
                                    cx,
                                )
                                .px_2()
                                .xsmall(),
                            ),
                    );
                if !self.assistant.template_form_error.is_empty() {
                    form = form.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(self.assistant.template_form_error.clone()),
                    );
                }
                form = form.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.assistant_button(
                                "assistant-template-save",
                                ui.text("保存模板", "Guardar plantilla"),
                                Action::AssistantTemplateSave,
                                cx,
                            )
                            .primary()
                            .px_2()
                            .xsmall(),
                        )
                        .child(
                            self.assistant_button(
                                "assistant-template-cancel",
                                ui.text("取消", "Cancelar"),
                                Action::AssistantTemplateCancelEdit,
                                cx,
                            )
                            .px_2()
                            .xsmall(),
                        ),
                );
                panel = panel.child(form);
            }
        }
        panel.into_any_element()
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
        let available_width = match mount {
            Mount::Column => column_width
                .max(assistant::MIN_COLUMN)
                .min(f32::from(window.viewport_size().width) - 16.),
            Mount::Page => {
                let fullscreen = self.video.fullscreen && self.page == "video";
                let navigation_width = if !fullscreen {
                    224. * self.navigation_progress()
                } else {
                    0.
                };
                (f32::from(window.viewport_size().width) - navigation_width).max(0.)
            }
        };
        let history_view = if let Some(view) = &self.assistant.history_view {
            view.clone()
        } else {
            let owner = cx.entity().downgrade();
            let view = cx.new(|cx| super::assistant_history_ui::HistoryView::new(owner, self, cx));
            self.assistant.history_view = Some(view.clone());
            view
        };
        history_view.update(cx, |view, cx| view.set_width(available_width, cx));
        let history = AnyView::from(history_view)
            .cached(StyleRefinement::default().flex_1().min_h_0().min_w_0());
        let mut composer = div()
            .id("assistant-composer-content")
            .flex_shrink_0()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap_1()
            // Keep editor mouse-downs from reaching selectable subtitle text
            // behind a narrow assistant overlay; history text must still reach
            // the window text-selection layer for reply selection.
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation());
        let refs = &self.assistant.references;
        let has_background = refs
            .iter()
            .any(|reference| reference.kind == ReferenceKind::TranscriptBackground);
        // Quick templates only make sense once material is quoted, and they
        // stay above the model picker so the status strip is the last thing
        // read before the question box.
        let mut prompts = div().flex().items_center().gap_2().flex_wrap();
        if !refs.is_empty() && !self.assistant.templates.templates.is_empty() {
            let default_id =
                prompt_templates::default_template(&self.assistant.templates, ui, target)
                    .map(|template| template.id.clone());
            let question_nonempty = !self.value(crate::InputKey::Question, cx).trim().is_empty();

            for template in &self.assistant.templates.templates {
                let is_active = question_nonempty
                    && self.assistant.active_template_id.as_deref() == Some(template.id.as_str());
                let label = template.effective_name(ui, target);
                let label = if default_id.as_deref() == Some(template.id.as_str()) {
                    format!("★ {label}")
                } else {
                    label
                };
                let key = template
                    .builtin_button_key()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("prompt-template-{}", template.id));
                let button = self
                    .assistant_button(
                        key,
                        label,
                        Action::AssistantTemplateApply(template.id.clone()),
                        cx,
                    )
                    .disabled(self.chat.running || self.chat.is_loading())
                    .when(is_active, |button| button.text_color(cx.theme().primary));
                prompts = prompts.child(
                    div()
                        .rounded_md()
                        .border_2()
                        .border_color(if is_active {
                            cx.theme().primary
                        } else {
                            gpui::transparent_black()
                        })
                        .when(is_active, |v| v.bg(cx.theme().primary.opacity(0.14)))
                        .child(button),
                );
            }
        }
        composer = composer
            .child(prompts.child(self.assistant_button(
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
            )))
            // The last confirmation before send: does this turn quote the
            // original? It sits directly above the question box, so the answer
            // is in view while the user is typing.
            .child(self.assistant_reference_status(refs, ui, cx));
        if self.assistant.enabled && !self.assistant.legacy && self.assistant.compare.enabled {
            let targets = self.assistant_model_targets();
            let effective = self.assistant_compare_targets().ok();
            let locked =
                self.chat.running || self.chat.is_loading() || self.tasks.foreground.is_running();
            let a_selected = effective.as_ref().map(|(a, _)| a.id.as_str()).unwrap_or("");
            let b_selected = effective.as_ref().map(|(_, b)| b.id.as_str()).unwrap_or("");
            let a_label = effective
                .as_ref()
                .map(|(a, _)| crate::ui::chip_label(&a.display_label()))
                .unwrap_or_else(|| "A".into());
            let b_label = effective
                .as_ref()
                .map(|(_, b)| crate::ui::chip_label(&b.display_label()))
                .unwrap_or_else(|| "B".into());
            let options = |side: ComparisonSide, selected: &str| {
                targets
                    .iter()
                    .map(|target| {
                        (
                            target.display_label(),
                            Action::AssistantCompareTarget(side, target.id.clone()),
                            target.id == selected,
                            false,
                        )
                    })
                    .collect::<Vec<_>>()
            };
            let row = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(self.assistant_dropdown(
                    "assistant-compare-a",
                    format!("A：{a_label} ▾"),
                    locked,
                    options(ComparisonSide::A, a_selected),
                    cx,
                ))
                .child(self.assistant_dropdown(
                    "assistant-compare-b",
                    format!("B：{b_label} ▾"),
                    locked,
                    options(ComparisonSide::B, b_selected),
                    cx,
                ));
            composer = composer.child(row).child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "两路同时请求会消耗两份额度；回答在同一轮内左右对比，并选择下一轮主回答。",
                        "Dos solicitudes simultáneas consumen doble cuota; compara las respuestas y elige la principal para el siguiente turno.",
                    )),
            );
            if effective.is_none() {
                composer =
                    composer.child(div().text_xs().text_color(cx.theme().danger).child(ui.text(
                        "双模型对比需要两个可用模型配置，请先在设置中配置第二个模型。",
                        "La comparación necesita dos configuraciones de modelo disponibles.",
                    )));
            }
        }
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
                    .when(self.chat.running, |row| {
                        row.child(
                            self.assistant_button(
                                "cancel-ai",
                                ui.text("停止回答", "Detener respuesta"),
                                Action::Cancel,
                                cx,
                            )
                            .disabled(!self.chat.running),
                        )
                    })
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
        let wide = self.assistant.fullscreen && window.viewport_size().width >= px(980.);
        let mut header = div()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(!wide, |v| v.flex_col())
                    .when(wide, |v| v.items_center().justify_between())
                    .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(ui.text("✦ 学习助手", "✦ Asistente de estudio")),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when(!self.video.fullscreen, |row| {
                                        row.child(
                                            self.assistant_button(
                                                "assistant-fullscreen-toggle",
                                                if self.assistant.fullscreen {
                                                    ui.text(
                                                        "退出全屏",
                                                        "Salir de pantalla completa",
                                                    )
                                                } else {
                                                    ui.text("全屏", "Pantalla completa")
                                                },
                                                Action::AssistantFullscreen,
                                                cx,
                                            )
                                            .ghost()
                                            .tooltip(
                                                if self.assistant.fullscreen {
                                                    ui.text(
                                                        "返回右侧边栏查看（Esc）",
                                                        "Volver al panel lateral (Esc)",
                                                    )
                                                } else {
                                                    ui.text(
                                                        "全屏展开学习助手，方便阅读长回答",
                                                        "Expandir el asistente a pantalla completa",
                                                    )
                                                },
                                            ),
                                        )
                                    })
                                    .child(
                                        self.assistant_button(
                                            "close-assistant",
                                            if mount == Mount::Column || self.assistant.fullscreen {
                                                ui.text("收起", "Ocultar")
                                            } else if matches!(
                                                self.page.as_str(),
                                                "video" | "listening"
                                            ) {
                                                ui.text("返回字幕", "Volver a los subtítulos")
                                            } else {
                                                ui.text("返回学习", "Volver al estudio")
                                            },
                                            Action::Assistant,
                                            cx,
                                        )
                                        .ghost(),
                                    ),
                            ),
                    )
                    .when(self.assistant.legacy, |v| {
                        v.child(ui.text("当前材料的历史会话", "Conversaciones sobre este material"))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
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
                                "chat-history",
                                ui.text("历史", "Historial"),
                                Action::AssistantSessions,
                                cx,
                            ))
                            .child(
                                self.assistant_button(
                                    "assistant-templates-toggle",
                                    if prompt_templates::default_template(
                                        &self.assistant.templates,
                                        ui,
                                        target,
                                    )
                                    .is_some()
                                    {
                                        ui.text("模板 · 默认", "Plantillas · Auto")
                                    } else {
                                        ui.text("模板", "Plantillas")
                                    },
                                    Action::AssistantTemplatesToggle,
                                    cx,
                                ),
                            )
                            .when(self.assistant.enabled && !self.assistant.legacy, |row| {
                                row.child(
                                    self.assistant_button(
                                        "assistant-compare-toggle",
                                        match (ui, self.assistant.compare.enabled) {
                                            (UiLang::Zh, true) => "✓ 对比",
                                            (UiLang::Zh, false) => "对比",
                                            (UiLang::Es, true) => "✓ Comparar",
                                            (UiLang::Es, false) => "Comparar",
                                        },
                                        Action::AssistantCompareToggle,
                                        cx,
                                    )
                                    .disabled(
                                        self.chat.running
                                            || self.chat.is_loading()
                                            || self.tasks.foreground.is_running(),
                                    )
                                    .tooltip(ui.text(
                                        "双模型对比：同一轮并行询问两个模型，消耗两份额度",
                                        "Comparar dos modelos en paralelo; consume doble cuota",
                                    )),
                                )
                            }),
                    ),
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
            .when_some(
                self.assistant
                    .templates_open
                    .then(|| self.assistant_templates_panel(cx)),
                |v, panel| v.child(panel),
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
