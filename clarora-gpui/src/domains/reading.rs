//! Reading commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    PdfOpen(PathBuf),
    PdfPage(i32),
    PdfZoom(i32),
    DocumentCopy,
    OpenDocumentLinkImport,
    ImportDocumentUrl(String),
    ImportDocumentClipboard,
}
impl Command {
    pub(super) fn effects(&self, _app: &AppView) -> Effects {
        Effects::default()
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::PdfOpen(path) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "已有任务正在执行，请完成或取消后重试"
                );
                if ebook::is_ebook(&path) {
                    app.begin("正在读取电子书…", move |lib, cancel, _| {
                        Ok(Outcome::Ebook(ebook::open(&lib, &path, false, &cancel)?))
                    });
                } else {
                    app.load_pdf(path, 0, app.reading.pdf_width);
                }
            }

            Command::OpenDocumentLinkImport => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "已有任务正在执行，请完成或取消后重试"
                );
                app.reading.library_open = false;
                app.reading.toc_open = false;
                app.reading.link_import_open = true;
                app.inputs.focus(crate::InputKey::DocumentUrl, window, cx);
            }

            Command::ImportDocumentUrl(url) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "已有任务正在执行，请完成或取消后重试"
                );
                let url = url.trim().to_owned();
                ensure!(!url.is_empty(), "请先粘贴网页文章或 X / Twitter 链接");
                app.reading.library_open = false;
                app.reading.toc_open = false;
                app.reading.link_import_open = false;
                app.begin(
                    "正在导入网页文章或 X / Twitter 链接…",
                    move |lib, cancel, _| {
                        let path = if clarora_gpui::twitter_doc::status_id(&url).is_some() {
                            clarora_gpui::twitter_doc::import(&lib, &url, &cancel)?
                        } else {
                            clarora_gpui::web_doc::import(&lib, &url, &cancel)?
                        };
                        Ok(Outcome::Ebook(ebook::open(&lib, &path, false, &cancel)?))
                    },
                );
            }

            Command::ImportDocumentClipboard => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "已有任务正在执行，请完成或取消后重试"
                );
                let url = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                ensure!(!url.trim().is_empty(), "剪贴板里没有文本链接");
                let url = url.trim().to_owned();
                app.reading.library_open = false;
                app.reading.toc_open = false;
                app.reading.link_import_open = false;
                app.begin(
                    "正在导入网页文章或 X / Twitter 链接…",
                    move |lib, cancel, _| {
                        let path = if clarora_gpui::twitter_doc::status_id(&url).is_some() {
                            clarora_gpui::twitter_doc::import(&lib, &url, &cancel)?
                        } else {
                            clarora_gpui::web_doc::import(&lib, &url, &cancel)?
                        };
                        Ok(Outcome::Ebook(ebook::open(&lib, &path, false, &cancel)?))
                    },
                );
            }

            Command::DocumentCopy => {
                cx.write_to_clipboard(ClipboardItem::new_string(app.reading.document_text.clone()));
                app.report_status(FeedbackKind::Info, "已复制全篇文字".into());
            }

            Command::PdfPage(delta) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "文档仍在载入，请稍后翻页"
                );
                if let Some(reading) = &app.reading.ebook_reading {
                    let page = (reading.page as i64 + i64::from(delta))
                        .clamp(0, reading.book.pages.len() as i64 - 1)
                        as usize;
                    let reading = app.reading.ebook_reading.as_mut().expect("ebook is open");
                    reading.page = page;
                    ebook::save_progress(&app.lib, reading)?;
                    app.lib.set_setting("pdf_current", &json!({"path":reading.book.path,"page":page,"width":app.reading.pdf_width}).to_string())?;
                    if let Some(offset) = app
                        .reading
                        .ebook_anchors
                        .get(page)
                        .and_then(|anchor| anchor.get())
                    {
                        app.page_scroll
                            .set_offset(point(px(0.), -offset.min(app.page_scroll.max_offset().y)));
                    } else {
                        app.reading.ebook_resume_page = Some(page);
                    }
                    cx.notify();
                } else {
                    let page = (app.reading.pdf_page as i32 + delta)
                        .clamp(0, app.reading.pdf_pages.saturating_sub(1) as i32)
                        as u16;
                    app.load_pdf(
                        app.reading.pdf_path.clone().context("请先导入文档")?,
                        page,
                        app.reading.pdf_width,
                    );
                }
            }

            Command::PdfZoom(delta) => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "文档仍在载入，请稍后缩放"
                );
                if let Some(reading) = app.reading.ebook_reading.as_mut() {
                    reading.font_size =
                        (i32::from(reading.font_size) + delta.signum() * 2).clamp(14, 32) as u8;
                    ebook::save_progress(&app.lib, reading)?;
                } else {
                    let width = (app.reading.pdf_width + delta).clamp(300, 2400);
                    app.load_pdf(
                        app.reading.pdf_path.clone().context("请先导入文档")?,
                        app.reading.pdf_page,
                        width,
                    );
                }
            }
        }
        Ok(())
    }
}

