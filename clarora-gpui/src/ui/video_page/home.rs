use super::*;
use clarora_gpui::video_discover::{Category, SubtitleSupport, curated_channels};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HomeFilter {
    #[default]
    Recommended,
    Domestic,
    English,
    Science,
    Bilingual,
}

struct LocalPick {
    title: &'static str,
    topic: &'static str,
    url: &'static str,
    category: Option<Category>,
}
const LOCAL: [LocalPick; 4] = [
    LocalPick {
        title: "6 Minute English",
        topic: "BBC 六分钟英语",
        url: "https://www.bilibili.com/video/BV1sbhdzfEqf/",
        category: Some(Category::Learning),
    },
    LocalPick {
        title: "TED Talks",
        topic: "学习一门新语言的诀窍",
        url: "https://www.bilibili.com/video/BV1QK411p7pR/",
        category: Some(Category::Learning),
    },
    LocalPick {
        title: "Science 101",
        topic: "国家地理 · 科普系列",
        url: "https://www.bilibili.com/video/BV1g4411V79x/",
        category: Some(Category::Toefl),
    },
    LocalPick {
        title: "China Daily",
        topic: "中国日报 · 英语新闻",
        url: "https://www.chinadaily.com.cn/video",
        category: None,
    },
];

impl AppView {
    pub(crate) fn has_video_study(&self) -> bool {
        self.video.path.is_some()
            || !self.video.cues.is_empty()
            || self.video.series.is_some()
            || self.video_preview_active()
    }

    pub(crate) fn video_section(&self) -> app_state::VideoSection {
        use app_state::VideoSection::*;
        if self.video.fullscreen || self.video_preview_active() {
            return Study;
        }
        match self.video.section {
            Study if !self.has_video_study() => Discover,
            section => section,
        }
    }

    pub(crate) fn video_home_visible(&self) -> bool {
        self.video_section() == app_state::VideoSection::Discover
    }

    pub(crate) fn video_navigation(&self, cx: &Context<Self>) -> Div {
        use app_state::VideoSection::*;
        let ui = self.ui_lang;
        let mut row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .rounded_lg()
            .p_1()
            .bg(cx.theme().muted);
        for (section, tab, label) in [
            (Study, 0, ui.text("学习中", "Estudiar")),
            (Library, 3, ui.text("我的视频", "Mis vídeos")),
            (Discover, 4, ui.text("发现视频", "Explorar")),
        ] {
            let btn = self
                .button(
                    format!("video-nav-{tab}"),
                    label,
                    Action::VideoPanel(tab),
                    cx,
                )
                .h(px(30.))
                .px_3()
                .disabled(section == Study && !self.has_video_study());
            row = row.child(if section == self.video_section() {
                btn.primary()
            } else {
                btn.ghost()
            });
        }
        row
    }

    pub(crate) fn video_home_domestic_search(&self) -> bool {
        let d = &self.video.discover;
        self.video_home_visible()
            && d.home_filter == HomeFilter::Domestic
            && d.active_channel.is_none()
            && d.search_results.is_none()
            && d.loading_label.is_none()
            && d.error.is_none()
    }

