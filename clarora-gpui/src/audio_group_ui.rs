//! Practice group deletion confirmation and local cleanup.
use super::*;

impl AppView {
    pub(super) fn open_audio_group_delete_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let ui = self.ui_lang;
        ensure!(self.page == "library", "请在音频管理中删除练习组");
        ensure!(!self.tasks.foreground.is_running(), "请等待当前任务完成");
        let group = self.audio.practice_id.clone();
        ensure!(!group.is_empty(), "请先选择练习组");
        let name = self
            .audio
            .practices
            .iter()
            .find(|row| text(row, "id") == group)
            .map(|row| text(row, "name"))
            .context("练习组已不存在")?;
        let count = self
            .audio
            .audios
            .iter()
            .filter(|row| text(row, "practice_id") == group)
            .count();
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            let confirm = view.clone();
            let group = group.clone();
            dialog
                .title(ui.text("删除这个练习组？", "¿Eliminar este grupo de estudio?"))
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(480.)))
                .margin_top(((window.viewport_size().height - px(280.)) / 2.).max(px(16.)))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text(ui.text("取消", "Cancelar"))
                        .ok_text(ui.text("删除练习组", "Eliminar grupo"))
                        .ok_variant(ButtonVariant::Danger),
                )
                .child(div().text_sm().child(match ui { UiLang::Zh => format!("练习组：{name}"), UiLang::Es => format!("Grupo: {name}") }))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(match ui { UiLang::Zh => format!("组内 {count} 条音频记录会一并删除；音频和字幕文件保留。此操作不可撤销。"
                        ), UiLang::Es => format!("Se eliminarán {count} registros de forma permanente. Los archivos de audio y subtítulos se conservarán."
                        ) }),
                )
                .on_ok(move |_, window, cx| {
                    confirm
                        .update(cx, |this, cx| {
                            match this.delete_audio_group(&group, window, cx) {
                                Ok(()) => {
                                    cx.notify();
                                    true
                                }
                                Err(error) => {
                                    this.report_status(
                                        FeedbackKind::Error,
                                        format!("删除练习组失败：{error:#}"),
                                    );
                                    cx.notify();
                                    false
                                }
                            }
                        })
                        .unwrap_or(true)
                })
        });
        Ok(())
    }

    fn delete_audio_group(
        &mut self,
        group: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            self.page == "library" && self.audio.practice_id == group,
            "练习组已切换，请重新打开确认"
        );
        ensure!(!self.tasks.foreground.is_running(), "请等待当前任务完成");
        let name = self
            .audio
            .practices
            .iter()
            .find(|row| text(row, "id") == group)
            .map(|row| text(row, "name"))
            .context("练习组已不存在")?;
        let removed = self.lib.delete_practice(group)?;
        self.card_notes.loaded_target = None;
        let mut remaining = self.lib.list("listening_practices")?;
        remaining.sort_by(|left, right| {
            text(left, "name")
                .to_lowercase()
                .cmp(&text(right, "name").to_lowercase())
                .then_with(|| text(left, "created_at").cmp(&text(right, "created_at")))
                .then_with(|| text(left, "id").cmp(&text(right, "id")))
        });
        let next = remaining
            .first()
            .map(|row| text(row, "id"))
            .unwrap_or_default();
        self.audio.practices = remaining;
        self.audio.practice_id = next.clone();
        self.lib.set_setting("library_group", &next)?;
        self.audio.note_open = false;
        self.audio.checked.clear();
        self.audio.library.selected.clear();
        self.audio.library.filter = 0;
        self.audio.library.tool.clear();
        self.audio.library.pending_delete.clear();
        self.audio.library.cancel_rename();
        self.set(crate::InputKey::LibrarySearch, "", window, cx);
        self.refresh_view_data();
        self.report_status(
            FeedbackKind::Info,
            format!("已删除练习组「{name}」及 {removed} 条音频记录，文件保留"),
        );
        cx.notify();
        Ok(())
    }
}
