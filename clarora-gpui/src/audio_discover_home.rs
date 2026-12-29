use super::*;
use clarora_gpui::audio_discover::{Category, PodcastShow, curated_shows};

const PICKS: [(&str, u32, u32); 8] = [
    ("A Phrasal Verb a Day", 0xe3efc8, 0x295440),
    ("All Ears English", 0xffdcad, 0x883616),
    ("NPR Short Wave", 0x23485c, 0xa4eeec),
    ("TED Talks Daily", 0xf8e3df, 0xb63029),
    ("Grammar Girl", 0xddd9fc, 0x49397d),
    ("Culips Everyday English", 0xf3c1b4, 0x682644),
    ("NPR Planet Money", 0x125b51, 0xecf5bf),
    ("NPR Up First", 0xf8eab7, 0x253e5f),
];

fn rank(show: &PodcastShow) -> usize {
    PICKS
        .iter()
        .position(|p| p.0 == show.title)
        .unwrap_or(PICKS.len())
}

impl AppView {
    pub(super) fn podcast_home(&mut self, width: f32, cx: &Context<Self>) -> AnyElement {
        let w = (width - 64.).clamp(240., 960.);
        let inner = if self.audio.discover.active_feed.is_some() {
            self.audio_discover_panel(cx)
        } else {
            self.podcast_catalog(w, cx)
        };
        div()
            .id(if self.audio.discover.active_feed.is_some() {
                "podcast-episodes"
            } else {
                "podcast-home"
            })
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .bg(cx.theme().background)
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px_3()
                    .py_8()
                    .child(div().w(px(w)).max_w_full().child(inner)),
            )
            .into_any_element()
    }

    fn podcast_catalog(&mut self, w: f32, cx: &Context<Self>) -> Div {
        let ui = self.ui_lang;
        let group = self
            .audio
            .practices
            .iter()
            .find(|r| text(r, "id") == self.audio.practice_id)
            .map(|r| text(r, "name"));
        let limited = group.is_some();
        let d = &self.audio.discover;
        let search = d.search_results.is_some();
        let mut shows = d
            .search_results
            .clone()
            .unwrap_or_else(|| curated_shows(d.category));
        if !search {
            shows.sort_by_key(rank);
        }
        let total = shows.len();
        let expandable =
            !search && d.category == Category::All && total > if limited { 4 } else { 8 };
        if expandable && !d.home_expanded {
            shows.truncate(if limited { 4 } else { 8 });
        }
        let d = &self.audio.discover;
        let title = match group {
            Some(name) => format!(
                "{} {name}",
                ui.text("把第一段音频加入", "Añade el primer audio a")
            ),
            None => ui
                .text("今天想听点什么？", "¿Qué quieres escuchar hoy?")
                .into(),
        };
        let subtitle = if limited {
            ui.text(
                "导入自己的材料，或从下方播客挑一集试听。",
                "Importa un audio o prueba un episodio.",
            )
        } else {
            ui.text(
                "选一档播客免费试听，喜欢再加入练习组。",
                "Escucha un episodio gratis y añádelo a un grupo.",
            )
        };
        let import = Button::new("podcast-import")
            .label(if limited {
                ui.text("＋ 导入音频 ▾", "＋ Importar ▾")
            } else {
                ui.text("＋ 导入本地音频 ▾", "＋ Importar audio ▾")
            })
            .h(px(38.));
        let header =
            crate::discovery_layout::heading(title, subtitle, cx).child(self.selection_menu(
                if limited {
                    import.primary()
                } else {
                    import.outline()
                },
                vec![
                    (
                        ui.text("导入音频", "Importar audio").into(),
                        Action::Pick("audio".into()),
                        false,
                        false,
                    ),
                    (
                        ui.text("导入文件夹", "Importar carpeta").into(),
                        Action::Pick("audio-directory".into()),
                        false,
                        false,
                    ),
                    (
                        ui.text("管理音频", "Gestionar audio").into(),
                        Action::Page("library".into()),
                        false,
                        false,
                    ),
                ],
                Some(170.),
                cx,
            ));
        let mut filters = div().flex().flex_wrap().gap_1().items_center();
        for (i, (cat, label)) in [
            (Category::All, ui.text("推荐", "Selección")),
            (Category::Learning, ui.text("短时精听", "Breves")),
            (Category::Daily, ui.text("日常口语", "Conversación")),
            (Category::Toefl, ui.text("托福 / 学术", "TOEFL")),
        ]
        .into_iter()
        .enumerate()
        {
            let b = self
                .button(
                    format!("podcast-filter-{i}"),
                    label,
                    Action::DiscoverCategory(cat),
                    cx,
                )
                .rounded_full()
                .px_3()
                .h(px(32.));
            filters = filters.child(if !search && cat == d.category {
                b.primary()
            } else {
                b.ghost()
            });
        }
        let tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(filters)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .w(px(330.))
                    .max_w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.inputs[InputKey::AudioDiscoverSearch])),
                    )
                    .child(
                        self.button(
                            "podcast-find",
                            ui.text("搜索", "Buscar"),
                            Action::DiscoverSearch,
                            cx,
                        )
                        .outline(),
                    )
                    .when(search || d.error.is_some(), |r| {
                        r.child(
                            self.button("podcast-clear", "×", Action::DiscoverClearSearch, cx)
                                .ghost(),
                        )
                    }),
            );
        let mut page = div().flex().flex_col().gap_5().child(header).child(tools);
        if let Some(label) = &d.loading_label {
            page = page.child(div().text_color(cx.theme().primary).child(label.clone()));
        }
        if let Some(error) = &d.error {
            page = page.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if shows.is_empty() {
            return page.child(ui.text(
                "没有找到播客，换个关键词或粘贴 RSS 链接试试。",
                "Sin resultados. Prueba otra búsqueda o pega un enlace RSS.",
            ));
        }
        let (mut grid, tile) = crate::discovery_layout::grid(w);
        for (i, show) in shows.iter().enumerate() {
            grid = grid.child(self.podcast_tile(show, i, tile, cx));
        }
        page = page.child(grid);
        if expandable {
            let expanded = d.home_expanded;
            let count = if expanded {
                format!(
                    "{} {total} {}",
                    ui.text("共", "Total"),
                    ui.text("档播客", "pódcasts")
                )
            } else {
                format!(
                    "{} {} {}",
                    ui.text("还有", "Otros"),
                    total - shows.len(),
                    ui.text("档播客", "pódcasts")
                )
            };
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(count)
                    .child(
                        Button::new("podcast-expand")
                            .ghost()
                            .label(if expanded {
                                ui.text("收起 ↑", "Menos ↑")
                            } else {
                                ui.text("查看全部 →", "Ver todos →")
                            })
                            .text_color(cx.theme().primary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.audio.discover.home_expanded =
                                    !this.audio.discover.home_expanded;
                                cx.notify();
                            })),
                    ),
            );
        }
        page
    }

    fn podcast_tile(
        &self,
        show: &PodcastShow,
        i: usize,
        width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (_, bg, ink) = PICKS[if rank(show) < PICKS.len() {
            rank(show)
        } else {
            i % PICKS.len()
        }];
        let color: Hsla = rgb(ink).into();
        let height = (width * 0.59).min(166.);
        let url = show.feed_url.clone();
        let cover = self.audio.discover.covers.get(&url).cloned().flatten();
        let info = [show.level.as_str(), show.typical_duration.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let info = if info.is_empty() {
            show.author.clone()
        } else {
            info
        };
        let tag = match show.category {
            Category::Learning => "ENGLISH",
            Category::Daily => "EVERYDAY",
            Category::Toefl => "ACADEMIC",
            Category::All => "PODCAST",
        };
        let mut wave = div()
            .absolute()
            .bottom_3()
            .right_3()
            .flex()
            .items_center()
            .gap(px(3.));
        for h in [6., 12., 22., 11., 18., 30., 16., 8., 15., 6.] {
            wave = wave.child(
                div()
                    .w(px(3.))
                    .h(px(h))
                    .rounded_full()
                    .bg(color.opacity(0.35)),
            );
        }
        let art = div()
            .relative()
            .overflow_hidden()
            .rounded_xl()
            .w_full()
            .h(px(height))
            .bg(rgb(bg))
            .text_color(color)
            .child(
                div()
                    .absolute()
                    .bottom(px(-65.))
                    .right(px(-30.))
                    .size(px(158.))
                    .rounded_full()
                    .bg(color.opacity(0.09)),
            )
            .child(wave)
            .child(
                div()
                    .absolute()
                    .top_3()
                    .left_4()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tag),
            )
            .child(
                div()
                    .absolute()
                    .top(px(34.))
                    .left_4()
                    .right_3()
                    .h(px(76.))
                    .overflow_hidden()
                    .text_size(px(21.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::BOLD)
                    .child(show.title.clone()),
            );
        div()
            .id(("podcast-show", i))
            .w(px(width))
            .flex()
            .flex_col()
            .gap_1()
            .cursor_pointer()
            .hover(|style| style.text_color(cx.theme().primary))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.handle(Action::DiscoverOpenFeed(url.clone()), window, cx);
            }))
            .child(art)
            .child(
                div()
                    .mt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(cover, |r, image| {
                        r.child(
                            img(image)
                                .size(px(34.))
                                .rounded_md()
                                .flex_shrink_0()
                                .object_fit(ObjectFit::Cover),
                        )
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(show.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(info),
                            ),
                    ),
            )
    }
}
