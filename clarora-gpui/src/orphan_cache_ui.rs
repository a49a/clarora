//! Selective cleanup for published video cache files without library references.
use super::*;
use crate::gpui_component::checkbox::Checkbox;
use clarora_gpui::local_cache::{
    UnreferencedKind, UnreferencedVideo, clean_unreferenced_video, format_bytes,
};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

impl AppView {
    pub(super) fn show_unreferenced_video_cache(
        &mut self,
        entries: Vec<UnreferencedVideo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != "settings" || window.has_active_dialog(cx) {
            return;
        }
        let ui = self.ui_lang;
        if entries.is_empty() {
            self.report_status(
                FeedbackKind::Info,
                ui.text(
                    "没有可清理的未引用缓存",
                    "No hay caché sin referencias para limpiar",
                )
                .into(),
            );
            return;
        }
        let selection = Rc::new(RefCell::new(BTreeSet::<usize>::new()));
        let entries = Rc::new(entries);
        let error = Rc::new(RefCell::new(String::new()));
        let view = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            let selected = selection.borrow().clone();
            let total = format_bytes(entries.iter().map(|entry| entry.bytes).sum());
            let selected_bytes =
                format_bytes(selected.iter().map(|&index| entries[index].bytes).sum());
            let mut items = div()
                .id("unreferenced-video-list")
                .flex()
                .flex_col()
                .gap_2()
                .min_w_0()
                .max_h((window.viewport_size().height - px(290.)).clamp(px(90.), px(360.)))
                .overflow_y_scroll();
            let mut video_count = 0usize;
            let mut subtitle_count = 0usize;
            let mut media_count = 0usize;
            let mut recording_count = 0usize;
            let mut temp_count = 0usize;
            for entry in entries.iter() {
                match entry.kind {
                    UnreferencedKind::Video => video_count += 1,
                    UnreferencedKind::Subtitle => subtitle_count += 1,
                    UnreferencedKind::Media => media_count += 1,
                    UnreferencedKind::Recording => recording_count += 1,
                    UnreferencedKind::Temp => temp_count += 1,
                }
            }
            for (index, entry) in entries.iter().enumerate() {
                let selection = selection.clone();
                let error = error.clone();
                let tag = match entry.kind {
                    UnreferencedKind::Video => ui.text("视频", "Vídeo"),
                    UnreferencedKind::Subtitle => ui.text("字幕", "Subtítulos"),
                    UnreferencedKind::Media => ui.text("媒体", "Media"),
                    UnreferencedKind::Recording => ui.text("录音", "Grabación"),
                    UnreferencedKind::Temp => ui.text("缓存", "Caché"),
                };
                items = items.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            Checkbox::new(("unreferenced-video", index))
                                .label(format!(
                                    "[{tag}] {} · {}",
                                    entry.name,
                                    format_bytes(entry.bytes)
                                ))
                                .checked(selected.contains(&index))
                                .on_click(move |checked, window, _| {
                                    if *checked {
                                        selection.borrow_mut().insert(index);
                                    } else {
                                        selection.borrow_mut().remove(&index);
                                    }
                                    error.borrow_mut().clear();
                                    window.refresh();
                                }),
                        )
                        .child(
                            div()
                                .id(("unreferenced-video-path", index))
                                .overflow_x_scroll()
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(entry.path.to_string_lossy().into_owned()),
                        ),
                );
            }
            let all_selected = !entries.is_empty() && selected.len() == entries.len();
            let toggle_selection = selection.clone();
            let toggle_error = error.clone();
            let entry_count = entries.len();
            let error_text = error.borrow().clone();
            let confirm_error = error.clone();
            let selection = selection.clone();
            let entries = entries.clone();
            let view = view.clone();
            let mut parts = Vec::new();
            if video_count > 0 {
                parts.push(match ui {
                    UiLang::Zh => format!("{video_count} 个视频"),
                    UiLang::Es => format!("{video_count} vídeos"),
                });
            }
            if subtitle_count > 0 {
                parts.push(match ui {
                    UiLang::Zh => format!("{subtitle_count} 个字幕"),
                    UiLang::Es => format!("{subtitle_count} subtítulos"),
                });
            }
            if media_count > 0 {
                parts.push(match ui {
                    UiLang::Zh => format!("{media_count} 个媒体"),
                    UiLang::Es => format!("{media_count} archivos multimedia"),
                });
            }
            if recording_count > 0 {
                parts.push(match ui {
                    UiLang::Zh => format!("{recording_count} 个录音"),
                    UiLang::Es => format!("{recording_count} grabaciones"),
                });
            }
            if temp_count > 0 {
                parts.push(match ui {
                    UiLang::Zh => format!("{temp_count} 个缓存/备份"),
                    UiLang::Es => format!("{temp_count} cachés"),
                });
            }
            let summary_line = match ui {
                UiLang::Zh => format!(
                    "找到 {} · 共 {total}。请选择要永久删除的文件。",
                    parts.join("、")
                ),
                UiLang::Es => format!(
                    "{} · {total}. Selecciona los archivos que quieres eliminar definitivamente.",
                    parts.join(", ")
                ),
            };
            dialog
                .title(ui.text("清理未引用的缓存", "Limpiar caché sin referencias"))
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(620.)))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text(ui.text("取消", "Cancelar"))
                        .ok_text(ui.text("清理所选文件", "Eliminar archivos seleccionados"))
                        .ok_variant(ButtonVariant::Danger),
                )
                .child(div().text_sm().child(summary_line))
                .child(items)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_sm().child(match ui {
                            UiLang::Zh => {
                                format!("已选 {} 个 · 可释放 {selected_bytes}", selected.len())
                            }
                            UiLang::Es => format!(
                                "{} seleccionados · {selected_bytes} por liberar",
                                selected.len()
                            ),
                        }))
                        .child(
                            Button::new("unreferenced-toggle-all")
                                .outline()
                                .small()
                                .label(if all_selected {
                                    ui.text("取消全选", "Deseleccionar todo")
                                } else {
                                    ui.text("全选", "Seleccionar todo")
                                })
                                .on_click(move |_, window, _| {
                                    let mut guard = toggle_selection.borrow_mut();
                                    if guard.len() == entry_count {
                                        guard.clear();
                                    } else {
                                        guard.clear();
                                        guard.extend(0..entry_count);
                                    }
                                    toggle_error.borrow_mut().clear();
                                    window.refresh();
                                }),
                        ),
                )
                .when(!error_text.is_empty(), |dialog| {
                    dialog.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .child(error_text),
                    )
                })
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        let selected: Vec<_> = selection
                            .borrow()
                            .iter()
                            .map(|&index| entries[index].clone())
                            .collect();
                        let result = (|| -> Result<()> {
                            ensure!(
                                !selected.is_empty(),
                                "{}",
                                ui.text(
                                    "请先选择要清理的文件",
                                    "Selecciona los archivos que quieres eliminar"
                                )
                            );
                            this.ensure_local_media_idle()?;
                            let active = domains::cache_in_use(this);
                            this.begin_scoped(
                                TaskScope::Application,
                                ui.text("正在清理所选缓存…", "Limpiando caché seleccionada…"),
                                move |lib, cancel, _| {
                                    let summary = clean_unreferenced_video(
                                        &lib, &selected, &active, &cancel,
                                    )?;
                                    Ok(Outcome::UnreferencedVideoCacheCleaned(summary))
                                },
                            );
                            Ok(())
                        })();
                        match result {
                            Ok(()) => {
                                cx.notify();
                                true
                            }
                            Err(error) => {
                                *confirm_error.borrow_mut() = format!("{error:#}");
                                window.refresh();
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(true)
                })
        });
    }
}
