//! Module pages consume view data; they do not refresh the repository.
use super::*;
use crate::app_state::PART_ROW_HEIGHT;

impl AppView {
    pub(super) fn handle_card_study_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        if !matches!(self.page.as_str(), "flashcard" | "discover" | "saved")
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let contexts = window.context_stack();
        if contexts
            .iter()
            .any(|c| c.contains("Input") || c.contains("PopupMenu"))
        {
            return false;
        }
        if matches!(self.page.as_str(), "flashcard" | "saved")
            && modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.shift
            && !event.is_held
        {
            let filter = match event.keystroke.key.as_str() {
                "1" => Some("all"),
                "2" => Some("word"),
                "3" => Some("sentence"),
                "4" => Some("clip"),
                "5" => Some("video"),
                "6" => Some("ai"),
                _ => None,
            };
            if let Some(filter) = filter {
                self.handle(Action::Filter(filter.into()), window, cx);
                return true;
            }
        }
        if !matches!(self.page.as_str(), "flashcard" | "discover")
            || !matches!(event.keystroke.key.as_str(), "space" | "r")
            || modifiers.control
            || modifiers.platform
            || modifiers.alt
            || modifiers.shift
        {
            return false;
        }
        let contexts = window.context_stack();
        if contexts
            .iter()
            .any(|c| c.contains("Input") || c.contains("PopupMenu"))
            || !(window.focused(cx) == Some(self.focus.clone())
                || contexts.iter().any(|c| c.contains("StudyCard")))
        {
            return false;
        }
        // A held key must not flood flips/reloads. Empty/loading cards never act
        // on a previous card's media or acquire a hidden back face.
        if !event.is_held && self.cards_ready() && self.current_card().is_some() {
            self.handle(
                if event.keystroke.key == "r" {
                    Action::ReplayCard
                } else {
                    Action::Flip
                },
                window,
                cx,
            );
        }
        true
    }

    fn sentence_composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.editing.is_some();
        let front = self.value("front", cx);
        panel(cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                                if editing {
                                    "编辑卡片"
                                } else {
                                    "添加句子卡"
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("输入原文，翻译可选；保存后会自动定位到新卡。"),
                            ),
                    )
                    .child(
                        self.button("composer-cancel", "取消", Action::Composer, cx)
                            .ghost(),
                    ),
            )
            .child(self.field("front", "原文 *"))
            .child(self.field("back", "翻译（选填）"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(if editing {
                        self.button("save-edited-card", "保存修改", Action::SaveEditedCard, cx)
                            .primary()
                    } else {
                        self.button("sentence-save", "保存句子卡", Action::SaveSentence, cx)
                            .primary()
                            .disabled(front.trim().is_empty())
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("只填原文也可以保存；保存后可在闪卡中继续补充翻译。"),
                    ),
            )
            .into_any_element()
    }

    fn saved_cards_view(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (scope_label, scope_empty) = match self.card_filter.as_str() {
            "word" => ("单词", "「单词」下还没有卡片"),
            "sentence" => ("句子", "「句子」下还没有卡片"),
            "clip" => ("音频片段", "「音频片段」下还没有卡片"),
            "video" => ("视频片段", "「视频片段」下还没有卡片"),
            "ai" => ("AI 问答", "「AI 问答」下还没有卡片"),
            _ => ("全部", "还没有闪卡"),
        };
        let mut view = div().flex().flex_col().gap_4().w_full();
        view = view.child(
            panel(cx).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("闪卡列表"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "共 {} 张卡片 · 当前「{}」分类",
                                        self.cards.len(),
                                        scope_label
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "saved-review-loop",
                                    if self.review_loop {
                                        "循环复习 ✓"
                                    } else {
                                        "循环复习"
                                    },
                                    Action::ReviewLoop(!self.review_loop),
                                    cx,
                                )
                                .outline()
                                .selected(self.review_loop)
                                .tooltip("开启后最后一张的下一张会回到第一张；关闭则停在最后一张"),
                            )
                            .child(
                                self.button("saved-review", "复习全部卡片", Action::ReviewAll, cx)
                                    .primary(),
                            ),
                    ),
            ),
        );
        view = view.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .flex_wrap()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("分类查看"),
                        )
                        .children(
                            [
                                ("all", "全部", "flashcard"),
                                ("word", "单词", "ocr"),
                                ("sentence", "句子", "sentences"),
                                ("clip", "音频片段", "listening"),
                                ("video", "视频片段", "video"),
                                ("ai", "AI 问答", "discover"),
                            ]
                            .into_iter()
                            .map(|(kind, label, icon)| {
                                self.button(
                                    format!("saved-filter-{kind}"),
                                    label,
                                    Action::Filter(kind.into()),
                                    cx,
                                )
                                .large()
                                .h_9()
                                .px_3()
                                .outline()
                                .icon(Icon::default().path(format!("ui/{icon}.svg")).size(px(15.)))
                            }),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("当前显示：{}", scope_label)),
                ),
        );
        if self.cards.is_empty() {
            view = view.child(
                panel(cx)
                    .child(div().text_lg().child(scope_empty))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "当前查看「{scope_label}」。在闪卡复习或随便学学中创建的卡片会集中显示在这里。"
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .when(self.card_filter != "all", |row| {
                                row.child(
                                    self.button(
                                        "saved-empty-all",
                                        "查看全部",
                                        Action::Filter("all".into()),
                                        cx,
                                    )
                                    .outline(),
                                )
                            })
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "saved-empty-review",
                                    "去闪卡复习",
                                    Action::Page("flashcard".into()),
                                    cx,
                                )
                                .primary(),
                            )
                            .child(
                                self.button(
                                    "saved-empty-import",
                                    "导入词表",
                                    Action::Pick("words".into()),
                                    cx,
                                )
                                .outline(),
                            ),
                    ),
            );
            return view.into_any_element();
        }
        for (index, card) in self.cards.iter().enumerate() {
            let kind = match card.kind.as_str() {
                "word" => "单词",
                "sentence" => "句子",
                "clip" => "音频片段",
                "video" => "视频片段",
                _ => "AI 问答",
            };
            let mut item = panel(cx)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().primary)
                                .child(kind.to_string()),
                        )
                        .when(!card.media.is_empty(), |v| {
                            v.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("含媒体片段"),
                            )
                        }),
                )
                .child(
                    TextView::markdown(
                        SharedString::from(format!("saved-card-front-{index}")),
                        card.front.clone(),
                        window,
                        cx,
                    )
                    .selectable(true),
                );
            if !card.back.trim().is_empty() {
                item = item.child(
                    TextView::markdown(
                        SharedString::from(format!("saved-card-back-{index}")),
                        card.back.clone(),
                        window,
                        cx,
                    )
                    .selectable(true),
                );
            }
            view = view.child(item);
        }
        view.into_any_element()
    }

    pub(super) fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut content = div()
            .flex()
            .flex_col()
            .gap_5()
            .w_full()
            .when(self.page == "listening", |v| v.h_full().min_h_0());
        if matches!(self.page.as_str(), "flashcard" | "discover" | "saved") && !self.cards_ready() {
            return content
                .child(
                    panel(cx)
                        .child(if self.loads.error.is_empty() {
                            "正在读取学习卡片…".to_string()
                        } else {
                            format!("读取失败：{}", self.loads.error)
                        })
                        .child(self.button("retry-card-load", "重新读取", Action::Refresh, cx)),
                )
                .into_any_element();
        }
        if !self.loads.error.is_empty() {
            content = content.child(panel(cx).text_color(cx.theme().danger).child(format!(
                "资料读取失败，正在显示上次内容：{}",
                self.loads.error
            )));
        }
        if !self.data.error.is_empty() {
            content = content.child(panel(cx).text_color(cx.theme().danger).child(format!(
                "读取页面资料失败，正在显示上次内容：{}",
                self.data.error
            )));
        }
        match self.page.as_str() {
            "sentences" => return self.sentence_search_view(window, cx),
            "flashcard" | "discover" => {
                let discover = self.page == "discover";
                content = content.child(
                    div()
                        .p_6()
                        .rounded_2xl()
                        .bg(cx.theme().accent)
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().text_xs().text_color(cx.theme().primary).child(
                                    if discover {
                                        "EXPLORE & LEARN"
                                    } else {
                                        "A LITTLE, EVERY DAY"
                                    },
                                ))
                                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(
                                    if discover {
                                        "让好奇心，带你学下一句。"
                                    } else {
                                        "把遇见的表达，变成熟悉。"
                                    },
                                ))
                                .when(discover, |hero| {
                                    hero.child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("从已导入的资料中随机抽取句子、片段和 AI 问答卡，打开就开始。"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_right()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().primary)
                                        .child(self.cards.len().to_string()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(if self.due && !discover {
                                            "待学卡片"
                                        } else {
                                            "可学卡片"
                                        }),
                                ),
                        ),
                );
                if !discover {
                    content = content.child(
                        div().flex().flex_col().gap_2().child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .flex_wrap()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("复习范围"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .flex_wrap()
                                                .child(
                                                    self.button(
                                                        "filter-all",
                                                        "全部",
                                                        Action::Filter("all".into()),
                                                        cx,
                                                    )
                                                    .large()
                                                    .h_9()
                                                    .px_3()
                                                    .outline()
                                                    .icon(
                                                        Icon::default()
                                                            .path("ui/flashcard.svg")
                                                            .size(px(15.)),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(1.))
                                                        .h(px(22.))
                                                        .bg(cx.theme().border)
                                                        .mx_1(),
                                                )
                                                .children(
                                                    [
                                                        ("word", "单词", "ocr"),
                                                        ("sentence", "句子", "sentences"),
                                                    ]
                                                    .into_iter()
                                                    .map(|(kind, label, icon)| {
                                                        self.button(
                                                            format!("filter-{kind}"),
                                                            label,
                                                            Action::Filter(kind.into()),
                                                            cx,
                                                        )
                                                        .large()
                                                        .h_9()
                                                        .px_4()
                                                        .outline()
                                                        .icon(
                                                            Icon::default()
                                                                .path(format!("ui/{icon}.svg"))
                                                                .size(px(15.)),
                                                        )
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(1.))
                                                        .h(px(22.))
                                                        .bg(cx.theme().border)
                                                        .mx_1(),
                                                )
                                                .children(
                                                    [
                                                        ("clip", "音频片段", "listening"),
                                                        ("video", "视频片段", "video"),
                                                        ("ai", "AI 问答", "discover"),
                                                    ]
                                                    .into_iter()
                                                    .map(|(kind, label, icon)| {
                                                        self.button(
                                                            format!("filter-{kind}"),
                                                            label,
                                                            Action::Filter(kind.into()),
                                                            cx,
                                                        )
                                                        .large()
                                                        .h_9()
                                                        .px_3()
                                                        .outline()
                                                        .icon(
                                                            Icon::default()
                                                                .path(format!("ui/{icon}.svg"))
                                                                .size(px(15.)),
                                                        )
                                                    }),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .p_1()
                                        .rounded_lg()
                                        .bg(cx.theme().muted)
                                        .child(
                                            self.button(
                                                "due",
                                                "计划复习",
                                                Action::ReviewMode(true),
                                                cx,
                                            )
                                            .large()
                                            .h_9()
                                            .px_4()
                                            .selected(self.due)
                                            .tooltip("只复习今天计划内的卡片"),
                                        )
                                        .child(
                                            self.button(
                                                "browse",
                                                "自由浏览",
                                                Action::ReviewMode(false),
                                                cx,
                                            )
                                            .large()
                                            .h_9()
                                            .px_4()
                                            .selected(!self.due)
                                            .tooltip("浏览当前范围内的全部卡片"),
                                        ),
                                ),
                        ),
                    );
                }
                if !discover && (self.composer_open || self.editing.is_some()) {
                    content = content.child(self.sentence_composer(cx));
                }
                content = content.child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(self.button("previous", "← 上一张", Action::Previous, cx))
                        .child(self.button("next", "下一张 →", Action::Next, cx).primary())
                        .child(
                            self.button(
                                "review-loop",
                                if self.review_loop {
                                    "循环复习 ✓"
                                } else {
                                    "循环复习"
                                },
                                Action::ReviewLoop(!self.review_loop),
                                cx,
                            )
                            .outline()
                            .selected(self.review_loop)
                            .tooltip("开启后最后一张的下一张会回到第一张；关闭则停在最后一张"),
                        )
                        .child(self.button("favorite", "收藏 / 取消", Action::Favorite, cx))
                        .child(format!(
                            "{} / {}",
                            if self.cards.is_empty() {
                                0
                            } else {
                                self.index + 1
                            },
                            self.cards.len()
                        )),
                );
                if discover {
                    content = content.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.button(
                                "discover-all",
                                "全部内容",
                                Action::Saved(false),
                                cx,
                            ))
                            .child(self.button(
                                "discover-saved",
                                "我的收藏",
                                Action::Saved(true),
                                cx,
                            )),
                    );
                }
                if let Some(card) = self.current_card() {
                    let back = if self.revealed {
                        if card.back.trim().is_empty() {
                            "暂无翻译 · 点击「编辑此卡」可随时补充".into()
                        } else {
                            card.back.clone()
                        }
                    } else {
                        "按空格键翻面查看释义".into()
                    };
                    content = content.child(
                        div()
                            .id("study-card")
                            .key_context("StudyCard")
                            .p_8()
                            .min_h(px(310.))
                            .rounded_2xl()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .shadow_sm()
                            .flex()
                            .flex_col()
                            .gap_6()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_xs()
                                            .text_color(cx.theme().primary)
                                            .child({
                                                let (icon, label) = match card.kind.as_str() {
                                                    "word" => ("ocr", "单词"),
                                                    "sentence" => ("sentences", "句子"),
                                                    "clip" => ("listening", "音频片段"),
                                                    "video" => ("video", "视频片段"),
                                                    _ => ("discover", "AI 问答"),
                                                };
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(design::icon(icon, cx.theme().primary))
                                                    .child(label)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{:02}  /  {:02}",
                                                self.index + 1,
                                                self.cards.len()
                                            )),
                                    ),
                            )
                            .child({
                                let front = div()
                                    .relative()
                                    .py_4()
                                    .text_size(px(if card.kind == "word" { 36. } else { 23. }))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(
                                        TextView::markdown(
                                            "card-front",
                                            card.front.clone(),
                                            window,
                                            cx,
                                        )
                                        .selectable(true),
                                    );
                                #[cfg(debug_assertions)]
                                let front = front.children(flashcard_shortcut_probe::front_probe());
                                front
                            })
                            .child(div().text_color(cx.theme().muted_foreground).child(
                                TextView::markdown("card-back", back, window, cx).selectable(true),
                            ))
                            .child(
                                div()
                                    .mt_4()
                                    .pt_5()
                                    .border_t_1()
                                    .border_color(cx.theme().border)
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if self.revealed {
                                                "空格键：收起答案"
                                            } else {
                                                "空格键：查看答案"
                                            })
                                            .when(!card.media.is_empty(), |hint| {
                                                hint.child("R 键：重播本卡音频")
                                            }),
                                    )
                                    .child(
                                        self.button(
                                            "flip",
                                            if self.revealed {
                                                "收起答案"
                                            } else {
                                                "查看答案  →"
                                            },
                                            Action::Flip,
                                            cx,
                                        )
                                        .primary()
                                        .tooltip("空格键：查看或收起答案"),
                                    ),
                            ),
                    );
                    if !card.media.is_empty() {
                        if card.kind == "video" {
                            content = content.child(
                                div()
                                    .id("card-video-picture")
                                    .relative()
                                    .w_full()
                                    .h(px(300.))
                                    .overflow_hidden()
                                    .bg(rgb(0x090e0c))
                                    .child(self.video_viewport_probe(cx))
                                    .when_some(
                                        self.media
                                            .snapshot
                                            .frame
                                            .clone()
                                            .filter(|_| self.media.snapshot.path == card.media),
                                        |view, image| {
                                            view.child(
                                                img(image)
                                                    .absolute()
                                                    .top_0()
                                                    .left_0()
                                                    .size_full()
                                                    .object_fit(ObjectFit::Contain),
                                            )
                                        },
                                    ),
                            );
                        }
                        content = content.child(self.transport(cx));
                    }
                    if !discover && self.due {
                        content = content.child(
                            div().flex().flex_wrap().gap_3().children(
                                [
                                    ("again", "忘了 · 10 分钟"),
                                    ("hard", "模糊"),
                                    ("good", "认识"),
                                ]
                                .into_iter()
                                .map(|(grade, label)| {
                                    self.button(
                                        format!("grade-{grade}"),
                                        label,
                                        Action::Grade(grade.into()),
                                        cx,
                                    )
                                    .disabled(!self.revealed)
                                }),
                            ),
                        );
                    }
                } else {
                    let scope = match self.card_filter.as_str() {
                        "word" => "单词",
                        "sentence" => "句子",
                        "clip" => "音频片段",
                        "video" => "视频片段",
                        "ai" => "AI 问答",
                        _ => "全部",
                    };
                    let (headline, detail) = if discover {
                        (
                            "还没有学习内容".to_string(),
                            "请导入词条、句子或带字幕的音频。".to_string(),
                        )
                    } else if self.due {
                        (
                            format!("「{scope}」今日计划中没有可复习卡片"),
                            "可能已经完成，或今日新卡额度已用完；可切换自由浏览继续查看。"
                                .to_string(),
                        )
                    } else {
                        (
                            format!("「{scope}」还没有可复习的卡片"),
                            "先导入对应资料，或切回全部类型。".to_string(),
                        )
                    };
                    let mut empty = panel(cx)
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(headline),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(detail),
                        );
                    if !discover {
                        empty = empty.child(
                            div()
                                .flex()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    self.button(
                                        "empty-add-sentence",
                                        "＋ 添加句子",
                                        Action::Composer,
                                        cx,
                                    )
                                    .primary(),
                                )
                                .when(self.due, |row| {
                                    row.child(self.button(
                                        "empty-free-browse",
                                        "自由浏览",
                                        Action::ReviewMode(false),
                                        cx,
                                    ))
                                })
                                .when(self.card_filter != "all", |row| {
                                    row.child(self.button(
                                        "empty-all-scope",
                                        "查看全部类型",
                                        Action::Filter("all".into()),
                                        cx,
                                    ))
                                })
                                .child(self.button(
                                    "empty-import-words",
                                    "导入词表",
                                    Action::Pick("words".into()),
                                    cx,
                                )),
                        );
                    }
                    content = content.child(empty);
                }
                content = content.child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(self.button(
                            "import-words",
                            "导入文本",
                            Action::Pick("words".into()),
                            cx,
                        ))
                        .child(self.button(
                            "import-dir",
                            "导入目录",
                            Action::Pick("directory".into()),
                            cx,
                        ))
                        .child(self.button(
                            "import-anki",
                            "Anki 导入",
                            Action::Pick("anki".into()),
                            cx,
                        )),
                );
                if !discover {
                    content = content.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.button("edit-card", "编辑此卡", Action::EditCard, cx))
                            .child(self.button(
                                "suspend-card",
                                "暂停此卡复习",
                                Action::Suspend(true),
                                cx,
                            ))
                            .child(self.button(
                                "resume-card",
                                "恢复此卡复习",
                                Action::Suspend(false),
                                cx,
                            )),
                    );
                }
            }
            "video" => {
                let ui = self.ui_lang;
                let available = (f32::from(window.viewport_size().width)
                    - if self.navigation_open { 224. } else { 0. }
                    - if self.assistant_embedded {
                        self.assistant_width
                    } else {
                        0.
                    }
                    - 32.)
                    .max(300.);
                let stacked = available < 780.;
                let side_width = self
                    .video
                    .panel_width
                    .clamp(300., (available * 0.48).max(300.));
                let picture_height = if stacked {
                    (available * 9. / 16.).clamp(220., 360.)
                } else {
                    ((available - side_width - 12.) * 9. / 16.).clamp(260., 410.)
                };
                let board_height = picture_height + 114.;
                let mut stage = div()
                    .flex_1()
                    .when(stacked, |v| v.w_full().flex_none())
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .rounded_2xl()
                    .overflow_hidden()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(rgb(0x0c1612))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_4()
                            .py_2()
                            .bg(cx.theme().muted)
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().text_sm().truncate().child(
                                    self.media
                                        .session
                                        .path
                                        .as_ref()
                                        .filter(|_| self.media.session.is_video())
                                        .and_then(|p| p.file_name())
                                        .map(|v| v.to_string_lossy().to_string())
                                        .unwrap_or_else(|| {
                                            ui.text("视频播放器", "Reproductor de vídeo").into()
                                        }),
                                ),
                            )
                            .when_some(
                                self.video
                                    .series
                                    .as_ref()
                                    .and_then(|s| s.current.map(|i| (i, s.parts.len()))),
                                |v, (i, count)| {
                                    v.child(self.button(
                                        "player-parts",
                                        format!("P{} / {} ▾", i + 1, count),
                                        Action::VideoPanel(1),
                                        cx,
                                    ))
                                    .child(
                                        self.button(
                                            "player-prev-part",
                                            "‹",
                                            Action::SelectPart(i.saturating_sub(1)),
                                            cx,
                                        )
                                        .tooltip(ui.text("上一 P", "Parte anterior"))
                                        .disabled(self.tasks.foreground.is_running() || i == 0),
                                    )
                                    .child(
                                        self.button(
                                            "player-next-part",
                                            "›",
                                            Action::SelectPart(i + 1),
                                            cx,
                                        )
                                        .tooltip(ui.text("下一 P", "Parte siguiente"))
                                        .disabled(
                                            self.tasks.foreground.is_running() || i + 1 >= count,
                                        ),
                                    )
                                },
                            )
                            .child(
                                self.player_menu(
                                    "video-collection-picker",
                                    format!(
                                        "{} · {}",
                                        ui.text("切换收藏", "Cambiar vídeo"),
                                        self.video.collection.items.len()
                                    ),
                                    self.video
                                        .collection
                                        .items
                                        .iter()
                                        .map(|v| {
                                            (
                                                if self
                                                    .video
                                                    .collection
                                                    .items
                                                    .iter()
                                                    .filter(|other| other.title == v.title)
                                                    .count()
                                                    > 1
                                                {
                                                    format!(
                                                        "{} · {}",
                                                        v.title,
                                                        v.path
                                                            .parent()
                                                            .and_then(|p| p.file_name())
                                                            .unwrap_or_default()
                                                            .to_string_lossy()
                                                    )
                                                } else {
                                                    v.title.clone()
                                                },
                                                Action::VideoSelect(v.id.clone()),
                                                self.video.collection.selected.as_ref()
                                                    == Some(&v.id),
                                                self.tasks.foreground.is_running()
                                                    || (v.playable_path().is_none()
                                                        && v.series.is_none()),
                                            )
                                        })
                                        .collect(),
                                    cx,
                                ),
                            )
                            .child(self.button(
                                "video-more",
                                if self.video.tools_open {
                                    ui.text("收起更多 ▴", "Ocultar opciones ▴")
                                } else {
                                    ui.text("更多 ▾", "Más ▾")
                                },
                                Action::VideoTools,
                                cx,
                            )),
                    );
                stage = stage.child(self.video_picture(Some(px(picture_height)), cx));
                stage = stage.child(self.transport(cx));
                let count = self.video.series.as_ref().map_or(0, |s| s.parts.len());
                let tabs = div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(
                        [
                            (
                                3,
                                format!(
                                    "{} · {}",
                                    ui.text("我的视频", "Mis vídeos"),
                                    self.video.collection.items.len()
                                ),
                            ),
                            (
                                0,
                                format!(
                                    "{} · {}",
                                    ui.text("字幕", "Subtítulos"),
                                    self.video.cues.len()
                                ),
                            ),
                            (1, format!("{} · {count}", ui.text("选集", "Episodios"))),
                        ]
                        .into_iter()
                        .map(|(tab, label)| {
                            self.button(
                                format!("video-tab-{tab}"),
                                label,
                                Action::VideoPanel(tab),
                                cx,
                            )
                            .selected(self.video.tab == tab)
                            .flex_none()
                        }),
                    );
                let mut study = div()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded_2xl()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .when(stacked, |v| v.w_full().h(px(480.)))
                    .when(!stacked, |v| {
                        v.w(px(side_width)).h(px(board_height)).flex_shrink_0()
                    })
                    .child(tabs);
                match self.video.tab {
                    3 => {
                        study = study.child(self.video_collection_panel(cx));
                    }
                    0 => {
                        let transcript = centered_list(
                            &self.video.center,
                            self.video.scroll.clone(),
                            self.video.follow && !self.has_subtitle_selection(),
                            self.video.active,
                            cx.processor(move |this, i: usize, _, cx| {
                                let Some(cue) = this.video.cues.get(i) else {
                                    return div().into_any_element();
                                };
                                let active = Some(i)
                                    == video_subtitles::active(
                                        &this.video.cues,
                                        this.media.snapshot.position,
                                    );
                                let saved = this.saved_at(false, cue.start, cue.end);
                                let (cue_front, _) =
                                    subtitles::languages(std::slice::from_ref(cue));
                                div()
                                    .id(("video-cue", i))
                                    .w_full()
                                    .px_3()
                                    .py_2()
                                    .flex()
                                    .gap_2()
                                    .cursor_pointer()
                                    .border_l_2()
                                    .border_color(if active {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().background
                                    })
                                    .bg(if active {
                                        cx.theme().accent
                                    } else {
                                        cx.theme().background
                                    })
                                    .child(
                                        div()
                                            .w(px(38.))
                                            .flex_shrink_0()
                                            .pt_1()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(clock(cue.start)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                {
                                                    let masked = this.video_repeat_blind()
                                                        && this
                                                            .media
                                                            .session
                                                            .video_sentence()
                                                            .is_some_and(|session| session.index == i);
                                                    if masked {
                                                        div()
                                                            .text_sm()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(ui.text("盲听 · 本句字幕暂时隐藏", "Escucha sin subtítulos · Frase oculta"))
                                                            .into_any_element()
                                                    } else {
                                                        let (_,translation)=subtitles::languages(std::slice::from_ref(cue));
                                                        div().flex().flex_col().gap_1()
                                                            .child(this.marked_cue(false,i,cue,14.,false,cx))
                                                            .when(!translation.is_empty(),|v|v.child(div().text_sm().text_color(cx.theme().muted_foreground).child(this.subtitle_fragment(subtitle_text_ui::Surface::Video,i,None,cx))))
                                                            .into_any_element()
                                                    }
                                                },
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_2()
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-copy-{i}"),
                                                            "复制",
                                                            Action::VideoCopySubtitle(Some(i)),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(if saved.is_empty() {
                                                        this.button(
                                                            format!("video-cue-save-{i}"),
                                                            ui.text("收藏本句", "Guardar frase"),
                                                            Action::VideoSaveCue(i),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .disabled(
                                                            this.tasks.foreground.is_running()
                                                                || cue_front.trim().is_empty(),
                                                        )
                                                        .tooltip("用本句时间范围导出片段并加入闪卡")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                    } else {
                                                        this.button(
                                                            format!("video-cue-saved-{i}"),
                                                            ui.text("已收藏", "Guardado"),
                                                            Action::SavedClips(saved),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .selected(true)
                                                        .tooltip(ui.text("已加入闪卡 · 点击管理收藏复习", "Guardado como tarjeta · Gestionar para repasar"))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                    })
                                                    .child(
                                                        this.button(
                                                            format!(
                                                                "video-cue-repeat-infinite-{i}"
                                                            ),
                                                            "单句循环",
                                                            Action::VideoSentenceRepeat(
                                                                Some(i),
                                                                None,
                                                            ),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-repeat-three-{i}"),
                                                            "每句三遍",
                                                            Action::VideoSentenceRepeat(
                                                                Some(i),
                                                                Some(3),
                                                            ),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-repeat-five-{i}"),
                                                            "每句五遍",
                                                            Action::VideoSentenceRepeat(
                                                                Some(i),
                                                                Some(5),
                                                            ),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    )
                                                    .child(
                                                        this.button(
                                                            format!("video-cue-ask-{i}"),
                                                            "问 AI",
                                                            Action::VideoAsk(video_qa::Scope::Cue(
                                                                i,
                                                            )),
                                                            cx,
                                                        )
                                                        .ghost()
                                                        .disabled(this.chat.running)
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        ),
                                                    ),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.subtitle_dragged(){cx.stop_propagation();return;}
                                        this.handle(Action::VideoPlayCue(i), window, cx)
                                    }))
                                    .into_any_element()
                            }),
                        )
                        .flex_1()
                        .min_h_0()
                        .w_full();
                        study = study.child(self.video_subtitle_toolbar(cx));
                        if self.video.transcript_open {
                            study = study.child(self.video_transcript_view(window, cx));
                        } else if self.video.cues.is_empty() {
                            study = study.child(
                                div()
                                    .p_5()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        ui.text("先生成或导入英文字幕，再逐句播放、复制全文或向 AI 提问。", "Genera o importa subtítulos para reproducir frase a frase, copiar la transcripción o preguntar a la IA."),
                                    ),
                            );
                        } else {
                            study = study.child(transcript);
                        }
                    }
                    1 => {
                        if let Some(series) = &self.video.series {
                            let current = series.current;
                            let parts = uniform_list(
                                "bilibili-parts",
                                count,
                                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .filter_map(|i| {
                                            let series = this.video.series.as_ref()?;
                                            let part = series.parts.get(i)?;
                                            let playing = this.media.session.is_video()
                                                && series.current == Some(i)
                                                && part.path.as_ref()
                                                    == this.media.session.path.as_ref();
                                            Some(
                                                div()
                                                    .id(("bili-part", i))
                                                    .h(px(PART_ROW_HEIGHT))
                                                    .w_full()
                                                    .px_3()
                                                    .py_2()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .cursor_pointer()
                                                    .bg(if playing {
                                                        cx.theme().accent
                                                    } else {
                                                        cx.theme().background
                                                    })
                                                    .child(
                                                        div()
                                                            .w(px(32.))
                                                            .flex_shrink_0()
                                                            .text_sm()
                                                            .text_color(cx.theme().primary)
                                                            .child(format!("P{}", part.number)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .truncate()
                                                                    .child(part.title.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(
                                                                        cx.theme().muted_foreground,
                                                                    )
                                                                    .child(format!(
                                                                        "{} · {}",
                                                                        clock(part.duration),
                                                                        if playing {
                                                                            ui.text("正在播放", "Reproduciendo")
                                                                        } else if series
                                                                            .cached(i)
                                                                            .is_some()
                                                                        {
                                                                            ui.text("已下载", "Descargado")
                                                                        } else {
                                                                            ui.text("点击下载并播放", "Haz clic para descargar y reproducir")
                                                                        }
                                                                    )),
                                                            ),
                                                    )
                                                    .child({
                                                        let star_key =
                                                            clarora_gpui::video_stars::part_key(
                                                                series, i,
                                                            )
                                                            .unwrap_or_default();
                                                        let starred =
                                                            clarora_gpui::video_stars::is_starred(
                                                                &this.lib, &star_key,
                                                            );
                                                        div()
                                                            .id(("bili-part-star", i))
                                                            .flex_shrink_0()
                                                            .px_2()
                                                            .text_lg()
                                                            .cursor_pointer()
                                                            .text_color(if starred {
                                                                cx.theme().primary
                                                            } else {
                                                                cx.theme().muted_foreground
                                                            })
                                                            .child(if starred {
                                                                "★"
                                                            } else {
                                                                "☆"
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    this.handle(
                                                                        Action::VideoStar(
                                                                            star_key.clone(),
                                                                        ),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if !this.tasks.foreground.is_running() {
                                                                this.handle(
                                                                    Action::SelectPart(i),
                                                                    window,
                                                                    cx,
                                                                );
                                                            }
                                                        },
                                                    ))
                                                    .into_any_element(),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::FitList)
                            .track_scroll(self.video.parts_scroll.clone())
                            .size_full()
                            .pr_3();
                            study = study
                                .child(div().px_3().py_2().flex().flex_col().gap_1()
                                    .child(self.button("parts-translate-all", {
                                        let name = ui.translation_name(clarora_gpui::language::TargetLang::from_library(&self.lib));
                                        match ui {
                                            UiLang::Zh => format!("全部P翻译{name}"),
                                            UiLang::Es => format!("Traducir todas las partes al {name}"),
                                        }
                                    },Action::VideoTranslateAll,cx).outline().disabled(self.tasks.foreground.is_running()||self.tasks.video_job.is_some()||self.video.series.is_none()))
                                    .child(self.button("parts-transcribe-all", ui.text("全部P生成字幕", "Generar subtítulos para todas las partes"),Action::VideoTranscribeAll,cx).primary().disabled(self.tasks.foreground.is_running()||self.tasks.video_job.is_some()||!self.media.session.is_video()||self.media.session.path.is_none()))
                                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(ui.text("已有字幕跳过 · 未下载的P先下载 · 可切换播放，退出应用会停止任务", "Omite las partes con subtítulos y descarga las que faltan. Puedes cambiar de vídeo. La tarea se detiene al salir."))))
                                .child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            self.button(
                                                "previous-part",
                                                ui.text("上一P", "Parte anterior"),
                                                Action::SelectPart(
                                                    current.unwrap_or(0).saturating_sub(1),
                                                ),
                                                cx,
                                            )
                                            .disabled(
                                                self.tasks.foreground.is_running()
                                                    || current.is_none_or(|i| i == 0),
                                            ),
                                        )
                                        .child(
                                            self.button(
                                                "next-part",
                                                ui.text("下一P", "Parte siguiente"),
                                                Action::SelectPart(current.unwrap_or(0) + 1),
                                                cx,
                                            )
                                            .disabled(
                                                self.tasks.foreground.is_running()
                                                    || current.is_none_or(|i| i + 1 >= count),
                                            ),
                                        )
                                        .child(
                                            self.button(
                                                "auto-next-part",
                                                if self.video.auto_next_part {
                                                    ui.text("自动连播 ✓", "Reproducción automática ✓")
                                                } else {
                                                    ui.text("自动连播", "Reproducción automática")
                                                },
                                                Action::AutoNextPart,
                                                cx,
                                            )
                                            .ghost(),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("bilibili-parts-viewport")
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_hidden()
                                        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                                        .child(parts)
                                        .child(
                                            Scrollbar::vertical(&self.video.parts_scroll)
                                                .scrollbar_show(ScrollbarShow::Always),
                                        ),
                                );
                        } else {
                            study = study.child(
                                div()
                                    .p_5()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        ui.text("在「导入视频」中粘贴 B 站、YouTube、抖音、TikTok、微博或 X 链接；B 站读取选集后可在这里切换。", "Pega un enlace de Bilibili, YouTube, Douyin, TikTok, Weibo o X en «Importar vídeo». Después puedes elegir episodios de Bilibili aquí."),
                                    ),
                            );
                        }
                    }
                    _ => {}
                }
                let divider = div()
                    .id("video-panel-resize")
                    .w(px(12.))
                    .h(px(board_height))
                    .flex_shrink_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(
                        div()
                            .w(px(3.))
                            .h(px(40.))
                            .rounded_full()
                            .bg(cx.theme().border),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, _| {
                            this.video.resize = Some((event.position.x, side_width));
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.video.resize = None),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.video.resize = None),
                    );
                content = content.child(
                    div()
                        .flex()
                        .items_start()
                        .when(stacked, |v| v.flex_col().gap_3())
                        .child(stage)
                        .when(!stacked, |v| v.child(divider))
                        .child(study),
                );
                if self.video.tools_open {
                    content = content.child(
                        self.button(
                            "video-export-srt",
                            ui.text("导出 SRT", "Exportar SRT"),
                            Action::VideoSubtitleExport,
                            cx,
                        )
                        .disabled(self.video.cues.is_empty()),
                    );
                    let mut tracks = div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(ui.text(
                            "字幕轨道 · 主字幕 / 第二字幕",
                            "Pistas de subtítulos · Principal y secundaria",
                        ))
                        .child(
                            self.surface_menu(
                                "video-external-sub",
                                self.ui_lang
                                    .text("加载外部字幕", "Cargar subtítulos externos")
                                    .into(),
                                self.subtitle_import_options(true)
                                    .into_iter()
                                    .map(|(label, action)| {
                                        (label, action, false, self.tasks.video_job.is_some())
                                    })
                                    .collect(),
                                cx,
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(self.button(
                                    "sub-off",
                                    ui.text("关闭主字幕", "Ocultar subtítulos principales"),
                                    Action::Subtitle(0, false),
                                    cx,
                                ))
                                .child(self.button(
                                    "secondary-off",
                                    ui.text("关闭第二字幕", "Ocultar subtítulos secundarios"),
                                    Action::Subtitle(0, true),
                                    cx,
                                )),
                        );
                    for track in &self.media.snapshot.tracks {
                        if track["type"] == "sub" {
                            let key = track["id"].as_i64().unwrap_or(0);
                            let label = track["title"]
                                .as_str()
                                .or(track["lang"].as_str())
                                .unwrap_or(ui.text("字幕", "Subtítulos"));
                            tracks = tracks.child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(self.button(
                                        format!("sub-{key}"),
                                        format!("{} {label}", ui.text("主：", "Principal:")),
                                        Action::Subtitle(key, false),
                                        cx,
                                    ))
                                    .child(self.button(
                                        format!("secondary-{key}"),
                                        format!("{} {label}", ui.text("副：", "Secundaria:")),
                                        Action::Subtitle(key, true),
                                        cx,
                                    )),
                            );
                        }
                    }
                    content = content
                        .child(tracks)
                        .child(self.field("front", ui.text("片段原文", "Texto del fragmento")))
                        .child(self.field("back", ui.text("片段翻译", "Traducción del fragmento")));
                }
            }
            "library" => {
                content = content.child(self.audio_library_view(window, cx));
            }
            "listening" => {
                content = content.child(self.audio_study(window, cx));
            }
            "speaking" => {
                content = content.child(self.speaking_library_view(window, cx)).child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button("record", "开始录音", Action::Record, cx)
                                .primary()
                                .disabled(self.recording.is_some()),
                        )
                        .child(
                            self.button("stop-record", "停止录音", Action::StopRecord, cx)
                                .disabled(self.recording.is_none()),
                        )
                        .child(self.button(
                            "pick-record",
                            "选择已有录音",
                            Action::Pick("recording".into()),
                            cx,
                        ))
                        .child(
                            self.button("score-record", "转写并对齐评分", Action::Score, cx)
                                .disabled(
                                    self.tasks.foreground.is_running()
                                        || self.value("reference", cx).trim().is_empty(),
                                ),
                        ),
                );
                if let Some(path) = &self.recorded {
                    content = content.child(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string(),
                    );
                }
                if !self.output.is_empty() {
                    content = content.child(
                        TextView::markdown("speaking-output", self.output.clone(), window, cx)
                            .selectable(true),
                    );
                }
                for (i, record) in self.data.speaking.iter().enumerate() {
                    content = content.child(
                        panel(cx)
                            .child(format!(
                                "记录 {} · {:.0}%",
                                i + 1,
                                record["accuracy"].as_f64().unwrap_or(0.) * 100.
                            ))
                            .child(
                                TextView::markdown(
                                    SharedString::from(format!("speaking-record-{i}")),
                                    format!(
                                        "{}\n\n{}",
                                        record["reference"].as_str().unwrap_or(""),
                                        record["transcript"].as_str().unwrap_or("")
                                    ),
                                    window,
                                    cx,
                                )
                                .selectable(true),
                            ),
                    );
                }
            }
            "writing" => {
                if let Some(view) = &self.writing {
                    content = content.child(view.clone());
                }
            }
            "pdf" => {
                content = content.child(self.document_view(window, cx));
            }
            "ocr" => {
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
                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(
                                        record["name"].as_str().unwrap_or("图片").to_string(),
                                    ))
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
            }
            "saved" => {
                content = content.child(self.saved_cards_view(window, cx));
            }
            "stats" => content = content.child(super::stats_ui::content(self, cx)),
            "meditation" => {
                content = content
                    .child(
                        panel(cx)
                            .items_center()
                            .p_10()
                            .child(div().text_3xl().child(clock(self.timer_seconds as f64)))
                            .child(if self.timer.awaiting_focus() {
                                "休息已结束，准备好后开始下一轮"
                            } else if self.timer.focus() {
                                "已专注时间"
                            } else {
                                "休息时间"
                            })
                            .child(div().text_sm().child(
                                "在顶部设置最低目标。达标后可继续学习，准备好时点击「结束本轮」。",
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("达标时轻响一声，计时继续。每轮结束后可记录疲劳。"),
                            )
                            .child(self.button(
                                "background-sound",
                                "选择本机背景音乐",
                                Action::Pick("background".into()),
                                cx,
                            )),
                    )
                    .child(self.focus_training(window, cx));
            }
            "settings" => {
                content = content.child(self.settings_view(window, cx));
            }
            _ => {}
        }
        content.into_any_element()
    }
}