// Completion policy belongs to this domain: cancellation may race a durable commit.
pub(super) enum Completed {
    Pdf(PathBuf, i32, documents::PdfPage),
    Ebook(ebook::Reading),
}
impl Completed {
    pub(super) fn apply(
        self,
        app: &mut AppView,
        context: &mut Completion,
        _window: &mut Window,
        _cx: &mut Context<AppView>,
    ) {
        match self {
            Completed::Ebook(mut reading) => {
                if context.cancelled {
                    drop(reading);
                    app.report_status(FeedbackKind::Info, "已取消，保留原阅读内容".into());
                } else {
                    reading.accept_import();
                    app.reading.document_text = reading.full_text();
                    app.reading.pdf_path = Some(reading.book.path.clone());
                    app.reading.pdf_image = None;
                    app.reading.pdf_bookmarks.clear();
                    if let Err(error) = ebook::save_progress(&app.lib, &reading) {
                        app.report_status(
                            FeedbackKind::Error,
                            format!("已载入，但进度保存失败：{error:#}"),
                        );
                    } else {
                        app.report_status(
                            FeedbackKind::Info,
                            format!("已载入《{}》", reading.book.title),
                        );
                    }
                    let _ = app.lib.set_setting("pdf_current", &json!({"path":reading.book.path,"page":reading.page,"width":app.reading.pdf_width}).to_string());
                    app.reading.ebook_anchors = (0..reading.book.pages.len())
                        .map(|_| Default::default())
                        .collect();
                    app.reading.ebook_resume_page = (reading.page > 0).then_some(reading.page);
                    app.reading.ebook_reading = Some(reading);
                    app.reading.toc_open = false;
                    app.reading.library_open = false;
                    app.reading.link_import_open = false;
                    app.page_scroll.set_offset(point(px(0.), px(0.)));
                }
            }

            Completed::Pdf(path, width, page) if !context.cancelled => {
                app.reading.pdf_path = Some(path);
                app.reading.pdf_width = width;
                app.reading.ebook_reading = None;
                app.reading.ebook_anchors.clear();
                app.reading.ebook_resume_page = None;
                app.reading.document_text = page.text;
                app.reading.pdf_image = Some(page.image);
                app.reading.pdf_page = page.page;
                app.reading.pdf_pages = page.count;
                app.reading.pdf_bookmarks = page.bookmarks;
                app.reading.toc_open = false;
                app.reading.library_open = false;
                app.reading.link_import_open = false;
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                let _ = app.lib.set_setting(
                    "pdf_current",
                    &json!({"path":app.reading.pdf_path,"page":app.reading.pdf_page,"width":app.reading.pdf_width})
                        .to_string(),
                );
                app.report_status(FeedbackKind::Info, "PDF 已载入".into());
            }

            _ => app.report_status(FeedbackKind::Info, "已取消".into()),
        }
    }
}

pub(super) fn enter(app: &mut AppView) {
    if app.page == "pdf"
        && app.reading.pdf_image.is_none()
        && app.reading.ebook_reading.is_none()
        && app.reading.pdf_path.is_some()
        && !app.tasks.foreground.is_running()
    {
        app.render_pdf();
    }
}