    pub(super) fn video_home(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let d = &self.video.discover;
        let ui = self.ui_lang;
        let w = (self.video_available_width(window) - 32.).clamp(240., 960.);
        if d.active_channel.is_some()
            || d.search_results.is_some()
            || d.loading_label.is_some()
            || d.error.is_some()
        {
            return div()
                .flex()
                .flex_col()
                .size_full()
                .min_h_0()
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w(px(w))
                        .max_w_full()
                        .h_full()
                        .min_h_0()
                        .when(
                            d.active_channel.is_none() && d.search_results.is_none(),
                            |r| {
                                r.child(self.discover_back_button(
                                    "video-home-back",
                                    ui.text("← 返回视频推荐", "← Volver"),
                                    Action::VideoDiscoverClearSearch,
                                    cx,
                                ))
                            },
                        )
                        .when_some(d.active_channel.as_ref(), |v, feed| {
                            v.child(self.video_channel_header(feed, cx))
                        })
                        .child(self.video_discover_panel(w < 620., cx)),
                )
                .into_any_element();
        }
        let group = !self.video.group.is_empty() && self.video.group != video_library::UNGROUPED;
        let limited = group && self.video.collection.group_count(&self.video.group) == 0;
        let title = if limited {
            format!(
                "{} {}",
                ui.text("把第一段视频加入", "Añade un vídeo a"),
                self.video.group
            )
        } else {
            ui.text("今天想看点什么？", "¿Qué quieres ver hoy?").into()
        };
        let subtitle = ui.text(
            "从 B 站导入视频，或选择海外频道在线试看。",
            "Importa desde Bilibili o prueba un canal internacional.",
        );
        let import = self
            .button(
                "video-home-import",
                ui.text("＋ 导入视频", "＋ Importar vídeo"),
                Action::VideoImport,
                cx,
            )
            .h(px(38.))
            .disabled(self.tasks.foreground.is_running());
        let header = discovery_layout::heading(title, subtitle, cx).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .when(
                    !self.video.collection.groups.is_empty()
                        || !self.video.collection.items.is_empty(),
                    |r| r.child(self.video_group_header_menu(cx)),
                )
                .child(if limited {
                    import.primary()
                } else {
                    import.outline()
                }),
        );
        let mut page = div()
            .flex()
            .flex_col()
            .gap_5()
            .w(px(w))
            .max_w_full()
            .child(header);
        let mut filters = div().flex().items_center().flex_wrap().gap_1();
        for (i, (filter, label)) in [
            (HomeFilter::Recommended, "推荐"),
            (HomeFilter::Domestic, "国内站点"),
            (HomeFilter::English, "英语口语"),
            (HomeFilter::Science, "托福 / 科普"),
            (HomeFilter::Bilingual, "官方双语"),
        ]
        .into_iter()
        .enumerate()
        {
            let b = Button::new(("video-filter", i))
                .label(label)
                .rounded_full()
                .px_3()
                .h(px(32.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.video.discover.home_filter = filter;
                    this.video.discover.home_expanded = false;
                    cx.notify();
                }));
            filters = filters.child(if filter == d.home_filter {
                b.primary()
            } else {
                b.ghost()
            });
        }
        page = page.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(filters)
                .child(
                    div()
                        .w(px(290.))
                        .max_w_full()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.inputs[InputKey::VideoDiscoverSearch])),
                        )
                        .child(
                            self.button(
                                "video-home-find",
                                if self.video_home_domestic_search() {
                                    ui.text("搜 B 站 ↗", "Bilibili ↗")
                                } else {
                                    ui.text("搜 YouTube", "YouTube")
                                },
                                Action::VideoDiscoverSearch,
                                cx,
                            )
                            .outline(),
                        ),
                ),
        );
        let (mut grid, tile) = discovery_layout::grid(w);
        let filter = d.home_filter;
        let cat = match filter {
            HomeFilter::English => Category::Learning,
            HomeFilter::Science => Category::Toefl,
            _ => Category::All,
        };
        let mut count = 0;
        for (i, pick) in LOCAL.iter().enumerate() {
            if filter == HomeFilter::Bilingual
                || (cat != Category::All && pick.category != Some(cat))
            {
                continue;
            }
            let url = pick.url;
            let bili = pick.category.is_some();
            let name = pick.topic;
            let show = cx.listener(move |this, _, _, cx| {
                this.open_domestic_channel(url, name);
                cx.notify();
            });
            let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| cx.open_url(url);
            let art = video_art(
                tile,
                i,
                if bili { "B 站" } else { "中国日报" },
                pick.title,
                cx,
            );
            grid = grid.child(
                div()
                    .w(px(tile))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .id(("domestic-video", i))
                            .cursor_pointer()
                            .on_click(show)
                            .child(art),
                    )
                    .child(
                        div()
                            .mt_1()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(pick.topic),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new(("open-video-web", i))
                                    .label("浏览器观看 ↗")
                                    .ghost()
                                    .small()
                                    .on_click(open),
                            )
                            .child(
                                Button::new(("domestic-episodes", i))
                                    .small()
                                    .outline()
                                    .label(if bili { "查看选集" } else { "最新视频" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_domestic_channel(url, name);
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
            count += 1;
        }
        let mut channels = curated_channels(cat);
        if filter == HomeFilter::Domestic {
            channels.clear();
        }
        if filter == HomeFilter::Bilingual {
            channels.retain(|v| v.subtitles == SubtitleSupport::Bilingual);
        }
        let preferred = [
            "TED-Ed",
            "BBC Learning English",
            "Kurzgesagt – In a Nutshell",
            "English with Lucy",
        ];
        channels.sort_by_key(|v| {
            preferred
                .iter()
                .position(|&n| n == v.title)
                .unwrap_or(preferred.len())
        });
        let total = count + channels.len();
        let limit = if limited { 4 } else { 8 };
        let expandable = filter == HomeFilter::Recommended && total > limit;
        if expandable && !d.home_expanded {
            channels.truncate(limit.saturating_sub(count));
        }
        for (i, channel) in channels.into_iter().enumerate() {
            let art = video_art(tile, count + i, "YouTube", &channel.title, cx);
            let info = format!("{} · {}", channel.level, channel.subtitles.channel_label());
            grid = grid.child(
                div()
                    .id(("international-channel", i))
                    .cursor_pointer()
                    .w(px(tile))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .hover(|s| s.text_color(cx.theme().primary))
                    .child(art)
                    .child(
                        div()
                            .mt_1()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(channel.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(info),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle(
                            Action::VideoDiscoverOpenChannel(channel.clone()),
                            window,
                            cx,
                        );
                    })),
            );
        }
        page = page.child(grid);
        if expandable {
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("共 {total} 个视频来源"))
                    .child(
                        Button::new("video-home-all")
                            .ghost()
                            .text_color(cx.theme().primary)
                            .label(if d.home_expanded {
                                "收起 ↑"
                            } else {
                                "查看全部频道 →"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.video.discover.home_expanded =
                                    !this.video.discover.home_expanded;
                                cx.notify();
                            })),
                    ),
            );
        }
        div()
            .id("video-home")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .bg(cx.theme().background)
            .child(
                div()
                    .flex()
                    .justify_center()
                    .w_full()
                    .px_3()
                    .py_8()
                    .child(page),
            )
            .into_any_element()
    }
}

