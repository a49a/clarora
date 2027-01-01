use super::*;

#[cfg(feature = "probes")]
fn reading_probe_child(key: impl Into<String>) -> Option<AnyElement> {
    crate::probes::ui_smoke_probe::calendar_probe_marker(&key.into())
}

#[cfg(not(feature = "probes"))]
fn reading_probe_child(_key: impl Into<String>) -> Option<AnyElement> {
    None
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn push_escaped_html(out: &mut String, text: &str) {
    out.push_str(&escaped(text).replace('\n', "<br/>"));
}

fn merged_skill_ranges(
    matches: &[clarora_gpui::learning_skills::SkillMatch],
) -> Vec<std::ops::Range<usize>> {
    let mut ranges: Vec<_> = matches
        .iter()
        .filter(|hit| !hit.range.is_empty())
        .map(|hit| hit.range.clone())
        .collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

fn marked_paragraph_html(
    text: &str,
    matches: &[clarora_gpui::learning_skills::SkillMatch],
) -> String {
    let ranges = merged_skill_ranges(matches);
    let mut html = String::from("<p>");
    if ranges.is_empty() {
        push_escaped_html(&mut html, text);
    } else {
        let mut cursor = 0usize;
        for range in ranges {
            if range.start > cursor {
                push_escaped_html(&mut html, &text[cursor..range.start]);
            }
            // GPUI's HTML text view only lets us color an underline through
            // the inline-code highlight style; reading_skill_underline_style
            // neutralizes code typography/box chrome so <code> renders as a
            // plain phrase with a purple underline.
            html.push_str("<code>");
            push_escaped_html(&mut html, &text[range.clone()]);
            html.push_str("</code>");
            cursor = range.end;
        }
        if cursor < text.len() {
            push_escaped_html(&mut html, &text[cursor..]);
        }
    }
    html.push_str("</p>");
    html
}

fn reading_paragraph_with_skill(text: AnyElement, hint: Option<AnyElement>) -> AnyElement {
    let Some(hint) = hint else {
        return text;
    };
    div()
        .w_full()
        .flex()
        .flex_shrink_0()
        .items_end()
        .gap_2()
        .child(div().flex_1().min_w_0().child(text))
        .child(div().flex_none().child(hint))
        .into_any_element()
}

impl AppView {
    pub(super) fn skill_marked_paragraph_html(&self, text: &str) -> String {
        let matches = self.learning_skills.cached_matches(text);
        marked_paragraph_html(text, &matches)
    }

    pub(super) fn reading_skill_underline_style(
        &self,
        window: &Window,
        font_size: Pixels,
        cx: &Context<Self>,
    ) -> StyleRefinement {
        let accent = design::skill_accent(cx);
        let mut style = StyleRefinement::default()
            .p_0()
            .bg(gpui::transparent_black());
        style.text.font_family = Some(window.text_style().font_family.clone());
        style.text.font_size = Some(font_size.into());
        style.text.color = Some(accent);
        style.text.underline = Some(UnderlineStyle {
            thickness: px(2.),
            color: Some(accent),
            wavy: false,
        });
        style
    }

    pub(super) fn document_view(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.tasks.foreground.is_running();
        let reading = self.reading.ebook_reading.as_ref();
        let selected = reading.is_some() || self.reading.pdf_path.is_some();
        let mut view = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_4();
        if !selected {
            view = view.child(self.document_library(busy, cx));
        } else {
            let content = if let Some(reading) = reading {
                div()
                    .w_full()
                    .max_w(px(740.))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(self.reading_heading(reading, cx))
                    .child(self.reading_body(reading, window, cx))
            } else {
                self.pdf_reading_body(busy, window, cx)
            };
            view = view.child(content);
        }
        view.into_any_element()
    }

    pub(super) fn reading_panel_open(&self) -> bool {
        let selected = self.reading.ebook_reading.is_some() || self.reading.pdf_path.is_some();
        self.reading.link_import_open
            || (selected && (self.reading.toc_open || self.reading.library_open))
    }

    pub(super) fn reading_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let reading = self.reading.ebook_reading.as_ref();
        let selected = reading.is_some() || self.reading.pdf_path.is_some();
        let busy = self.tasks.foreground.is_running();
        let (key, panel) = if self.reading.link_import_open {
            (
                "reading-panel-link",
                self.reading_link_import_panel(busy, cx),
            )
        } else if selected && self.reading.toc_open {
            (
                "reading-panel-toc",
                self.reading_toc_panel(reading, busy, cx),
            )
        } else if selected && self.reading.library_open {
            ("reading-panel-library", self.reading_library_panel(cx))
        } else {
            return None;
        };
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(360.))
                .max_w_full()
                .bg(cx.theme().background)
                .border_l_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .child(
                    div()
                        .id("reading-drawer-content")
                        .relative()
                        .h_full()
                        .overflow_y_scroll()
                        .p_3()
                        .children(reading_probe_child(key))
                        .child(panel),
                )
                .into_any_element(),
        )
    }

    fn document_import_button(
        &self,
        key: &'static str,
        label: SharedString,
        primary: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running();
        let button = Button::new(key)
            .label(label)
            .h(px(36.))
            .px_3()
            .min_w(px(88.))
            .font_weight(FontWeight::SEMIBOLD)
            .dropdown_caret(true);
        let button = if primary {
            button.primary()
        } else {
            button.outline()
        };
        if busy {
            return button.disabled(true).into_any_element();
        }
        let view = cx.entity().downgrade();
        let focus = self.focus.clone();
        button
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                menu = menu.action_context(focus.clone());
                for (label, action) in [
                    (
                        ui.text(
                            "本地文件（PDF / EPUB / TXT）",
                            "Archivo local (PDF / EPUB / TXT)",
                        )
                        .to_string(),
                        Action::Pick("pdf".into()),
                    ),
                    (
                        ui.text(
                            "网页文章或 X / Twitter 链接",
                            "Artículo web o enlace de X / Twitter",
                        )
                        .to_string(),
                        Action::OpenDocumentLinkImport,
                    ),
                ] {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let view = view.clone();
                        let action = action.clone();
                        let handle = window.window_handle();
                        // Let the popup restore its action context before the
                        // chosen flow focuses its own input or opens a picker.
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| this.handle(action, window, cx));
                            });
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }

    fn reading_link_import_panel(&self, busy: bool, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        panel(cx)
            .w(px(460.))
            .max_w_full()
            .p_4()
            .shadow_lg()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ui.text("导入网页链接", "Importar enlace web")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "粘贴公开网页文章或 X / Twitter 推文链接，把正文保存为本机 EPUB；长文或带图推文也会保存插图，视频不会下载。",
                        "Pega un artículo público o una publicación de X / Twitter para guardarla como EPUB local con sus ilustraciones. Los videos no se descargan.",
                    )),
            )
            .child(self.field(
                crate::InputKey::DocumentUrl,
                ui.text(
                    "网页文章或 X / Twitter 链接",
                    "Artículo web o enlace de X / Twitter",
                ),
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "document-url-import",
                            ui.text("导入链接", "Importar enlace"),
                            Action::ImportDocumentUrl(self.value(crate::InputKey::DocumentUrl, cx)),
                            cx,
                        )
                        .primary()
                        .disabled(busy),
                    )
                    .child(
                        self.button(
                            "document-clipboard-import",
                            ui.text("粘贴剪贴板链接", "Pegar enlace del portapapeles"),
                            Action::ImportDocumentClipboard,
                            cx,
                        )
                        .outline()
                        .disabled(busy),
                    )
                    .child(
                        Button::new("document-link-import-cancel")
                            .label(ui.text("取消", "Cancelar"))
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reading.link_import_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .id("reading-link-import-panel")
            .into_any_element()
    }

    pub(super) fn reading_header_actions(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(
                div()
                    .relative()
                    .children(reading_probe_child("reading-library-toggle"))
                    .child(
                        Button::new("reading-library-toggle")
                            .label(ui.text("书库", "Biblioteca de libros"))
                            .h(px(36.))
                            .px_3()
                            .min_w(px(72.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .outline()
                            .selected(self.reading.library_open)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reading.library_open = !this.reading.library_open;
                                this.reading.toc_open = false;
                                this.reading.link_import_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .relative()
                    .children(reading_probe_child("reading-toc-toggle"))
                    .child(
                        Button::new("reading-toc-toggle")
                            .label(ui.text("目录", "Índice"))
                            .h(px(36.))
                            .px_3()
                            .min_w(px(72.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .outline()
                            .selected(self.reading.toc_open)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reading.toc_open = !this.reading.toc_open;
                                this.reading.library_open = false;
                                this.reading.link_import_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.reading.ebook_reading.as_ref(), |row, reading| {
                let busy = self.tasks.foreground.is_running();
                row.child(self.button_menu(
                    "ebook-text-settings",
                    format!("Aa · {}", reading.font_size),
                    vec![
                        (
                            ui.text("缩小字号", "Reducir tamaño").into(),
                            Action::PdfZoom(-200),
                            false,
                            busy || reading.font_size <= 14,
                        ),
                        (
                            ui.text("增大字号", "Aumentar tamaño").into(),
                            Action::PdfZoom(200),
                            false,
                            busy || reading.font_size >= 32,
                        ),
                        (
                            ui.text("复制全篇文字", "Copiar texto completo").into(),
                            Action::DocumentCopy,
                            false,
                            false,
                        ),
                    ],
                    cx,
                ))
            })
            .child(
                div()
                    .relative()
                    .children(reading_probe_child("reading-import"))
                    .child(self.document_import_button(
                        "reading-import",
                        ui.text("＋ 导入", "＋ Importar").into(),
                        true,
                        cx,
                    )),
            )
            .into_any_element()
    }

    pub(super) fn reading_panel_backdrop(&self, cx: &Context<Self>) -> AnyElement {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .id("reading-panel-backdrop")
            .occlude()
            .bg(cx.theme().foreground.opacity(0.10))
            .on_click(cx.listener(|this, _, _, cx| {
                this.reading.library_open = false;
                this.reading.toc_open = false;
                this.reading.link_import_open = false;
                cx.notify();
            }))
            .into_any_element()
    }

    fn reading_toc_panel(
        &self,
        reading: Option<&ebook::Reading>,
        busy: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let mut list = div().flex().flex_col().gap_1();
        let mut count = 0;
        if let Some(reading) = reading {
            for (i, entry) in reading.book.toc.iter().enumerate() {
                count += 1;
                let delta = entry.page as i32 - reading.page as i32;
                list = list.child(
                    Button::new(ElementId::Name(format!("ebook-chapter-{i}").into()))
                        .small()
                        .outline()
                        .w_full()
                        .justify_start()
                        .label(format!("{}  ·  {}", entry.label, entry.page + 1))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.reading.toc_open = false;
                            this.reading.library_open = false;
                            this.handle(Action::PdfPage(delta), window, cx);
                        })),
                );
            }
        } else {
            for (i, (title, page)) in self.reading.pdf_bookmarks.iter().enumerate() {
                count += 1;
                let delta = i32::from(*page) - i32::from(self.reading.pdf_page);
                list = list.child(
                    Button::new(ElementId::Name(format!("pdf-bookmark-{i}").into()))
                        .small()
                        .outline()
                        .w_full()
                        .justify_start()
                        .label(format!("{}  ·  {}", title, *page + 1))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.reading.toc_open = false;
                            this.reading.library_open = false;
                            this.handle(Action::PdfPage(delta), window, cx);
                        })),
                );
            }
        }
        let mut panel = panel(cx)
            .w(px(320.))
            .max_h(px(560.))
            .p_3()
            .shadow_lg()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if count == 0 {
                        ui.text("目录", "Índice").to_string()
                    } else {
                        match ui {
                            UiLang::Zh => format!("目录 · {count}"),
                            UiLang::Es => format!("Índice · {count}"),
                        }
                    }),
            );
        if count == 0 {
            panel = panel.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text("本书暂无目录", "Este libro no tiene índice")),
            );
        } else {
            panel = panel.child(
                div()
                    .id("reading-toc-list")
                    .max_h(px(500.))
                    .overflow_y_scroll()
                    .child(list),
            );
        }
        panel.id("reading-toc-panel").into_any_element()
    }

    fn reading_library_panel(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let selected = self.reading.pdf_path.as_deref();
        let mut books = div().flex().flex_col().gap_1();
        for (i, path) in self.data.document_files.iter().enumerate() {
            books = books.child(self.document_button(
                format!("reading-library-{i}"),
                ebook::ui_label(path),
                path.clone(),
                selected == Some(path.as_path()),
                cx,
            ));
        }
        let mut panel = panel(cx)
            .w(px(360.))
            .max_h(px(560.))
            .p_3()
            .shadow_lg()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ui.text("书库", "Biblioteca de libros")),
            );
        if self.data.document_files.is_empty() {
            panel = panel.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "书库为空。点击上方「导入」选择本地文件或网页文章 / X 链接。",
                        "La biblioteca está vacía. Usa «Importar» arriba para elegir un archivo local o un artículo web o enlace de X.",
                    )),
            );
        } else {
            panel = panel.child(
                div()
                    .id("reading-library-list")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .child(books),
            );
        }
        panel.id("reading-library-panel").into_any_element()
    }

    fn pdf_reading_body(&self, busy: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ui = self.ui_lang;
        let mut body = div().w_full().flex().flex_col().gap_4();
        body = body.child(
            div().flex().items_center().gap_3().flex_wrap().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(
                        self.reading
                            .pdf_path
                            .as_deref()
                            .map(ebook::ui_label)
                            .unwrap_or_else(|| ui.text("文档", "Documento").into()),
                    ),
            ),
        );
        body = body.child(
            div()
                .flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(
                    self.button(
                        "pdf-smaller",
                        ui.text("缩小", "Alejar"),
                        Action::PdfZoom(-200),
                        cx,
                    )
                    .disabled(busy || self.reading.pdf_image.is_none()),
                )
                .child(
                    self.button(
                        "pdf-larger",
                        ui.text("放大", "Acercar"),
                        Action::PdfZoom(200),
                        cx,
                    )
                    .disabled(busy || self.reading.pdf_image.is_none()),
                )
                .child(format!(
                    "{}% · {} / {}",
                    self.reading.pdf_width / 10,
                    if self.reading.pdf_pages == 0 {
                        0
                    } else {
                        self.reading.pdf_page + 1
                    },
                    self.reading.pdf_pages
                )),
        );
        if let Some(image) = &self.reading.pdf_image {
            body = body.child(
                img(image.clone())
                    .w(relative(self.reading.pdf_width as f32 / 1000.))
                    .flex_shrink_0()
                    .object_fit(ObjectFit::Contain),
            );
        }
        if !self.reading.document_text.trim().is_empty() {
            body = body.child(
                panel(cx)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text(
                            "本页文字 · 可选取后问 AI",
                            "Texto de esta página · Selecciona un fragmento para preguntar a la IA",
                        )),
                    )
                    .child(reading_paragraph_with_skill(
                        TextView::html(
                            "pdf-selectable-text",
                            self.skill_marked_paragraph_html(&self.reading.document_text),
                        )
                        .inline_code_style(self.reading_skill_underline_style(
                            window,
                            window.text_style().font_size.to_pixels(window.rem_size()),
                            cx,
                        ))
                        .selectable(true)
                        .into_any_element(),
                        self.learning_skill_hint(
                            &format!("pdf-{}", self.reading.pdf_page),
                            &self.reading.document_text,
                            cx,
                        ),
                    )),
            );
        }
        body
    }

    fn document_library(&self, busy: bool, cx: &Context<Self>) -> Div {
        let ui = self.ui_lang;
        let mut shelf = div().flex().flex_col().gap_2();
        for (i, path) in self.data.document_files.iter().enumerate() {
            let label = ebook::ui_label(path);
            shelf = shelf.child(
                self.document_button(
                    format!("document-library-{i}"),
                    label,
                    path.clone(),
                    false,
                    cx,
                )
                .disabled(busy),
            );
        }
        let empty = self.data.document_files.is_empty();
        let import = self.document_import_button(
            "import-document",
            ui.text("＋ 导入文档", "＋ Importar documento").into(),
            true,
            cx,
        );
        let mut panel = div().w_full().flex().flex_col().gap_4();
        if empty {
            panel=panel.pt(px(130.)).items_center().text_center()
                .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(ui.text("开始阅读第一篇文档","Lee tu primer documento")))
                .child(div().max_w(px(460.)).text_color(cx.theme().muted_foreground).child(ui.text("导入 PDF、EPUB、TXT 或网页链接，自动记住阅读进度。","Importa PDF, EPUB, TXT o un enlace web. Tu progreso se guarda automáticamente.")))
                .child(import);
        } else {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ui.text("书库", "Biblioteca")),
                    )
                    .child(import),
            );
            panel = panel.child(
                div()
                    .id("document-library-list")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .child(shelf),
            );
        }
        panel
    }

    fn document_button(
        &self,
        key: impl Into<SharedString>,
        label: String,
        path: PathBuf,
        selected: bool,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(ElementId::Name(key.into()))
            .small()
            .outline()
            .w_full()
            .justify_start()
            .flex_shrink_0()
            .selected(selected)
            .child(div().min_w_0().w_full().truncate().child(label.clone()))
            .tooltip(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.reading.library_open = false;
                this.reading.toc_open = false;
                this.reading.link_import_open = false;
                this.handle(Action::PdfOpen(path.clone()), window, cx);
            }))
    }

    pub(super) fn reading_nav_dock(&self, cx: &Context<Self>) -> AnyElement {
        let busy = self.tasks.foreground.is_running();
        if let Some(reading) = &self.reading.ebook_reading {
            let chapters = &reading.book.toc;
            if chapters.len() < 2 {
                return div().into_any_element();
            }
            let index = chapters
                .partition_point(|chapter| chapter.page <= reading.page)
                .saturating_sub(1);
            let delta = |chapter: usize| chapters[chapter].page as i32 - reading.page as i32;
            let ui = self.ui_lang;
            return div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .occlude()
                .bg(cx.theme().background)
                .border_t_1()
                .border_color(cx.theme().border)
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_2()
                .child(
                    self.button(
                        "ebook-prev-chapter",
                        ui.text("上一章", "Capítulo anterior"),
                        Action::PdfPage(delta(index.saturating_sub(1))),
                        cx,
                    )
                    .ghost()
                    .disabled(busy || index == 0),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{} / {}", index + 1, chapters.len())),
                )
                .child(
                    self.button(
                        "ebook-next-chapter",
                        ui.text("下一章", "Capítulo siguiente"),
                        Action::PdfPage(delta((index + 1).min(chapters.len() - 1))),
                        cx,
                    )
                    .ghost()
                    .disabled(busy || index + 1 >= chapters.len()),
                )
                .into_any_element();
        }
        let (page, total) = if self.reading.pdf_path.is_some() && self.reading.pdf_pages > 0 {
            (
                usize::from(self.reading.pdf_page) + 1,
                usize::from(self.reading.pdf_pages),
            )
        } else {
            return div().into_any_element();
        };
        if total == 0 {
            return div().into_any_element();
        }
        let progress = (page as f32 / total as f32).clamp(0., 1.);
        let mut track = div()
            .relative()
            .w(px(96.))
            .h(px(5.))
            .rounded_full()
            .bg(cx.theme().muted);
        track = track.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(relative(progress))
                .rounded_full()
                .bg(cx.theme().primary),
        );
        div()
            .absolute()
            .bottom(px(14.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .occlude()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_full()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover.opacity(0.94))
                    .shadow_lg()
                    .child(
                        self.button("dock-prev", "←", Action::PdfPage(-1), cx)
                            .disabled(busy || page <= 1),
                    )
                    .child(
                        div()
                            .min_w(px(72.))
                            .text_center()
                            .text_sm()
                            .child(format!("{page} / {total}")),
                    )
                    .child(track)
                    .child(
                        self.button("dock-next", "→", Action::PdfPage(1), cx)
                            .disabled(busy || page >= total),
                    )
                    .child(
                        div()
                            .id("reading-back-to-top")
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|style| style.bg(cx.theme().accent))
                            .child("↑")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.page_scroll.set_offset(point(px(0.), px(0.)));
                            })),
                    ),
            )
            .into_any_element()
    }

    fn reading_heading(&self, reading: &ebook::Reading, cx: &Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(reading.book.title.clone()),
            )
            .when(!reading.book.author.is_empty(), |heading| {
                heading.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(reading.book.author.clone()),
                )
            })
    }

    fn reading_body(
        &self,
        reading: &ebook::Reading,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_4()
            .p_3();
        for (page_index, page) in reading.book.pages.iter().enumerate() {
            let scroll = self.page_scroll.clone();
            let marker = self.reading.ebook_anchors.get(page_index).cloned();
            let resuming = self.reading.ebook_resume_page == Some(page_index);
            body = body.child(
                div()
                    .w_full()
                    .h(px(1.))
                    .flex_none()
                    .bg(cx.theme().border)
                    .child(
                        canvas(
                            move |bounds: Bounds<Pixels>, window, _| {
                                if let Some(marker) = &marker {
                                    marker.set(Some(
                                        (bounds.top() - scroll.bounds().top() - scroll.offset().y)
                                            .max(px(0.)),
                                    ));
                                    if resuming {
                                        window.request_animation_frame();
                                    }
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .size_full(),
                    ),
            );
            for (i, block) in page.blocks.iter().enumerate() {
                if block.image.is_some() {
                    if let Some(image) = reading.all_images.get(&(page_index, i)) {
                        body = body.child(
                            img(image.clone())
                                .w_full()
                                .h(px(360.))
                                .object_fit(ObjectFit::Contain),
                        );
                    }
                    body = body.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(block.text.clone()),
                    );
                } else {
                    let font = if block.heading > 0 {
                        reading.font_size.saturating_add(8 - block.heading).min(38)
                    } else {
                        reading.font_size
                    };
                    let font_size = px(f32::from(font));
                    // Only escaped text enters the HTML renderer; images are supplied as decoded pixels.
                    body = body.child(reading_paragraph_with_skill(
                        TextView::html(
                            SharedString::from(format!(
                                "ebook-{}-{}-{i}",
                                reading.book.identity, page_index
                            )),
                            self.skill_marked_paragraph_html(&block.text),
                        )
                        .inline_code_style(
                            self.reading_skill_underline_style(window, font_size, cx),
                        )
                        .selectable(true)
                        .text_size(font_size)
                        .into_any_element(),
                        self.learning_skill_hint(
                            &format!("ebook-{}-{page_index}-{i}", reading.book.identity),
                            &block.text,
                            cx,
                        ),
                    ));
                }
            }
        }
        if !reading.warnings.is_empty() {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "部分插图暂不支持，已保留图片说明。",
                        "Se muestran las descripciones de las imágenes que no se pudieron cargar.",
                    )),
            );
        }
        body
    }
}
