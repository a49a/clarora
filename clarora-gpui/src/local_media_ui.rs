//! Manage the library record and the on-disk file in a single confirmation.
//!
//! IA note (AGENTS UI Rules 5 & 8): replaces separate per-row "移除记录/收藏"
//! actions with a single contextual "管理文件…" confirmation dialog that merges
//! record removal, local-file deletion, and combined removal, defaulting to the
//! non-destructive "只移除记录/收藏" option to avoid button accumulation.
use super::*;
use crate::gpui_component::{checkbox::Checkbox, radio::Radio};
use clarora_gpui::local_cache::{DeletePlan, DeleteTarget, format_bytes, plan_delete};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone)]
pub(super) enum ManageTarget {
    Audio { group: String, id: String },
    Video(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FileChoice {
    Remove,
    DeleteFile,
    RemoveAndDelete,
}

impl FileChoice {
    fn deletes_file(self) -> bool {
        self != Self::Remove
    }

    fn removes_record(self) -> bool {
        self != Self::DeleteFile
    }
}

impl ManageTarget {
    fn audio(&self) -> bool {
        matches!(self, Self::Audio { .. })
    }

    fn remove_label(&self, ui: UiLang) -> &'static str {
        match self {
            Self::Audio { .. } => ui.text("只移除音频记录", "Quitar solo el registro de audio"),
            Self::Video(_) => ui.text("只移除收藏", "Quitar solo de la biblioteca"),
        }
    }

    fn resolve(&self, lib: &Library) -> Result<(String, DeleteTarget)> {
        match self {
            Self::Audio { group, id } => {
                let row = lib
                    .list("listening_audios")?
                    .into_iter()
                    .find(|row| text(row, "practice_id") == *group && text(row, "id") == *id)
                    .context("音频或练习组已变化，请重新选择")?;
                Ok((text(&row, "name"), DeleteTarget::Audio(id.clone())))
            }
            Self::Video(id) => {
                let video = video_library::Collection::load_read_only(lib)?
                    .items
                    .into_iter()
                    .find(|video| video.id == *id)
                    .context("该视频已移出收藏")?;
                let path = video.playable_path().unwrap_or(video.path);
                Ok((video.title, DeleteTarget::Video(id.clone(), path)))
            }
        }
    }
}

impl AppView {
    pub(super) fn open_local_media_manager(
        &mut self,
        target: ManageTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.open_local_media_choices(target, Rc::new(Cell::new(FileChoice::Remove)), window, cx)
    }