fn video_art(
    width: f32,
    i: usize,
    source: &'static str,
    title: &str,
    cx: &Context<AppView>,
) -> Div {
    let palette = [
        (0x204b60, 0xc2f5fa),
        (0xffdfd3, 0xa52d29),
        (0xdcecc4, 0x23503e),
        (0xdbe6ff, 0x284980),
        (0x732639, 0xffded7),
        (0xffdeaa, 0x773817),
        (0xddd9fc, 0x49397d),
        (0x125b51, 0xecf5bf),
    ];
    let (bg, fg) = palette[i % palette.len()];
    let ink: Hsla = rgb(fg).into();
    let primary = cx.theme().primary;
    div()
        .relative()
        .w_full()
        .h(px(width * 9. / 16.))
        .rounded_xl()
        .overflow_hidden()
        .bg(rgb(bg))
        .text_color(ink)
        .border_2()
        .border_color(gpui::transparent_black())
        .hover(move |s| s.border_color(primary))
        .child(
            div()
                .absolute()
                .right(px(-36.))
                .bottom(px(-57.))
                .size(px(154.))
                .rounded_full()
                .bg(ink.opacity(0.10)),
        )
        .child(
            div()
                .absolute()
                .left_4()
                .top_3()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(source),
        )
        .child(
            div()
                .absolute()
                .left_4()
                .right_4()
                .top(px(35.))
                .text_size(px(20.))
                .line_height(px(23.))
                .font_weight(FontWeight::BOLD)
                .child(title.split(" – ").next().unwrap_or(title).to_owned()),
        )
        .child(
            div()
                .absolute()
                .bottom_2()
                .right_3()
                .rounded_full()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .bg(ink.opacity(0.14))
                .text_sm()
                .child("▶"),
        )
}
