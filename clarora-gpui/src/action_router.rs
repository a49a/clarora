//! Application actions coordinate domain controllers.
use super::*;

impl AppView {
    pub(super) fn handle(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let action = if self.page == "sentences" {
            match action {
                Action::Play => Action::Sentence(sentence_search_ui::Command::Toggle),
                Action::Next => Action::Sentence(sentence_search_ui::Command::Step(true)),
                Action::Previous => Action::Sentence(sentence_search_ui::Command::Step(false)),
                other => other,
            }
        } else {
            action
        };
        if self.focus_mode.active()
            && matches!(
                &action,
                Action::Timer(_)
                    | Action::TimerPause
                    | Action::TimerReset
                    | Action::FocusStart(_)
                    | Action::FocusResume
            )
        {
            self.report_status(
                FeedbackKind::Info,
                "电脑专注期间不能暂停、重置或改变时长；如需提前结束，请使用顶部「紧急结束」".into(),
            );
            cx.notify();
            return;
        }
        self.video.picture_click = None;
        // Modal confirmation owns interaction until it is confirmed or dismissed.
        if window.has_active_dialog(cx) && !matches!(action, Action::LibraryConfirmDelete(_)) {
            return;
        }
        if !matches!(action, Action::VideoArrow(..)) {
            if matches!(action, Action::SelectPart(_) | Action::SelectPartAtEnd(_)) {
                self.video.part_confirmation = None;
            } else {
                self.dismiss_video_part_confirmation();
            }
        }
        if matches!(
            &action,
            Action::Flip
                | Action::ReplayCard
                | Action::CardRevealText
                | Action::CardPlayMode(..)
                | Action::CardCaptions
                | Action::CardVideoPicture
                | Action::CardVideoMask
                | Action::CardPlayWord(..)
                | Action::Next
                | Action::Previous
                | Action::Grade(_)
                | Action::UndoGrade
                | Action::EndReviewSession
                | Action::WeakCardsPractice
                | Action::CloseReviewSummary
                | Action::EditCard
                | Action::Favorite
                | Action::Play
                | Action::CardNoteEdit
                | Action::CardNoteSave
                | Action::CardNoteDelete
                | Action::CardNoteCopy
                | Action::CardAnnotationAdd
                | Action::CardAnnotationEdit(_)
                | Action::CardAnnotationSave
                | Action::CardAnnotationDelete(_)
                | Action::CardDeletePrompt
                | Action::CardDeleteConfirm
                | Action::JumpCardSource
        ) && matches!(self.page.as_str(), "discover" | "flashcard")
            && !self.cards_ready()
        {
            self.report_status(FeedbackKind::Info, "正在读取学习卡片，请稍候".into());
            cx.notify();
            return;
        }
        if self.begin_feedback_action(&action, window, cx) {
            return;
        }
        let action_retry = self.feedback.retry_candidate.clone();
        let nav_source = self.telemetry_ui.nav_source;
        if matches!(&action, Action::NavigateBack | Action::NavigateForward) {
            self.telemetry_ui.nav_source = "back_stack";
        }
        let telemetry_action = match &action {
            Action::AudioBlind(_) => Some("audio.blind_mode"),
            Action::AudioClipMode => Some("audio.ab_clip"),
            Action::Clip if self.page == "listening" => Some("audio.clip_save"),
            Action::Clip if self.page == "video" => Some("video.clip_save"),
            Action::VideoCaptions => Some("video.sub_toggle"),
            Action::Grade(_) => Some("flashcard.grade"),
            _ => None,
        };
        let command = domains::Command::from(action);
        let effects = command.effects(self);
        effects.before(self);
        let result = command.execute(self, window, cx);
        let success = result.is_ok();
        if let Err(error) = result {
            self.report_status(FeedbackKind::Error, format!("{error:#}"));
            self.feedback.attach_retry(action_retry);
        }
        effects.after(self, success, window, cx);
        self.telemetry_page_changed(window);
        self.telemetry_ui.nav_source = nav_source;
        if success && let Some(action) = telemetry_action {
            self.telemetry_track(
                clarora_gpui::telemetry::Name::UiAction,
                serde_json::json!({"action": action}),
            );
        }
        cx.notify();
    }
}