    pub(super) fn open_local_media_choices(
        &mut self,
        target: ManageTarget,
        choice: Rc<Cell<FileChoice>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.ensure_media_management_allowed(&target, false)?;
        let (name, file) = target.resolve(&self.lib)?;
        let (plan, unavailable) = if self.tasks.video_job.is_some() {
            (
                None,
                Some(
                    self.ui_lang
                        .text(
                            "当前视频任务进行中，只能先移除收藏",
                            "Hay una tarea de vídeo en curso; solo puedes quitar de la biblioteca",
                        )
                        .to_string(),
                ),
            )
        } else {
            match plan_delete(&self.lib, file) {
                Ok(plan) => (Some(plan), None),
                Err(error) => (None, Some(error.to_string())),
            }
        };
        let plan_state = Rc::new(RefCell::new(plan));
        let clear_subtitles = Rc::new(Cell::new(true));
        let ui = self.ui_lang;
        let view = cx.entity().downgrade();
        let error = Rc::new(RefCell::new(String::new()));
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            let selected = choice.get();
            let clear_video_subtitles =
                !target.audio() && selected == FileChoice::RemoveAndDelete && clear_subtitles.get();
            let plan = plan_state.borrow().clone();
            let external = plan.as_ref().is_some_and(|plan| plan.external);
            let confirm_text = match (selected, external) {
                (FileChoice::Remove, _) => ui.text("确认移除", "Confirmar retirada"),
                (FileChoice::DeleteFile, false) => ui.text("删除本机文件", "Eliminar archivo local"),
                (FileChoice::DeleteFile, true) => ui.text("删除原文件", "Eliminar archivo original"),
                (FileChoice::RemoveAndDelete, false) => ui.text("移除并删除", "Quitar y eliminar"),
                (FileChoice::RemoveAndDelete, true) => ui.text("移除并删除原文件", "Quitar y eliminar el original"),
            };
            let mut options = div().flex().flex_col().gap_2();
            for (index, mode, label) in [
                (0usize, FileChoice::Remove, target.remove_label(ui)),
                (1, FileChoice::DeleteFile, ui.text("只删除本机文件", "Eliminar solo el archivo local")),
                (2, FileChoice::RemoveAndDelete, ui.text("移除并删除本机文件", "Quitar el registro y eliminar el archivo")),
            ] {
                let choice = choice.clone();
                let error = error.clone();
                options = options.child(
                    Radio::new(("manage-media-option", index)).label(label).checked(mode == selected)
                        .disabled(mode.deletes_file() && plan.is_none())
                        .on_click(move |_, window, _| {
                            choice.set(mode);
                            error.borrow_mut().clear();
                            window.refresh();
                        }),
                );
            }
            if !target.audio() && selected == FileChoice::RemoveAndDelete {
                let clear_subtitles = clear_subtitles.clone();
                let error = error.clone();
                options = options.child(
                    div().pl_6().child(
                        Checkbox::new("manage-media-clear-subtitles")
                            .label(ui.text("同时清除字幕缓存", "Eliminar también la caché de subtítulos"))
                            .checked(clear_video_subtitles)
                            .on_click(move |checked, window, _| {
                                clear_subtitles.set(*checked);
                                error.borrow_mut().clear();
                                window.refresh();
                            }),
                    ),
                );
            }
            let explanation = match (target.audio(), selected, clear_video_subtitles) {
                (_, FileChoice::Remove, _) => ui.text("本机媒体文件和字幕会保留。", "Se conservan los archivos locales y los subtítulos."),
                (true, FileChoice::DeleteFile, _) => ui.text("保留音频记录、字幕和笔记。", "Se conservan el registro, los subtítulos y las notas."),
                (false, FileChoice::DeleteFile, _) => ui.text("保留收藏、字幕和学习记录。", "Se conservan el favorito, los subtítulos y el historial."),
                (true, FileChoice::RemoveAndDelete, _) => ui.text("字幕文件会保留。移除音频记录也会移除这条记录的笔记、星标和播放统计。", "Se conservan los archivos de subtítulos. Al quitar el registro se pierden sus notas, el destacado y las estadísticas de reproducción."),
                (false, FileChoice::RemoveAndDelete, true) => ui.text("移除收藏、删除下方所列文件并清除字幕缓存。学习记录会保留。", "Quita el favorito, elimina el archivo indicado y borra la caché de subtítulos. Se conserva el historial."),
                (false, FileChoice::RemoveAndDelete, false) => ui.text("移除收藏并删除下方所列文件。字幕和学习记录会保留。", "Quita el favorito y elimina el archivo indicado. Se conservan los subtítulos y el historial."),
            };
            let mut details = div().flex().flex_col().gap_1().text_sm()
                .child(explanation);
            if target.audio() && selected == FileChoice::Remove {
                details = details.child(ui.text(
                    "这条记录的笔记、星标和播放统计会随记录移除。",
                    "Las notas, el destacado y las estadísticas se quitan con el registro.",
                ));
            }
            if let Some(plan) = &plan {
                let size = format_bytes(plan.bytes);
                details = details
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(match (ui, selected.deletes_file()) {
                        (UiLang::Zh, true) => format!("永久删除 · 释放 {size}"),
                        (UiLang::Zh, false) => format!("本机文件 · {size}"),
                        (UiLang::Es, true) => format!("Eliminación irreversible · {size} liberados"),
                        (UiLang::Es, false) => format!("Archivo local · {size}"),
                    }))
                    .child(div().id("manage-media-path").overflow_x_scroll().whitespace_nowrap().text_xs()
                        .child(plan.path.to_string_lossy().into_owned()));
                if selected == FileChoice::DeleteFile {
                    details = details.child(ui.text(
                        "缺失的本机文件可能阻止备份或同步。可恢复文件或在需要时移除这条记录。",
                        "La ausencia del archivo puede impedir la copia o la sincronización. Puedes recuperar el archivo o retirar el registro.",
                    ));
                }
                if external && selected.deletes_file() {
                    details = details.child(ui.text(
                        "文件位于 Clarora 管理目录之外，将永久删除原件。",
                        "El archivo está fuera de Clarora. Se eliminará el original.",
                    ));
                }
            } else if let Some(reason) = &unavailable {
                details = details.child(div().text_xs().text_color(cx.theme().muted_foreground).child(reason.clone()));
            }
            let current_error = error.borrow().clone();
            let confirm_error = error.clone();
            let confirmed_choice = choice.clone();
            let confirmed_clear_subtitles = clear_subtitles.clone();
            let confirmed_plan = plan_state.clone();
            let target = target.clone();
            let plan = plan.clone();
            let view = view.clone();
            dialog
                .title(ui.text("管理文件", "Gestionar archivo"))
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(520.)))
                .button_props(DialogButtonProps::default().cancel_text(ui.text("取消", "Cancelar"))
                    .ok_text(confirm_text).ok_variant(ButtonVariant::Danger))
                .child(div().font_weight(FontWeight::SEMIBOLD)
                    .child(plan.as_ref().map_or_else(|| name.clone(), |plan| plan.name.clone())))
                .child(options)
                .child(details)
                .when(!current_error.is_empty(), |dialog| {
                    dialog.child(div().text_sm().text_color(cx.theme().danger).child(current_error))
                })
                .on_ok(move |_, window, cx| {
                    if selected != confirmed_choice.get()
                        || clear_video_subtitles
                            != (!target.audio()
                                && selected == FileChoice::RemoveAndDelete
                                && confirmed_clear_subtitles.get())
                    {
                        window.refresh();
                        return false;
                    }
                    view.update(cx, |this, cx| {
                        match this.confirm_media_management(
                            &target,
                            selected,
                            clear_video_subtitles,
                            plan.as_ref(),
                            window,
                            cx,
                        ) {
                            Ok(()) => true,
                            Err(error) => {
                                if plan.as_ref().is_some_and(|plan| {
                                    plan.path.symlink_metadata().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                                }) {
                                    confirmed_plan.borrow_mut().take();
                                    confirmed_choice.set(FileChoice::Remove);
                                    this.refresh();
                                }
                                *confirm_error.borrow_mut() = format!("{error:#}");
                                window.refresh();
                                cx.notify();
                                false
                            }
                        }
                    }).unwrap_or(true)
                })
        });
        Ok(())
    }

    fn confirm_media_management(
        &mut self,
        target: &ManageTarget,
        choice: FileChoice,
        clear_video_subtitles: bool,
        plan: Option<&DeletePlan>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.ensure_media_management_allowed(target, choice.deletes_file())?;
        let (_, current_file) = target.resolve(&self.lib)?;
        let subtitle_clear_plan = if clear_video_subtitles
            && choice == FileChoice::RemoveAndDelete
            && let ManageTarget::Video(id) = target
        {
            let mut paths = Vec::new();
            if let Some(plan) = plan {
                paths.push(plan.path.clone());
            }
            if let Some(video) = video_library::Collection::load_read_only(&self.lib)?
                .items
                .into_iter()
                .find(|video| video.id == *id)
            {
                paths.push(video.path);
                if let Some(series) = video.series {
                    for part in series.parts {
                        if let Some(path) = part.path {
                            paths.push(path);
                        }
                    }
                }
            }
            Some(video_subtitles::ClearPlan::for_paths(&self.lib, &paths)?)
        } else {
            None
        };
        let mut affected_path = None;
        if choice.deletes_file() {
            let plan = plan.context("此文件不可删除，请重新选择")?;
            ensure!(
                plan.matches_target(&current_file),
                "记录的文件已变化，请重新确认"
            );
            self.delete_local_media(plan, !choice.removes_record(), window, cx)?;
            affected_path = Some(plan.path.as_path());
            self.settings.media_release_preview = None;
            self.refresh();
        }
        if choice.removes_record() {
            let result = match target {
                ManageTarget::Audio { group, id } => self
                    .lib
                    .delete_audio_records(group, std::slice::from_ref(id))
                    .map(|()| {
                        self.audio.checked.remove(id);
                        if self.audio.current_id == *id {
                            if self.media.session.is_audio(id) {
                                self.media.player.command(["stop"]);
                                self.media.release();
                            }
                            self.audio.current_id.clear();
                        }
                    }),
                ManageTarget::Video(id) => self.remove_video_favorite(id, window, cx),
            };
            if let Err(error) = result {
                if choice.deletes_file() {
                    return Err(error).context("文件已删除，移除记录未完成。请改选「只移除」重试");
                }
                return Err(error);
            }
        }
        if choice.removes_record()
            && let Some(path) = affected_path
        {
            clarora_gpui::local_cache::clear_manual_deletion(&self.lib, path)?;
        }
        if let Some(clear_plan) = subtitle_clear_plan {
            clear_plan.execute(&self.lib)?;
        }
        self.settings.media_release_preview = None;
        self.refresh();
        let message = match (choice, clear_video_subtitles) {
            (FileChoice::Remove, _) => self.ui_lang.text(
                "已移除记录，本机文件保留",
                "Registro retirado. Se conserva el archivo local.",
            ),
            (FileChoice::DeleteFile, _) => self.ui_lang.text(
                "已删除本机文件，记录已保留",
                "Archivo local eliminado. Se conserva el registro.",
            ),
            (FileChoice::RemoveAndDelete, true) => self.ui_lang.text(
                "已移除记录、删除本机文件并清除字幕缓存",
                "Registro retirado, archivo local eliminado y caché de subtítulos borrada.",
            ),
            (FileChoice::RemoveAndDelete, false) => self.ui_lang.text(
                "已移除记录并删除本机文件",
                "Registro retirado y archivo local eliminado.",
            ),
        };
        self.report_status(FeedbackKind::Info, message.into());
        cx.notify();
        Ok(())
    }

    pub(super) fn ensure_media_management_allowed(
        &self,
        target: &ManageTarget,
        deletes_file: bool,
    ) -> Result<()> {
        if deletes_file {
            return self.ensure_local_media_idle();
        }
        let target_video_job_only = matches!(target, ManageTarget::Video(id) if self
            .tasks
            .video_job
            .as_ref()
            .is_some_and(|job| job.source_id == *id));
        let allowed = !self.tasks.foreground.is_running()
            && !self.tasks.cloud.is_running()
            && !self.tasks.audio_subtitles.lane.is_running()
            && self.audio.waveform_rx.is_none()
            && self.recording.is_none()
            && (self.tasks.video_job.is_none() || target_video_job_only);
        ensure!(
            allowed,
            "{}",
            self.ui_lang.text(
                "请先完成当前媒体或备份任务",
                "Espera a que termine la tarea multimedia o de copia de seguridad",
            )
        );
        Ok(())
    }

    pub(super) fn ensure_local_media_idle(&self) -> Result<()> {
        ensure!(
            domains::media_idle(self) && !self.tasks.cloud.is_running(),
            "{}",
            self.ui_lang.text(
                "请先完成当前媒体或备份任务",
                "Espera a que termine la tarea multimedia o de copia de seguridad",
            )
        );
        Ok(())
    }

    fn delete_local_media(
        &mut self,
        plan: &DeletePlan,
        keep_record: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.ensure_local_media_idle()?;
        let matches = |path: &std::path::Path| plan.matches_path(path);
        let active = self.media.session.path.as_deref().is_some_and(matches);
        let current_video = self.video.path.as_deref().is_some_and(matches);
        if current_video {
            self.save_video_progress();
        }
        if active {
            if self.media.session.is_video() {
                self.clear_video_sentence_repeat();
                self.leave_video_fullscreen(window, cx);
            }
            self.media.release();
        }
        let playing = self.media.player.snapshot().path;
        if active || (self.media.session.path.is_none() && matches(playing.as_ref())) {
            self.media.player.command(["stop"]);
        }
        let preload = self.media.preloader.snapshot().path;
        if matches(preload.as_ref()) {
            self.media.preloader.command(["stop"]);
        }
        if self
            .video
            .pending_start
            .as_ref()
            .is_some_and(|pending| matches(&pending.path))
        {
            self.video.pending_start = None;
        }
        plan.delete(&self.lib)?;
        if current_video && keep_record {
            self.video.path = None;
            self.video.series = None;
            self.video.set_cues(vec![]);
            self.refresh_video_annotations();
            self.video.active = None;
            self.video.material = None;
            self.video.material_error.clear();
            self.refresh_saved_ranges();
        }
        Ok(())
    }
}
