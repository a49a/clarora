//! Native audio-library workspace. Selection does not touch player state.
use super::*;
impl AppView {
    pub(super) fn audio_library_view(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let width = (f32::from(window.viewport_size().width)
            - if self.navigation_open { 224. } else { 0. }
            - if self.assistant_embedded {
                self.assistant_width
            } else {
                0.
            }
            - 64.)
            .max(260.);
        let empty_library = self.audio.practices.is_empty();
        let group_rail = width >= 1000. && !empty_library;
        let group_name = self
            .audio
            .practices
            .iter()
            .find(|r| text(r, "id") == self.audio.practice_id)
            .map(|r| text(r, "name"))
            .unwrap_or_else(|| "还没有练习组".into());
        let busy = self.tasks.foreground.is_running();
        let hidden_sources = self
            .audio
            .audios
            .iter()
            .filter(|r| {
                text(r, "practice_id") == self.audio.practice_id
                    && self.audio.library.merges.hidden(&text(r, "id"))
            })
            .count();
        let group_total = self
            .audio
            .audios
            .iter()
            .filter(|r| text(r, "practice_id") == self.audio.practice_id)
            .count();
        let group_starred = self.audio.audios.iter().any(|r| {
            text(r, "practice_id") == self.audio.practice_id
                && self.audio.library.starred.contains(&text(r, "id"))
        });
        let attached = self
            .audio
            .audios
            .iter()
            .filter(|r| {
                text(r, "practice_id") == self.audio.practice_id
                    && self.audio.library.subtitle_ids.contains(&text(r, "id"))
            })
            .count();
        let mut root = div()
            .relative()
            .h_full()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .min_h_0();
        let group_query = self
            .value(crate::InputKey::LibraryGroups, cx)
            .trim()
            .to_lowercase();
        let group_options = self
            .audio
            .practices
            .iter()
            .filter(|r| text(r, "name").to_lowercase().contains(&group_query))
            .map(|r| {
                (
                    format!(
                        "{} · {} 条",
                        text(r, "name"),
                        self.audio
                            .audios
                            .iter()
                            .filter(|a| text(a, "practice_id") == text(r, "id"))
                            .count()
                    ),
                    Action::Practice(text(r, "id")),
                    text(r, "id") == self.audio.practice_id,
                    false,
                )
            })
            .collect();
        let mut toolbar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border);
        if !group_rail {
            toolbar = toolbar
                .when(
                    self.audio.practices.len() > 5 || !group_query.is_empty(),
                    |v| {
                        v.child(
                            div()
                                .w(px(140.))
                                .child(Input::new(&self.inputs[InputKey::LibraryGroups])),
                        )
                    },
                )
                .child(self.player_menu(
                    "library-group-menu",
                    format!("{} ▾", group_name.chars().take(24).collect::<String>()),
                    group_options,
                    cx,
                ));
        }
        let group_missing = self.audio.practice_id.is_empty();
        let batch_disabled = busy
            || self.tasks.audio_subtitles.lane.is_running()
            || group_missing
            || group_total <= hidden_sources;
        let scanning_short_merge = self
            .audio
            .short_merge_scan
            .as_ref()
            .is_some_and(|scan| scan.group == self.audio.practice_id);
        let short_merge_disabled = busy
            || scanning_short_merge
            || group_missing
            || group_total.saturating_sub(hidden_sources) < 2;
        toolbar = toolbar
            .child(div().flex_1())
            .child(
                self.button(
                    "library-short-merge",
                    if scanning_short_merge {
                        self.ui_lang.text("扫描短音频…", "Buscando cortos…")
                    } else {
                        self.ui_lang.text("合并短音频", "Combinar cortos")
                    },
                    Action::ScanShortAudioMerge,
                    cx,
                )
                .outline()
                .disabled(short_merge_disabled),
            )
            .child(self.button_menu(
                "library-group-actions",
                "组设置 ▾".into(),
                vec![
                    (
                        "整组生成英文字幕".into(),
                        Action::AudioGroupSubtitles(clarora_gpui::audio_batch::Mode::English),
                        false,
                        batch_disabled,
                    ),
                    (
                        "整组补充译文".into(),
                        Action::AudioGroupSubtitles(clarora_gpui::audio_batch::Mode::Chinese),
                        false,
                        batch_disabled,
                    ),
                    (
                        "检查短音频合并（≤10秒）".into(),
                        Action::ScanShortAudioMerge,
                        false,
                        short_merge_disabled,
                    ),
                    (
                        "新建组".into(),
                        Action::LibraryTool("group-new".into()),
                        false,
                        busy,
                    ),
                    (
                        "重命名或删除组".into(),
                        Action::LibraryTool("group-rename".into()),
                        false,
                        busy || group_missing,
                    ),
                    (
                        "复习星标".into(),
                        Action::LibraryStudyStarred,
                        false,
                        busy || !group_starred,
                    ),
                ],
                cx,
            ))
            .child(
                Button::new("library-add")
                    .label("＋ 添加音频 ▾")
                    .small()
                    .primary()
                    .disabled(busy)
                    .dropdown_menu_with_anchor(Anchor::BottomRight, {
                        let owner = cx.entity().downgrade();
                        let focus = self.focus.clone();
                        move |menu, _, _| {
                            menu.action_context(focus.clone())
                                .item(PopupMenuItem::label("本地导入"))
                                .item(
                                    crate::audio_player_ui::card_menu_action_item(
                                        owner.clone(),
                                        "导入音频文件…",
                                        if group_missing {
                                            Action::LibraryTool("group-new".into())
                                        } else {
                                            Action::Pick("audio".into())
                                        },
                                        false,
                                    )
                                    .disabled(busy),
                                )
                                .item(
                                    crate::audio_player_ui::card_menu_action_item(
                                        owner.clone(),
                                        "导入文件夹",
                                        Action::Pick("audio-directory".into()),
                                        false,
                                    )
                                    .disabled(busy),
                                )
                                .separator()
                                .item(PopupMenuItem::label("在线与生成"))
                                .item(
                                    crate::audio_player_ui::card_menu_action_item(
                                        owner.clone(),
                                        "发现公开英语音频",
                                        Action::AudioDiscoverOpen,
                                        false,
                                    )
                                    .disabled(busy),
                                )
                                .item(
                                    crate::audio_player_ui::card_menu_action_item(
                                        owner.clone(),
                                        "文字转音频",
                                        Action::LibraryTool("tts".into()),
                                        false,
                                    )
                                    .disabled(group_missing),
                                )
                        }
                    }),
            );
        root = root
            .bg(cx.theme().background)
            .when(!empty_library, |v| v.child(toolbar));
        let mut board = div().flex().flex_1().min_h_0().min_w_0();
        if group_rail {
            let group_query = self
                .value(crate::InputKey::LibraryGroups, cx)
                .trim()
                .to_lowercase();
            let mut groups = div()
                .id("library-group-list")
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_1();
            for row in self
                .audio
                .practices
                .iter()
                .filter(|r| text(r, "name").to_lowercase().contains(&group_query))
            {
                let key = text(row, "id");
                let count = self
                    .audio
                    .audios
                    .iter()
                    .filter(|a| text(a, "practice_id") == key)
                    .count();
                groups = groups.child(
                    div()
                        .id(SharedString::from(format!("library-group-{key}")))
                        .px_3()
                        .py_3()
                        .rounded_lg()
                        .bg(if key == self.audio.practice_id {
                            cx.theme().accent
                        } else {
                            cx.theme().background
                        })
                        .cursor_pointer()
                        .hover(|v| v.bg(cx.theme().accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle(Action::Practice(key.clone()), window, cx)
                        }))
                        .child(div().text_sm().truncate().child(text(row, "name")))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{count} 条音频")),
                        ),
                );
            }
            if !self
                .audio
                .practices
                .iter()
                .any(|r| text(r, "name").to_lowercase().contains(&group_query))
            {
                groups = groups.child(div().p_3().text_sm().child("没有匹配的练习组"));
            }
            board = board.child(
                panel(cx)
                    .w(px(180.))
                    .flex_shrink_0()
                    .p_3()
                    .min_h_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("练习组 · {}", self.audio.practices.len())),
                    )
                    .child(Input::new(&self.inputs[crate::InputKey::LibraryGroups]))
                    .child(groups),
            );
        }
        let query = self.value(crate::InputKey::LibrarySearch, cx);
        let visible =
            self.audio
                .library
                .visible(&self.audio.audios, &self.audio.practice_id, &query);
        let mut list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden();
        let mut list_head=div().flex_none().px_4().py_3().flex().flex_col().gap_2().border_b_1().border_color(cx.theme().border)
            .when(hidden_sources>0,|v|v.child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("学习时使用合并版本；已隐藏 {hidden_sources} 条原音频，原文件和字幕均保留。"))));
        let mut filters = div().flex().gap_1().items_center().flex_wrap();
        for (i, label) in [(0, "全部"), (1, "附字幕"), (2, "待配字幕"), (3, "★ 星标")]
        {
            filters = filters.child(
                self.button(
                    SharedString::from(format!("library-filter-{i}")),
                    label,
                    Action::LibraryFilter(i),
                    cx,
                )
                .ghost()
                .h(px(32.))
                .selected(self.audio.library.filter == i),
            );
        }
        filters = filters
            .when(hidden_sources > 0 || self.audio.library.show_sources, |v| {
                v.child(
                    self.button(
                        "library-show-sources",
                        if self.audio.library.show_sources {
                            "隐藏原音频"
                        } else {
                            "显示原音频"
                        },
                        Action::LibraryShowSources,
                        cx,
                    )
                    .outline()
                    .selected(self.audio.library.show_sources)
                    .disabled(busy),
                )
            })
            .child(
                self.player_menu(
                    "library-sort",
                    ["最近添加", "名称 A–Z", "最早添加"][self.audio.library.sort.min(2) as usize]
                        .into(),
                    [(0, "最近添加"), (1, "名称 A–Z"), (2, "最早添加")]
                        .into_iter()
                        .map(|(i, s)| {
                            (
                                s.into(),
                                Action::LibrarySort(i),
                                self.audio.library.sort == i,
                                false,
                            )
                        })
                        .collect(),
                    cx,
                ),
            )
            .child(
                self.button(
                    "library-batch",
                    if self.audio.library.batch {
                        "退出多选"
                    } else {
                        "多选"
                    },
                    Action::LibraryBatch,
                    cx,
                )
                .selected(self.audio.library.batch)
                .disabled(busy || group_total == 0),
            );
        if !query.trim().is_empty() || self.audio.library.filter != 0 {
            filters =
                filters.child(self.button("library-reset", "重置筛选", Action::LibraryReset, cx));
        }
        list_head = list_head.child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .items_center()
                .child(filters)
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{group_total} 条音频 · {attached} 条附字幕")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.))
                        .child(Input::new(&self.inputs[InputKey::LibrarySearch])),
                ),
        );
        if self.audio.library.batch {
            let ids = audio_library::scoped_ids(
                &self.audio.audios,
                &self.audio.practice_id,
                &self.audio.checked,
            );
            list_head = list_head.child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(div().text_xs().child(format!("已选 {} 条", ids.len())))
                    .child(
                        self.button(
                            "library-select-all",
                            "全选 / 取消当前结果",
                            Action::LibrarySelectAll,
                            cx,
                        )
                        .disabled(busy || visible.is_empty()),
                    )
                    .child(
                        self.button(
                            "library-move",
                            "移动到…",
                            Action::LibraryTool("move".into()),
                            cx,
                        )
                        .disabled(busy || ids.is_empty()),
                    )
                    .child(
                        self.button("library-merge", "合并所选音频", Action::MergeAudios, cx)
                            .outline()
                            .tooltip(
                                "按当前列表排序合并，字幕同步衔接；原音频保留，学习时使用合并版本",
                            )
                            .disabled(busy || ids.len() < 2),
                    )
                    .child(
                        self.button(
                            "library-delete-batch",
                            "移除",
                            Action::LibraryDelete(ids.clone()),
                            cx,
                        )
                        .disabled(busy || ids.is_empty()),
                    ),
            );
            list_head = list_head.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("合并按当前列表排序进行；原音频和字幕保留，学习时自动隐藏原条目。"),
            );
        }
        if let Some(suggestion) =
            self.audio.library.short_merge.as_ref().filter(|s| {
                s.group == self.audio.practice_id && !s.dismissed && s.short_count() >= 2
            })
        {
            let count = suggestion.short_count();
            let total_seconds = suggestion.short_duration();
            list_head = list_head.child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(cx.theme().primary.opacity(0.08))
                    .border_1()
                    .border_color(cx.theme().primary.opacity(0.28))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(format!(
                                "发现 {count} 条短音频（≤ 10 秒，共 {}），可合并为 1 条精听音频（原音频保留）",
                                format_short_duration(total_seconds)
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                self.button(
                                    "library-short-merge-review",
                                    "核对合并",
                                    Action::LibraryTool("merge-suggest".into()),
                                    cx,
                                )
                                .primary()
                                .disabled(busy),
                            )
                            .child(
                                self.button(
                                    "library-short-merge-dismiss",
                                    "暂不合并",
                                    Action::DismissShortAudioMerge,
                                    cx,
                                )
                                .ghost(),
                            ),
                    ),
            );
        }
        list = list.when(group_total > 0, |v| v.child(list_head));
        let mut rows = div()
            .id("library-audio-list")
            .track_scroll(&self.audio.library_scroll)
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        for (index, row) in visible.iter().enumerate() {
            let key = text(row, "id");
            let selected = key == self.audio.library.selected;
            let subtitle = self.audio.library.subtitle_ids.contains(&key);
            let starred = self.audio.library.starred.contains(&key);
            let missing = !self.data.available_audio.contains(&text(row, "audio_uri"));
            let click_key = key.clone();
            let rename_key = key.clone();
            let mut item = div()
                .id(SharedString::from(format!("library-row-{key}")))
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .min_w_0()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(if selected {
                    cx.theme().accent
                } else {
                    cx.theme().background
                })
                .cursor_pointer()
                .hover(|v| v.bg(cx.theme().accent))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.handle(
                        Action::LibrarySelect {
                            id: click_key.clone(),
                            reveal: true,
                        },
                        window,
                        cx,
                    )
                }));
            item = item.child(
                self.button(
                    SharedString::from(format!("library-star-{key}")),
                    if starred { "★" } else { "☆" },
                    Action::LibraryStar(key.clone()),
                    cx,
                )
                .small()
                .ghost()
                .selected(starred)
                .disabled(busy)
                .tooltip(if starred {
                    "取消星标"
                } else {
                    "加星标，之后可按星标重点复习"
                }),
            );
            if self.audio.library.batch {
                item = item.child(
                    self.button(
                        SharedString::from(format!("library-check-{key}")),
                        if self.audio.checked.contains(&key) {
                            "☑"
                        } else {
                            "□"
                        },
                        Action::CheckAudio(key.clone()),
                        cx,
                    )
                    .disabled(busy),
                );
            } else {
                item = item.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{:02}", index + 1)),
                );
            }
            let name = if self
                .audio
                .library
                .renaming
                .as_ref()
                .is_some_and(|target| target.id == key)
            {
                div()
                    .id(SharedString::from(format!("library-inline-rename-{key}")))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .capture_action(cx.listener(
                        |this, _: &gpui_component::input::Escape, window, cx| {
                            let composing = this.inputs[crate::InputKey::LibraryAudioName].update(
                                cx,
                                |state, cx| {
                                    let composing = state.marked_text_range(window, cx).is_some();
                                    if composing {
                                        state.unmark_text(window, cx);
                                        cx.notify();
                                    }
                                    composing
                                },
                            );
                            if !composing {
                                this.handle(Action::LibraryCancelRename, window, cx);
                            }
                            cx.stop_propagation();
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.inputs[crate::InputKey::LibraryAudioName])
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                self.button(
                                    "library-inline-save",
                                    "保存",
                                    Action::LibraryCommitRename,
                                    cx,
                                )
                                .small()
                                .disabled(busy),
                            )
                            .child(
                                self.button(
                                    "library-inline-cancel",
                                    "取消",
                                    Action::LibraryCancelRename,
                                    cx,
                                )
                                .small(),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Enter 保存 · Esc 取消"),
                    )
                    .into_any_element()
            } else {
                div()
                    .id(SharedString::from(format!("library-name-{key}")))
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if !event.standard_click() {
                            return;
                        }
                        let action = match event.click_count() {
                            1 => Action::LibrarySelect {
                                id: rename_key.clone(),
                                reveal: false,
                            },
                            2 => Action::LibraryRenameAudio(rename_key.clone()),
                            _ => return,
                        };
                        // Keep the first click's target in place in a narrow window.
                        cx.stop_propagation();
                        this.handle(action, window, cx);
                    }))
                    .child(text(row, "name"))
                    .into_any_element()
            };
            rows = rows.child(
                item.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(name)
                        .when(self.audio.library.merges.source_count(&key) > 0, |v| {
                            v.child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().primary)
                                    .child(format!(
                                        "合并学习版 · {} 条音频",
                                        self.audio.library.merges.source_count(&key)
                                    )),
                            )
                        })
                        .when(self.audio.library.merges.hidden(&key), |v| {
                            v.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("原音频 · 已包含在合并学习版中"),
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .text_color(if missing {
                                    cx.theme().danger
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(if missing {
                                    "音频文件缺失"
                                } else if subtitle {
                                    "附字幕"
                                } else {
                                    "待配字幕"
                                }),
                        ),
                )
                .when(!self.audio.library.batch && !missing, |item| {
                    let id = key.clone();
                    item.child(
                        Button::new(SharedString::from(format!("library-study-{key}")))
                            .label("学习 ›")
                            .ghost()
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.handle(
                                    Action::LibrarySelect {
                                        id: id.clone(),
                                        reveal: false,
                                    },
                                    window,
                                    cx,
                                );
                                if this.audio.library.selected == id {
                                    this.handle(Action::LibraryStudy(false), window, cx);
                                }
                            })),
                    )
                }),
            );
        }
        if visible.is_empty() {
            if empty_library {
                rows = rows
                    .justify_center()
                    .items_center()
                    .gap_4()
                    .p_6()
                    .text_center()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("开始你的第一组精听"),
                    )
                    .child(div().text_color(cx.theme().muted_foreground).child(
                        "挑选精选托福、短精听或日常英语播客，试听后一键导入；也可导入本地音频。",
                    ))
                    .child(
                        self.button(
                            "library-first-discover",
                            "发现推荐英语音频",
                            Action::AudioDiscoverOpen,
                            cx,
                        )
                        .primary()
                        .h(px(42.))
                        .px_5()
                        .disabled(busy),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_2()
                            .child(
                                self.button(
                                    "library-first-group",
                                    "＋ 新建练习组",
                                    Action::LibraryTool("group-new".into()),
                                    cx,
                                )
                                .outline()
                                .disabled(busy),
                            )
                            .child(
                                self.button(
                                    "library-first-folder",
                                    "从文件夹导入",
                                    Action::Pick("audio-directory".into()),
                                    cx,
                                )
                                .ghost()
                                .disabled(busy),
                            ),
                    );
            } else {
                rows = rows.child(
                    div()
                        .p_6()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(div().text_lg().child(if self.audio.practice_id.is_empty() {
                            "先创建一个练习组"
                        } else if group_total == 0 {
                            "把想学的内容放进来"
                        } else {
                            "没有匹配的音频"
                        }))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(if group_total == 0 {
                                    "导入本地音频、从精选公开英语播客挑选单集，或把文字生成带字幕的语音。"
                                } else {
                                    "调整搜索词或字幕筛选条件。"
                                }),
                        )
                        .when(group_total == 0, |empty| {
                            empty.child(
                                div().flex().flex_wrap().gap_2().child(
                                    self.button(
                                        "library-empty-discover",
                                        "发现公开英语音频",
                                        Action::AudioDiscoverOpen,
                                        cx,
                                    )
                                    .outline()
                                    .disabled(busy),
                                ),
                            )
                        }),
                );
            }
        }
        list = list.child(rows);
        root.child(board.child(list))
            .when(!self.audio.library.tool.is_empty(), |root| {
                root.child(
                    div()
                        .id("library-details-overlay")
                        .absolute()
                        .inset_0()
                        .flex()
                        .justify_end()
                        .bg(cx.theme().foreground.opacity(0.13))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.handle(Action::LibraryTool(String::new()), window, cx);
                        }))
                        .child(
                            div()
                                .id("library-details-panel")
                                .occlude()
                                .w(px(405.))
                                .max_w_full()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_4()
                                .bg(cx.theme().background)
                                .border_l_1()
                                .border_color(cx.theme().border)
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(self.library_detail(cx)),
                        ),
                )
            })
            .into_any_element()
    }
    fn library_detail(&self, cx: &Context<Self>) -> Stateful<Div> {
        let busy = self.tasks.foreground.is_running();
        let mut detail = div()
            .id("library-detail")
            .flex()
            .flex_col()
            .gap_3()
            .min_w_0();
        let close = self.button(
            "library-tool-close",
            "返回音频列表",
            Action::LibraryTool(String::new()),
            cx,
        );
        match self.audio.library.tool.as_str() {
            "tts" => return detail.child(close).child(self.tts_panel(cx)),
            "merge-suggest" => {
                let Some(suggestion) = self
                    .audio
                    .library
                    .short_merge
                    .as_ref()
                    .filter(|s| s.group == self.audio.practice_id)
                else {
                    return detail.child(
                        panel(cx)
                            .child(div().text_lg().child("核对短音频合并"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("当前组没有待核对的短音频（≤ 10 秒至少需要 2 条）。"),
                            )
                            .child(close),
                    );
                };
                let selected_count = suggestion.selected_count();
                let total_count = suggestion.items.len();
                let short_count = suggestion.short_count();
                let selected_duration = suggestion.selected_duration();
                let mixed_subtitles = suggestion.has_mixed_subtitles();
                let can_confirm = !busy && (2..=500).contains(&selected_count);
                let mut card = panel(cx)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("核对音频合并（默认勾选 ≤ 10 秒短音频）"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "已选 {selected_count} / {total_count} 条（短音频 {short_count} 条）· 预计总长 {} · 组内长音频也已按顺序展示，可按需勾选合并；原音频和字幕全部保留。",
                                format_short_duration(selected_duration)
                            )),
                    )
                    .when(mixed_subtitles, |card| {
                        card.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child("提示：所选音频中部分缺少字幕，合并后需为合并版本重新生成字幕（原字幕保留）。"),
                        )
                    })
                    .when(selected_count > 500, |card| {
                        card.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child("单次最多合并 500 条，请取消勾选超出部分。"),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                self.button(
                                    "short-merge-select-all",
                                    "全选",
                                    Action::SelectAllShortAudioCandidates(true),
                                    cx,
                                )
                                .disabled(busy || selected_count == total_count.min(500)),
                            )
                            .child(
                                self.button(
                                    "short-merge-clear",
                                    "清空",
                                    Action::SelectAllShortAudioCandidates(false),
                                    cx,
                                )
                                .disabled(busy || selected_count == 0),
                            ),
                    );
                let mut items_list = div().flex().flex_col().gap_1().w_full().min_w_0();
                for (idx, item) in suggestion.items.iter().enumerate() {
                    let checked = suggestion.selected.contains(&item.id);
                    let id = item.id.clone();
                    items_list = items_list.child(
                        div()
                            .id(SharedString::from(format!("short-merge-item-{idx}")))
                            .w_full()
                            .min_w_0()
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(if checked {
                                cx.theme().primary.opacity(0.45)
                            } else {
                                cx.theme().border
                            })
                            .bg(if checked {
                                cx.theme().primary.opacity(0.06)
                            } else {
                                cx.theme().background
                            })
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.handle(
                                    Action::ToggleShortAudioCandidate(id.clone()),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .w(px(16.))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if checked {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if checked { "✓" } else { "○" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(item.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{:.1}s · {}",
                                        item.duration,
                                        if item.has_subtitle {
                                            "有字幕"
                                        } else {
                                            "无字幕"
                                        }
                                    )),
                            ),
                    );
                }
                card = card.child(items_list).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .pt_2()
                        .child(
                            self.button(
                                "short-merge-confirm",
                                format!("确认合并（{selected_count} 条）"),
                                Action::ConfirmShortAudioMerge,
                                cx,
                            )
                            .primary()
                            .disabled(!can_confirm),
                        )
                        .child(
                            self.button(
                                "short-merge-cancel",
                                "暂不合并",
                                Action::DismissShortAudioMerge,
                                cx,
                            )
                            .outline(),
                        )
                        .child(close),
                );
                return detail.child(card);
            }
            "merge-manage" => {
                let mut card = panel(cx).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("管理合并片段"),
                        )
                        .child(
                            self.button(
                                "merge-manage-close-top",
                                "关闭",
                                Action::CloseMergeManage,
                                cx,
                            )
                            .ghost(),
                        ),
                );
                let Some(manage) = self.audio.library.merge_manage.as_ref() else {
                    return detail.child(
                        card.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("正在读取合并音频的子片段与字幕预览…"),
                        ),
                    );
                };
                let total = manage.items.len();
                card = card
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(manage.target_name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "共 {total} 条 · 点 ▶ 试听；点「移出合并」或「彻底删除」后再点一次确认生效。"
                            )),
                    );
                let mut rows_list = div().flex().flex_col().gap_1p5().w_full().min_w_0();
                for (idx, item) in manage.items.iter().enumerate() {
                    let pending_remove = manage.is_pending(
                        &item.id,
                        clarora_gpui::audio_tools::MergeMemberDecision::RemoveFromMerge,
                    );
                    let pending_delete = manage.is_pending(
                        &item.id,
                        clarora_gpui::audio_tools::MergeMemberDecision::DeletePermanently,
                    );
                    let is_active = manage.active_source_id.as_deref() == Some(item.id.as_str());
                    let is_previewing = manage.previewing_id.as_deref() == Some(item.id.as_str());
                    let border_color = if pending_delete {
                        cx.theme().danger.opacity(0.65)
                    } else if pending_remove || is_active {
                        cx.theme().primary.opacity(0.55)
                    } else {
                        cx.theme().border
                    };
                    let bg_color = if pending_delete {
                        cx.theme().danger.opacity(0.06)
                    } else if pending_remove || is_active {
                        cx.theme().primary.opacity(0.06)
                    } else {
                        cx.theme().background
                    };
                    let id_preview = item.id.clone();
                    let id_remove = item.id.clone();
                    let id_delete = item.id.clone();
                    let id_cancel = item.id.clone();
                    let dur_label = if item.duration > 0. {
                        format!("{:.1}s", item.duration)
                    } else {
                        "—".to_string()
                    };
                    let preview_line = if !item.preview_text.is_empty() {
                        item.preview_text.clone()
                    } else if item.has_subtitle {
                        "（有字幕）".to_string()
                    } else {
                        "（无字幕）".to_string()
                    };
                    let action_row = if pending_remove {
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "merge-member-confirm-remove-{idx}"
                                )))
                                .xsmall()
                                .primary()
                                .label(if total <= 2 {
                                    "再次点击确认移出（将解散合并）"
                                } else {
                                    "再次点击确认移出"
                                })
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle(
                                        Action::SetMergeMemberDecision {
                                            id: id_remove.clone(),
                                            decision: clarora_gpui::audio_tools::MergeMemberDecision::RemoveFromMerge,
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "merge-member-cancel-{idx}"
                                )))
                                .xsmall()
                                .ghost()
                                .label("取消")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle(
                                        Action::SetMergeMemberDecision {
                                            id: id_cancel.clone(),
                                            decision: clarora_gpui::audio_tools::MergeMemberDecision::Keep,
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                            )
                    } else if pending_delete {
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "merge-member-confirm-delete-{idx}"
                                )))
                                .xsmall()
                                .danger()
                                .label(if total <= 2 {
                                    "再次点击确认彻底删除（将解散合并）"
                                } else {
                                    "再次点击确认彻底删除"
                                })
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle(
                                        Action::SetMergeMemberDecision {
                                            id: id_delete.clone(),
                                            decision: clarora_gpui::audio_tools::MergeMemberDecision::DeletePermanently,
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "merge-member-cancel-{idx}"
                                )))
                                .xsmall()
                                .ghost()
                                .label("取消")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle(
                                        Action::SetMergeMemberDecision {
                                            id: id_cancel.clone(),
                                            decision: clarora_gpui::audio_tools::MergeMemberDecision::Keep,
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                            )
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "merge-member-remove-{idx}"
                                )))
                                .xsmall()
                                .outline()
                                .label("移出合并")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle(
                                        Action::SetMergeMemberDecision {
                                            id: id_remove.clone(),
                                            decision: clarora_gpui::audio_tools::MergeMemberDecision::RemoveFromMerge,
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "merge-member-delete-{idx}"
                                )))
                                .xsmall()
                                .ghost()
                                .label("彻底删除")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.handle(
                                        Action::SetMergeMemberDecision {
                                            id: id_delete.clone(),
                                            decision: clarora_gpui::audio_tools::MergeMemberDecision::DeletePermanently,
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                            )
                    };
                    rows_list =
                        rows_list.child(
                            div()
                                .id(SharedString::from(format!("merge-member-row-{idx}")))
                                .w_full()
                                .min_w_0()
                                .p_2p5()
                                .rounded_md()
                                .border_1()
                                .border_color(border_color)
                                .bg(bg_color)
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w_0()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "merge-member-preview-{idx}"
                                            )))
                                            .xsmall()
                                            .when(is_previewing, |b| b.primary().label("⏹ 停止"))
                                            .when(!is_previewing, |b| b.outline().label("▶ 试听"))
                                            .disabled(
                                                busy || (!item.file_exists
                                                    && item.merged_start.is_none()),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.handle(
                                                    Action::PreviewMergeMember(id_preview.clone()),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(item.name.clone()),
                                        )
                                        .when(is_active, |row| {
                                            row.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_full()
                                                    .bg(cx.theme().primary.opacity(0.14))
                                                    .text_xs()
                                                    .text_color(cx.theme().primary)
                                                    .child("当前播放"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(dur_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(preview_line),
                                )
                                .child(action_row),
                        );
                }
                card = card.child(rows_list);
                return detail.child(card);
            }
            "group-new" | "group-rename" => {
                let title = match self.audio.library.tool.as_str() {
                    "group-new" => "新建练习组",
                    _ => "练习组设置",
                };
                return detail.child(
                    panel(cx)
                        .child(div().text_lg().child(title))
                        .child(self.field(crate::InputKey::LibraryName, "名称"))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    self.button(
                                        "library-save-name",
                                        "保存设置",
                                        Action::LibrarySaveName,
                                        cx,
                                    )
                                    .primary()
                                    .disabled(busy),
                                )
                                .when(self.audio.library.tool == "group-rename", |row| {
                                    row.child(
                                        self.button(
                                            "library-delete-group",
                                            "删除练习组",
                                            Action::LibraryDeleteGroup,
                                            cx,
                                        )
                                        .danger()
                                        .disabled(busy),
                                    )
                                })
                                .child(close),
                        ),
                );
            }
            "move" => {
                let count = audio_library::scoped_ids(
                    &self.audio.audios,
                    &self.audio.practice_id,
                    &self.audio.checked,
                )
                .len();
                let mut targets = panel(cx)
                    .child(div().text_lg().child(format!("将 {count} 条音频移动到")))
                    .child(close);
                for row in self
                    .audio
                    .practices
                    .iter()
                    .filter(|r| text(r, "id") != self.audio.practice_id)
                {
                    targets = targets.child(
                        self.button(
                            SharedString::from(format!("library-destination-{}", text(row, "id"))),
                            text(row, "name"),
                            Action::LibraryMove(text(row, "id")),
                            cx,
                        )
                        .disabled(busy || count == 0),
                    );
                }
                if self.audio.practices.len() < 2 {
                    targets = targets.child("先新建另一个练习组，再移动音频。");
                }
                return detail.child(targets);
            }
            _ => {}
        }
        if self.audio.library.tool == "detail" {
            detail = detail.child(close);
        }
        let Some(row) = self.audio.audios.iter().find(|r| {
            text(r, "id") == self.audio.library.selected
                && text(r, "practice_id") == self.audio.practice_id
        }) else {
            return detail.child(
                panel(cx)
                    .child(div().text_lg().child("选择一条音频"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("单击列表查看详情，再开始学习。"),
                    ),
            );
        };
        let key = text(row, "id");
        let starred = self.audio.library.starred.contains(&key);
        let missing = !self.data.available_audio.contains(&text(row, "audio_uri"));
        let mut card = panel(cx)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("所选音频"),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text(row, "name")),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "library-start",
                            "▶ 开始学习",
                            Action::LibraryStudy(false),
                            cx,
                        )
                        .primary()
                        .disabled(busy || missing),
                    )
                    .child(
                        self.button(
                            "library-star-audio",
                            if starred {
                                "★ 已星标"
                            } else {
                                "☆ 加星标"
                            },
                            Action::LibraryStar(key.clone()),
                            cx,
                        )
                        .outline()
                        .selected(starred)
                        .disabled(busy),
                    )
                    .when(self.audio.library.merges.source_count(&key) > 0, |row| {
                        let count = self.audio.library.merges.flatten_sources(&key).0.len();
                        row.child(
                            self.button(
                                "library-manage-merge",
                                format!("管理合并片段（{count} 条）"),
                                Action::OpenMergeManage(key.clone()),
                                cx,
                            )
                            .outline()
                            .disabled(busy),
                        )
                    }),
            )
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(
                if self.audio.library.subtitle_count > 0 {
                    format!("字幕 · {} 句", self.audio.library.subtitle_count)
                } else {
                    "字幕尚未就绪".into()
                },
            ))
            .child(
                self.button(
                    "library-captions",
                    if self.audio.library.subtitle_count > 0 {
                        "查看 / 管理字幕"
                    } else {
                        "生成 / 导入字幕"
                    },
                    Action::LibraryStudy(true),
                    cx,
                )
                .disabled(busy || missing),
            );
        if self.audio.library.subtitle_count == 0 {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("进入学习页的“字幕”菜单，可生成原文、导入字幕或添加中文翻译。"),
            );
        } else {
            for cue in &self.audio.library.preview {
                card = card.child(
                    div()
                        .text_sm()
                        .py_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(cue.text.clone()),
                );
            }
            if self.audio.library.subtitle_count > 5 {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("显示前 5 句，完整字幕见学习页。"),
                );
            }
        }
        card = card
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        self.button(
                            "library-rename-audio",
                            "重命名",
                            Action::LibraryRenameAudio(key.clone()),
                            cx,
                        )
                        .disabled(busy),
                    )
                    .child(
                        self.button(
                            "library-audio-management",
                            self.ui_lang.text("管理文件…", "Gestionar archivo…"),
                            Action::ManageLocalMedia(local_media_ui::ManageTarget::Audio {
                                group: self.audio.practice_id.clone(),
                                id: key,
                            }),
                            cx,
                        )
                        .disabled(busy),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("文件位置"),
            )
            .child(
                div()
                    .text_xs()
                    .overflow_hidden()
                    .child(text(row, "audio_uri")),
            );
        detail = detail.child(card);
        detail
    }

    pub(super) fn start_short_merge_scan(&mut self, group: &str, open_drawer: bool) {
        if group.is_empty() {
            return;
        }
        self.audio.short_merge_scan_seq = self.audio.short_merge_scan_seq.wrapping_add(1);
        let id = self.audio.short_merge_scan_seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let lib = self.lib.clone();
        let group_owned = group.to_string();
        let (tx, rx) = mpsc::channel();
        self.audio.short_merge_scan = Some(app_state::ShortMergeScan {
            id,
            group: group_owned.clone(),
            open_drawer,
            cancel,
            rx,
        });
        std::thread::spawn(move || {
            let result = clarora_gpui::audio_tools::scan_group_merge_candidates(
                &lib,
                &group_owned,
                clarora_gpui::audio_tools::SHORT_AUDIO_MAX_SECONDS,
                &worker_cancel,
            )
            .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
    }

    pub(super) fn poll_short_merge_scan(&mut self, _cx: &mut Context<Self>) -> bool {
        let result = match self
            .audio
            .short_merge_scan
            .as_ref()
            .map(|scan| scan.rx.try_recv())
        {
            Some(Ok(result)) => result,
            Some(Err(mpsc::TryRecvError::Empty)) | None => return false,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.audio.short_merge_scan = None;
                return false;
            }
        };
        let Some(scan) = self.audio.short_merge_scan.take() else {
            return false;
        };
        if scan.id != self.audio.short_merge_scan_seq || scan.group != self.audio.practice_id {
            return false;
        }
        match result {
            Ok(candidates) => {
                let short_count = candidates.iter().filter(|item| item.is_short).count();
                if candidates.len() >= 2 && (scan.open_drawer || short_count >= 2) {
                    self.audio.library.short_merge = Some(
                        audio_library::ShortMergeSuggestion::new(scan.group.clone(), candidates),
                    );
                    if scan.open_drawer {
                        self.audio.library.tool = "merge-suggest".into();
                    }
                } else {
                    self.audio.library.short_merge = None;
                    if scan.open_drawer {
                        self.report_status(
                            FeedbackKind::Info,
                            "当前组内可合并音频不足 2 条".into(),
                        );
                    }
                }
            }
            Err(error) => {
                if scan.open_drawer {
                    self.report_status(FeedbackKind::Error, format!("扫描短音频失败：{error}"));
                }
            }
        }
        true
    }

    pub(super) fn stop_merge_member_preview(&mut self) {
        if let Some(manage) = self.audio.library.merge_manage.as_mut() {
            manage.previewing_id = None;
        }
        if self.media.session.owner() == Some(&PlaybackOwner::AudioPreview)
            && self.audio.discover.preview_active.is_none()
        {
            self.media.player.command(["stop"]);
            self.media.release();
        }
    }

    pub(super) fn start_merge_manage_scan(
        &mut self,
        target_id: &str,
        target_name: &str,
        group: &str,
        active_time: Option<f64>,
    ) {
        self.audio.merge_manage_scan_seq = self.audio.merge_manage_scan_seq.wrapping_add(1);
        let id = self.audio.merge_manage_scan_seq;
        let cancel = process::cancel_token();
        let worker_cancel = cancel.clone();
        let lib = self.lib.clone();
        let target_owned = target_id.to_string();
        let name_owned = target_name.to_string();
        let group_owned = group.to_string();
        let (tx, rx) = mpsc::channel();
        self.audio.merge_manage_scan = Some(app_state::MergeManageScan {
            id,
            target_id: target_owned.clone(),
            target_name: name_owned,
            group: group_owned.clone(),
            active_time,
            cancel,
            rx,
        });
        std::thread::spawn(move || {
            let result = clarora_gpui::audio_tools::inspect_merge_members(
                &lib,
                &target_owned,
                &group_owned,
                &worker_cancel,
            )
            .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
    }

    pub(super) fn poll_merge_manage_scan(&mut self, _cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if let Some(manage) = self.audio.library.merge_manage.as_mut()
            && manage.previewing_id.is_some()
        {
            let still_previewing = self.media.session.owner() == Some(&PlaybackOwner::AudioPreview)
                && !self.media.snapshot.eof;
            if !still_previewing {
                manage.previewing_id = None;
                changed = true;
            }
        }
        let result = match self
            .audio
            .merge_manage_scan
            .as_ref()
            .map(|scan| scan.rx.try_recv())
        {
            Some(Ok(result)) => result,
            Some(Err(mpsc::TryRecvError::Empty)) | None => return changed,
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.audio.merge_manage_scan = None;
                return changed;
            }
        };
        let Some(scan) = self.audio.merge_manage_scan.take() else {
            return changed;
        };
        if scan.id != self.audio.merge_manage_scan_seq {
            return changed;
        }
        match result {
            Ok(items) => {
                let active_source_id = scan.active_time.and_then(|t| {
                    items
                        .iter()
                        .find(|item| {
                            item.merged_start.is_some_and(|s| t >= s)
                                && item.merged_end.is_some_and(|e| t < e)
                        })
                        .or_else(|| {
                            items
                                .last()
                                .filter(|item| item.merged_start.is_some_and(|s| t >= s))
                        })
                        .map(|item| item.id.clone())
                });
                self.audio.library.merge_manage = Some(audio_library::MergeManageState::new(
                    scan.target_id.clone(),
                    scan.target_name.clone(),
                    scan.group.clone(),
                    items,
                    active_source_id,
                ));
            }
            Err(error) => {
                if self.audio.library.tool == "merge-manage" {
                    self.audio.library.tool.clear();
                }
                self.report_status(FeedbackKind::Error, format!("读取合并片段失败：{error}"));
            }
        }
        true
    }
}

fn format_short_duration(seconds: f64) -> String {
    let total = seconds.round().max(0.) as u64;
    if total >= 60 {
        format!("{} 分 {} 秒", total / 60, total % 60)
    } else {
        format!("{total} 秒")
    }
}
