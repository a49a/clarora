use super::*;

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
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
    pub(super) fn document_view(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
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
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        self.button(
                            "import-document",
                            ui.text("导入 PDF / EPUB / TXT", "Importar PDF, EPUB o TXT"),
                            Action::Pick("pdf".into()),
                            cx,
                        )
                        .primary()
                        .disabled(busy),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("书籍保存在本机，自动记住阅读进度", "Los libros se guardan localmente y se recuerda tu posición de lectura.")),
                    ),
            );
            view = view.child(self.document_link_import_panel(busy, cx));
            view = view.child(self.document_library(busy, cx));
        } else {
            let content = if let Some(reading) = reading {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(self.reading_heading(reading, busy, cx))
                    .child(self.reading_body(reading, window, cx))
            } else {
                self.pdf_reading_body(busy, window, cx)
            };
            view = view.child(content);
            if self.reading.library_open || self.reading.toc_open {
                let panel = if self.reading.toc_open {
                    self.reading_toc_panel(reading, busy, cx)
                } else {
                    self.reading_library_panel(busy, cx)
                };
                view = view.child(self.reading_panel_backdrop(cx)).child(panel);
            }
        }
        view.into_any_element()
    }

    fn document_link_import_panel(&self, busy: bool, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        panel(cx)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ui.text("从网页文章或 X / Twitter 链接导入", "Importar artículo web o enlace de X / Twitter")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text("粘贴公开网页文章或推文链接，把正文保存为本机书籍；网页文章会生成 EPUB，长文或带图推文也会生成图文 EPUB 并下载插图，视频不会下载。", "Pega el enlace de un artículo público o de una publicación para guardarlo como libro. Los artículos web se guardan como EPUB con ilustraciones, igual que los textos largos o con imágenes de X / Twitter. Los videos no se descargan.")),
            )
            .child(self.field(
                crate::InputKey::DocumentUrl,
                ui.text(
                    "https://example.com/article 或 https://x.com/user/status/…",
                    "https://example.com/article o https://x.com/user/status/…",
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
                    ),
            )
            .into_any_element()
    }

    pub(super) fn reading_header_actions(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running();
        div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new("reading-library-toggle")
                    .label(ui.text("书库", "Biblioteca de libros"))
                    .small()
                    .outline()
                    .selected(self.reading.library_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reading.library_open = !this.reading.library_open;
                        this.reading.toc_open = false;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("reading-toc-toggle")
                    .label(ui.text("目录", "Índice"))
                    .small()
                    .outline()
                    .selected(self.reading.toc_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reading.toc_open = !this.reading.toc_open;
                        this.reading.library_open = false;
                        cx.notify();
                    })),
            )
            .child(
                self.button(
                    "reading-import",
                    ui.text("＋ 导入", "＋ Importar"),
                    Action::Pick("pdf".into()),
                    cx,
                )
                .small()
                .outline()
                .disabled(busy),
            )
            .into_any_element()
    }

    fn reading_panel_backdrop(&self, cx: &Context<Self>) -> AnyElement {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .id("reading-panel-backdrop")
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.reading.library_open = false;
                this.reading.toc_open = false;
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
        panel
            .absolute()
            .top(px(58.))
            .left(px(0.))
            .id("reading-toc-panel")
            .into_any_element()
    }

    fn reading_library_panel(&self, busy: bool, cx: &Context<Self>) -> AnyElement {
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
        let link_import = div()
            .flex()
            .flex_col()
            .gap_2()
            .pb_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "从网页文章或 X 链接导入",
                        "Importar artículo web o enlace de X",
                    )),
            )
            .child(self.field(
                crate::InputKey::DocumentUrl,
                ui.text(
                    "https://example.com/article 或 https://x.com/…",
                    "https://example.com/article o https://x.com/…",
                ),
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "library-document-url-import",
                            ui.text("导入链接", "Importar enlace"),
                            Action::ImportDocumentUrl(self.value(crate::InputKey::DocumentUrl, cx)),
                            cx,
                        )
                        .primary()
                        .small()
                        .disabled(busy),
                    )
                    .child(
                        self.button(
                            "library-document-clipboard-import",
                            ui.text("粘贴剪贴板", "Pegar enlace"),
                            Action::ImportDocumentClipboard,
                            cx,
                        )
                        .outline()
                        .small()
                        .disabled(busy),
                    ),
            );
        let mut panel = panel(cx)
            .w(px(380.))
            .max_h(px(620.))
            .p_3()
            .shadow_lg()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ui.text("书库", "Biblioteca de libros")),
            )
            .child(link_import);
        if self.data.document_files.is_empty() {
            panel = panel.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "导入 PDF、EPUB 或 TXT 开始阅读",
                        "Importa un PDF, EPUB o TXT para empezar a leer",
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
        panel
            .absolute()
            .top(px(58.))
            .left(px(0.))
            .id("reading-library-panel")
            .into_any_element()
    }

    fn pdf_reading_body(&self, busy: bool, _window: &mut Window, cx: &mut Context<Self>) -> Div {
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
                            format!(
                                "<p>{}</p>",
                                escaped(&self.reading.document_text).replace('\n', "<br/>")
                            ),
                        )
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
        let mut panel = panel(cx).gap_2().child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(ui.text("书库", "Biblioteca de libros")),
        );
        if self.data.document_files.is_empty() {
            panel = panel.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text("导入 PDF、EPUB 或 TXT 开始阅读。EPUB 支持目录、文字重排和常见插图；暂不支持加密书籍与 MOBI/AZW3。", "Importa un PDF, EPUB o TXT. Los EPUB admiten índice, texto ajustable e imágenes comunes. Formatos sin soporte: MOBI, AZW3 y libros cifrados.")),
            );
        } else {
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
                this.handle(Action::PdfOpen(path.clone()), window, cx);
            }))
    }

    pub(super) fn reading_nav_dock(&self, cx: &Context<Self>) -> AnyElement {
        let busy = self.tasks.foreground.is_running();
        if self.reading.ebook_reading.is_some() {
            return div().into_any_element();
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

    fn reading_heading(&self, reading: &ebook::Reading, busy: bool, cx: &Context<Self>) -> Div {
        let ui = self.ui_lang;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div().flex().items_center().gap_2().flex_wrap().child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .child(reading.book.title.clone()),
                        )
                        .when(!reading.book.author.is_empty(), |v| {
                            v.child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(reading.book.author.clone()),
                            )
                        }),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(
                        self.button("ebook-smaller", "A−", Action::PdfZoom(-200), cx)
                            .disabled(busy || reading.font_size <= 14),
                    )
                    .child(
                        self.button("ebook-larger", "A+", Action::PdfZoom(200), cx)
                            .disabled(busy || reading.font_size >= 32),
                    )
                    .child(match ui { UiLang::Zh => format!("整篇滚动 · {}px", reading.font_size), UiLang::Es => format!("Desplazamiento continuo · {} px", reading.font_size) })
                    .child(self.button("ebook-copy", ui.text("复制全篇文字", "Copiar texto completo"), Action::DocumentCopy, cx)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text("整篇文章上下滚动阅读 · AI 提问引用当前片段", "Desplázate por todo el texto. Las preguntas a la IA citan el fragmento actual.")),
            )
    }

    fn reading_body(
        &self,
        reading: &ebook::Reading,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = self.ui_lang;
        let mut body = panel(cx).w_full().flex_shrink_0().gap_4().p_6();
        for (page_index, page) in reading.book.pages.iter().enumerate() {
            if page_index > 0 {
                body = body.child(div().w_full().h(px(1.)).bg(cx.theme().border));
            }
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
                    // Only escaped text enters the HTML renderer; images are supplied as decoded pixels.
                    body = body.child(reading_paragraph_with_skill(
                        TextView::html(
                            SharedString::from(format!(
                                "ebook-{}-{}-{i}",
                                reading.book.identity, page_index
                            )),
                            format!("<p>{}</p>", escaped(&block.text).replace('\n', "<br/>")),
                        )
                        .selectable(true)
                        .text_size(px(f32::from(font)))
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
