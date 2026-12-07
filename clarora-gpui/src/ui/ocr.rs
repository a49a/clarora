//! Image OCR capture and saved record list.
use crate::*;

impl AppView {
    pub(crate) fn ocr_page_view(
        &mut self,
        mut content: Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        content = content.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    self.button(
                        "ocr-image",
                        "导入图片并识字",
                        Action::Pick("ocr".into()),
                        cx,
                    )
                    .primary()
                    .disabled(self.tasks.foreground.is_running()),
                )
                .child(
                    self.button(
                        "ocr-paste-image",
                        "粘贴剪贴板图片",
                        Action::PasteOcrImage,
                        cx,
                    )
                    .outline()
                    .disabled(self.tasks.foreground.is_running()),
                ),
        );
        if self.data.ocr.is_empty() {
            content = content.child(
                        panel(cx).child("还没有识别记录").child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("导入一张图片，或复制截图后按 Cmd/Ctrl+V 直接粘贴识别；结果会保存在本机，可复制或删除。"),
                        ),
                    );
        } else {
            content = content.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child("识别记录"),
            );
        }
        for (i, record) in self.data.ocr.iter().enumerate() {
            let body = record["text"].as_str().unwrap_or("").to_string();
            let page_id = record["pageId"].as_str().unwrap_or("").to_string();
            content = content.child(
                panel(cx)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(record["name"].as_str().unwrap_or("图片").to_string()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        self.button(
                                            format!("ocr-copy-{i}"),
                                            "复制",
                                            Action::CopySelection(body.clone()),
                                            cx,
                                        )
                                        .outline()
                                        .disabled(body.trim().is_empty()),
                                    )
                                    .child(
                                        self.button(
                                            format!("ocr-delete-{i}"),
                                            "删除",
                                            Action::OcrDelete(page_id.clone()),
                                            cx,
                                        )
                                        .outline()
                                        .disabled(page_id.is_empty()),
                                    ),
                            ),
                    )
                    .child(
                        TextView::markdown(
                            SharedString::from(format!("ocr-record-{i}")),
                            body,
                            window,
                            cx,
                        )
                        .selectable(true),
                    ),
            );
        }
        content
    }
}
