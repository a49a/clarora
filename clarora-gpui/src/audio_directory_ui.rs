//! Folder import confirmation: target the current group or a named new group.
use super::*;

impl AppView {
    pub(super) fn open_audio_directory_import_dialog(
        &mut self,
        directory: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.tasks.foreground.is_running(),
            "请完成或取消当前任务后再导入文件夹"
        );
        ensure!(directory.is_dir(), "请选择一个音频文件夹");
        let folder = directory
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .context("无法读取文件夹名称")?
            .to_string();
        let current = self
            .audio
            .practices
            .iter()
            .find(|row| text(row, "id") == self.audio.practice_id)
            .map(|row| (text(row, "id"), text(row, "name")));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("练习组名称"));
        input.update(cx, |input, cx| {
            input.set_value(folder.clone(), window, cx);
        });
        let error = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let view = cx.entity().downgrade();
        let path = directory.clone();
        let dialog_input = input.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let confirm = view.clone();
            let input = dialog_input.clone();
            let path = path.clone();
            let current = current.clone();
            let confirm_error = error.clone();
            let current_error = error.borrow().clone();
            let mut dialog = dialog
                .title("导入音频文件夹")
                .confirm()
                .w((window.viewport_size().width - px(32.)).min(px(520.)))
                .margin_top(((window.viewport_size().height - px(360.)) / 2.).max(px(16.)))
                .button_props(
                    DialogButtonProps::default()
                        .cancel_text("取消")
                        .ok_text("新建组并导入"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .line_clamp(2)
                        .child(format!("文件夹：{}", path.display())),
                );
            if let Some((group, name)) = current.clone() {
                let current_view = confirm.clone();
                let current_path = path.clone();
                let current_error = confirm_error.clone();
                dialog = dialog
                    .child(
                        div()
                            .text_sm()
                            .child(format!("当前练习组：{name}")),
                    )
                    .child(
                        Button::new("folder-import-current")
                            .label("导入当前组")
                            .outline()
                            .w_full()
                            .on_click(move |_, window, cx| {
                                let close = current_view
                                    .update(cx, |this, cx| {
                                        if this.tasks.foreground.is_running() {
                                            *current_error.borrow_mut() =
                                                "请完成或取消当前任务后再导入".into();
                                            cx.notify();
                                            return false;
                                        }
                                        this.start_audio_directory_import(
                                            current_path.clone(),
                                            Some(group.clone()),
                                            name.clone(),
                                        );
                                        true
                                    })
                                    .unwrap_or(true);
                                if close {
                                    window.close_dialog(cx);
                                }
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("或新建练习组"),
                    );
            }
            dialog
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if current.is_some() { "新建练习组名称" } else { "练习组名称" }),
                )
                .child(Input::new(&input).small())
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(match &current {
                            Some((_, name)) => format!(
                                "导入当前组会直接加入「{name}」；新建组会使用下方名称。同名音频会逐条报告。"
                            ),
                            None => "文件夹内的音频会导入这个练习组。同名练习组会复用，同组同名音频会逐条报告。".into(),
                        }),
                )
                .when(!current_error.is_empty(), |dialog| {
                    dialog.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .child(current_error),
                    )
                })
                .on_ok(move |_, _, cx| {
                    confirm
                        .update(cx, |this, cx| {
                            if this.tasks.foreground.is_running() {
                                *confirm_error.borrow_mut() = "请完成或取消当前任务后再导入".into();
                                cx.notify();
                                return false;
                            }
                            let name = input.read(cx).value().trim().to_string();
                            if name.is_empty() || name.chars().count() > 120 {
                                *confirm_error.borrow_mut() = "练习组名称需为 1–120 字".into();
                                cx.notify();
                                return false;
                            }
                            this.start_audio_directory_import(path.clone(), None, name);
                            true
                        })
                        .unwrap_or(true)
                })
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        Ok(())
    }

    fn start_audio_directory_import(&mut self, path: PathBuf, group: Option<String>, name: String) {
        let label = format!("正在导入音频文件夹到「{name}」…");
        self.begin(&label, move |lib, cancel, _| {
            Ok(Outcome::AudioDirectoryImported(
                lib.import_audio_directory_target_cancellable(
                    &path,
                    group.as_deref(),
                    &name,
                    &cancel,
                )?,
            ))
        });
    }
}
