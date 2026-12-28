//! Focus commands own their action effects and execution.
use super::*;

impl AppView {
    /// Intercept Cmd/Ctrl+V before the focused text input consumes it only when
    /// the clipboard holds an image. Plain text paste continues untouched.
    pub(crate) fn focus_note_clipboard_has_image(&self, cx: &gpui::App) -> bool {
        super::speech::clipboard_image(cx).is_some()
    }

    /// Copy the image currently shown in the full-size preview. Callers use it
    /// from the overlay button and the Cmd/Ctrl+C interception while the
    /// preview stays open.
    pub(crate) fn copy_focus_note_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stored) = self
            .focus_note_preview
            .as_ref()
            .map(|preview| preview.stored.clone())
        {
            self.handle(Action::FocusNoteCopyImage(stored), window, cx);
        }
    }
}

pub(super) enum Command {
    Timer(u64),
    TimerPause,
    TimerReset,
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
}
impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
        Effects {
            restore_focus: matches!(app.page.as_str(), "listening" | "video")
                && matches!(
                    self,
                    Self::Timer(..) | Self::TimerPause | Self::TimerReset | Self::FocusFinish
                ),
            ..Effects::default()
        }
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        let now = focus_timer::now_ms();
        match self {
            Command::Timer(seconds) => app.timer.set_goal(&app.lib, seconds)?,
            Command::FocusStart(seconds) => {
                app.start_focus_mode(Some(seconds), window, cx)?;
                if app.page == "stats" {
                    app.refresh_view_data();
                }
            }
            Command::FocusResume => {
                app.start_focus_mode(None, window, cx)?;
                if app.page == "stats" {
                    app.refresh_view_data();
                }
            }
            Command::FocusEmergency => {
                app.emergency_focus_end(window, cx)?;
                if app.page == "stats" {
                    app.refresh_view_data();
                }
            }
            Command::FocusKeep => app.focus_mode.escape = None,
            Command::TimerPause => {
                match app.timer.toggle(&app.lib, now)? {
                    focus_timer::Toggle::Started => app.play_timer_chime(timer_chimes::Cue::Start),
                    focus_timer::Toggle::Completed(event) => app.focus_phase_completed(event),
                    focus_timer::Toggle::Paused | focus_timer::Toggle::Resumed => {}
                }
                if app.page == "stats" {
                    app.refresh_view_data();
                }
            }
            Command::TimerReset => {
                app.timer.reset(&app.lib)?;
                app.timer_chimes.stop();
                if app.page == "stats" {
                    app.refresh_view_data();
                }
            }
            Command::FocusFinish => {
                if app.focus_mode.active() && !app.timer.goal_met(now) {
                    let view = cx.entity().downgrade();
                    window.open_alert_dialog(cx, move |dialog, window, _cx| {
                        let view = view.clone();
                        dialog
                            .title("还没达到最低目标")
                            .confirm()
                            .w((window.viewport_size().width - px(32.)).min(px(480.)))
                            .button_props(
                                DialogButtonProps::default()
                                    .cancel_text("继续专注")
                                    .ok_text("结束本轮")
                                    .ok_variant(ButtonVariant::Danger),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .child("本轮会按实际专注时长记录，并解除电脑专注、退出全屏。"),
                            )
                            .on_ok(move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    if let Err(error) = this.finish_focus_round(window, cx) {
                                        this.report_status(
                                            FeedbackKind::Error,
                                            format!("结束专注失败：{error:#}"),
                                        );
                                    }
                                    cx.notify();
                                });
                                true
                            })
                    });
                    return Ok(());
                }
                app.finish_focus_round(window, cx)?;
            }
            Command::FocusDistraction => app.timer.record_distraction(&app.lib)?,
            Command::FocusReview(id, fatigue) => {
                app.timer.review(&app.lib, &id, fatigue)?;
                if fatigue.is_some() {
                    app.report_status(FeedbackKind::Info, app.focus_advice());
                }
            }
            Command::FocusNoteToggle => {
                app.focus_note_open = !app.focus_note_open;
                if app.focus_note_open {
                    let key = if app.focus_note_editing.is_some() {
                        crate::InputKey::FocusNoteEdit
                    } else {
                        crate::InputKey::FocusNote
                    };
                    app.inputs
                        .textarea(key)
                        .update(cx, |input, cx| input.focus(window, cx));
                } else {
                    app.focus_note_preview = None;
                    window.focus(&app.focus, cx);
                }
            }
            Command::FocusNoteEdit(id) => {
                if let Some(editing) = app.focus_note_editing.as_deref()
                    && editing != id
                {
                    anyhow::bail!("请先保存或取消当前正在编辑的想法");
                }
                let note = app
                    .focus_notes
                    .iter()
                    .find(|note| note.id == id)
                    .cloned()
                    .context("想法不存在或已删除")?;
                if app.focus_note_editing.as_deref() != Some(id.as_str()) {
                    let images = note
                        .images
                        .iter()
                        .map(|stored| app_state::FocusNoteDraftImage::Stored {
                            stored: stored.clone(),
                            thumb: app.focus_note_thumbnail(stored),
                        })
                        .collect();
                    app.focus_note_editing = Some(id.clone());
                    app.focus_note_edit_images = images;
                    app.focus_note_preview = None;
                    app.set(crate::InputKey::FocusNoteEdit, note.body, window, cx);
                }
                app.focus_note_open = true;
                app.focus_note_preview = None;
                app.inputs
                    .textarea(crate::InputKey::FocusNoteEdit)
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            Command::FocusNoteEditCancel => {
                if app.focus_note_editing.take().is_some() {
                    app.focus_note_edit_images.clear();
                    app.focus_note_preview = None;
                    app.set(crate::InputKey::FocusNoteEdit, "", window, cx);
                    window.focus(&app.focus, cx);
                }
            }
            Command::FocusNotePasteImage => {
                ensure!(
                    app.focus_note_editor_images().len() < focus_notes::MAX_IMAGES,
                    "单条想法最多附加 4 张图片"
                );
                let source = super::speech::clipboard_image(cx)
                    .context("剪贴板中没有图片。请复制截图或图片文件后再试")?;
                let image = match source {
                    super::speech::ClipboardSource::Bytes(bytes) => {
                        focus_notes::PreparedImage::from_bytes(bytes)?
                    }
                    super::speech::ClipboardSource::Path(path) => {
                        focus_notes::PreparedImage::from_path(&path)?
                    }
                };
                app.add_focus_note_image(image)?;
                app.report_status(FeedbackKind::Info, "已添加图片".into());
            }
            Command::FocusNoteRemoveImage(index) => {
                let images = app.focus_note_editor_images_mut();
                if index < images.len() {
                    images.remove(index);
                }
            }
            Command::FocusNotePreview(path) => {
                let image = focus_notes::render_stored(&app.lib, &path, None)?;
                app.focus_note_preview = Some(app_state::FocusNotePreview {
                    stored: path,
                    image,
                });
                window.focus(&app.focus, cx);
            }
            Command::FocusNotePreviewClose => {
                app.focus_note_preview = None;
                window.focus(&app.focus, cx);
            }
            Command::FocusNoteCopyImage(path) => {
                focus_notes::copy_image(&app.lib, &path)?;
                app.report_status(FeedbackKind::Info, "已复制图片到剪贴板".into());
            }
            Command::FocusNoteSave => {
                if let Some(id) = app.focus_note_editing.clone() {
                    let body = app.value(crate::InputKey::FocusNoteEdit, cx);
                    let index = app
                        .focus_notes
                        .iter()
                        .position(|note| note.id == id)
                        .context("想法不存在或已删除")?;
                    let keep_images: Vec<String> = app
                        .focus_note_edit_images
                        .iter()
                        .filter_map(|draft| match draft {
                            app_state::FocusNoteDraftImage::Stored { stored, .. } => {
                                Some(stored.clone())
                            }
                            app_state::FocusNoteDraftImage::New { .. } => None,
                        })
                        .collect();
                    let new_images: Vec<_> = app
                        .focus_note_edit_images
                        .iter()
                        .filter_map(|draft| match draft {
                            app_state::FocusNoteDraftImage::New { image, .. } => {
                                Some(image.clone())
                            }
                            app_state::FocusNoteDraftImage::Stored { .. } => None,
                        })
                        .collect();
                    let note = focus_notes::update_with_images(
                        &app.lib,
                        &id,
                        &body,
                        &keep_images,
                        &new_images,
                    )?;
                    app.focus_notes[index] = note;
                    app.focus_note_editing = None;
                    app.focus_note_edit_images.clear();
                    app.focus_note_preview = None;
                    app.focus_note_thumbs.borrow_mut().clear();
                    app.set(crate::InputKey::FocusNoteEdit, "", window, cx);
                    window.focus(&app.focus, cx);
                    app.report_status(FeedbackKind::Info, "想法已更新".into());
                } else {
                    let body = app.value(crate::InputKey::FocusNote, cx);
                    let images: Vec<_> = app
                        .focus_note_images
                        .iter()
                        .filter_map(|draft| match draft {
                            app_state::FocusNoteDraftImage::New { image, .. } => {
                                Some(image.clone())
                            }
                            app_state::FocusNoteDraftImage::Stored { .. } => None,
                        })
                        .collect();
                    let note = focus_notes::save_with_images(&app.lib, &body, &images, now)?;
                    app.focus_notes.insert(0, note);
                    app.focus_notes.truncate(100);
                    app.focus_note_images.clear();
                    app.focus_note_preview = None;
                    app.set(crate::InputKey::FocusNote, "", window, cx);
                    app.report_status(
                        FeedbackKind::Info,
                        "想法已记录；专注结束后可在「冥想放松 → 分心想法记录」查看".into(),
                    );
                }
            }
            Command::FocusNoteDelete(id) => {
                let preview = app
                    .focus_notes
                    .iter()
                    .find(|note| note.id == id)
                    .map(|note| {
                        if note.body.trim().is_empty() {
                            return format!("{} 张图片", note.images.len());
                        }
                        let body: String = note.body.chars().take(120).collect();
                        if body.chars().count() < note.body.chars().count() {
                            format!("{body}…")
                        } else {
                            body
                        }
                    })
                    .unwrap_or_default();
                let view = cx.entity().downgrade();
                window.open_alert_dialog(cx, move |dialog, window, cx| {
                    let view = view.clone();
                    let id = id.clone();
                    dialog
                        .title("删除这条想法？")
                        .confirm()
                        .w((window.viewport_size().width - px(32.)).min(px(480.)))
                        .button_props(
                            DialogButtonProps::default()
                                .cancel_text("取消")
                                .ok_text("确认删除")
                                .ok_variant(ButtonVariant::Danger),
                        )
                        .child(div().text_sm().child(preview.clone()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("删除后不能恢复；其它想法和专注记录不受影响。"),
                        )
                        .on_ok(move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                match focus_notes::delete(&this.lib, &id) {
                                    Ok(()) => {
                                        this.apply_focus_note_deleted(&id, window, cx);
                                        this.report_status(
                                            FeedbackKind::Info,
                                            "已删除这条想法".into(),
                                        );
                                    }
                                    Err(error) => this.report_status(
                                        FeedbackKind::Error,
                                        format!("删除想法失败：{error:#}"),
                                    ),
                                }
                                cx.notify();
                                true
                            })
                            .unwrap_or(true);
                            true
                        })
                });
            }
        }
        app.timer_seconds = app.timer.display_seconds(focus_timer::now_ms());
        app.timer_retry = None;
        Ok(())
    }
}
