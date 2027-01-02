//! Chat editor and asynchronous repository coordination.
use super::*;

pub(super) struct Closing {
    reply: mpsc::Receiver<std::result::Result<(), String>>,
    editor: String,
    context: String,
    requested_context: String,
    revision: u64,
    started: Instant,
}

impl AppView {
    pub(super) fn chat_context_key(&self, cx: &App) -> String {
        if self.assistant.enabled && !self.assistant.legacy {
            return clarora_gpui::assistant::CONTEXT.into();
        }
        use sha2::{Digest, Sha256};
        let material = match self.page.as_str() {
            "flashcard" | "discover" => self
                .current_card()
                .filter(|_| self.cards_ready())
                .map(|c| format!("{}:{}", c.kind, c.id))
                .unwrap_or_default(),
            "listening" if self.audio.blind.enabled => format!(
                "blind:{}:{}:{}",
                self.audio.current_id,
                self.audio.blind_chinese,
                self.audio
                    .blind
                    .revealed
                    .as_ref()
                    .map(|r| format!("{}:{}:{}", r.cue.start, r.cue.end, r.cue.text))
                    .unwrap_or_else(|| "hidden".into())
            ),
            "listening" => self.audio.current_id.clone(),
            "video" if self.video.material.is_some() => {
                self.video.material.as_ref().unwrap().key.clone()
            }
            "video" => self
                .media
                .session
                .path
                .as_ref()
                .filter(|_| self.media.session.is_video())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            "pdf" => self
                .reading
                .pdf_path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            "ocr" => self
                .ocr
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            "speaking" => self
                .recorded
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            "writing" => self
                .writing
                .as_ref()
                .map(|view| view.read(cx).context_key())
                .unwrap_or_default(),
            _ => self.page.clone(),
        };
        hex::encode(Sha256::digest(
            format!("{}:{material}", self.page).as_bytes(),
        ))
    }
    pub(super) fn sync_chat(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let context = self.chat_context_key(cx);
        if context == self.chat_requested_context {
            return;
        }
        if self.chat.running && self.chat.requested_context() != context {
            self.cancel_chat_task();
        }
        let draft = self.value(crate::InputKey::Question, cx);
        match self.chat.switch_context(&context, &draft) {
            Ok(_) if self.chat.requested_context() == context => {
                self.chat_requested_context = context
            }
            Ok(_) => {} // Retry backoff has not queued a request yet.
            Err(error) => {
                self.report_status(FeedbackKind::Error, format!("读取材料会话失败：{error:#}"))
            }
        }
    }
    pub(super) fn sync_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.assistant.enabled
            && self.page == "video"
            && (self.assistant_open || self.video.tab == 2)
            && self.video.material.is_none()
            && self.video.material_error.is_empty()
        {
            let _ = self.prepare_video_material(video_qa::Scope::All);
        }
        self.sync_chat(window, cx);
        self.sync_assistant_history(cx);
    }
    pub(super) fn poll_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let draft = self.value(crate::InputKey::Question, cx);
        self.chat.observe_draft(&draft);
        let update = self.chat.poll();
        let mut changed = update.changed;
        if let Some(draft) = update.draft {
            self.set(crate::InputKey::Question, draft, window, cx);
            changed = true;
        }
        for error in update.errors {
            self.report_status(FeedbackKind::Error, error);
        }
        if self.assistant.pending_auto_template.is_some() && !self.chat.is_loading() {
            if self.chat.context == self.chat_context_key(cx) {
                if let Some((template_id, rendered)) = self.assistant.pending_auto_template.take() {
                    if let Some(notice) =
                        self.apply_rendered_default_template(template_id, rendered, window, cx)
                    {
                        self.report_status(FeedbackKind::Info, notice);
                    }
                    changed = true;
                }
            } else {
                self.assistant.pending_auto_template = None;
                changed = true;
            }
        }
        if self.assistant.enabled
            && self.assistant.pending_committed
            && !self.chat.running
            && self.assistant.error.is_empty()
            && !self.chat.is_loading()
            && let Some((question, references)) = &self.assistant.pending
        {
            let sent = self.chat.history.iter().rev().find(|m| m["role"] == "user");
            if sent.is_some_and(|m| {
                m["content"].as_str() == Some(question)
                    && clarora_gpui::assistant::references(m) == *references
            }) {
                if self.value(crate::InputKey::Question, cx) == *question {
                    self.set(crate::InputKey::Question, String::new(), window, cx);
                }
                self.assistant.auto_applied_template = None;
                self.assistant.active_template_id = None;
                if self.assistant.references == *references {
                    self.assistant.references.clear();
                    self.assistant.auto_background = false;
                    self.assistant.pending_auto_background = false;
                    self.assistant.draft_initialized = true;
                    if let Err(error) = self.persist_assistant_references() {
                        self.report_status(
                            FeedbackKind::Error,
                            format!("引用草稿保存失败：{error:#}"),
                        );
                    }
                }
                self.assistant.pending = None;
                self.assistant.pending_committed = false;
                changed = true;
            }
        }
        changed
    }
    pub(super) fn prepare_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.focus_mode.active() {
            self.report_status(
                FeedbackKind::Info,
                "电脑专注尚未结束。需要提前离开时，请点击顶部「紧急结束」".into(),
            );
            cx.notify();
            return false;
        }
        if self.chat_closing.is_some() {
            return false;
        }
        let note = self.value(crate::InputKey::FocusNote, cx);
        let note = note.trim();
        if (!note.is_empty() || !self.focus_note_images.is_empty())
            && self.focus_note_close_saved.as_deref() != Some(note)
        {
            let images: Vec<_> = self
                .focus_note_images
                .iter()
                .filter_map(|draft| match draft {
                    app_state::FocusNoteDraftImage::New { image, .. } => Some(image.clone()),
                    app_state::FocusNoteDraftImage::Stored { .. } => None,
                })
                .collect();
            match focus_notes::save_with_images(&self.lib, note, &images, focus_timer::now_ms()) {
                Ok(saved) => {
                    self.focus_note_close_saved = Some(note.to_owned());
                    self.focus_notes.insert(0, saved);
                    self.focus_notes.truncate(100);
                    self.focus_note_images.clear();
                }
                Err(error) => {
                    self.report_status(
                        FeedbackKind::Error,
                        format!("想法尚未保存，窗口保持打开：{error:#}"),
                    );
                    cx.notify();
                    return false;
                }
            }
        }
        if let Some(id) = self.focus_note_editing.clone() {
            let body = self.value(crate::InputKey::FocusNoteEdit, cx);
            let keep_images: Vec<String> = self
                .focus_note_edit_images
                .iter()
                .filter_map(|draft| match draft {
                    app_state::FocusNoteDraftImage::Stored { stored, .. } => Some(stored.clone()),
                    app_state::FocusNoteDraftImage::New { .. } => None,
                })
                .collect();
            let new_images: Vec<_> = self
                .focus_note_edit_images
                .iter()
                .filter_map(|draft| match draft {
                    app_state::FocusNoteDraftImage::New { image, .. } => Some(image.clone()),
                    app_state::FocusNoteDraftImage::Stored { .. } => None,
                })
                .collect();
            match focus_notes::update_with_images(&self.lib, &id, &body, &keep_images, &new_images)
            {
                Ok(saved) => {
                    if let Some(slot) = self.focus_notes.iter_mut().find(|note| note.id == id) {
                        *slot = saved;
                    }
                    self.focus_note_editing = None;
                    self.focus_note_edit_images.clear();
                    self.focus_note_thumbs.borrow_mut().clear();
                }
                Err(error) => {
                    self.report_status(
                        FeedbackKind::Error,
                        format!("想法修改尚未保存，窗口保持打开：{error:#}"),
                    );
                    cx.notify();
                    return false;
                }
            }
        }
        if let Err(error) = self.flush_speaking_draft(cx) {
            self.report_status(
                FeedbackKind::Error,
                format!("口语草稿尚未保存，窗口保持打开：{error:#}"),
            );
            cx.notify();
            return false;
        }
        if let Err(error) = self.flush_writing(cx) {
            self.report_status(
                FeedbackKind::Error,
                format!("写作草稿尚未保存，窗口保持打开：{error:#}"),
            );
            cx.notify();
            return false;
        }
        let editor = self.value(crate::InputKey::Question, cx);
        self.chat.observe_draft(&editor);
        self.chat_closing = Some(Closing {
            reply: self.chat.flush_async(),
            editor,
            context: self.chat.context.clone(),
            requested_context: self.chat.requested_context().into(),
            revision: self.chat.draft_revision(),
            started: Instant::now(),
        });
        if let Err(error) = self.flush_browser_usage() {
            eprintln!("关闭前 Chrome 使用时长保存失败：{error:#}");
        }
        cx.notify();
        false
    }
    pub(super) fn poll_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(closing) = &self.chat_closing else {
            return false;
        };
        let result = match closing.reply.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty)
                if closing.started.elapsed() < Duration::from_secs(12) =>
            {
                return false;
            }
            Err(mpsc::TryRecvError::Empty) => {
                Err("等待问题草稿保存超时，窗口保持打开，请重试".into())
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("问题草稿保存线程已结束，窗口保持打开".into())
            }
        };
        let closing = self.chat_closing.take().unwrap();
        match result {
            Ok(())
                if closing.editor == self.value(crate::InputKey::Question, cx)
                    && closing.context == self.chat.context
                    && closing.requested_context == self.chat.requested_context()
                    && closing.revision == self.chat.draft_revision() =>
            {
                if let Err(error) = self.flush_speaking_draft(cx) {
                    self.report_status(
                        FeedbackKind::Error,
                        format!("口语草稿尚未保存，窗口保持打开：{error:#}"),
                    );
                    cx.notify();
                    return false;
                }
                if let Err(error) = self.flush_writing(cx) {
                    self.report_status(
                        FeedbackKind::Error,
                        format!("写作草稿尚未保存，窗口保持打开：{error:#}"),
                    );
                    cx.notify();
                    return false;
                }
                if self.timer.active_round()
                    && self.timer.is_running()
                    && let Err(error) =
                        self.timer
                            .interrupt(&self.lib, focus_timer::now_ms(), false)
                {
                    self.report_status(FeedbackKind::Error, format!("专注进度保存失败：{error:#}"));
                    cx.notify();
                    return false;
                }
                #[cfg(feature = "probes")]
                self.diagnostic_closing(window, cx);
                if let Err(error) = self.flush_browser_usage() {
                    eprintln!("关闭窗口前 Chrome 使用时长保存失败：{error:#}");
                }
                self.telemetry_shutdown();
                window.remove_window();
                true
            }
            Ok(()) => {
                self.prepare_close(cx);
                false
            }
            Err(error) => {
                self.report_status(FeedbackKind::Error, error);
                cx.notify();
                false
            }
        }
    }
}
