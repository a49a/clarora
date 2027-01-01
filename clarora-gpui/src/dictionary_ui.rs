//! Local dictionary state, settings import flow and the subtitle lookup popover.
use super::*;
use clarora_gpui::dictionary;

pub(super) struct State {
    pub info: Option<dictionary::Info>,
    pub book: Option<dictionary::Book>,
    pub lookup: Option<LookupView>,
    pub scroll: ScrollHandle,
    pub error: Option<String>,
    generation: u64,
}

pub(super) struct LookupView {
    pub query: String,
    pub matched_key: String,
    pub lemma: Option<String>,
    pub found: bool,
    pub html: String,
    pub suggestions: Vec<String>,
    pub position: Point<Pixels>,
    pub generation: u64,
}

impl State {
    pub(super) fn new(lib: &Library) -> Self {
        Self {
            info: dictionary::load_info(lib),
            book: None,
            lookup: None,
            scroll: ScrollHandle::new(),
            error: None,
            generation: 0,
        }
    }

    pub(super) fn close_lookup(&mut self) {
        self.lookup = None;
        self.scroll.set_offset(Point::default());
    }
}

impl AppView {
    pub(super) fn dictionary_import_picked(&mut self, directory: PathBuf, cx: &mut Context<Self>) {
        let result = (|| -> Result<(dictionary::Info, dictionary::Book)> {
            let info = dictionary::import_directory(&directory)?;
            let book = dictionary::Book::open(info.clone())?;
            dictionary::save_info(&self.lib, &info)?;
            Ok((info, book))
        })();
        match result {
            Ok((info, book)) => {
                let name = info.name.clone();
                let count = info.entry_count;
                self.dictionary.info = Some(info);
                self.dictionary.book = Some(book);
                self.dictionary.error = None;
                self.dictionary.close_lookup();
                self.settings.active_tab = app_state::SettingsTab::Dictionary;
                self.report_status(
                    FeedbackKind::Info,
                    match self.ui_lang {
                        UiLang::Zh => format!("已导入词典《{name}》（{count} 条词目）"),
                        UiLang::Es => format!("Diccionario «{name}» importado ({count} entradas)"),
                    },
                );
                cx.notify();
            }
            Err(error) => {
                self.dictionary.error = Some(format!("{error:#}"));
                self.report_status(
                    FeedbackKind::Error,
                    match self.ui_lang {
                        UiLang::Zh => format!("词典导入失败：{error:#}"),
                        UiLang::Es => format!("No se pudo importar el diccionario: {error:#}"),
                    },
                );
            }
        }
    }

    pub(super) fn dictionary_remove(&mut self, cx: &mut Context<Self>) -> Result<()> {
        dictionary::remove_info(&self.lib)?;
        self.dictionary.info = None;
        self.dictionary.book = None;
        self.dictionary.error = None;
        self.dictionary.close_lookup();
        self.report_status(
            FeedbackKind::Info,
            match self.ui_lang {
                UiLang::Zh => "已移除本地词典".into(),
                UiLang::Es => "Diccionario local eliminado".into(),
            },
        );
        cx.notify();
        Ok(())
    }

