//! Selective cleanup for published video cache files without library references.
use super::*;
use crate::gpui_component::checkbox::Checkbox;
use clarora_gpui::local_cache::{UnreferencedVideo, clean_unreferenced_video, format_bytes};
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
                    "没有可清理的未引用视频缓存",
                    "No hay caché de vídeo sin referencias para limpiar",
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
            let selected_bytes = format_bytes(selected.iter().map(|&index| entries[index].bytes).sum());
            let mut items = div().id("unreferenced-video-list")
                .flex().flex_col().gap_2().min_w_0()
                .max_h((window.viewport_size().height - px(290.)).clamp(px(90.), px(360.)))
                .overflow_y_scroll();
            for (index, entry) in entries.iter().enumerate() {
                let selection = selection.clone();
                let error = error.clone();
                items = items.child(div().flex().flex_col().gap_1().child(
                    Checkbox::new(("unreferenced-video", index))
                        .label(format!("{} · {}", entry.name, format_bytes(entry.bytes)))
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
                ).child(div().id(("unreferenced-video-path", index)).overflow_x_scroll().whitespace_nowrap().text_xs().text_color(cx.theme().muted_foreground)
                    .child(entry.path.to_string_lossy().into_owned())));
            }
            let error_text = error.borrow().clone();
            let confirm_error = error.clone();
            let selection = selection.clone();
            let entries = entries.clone();
            let view = view.clone();
            dialog.title(ui.text("清理未引用的视频缓存", "Limpiar caché de vídeo sin referencias"))
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(620.)))
                .button_props(DialogButtonProps::default()
                    .cancel_text(ui.text("取消", "Cancelar"))
                    .ok_text(ui.text("清理所选文件", "Eliminar archivos seleccionados"))
                    .ok_variant(ButtonVariant::Danger))
                .child(div().text_sm().child(match ui {
                    UiLang::Zh => format!("找到 {} 个视频 · 共 {total}。请选择要永久删除的文件。", entries.len()),
                    UiLang::Es => format!("{} vídeos · {total}. Selecciona los archivos que quieres eliminar definitivamente.", entries.len()),
                }))
                .child(items)
                .child(div().text_sm().child(match ui {
                    UiLang::Zh => format!("已选 {} 个 · 可释放 {selected_bytes}", selected.len()),
                    UiLang::Es => format!("{} seleccionados · {selected_bytes} por liberar", selected.len()),
                }))
                .when(!error_text.is_empty(), |dialog| dialog.child(
                    div().text_sm().text_color(cx.theme().danger).child(error_text)
                ))
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        let selected: Vec<_> = selection.borrow().iter().map(|&index| entries[index].clone()).collect();
                        let result = (|| -> Result<()> {
                            ensure!(!selected.is_empty(), "{}", ui.text("请先选择要清理的文件", "Selecciona los archivos que quieres eliminar"));
                            this.ensure_local_media_idle()?;
                            let active = domains::cache_in_use(this);
                            this.begin_scoped(
                                TaskScope::Application,
                                ui.text("正在清理所选视频缓存…", "Limpiando caché de vídeo seleccionada…"),
                                move |lib, cancel, _| {
                                    let summary = clean_unreferenced_video(&lib, &selected, &active, &cancel)?;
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
                    }).unwrap_or(true)
                })
        });
    }
}