    pub(super) fn dictionary_lookup(
        &mut self,
        query: String,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.telemetry_track(
            clarora_gpui::telemetry::Name::UiAction,
            serde_json::json!({"action": "dict.lookup"}),
        );
        let Some(info) = self.dictionary.info.clone() else {
            self.settings.active_tab = app_state::SettingsTab::Dictionary;
            if self.page != "settings" {
                self.handle(Action::Page("settings".into()), window, cx);
            }
            self.report_status(
                FeedbackKind::Info,
                match self.ui_lang {
                    UiLang::Zh => "请先在设置 → 词典导入本地词典".into(),
                    UiLang::Es => {
                        "Importa primero un diccionario local en Ajustes → Diccionario".into()
                    }
                },
            );
            return Ok(());
        };
        ensure!(
            info.available(),
            "{}",
            match self.ui_lang {
                UiLang::Zh => format!(
                    "词典文件不存在：{}。请在设置 → 词典重新导入。",
                    info.mdx_path.display()
                ),
                UiLang::Es => format!(
                    "No se encuentra el archivo del diccionario: {}. Vuelve a importarlo en Ajustes → Diccionario.",
                    info.mdx_path.display()
                ),
            }
        );
        if self.dictionary.book.is_none() {
            match dictionary::Book::open(info.clone()) {
                Ok(book) => {
                    self.dictionary.book = Some(book);
                    self.dictionary.error = None;
                }
                Err(error) => {
                    self.dictionary.error = Some(format!("{error:#}"));
                    return Err(error);
                }
            }
        }
        let result = self
            .dictionary
            .book
            .as_mut()
            .context("本地词典尚未加载")?
            .lookup(&query)?;
        let viewport = window.viewport_size();
        let anchor = position
            .or_else(|| self.assistant.offer.as_ref().map(|(_, point)| *point))
            .or(self.assistant.last_press)
            .unwrap_or_else(|| point(viewport.width / 2., viewport.height / 3.));
        self.dictionary.generation = self.dictionary.generation.wrapping_add(1);
        let generation = self.dictionary.generation;
        self.dictionary.scroll.set_offset(Point::default());
        self.dictionary.lookup = Some(LookupView {
            query: result.query,
            matched_key: result.matched_key,
            lemma: result.lemma,
            found: result.found,
            html: result.html,
            suggestions: result.suggestions,
            position: anchor,
            generation,
        });
        cx.notify();
        Ok(())
    }

    pub(super) fn dictionary_lookup_view(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let state = &self.dictionary;
        let lookup = state.lookup.as_ref()?;
        let info = state.info.as_ref()?;
        let ui = self.ui_lang;
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 32.).clamp(280., 460.);
        let max_height = (f32::from(viewport.height) - 88.).clamp(220., 560.);
        let left = lookup
            .position
            .x
            .min(viewport.width - px(width + 16.))
            .max(px(8.));
        let top = (lookup.position.y + px(24.))
            .min(viewport.height - px(max_height + 16.))
            .max(px(8.));
        let heading = if lookup.matched_key.is_empty() {
            lookup.query.clone()
        } else if lookup.lemma.is_some() && !lookup.matched_key.eq_ignore_ascii_case(&lookup.query)
        {
            format!("{} → {}", lookup.query, lookup.matched_key)
        } else {
            lookup.matched_key.clone()
        };
        let body: AnyElement = if lookup.found {
            TextView::html(
                SharedString::from(format!("dictionary-entry-{}", lookup.generation)),
                lookup.html.clone(),
            )
            .selectable(true)
            .into_any_element()
        } else {
            let message = match ui {
                UiLang::Zh => format!("未在《{}》中找到「{}」", info.name, lookup.query),
                UiLang::Es => format!("No se encontró «{}» en «{}»", lookup.query, info.name),
            };
            let mut empty = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().whitespace_normal().child(message));
            if !lookup.suggestions.is_empty() {
                empty = empty.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .whitespace_normal()
                        .child(match ui {
                            UiLang::Zh => format!("相近词条：{}", lookup.suggestions.join(" · ")),
                            UiLang::Es => {
                                format!("Entradas cercanas: {}", lookup.suggestions.join(" · "))
                            }
                        }),
                );
            }
            empty.into_any_element()
        };
        Some(
            div()
                .id("dictionary-lookup")
                .absolute()
                .left(left)
                .top(top)
                .w(px(width))
                .max_h(px(max_height))
                .occlude()
                .flex()
                .flex_col()
                .rounded_lg()
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .overflow_hidden()
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex_shrink_0()
                        .px_4()
                        .py_3()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .flex()
                        .items_start()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(
                                            ui.text("本地词典 · ", "Diccionario local · ")
                                                .to_string()
                                                + &info.name,
                                        ),
                                )
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(heading),
                                ),
                        )
                        .child(
                            self.button(
                                "dictionary-lookup-close",
                                "✕",
                                Action::DictionaryClose,
                                cx,
                            )
                            .ghost()
                            .xsmall(),
                        ),
                )
                .child(
                    div()
                        .id("dictionary-lookup-scroll")
                        .track_scroll(&state.scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_4()
                        .text_sm()
                        .text_color(cx.theme().foreground)
                        .child(body),
                )
                .into_any_element(),
        )
    }
}
