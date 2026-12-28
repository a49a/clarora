//! Search and playback state live outside render; scanning runs on a cancellable worker.
use super::*;
use clarora_gpui::sentence_search::{self, Audition, MatchMode, Query, Results, Scope};
const PAGE_SIZE: usize = 20;
#[derive(Clone)]
pub(super) enum Command {
    Search,
    Preset(String),
    OpenPhrase(String),
    Locate(usize),
    Mode(MatchMode),
    Scope(Scope),
    Cancel,
    Play(usize),
    Toggle,
    Step(bool),
    Stop,
    Autoplay,
    Repeats(u8),
    Page(i32),
}
pub(super) struct State {
    pub mode: MatchMode,
    pub scope: Scope,
    pub results: Option<Results>,
    pub phrase: String,
    pub error: String,
    controller: sentence_search::Controller,
    pub audition: Option<Audition>,
    playback: clarora_gpui::media::Playback,
    pub page: usize,
    scroll: ScrollHandle,
    located: Option<usize>,
    pub subscription: Option<Subscription>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            mode: MatchMode::Contains,
            scope: Scope::All,
            results: None,
            phrase: String::new(),
            error: String::new(),
            controller: Default::default(),
            audition: None,
            playback: Default::default(),
            page: 0,
            scroll: ScrollHandle::new(),
            located: None,
            subscription: None,
        }
    }
}
impl State {
    pub fn cancel(&mut self) {
        self.controller.cancel();
    }
    pub fn stop(&mut self) {
        if let Some(queue) = &mut self.audition {
            queue.stop();
        }
    }
    pub fn suspend(&mut self) {
        if let Some(queue) = &mut self.audition {
            let index = queue.index;
            queue.stop();
            queue.index = index;
            queue.finished = true;
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl AppView {
    fn search_sentences(&mut self, cx: &App) -> Result<()> {
        let phrase = self.value(crate::InputKey::SentenceQuery, cx);
        ensure!(
            !phrase.trim().is_empty(),
            "请输入句型，例如 When is 或 Why did"
        );
        ensure!(phrase.chars().count() <= 120, "句型最多 120 个字符");
        self.sentences.cancel();
        self.sentences.stop();
        self.sentences.results = None;
        self.sentences.page = 0;
        self.sentences.scroll.set_offset(Point::default());
        self.sentences.located = None;
        self.sentences.error.clear();
        self.sentences.phrase = phrase.trim().to_string();
        let query = Query {
            phrase,
            mode: self.sentences.mode,
            scope: self.sentences.scope,
        };
        self.sentences.controller.request(&self.lib, query);
        Ok(())
    }
    pub(super) fn sentence_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        match command {
            Command::Search => self.search_sentences(cx)?,
            Command::OpenPhrase(phrase) => {
                crate::domains::navigate(self, "sentences".into(), true, window, cx)?;
                self.set(crate::InputKey::SentenceQuery, phrase, window, cx);
                self.sentences.mode = MatchMode::Contains;
                self.sentences.scope = Scope::All;
                self.search_sentences(cx)?;
            }
            Command::Locate(index) => self.locate_sentence(index, window, cx)?,
            Command::Preset(phrase) => {
                self.set(crate::InputKey::SentenceQuery, phrase, window, cx);
                self.search_sentences(cx)?;
            }
            Command::Mode(mode) => {
                self.sentences.mode = mode;
                if !self
                    .value(crate::InputKey::SentenceQuery, cx)
                    .trim()
                    .is_empty()
                {
                    self.search_sentences(cx)?;
                }
            }
            Command::Scope(scope) => {
                self.sentences.scope = scope;
                if !self
                    .value(crate::InputKey::SentenceQuery, cx)
                    .trim()
                    .is_empty()
                {
                    self.search_sentences(cx)?;
                }
            }
            Command::Cancel => {
                self.sentences.cancel();
                self.sentences.error = "搜索已取消".into();
            }
            Command::Page(delta) => {
                let len = self.sentences.results.as_ref().map_or(0, |r| r.hits.len());
                self.sentences.page = (self.sentences.page as i32 + delta)
                    .clamp(0, (len.saturating_sub(1) / PAGE_SIZE) as i32)
                    as usize;
                self.sentences.scroll.set_offset(Point::default());
            }
            other => {
                let results = self.sentences.results.as_ref().context("请先搜索句型")?;
                ensure!(!results.hits.is_empty(), "没有可试听的匹配句子");
                let queue = self
                    .sentences
                    .audition
                    .get_or_insert_with(|| Audition::new(clarora_gpui::media::Player::new()));
                match other {
                    Command::Play(index) => queue.select(&results.hits, index)?,
                    Command::Toggle => queue.toggle(&results.hits)?,
                    Command::Step(next) => queue.step(&results.hits, next)?,
                    Command::Stop => queue.stop(),
                    Command::Autoplay => queue.autoplay = !queue.autoplay,
                    Command::Repeats(count) => {
                        ensure!([0, 1, 3, 5].contains(&count), "重复方式无效");
                        queue.repeats = count;
                        if let Some(i) = queue.index {
                            queue.select(&results.hits, i)?;
                        }
                    }
                    _ => unreachable!(),
                }
                if let Some(index) = queue.index {
                    self.sentences.page = index / PAGE_SIZE;
                }
                self.sentences.error = queue.error.clone();
                window.focus(&self.focus, cx);
            }
        }
        Ok(())
    }
    fn locate_sentence(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let hit = self
            .sentences
            .results
            .as_ref()
            .and_then(|result| result.hits.get(index))
            .cloned()
            .context("这条搜索结果已经失效，请重新搜索")?;
        ensure!(hit.path.is_file(), "原文媒体文件已不存在");
        match hit.kind {
            Scope::Audio => {
                let row = self
                    .lib
                    .rows(
                        "SELECT * FROM listening_audios WHERE audio_uri=? ORDER BY id LIMIT 1",
                        &[hit.path.to_string_lossy().to_string().into()],
                    )?
                    .into_iter()
                    .next()
                    .context("原音频已从资料库移除")?;
                let group = text(&row, "practice_id");
                self.lib.set_setting("library_group", &group)?;
                self.audio.practice_id = group;
                crate::domains::navigate(self, "listening".into(), true, window, cx)?;
                self.audio.starred_review = false;
                self.open_audio_at(&row, hit.cue.start, true);
            }
            Scope::Video => {
                let collection = video_library::Collection::load_read_only(&self.lib)?;
                let path = collection
                    .resolve_media_path(&hit.path)
                    .context("原视频已从资料库移除")?;
                crate::domains::navigate(self, "video".into(), true, window, cx)?;
                ensure!(self.open_at(path, hit.cue.start, true), "无法打开原文视频");
                self.video.tools_open = false;
            }
            Scope::All => anyhow::bail!("没有对应的原文媒体"),
        }
        self.sentences.located = Some(index);
        Ok(())
    }

    pub(super) fn poll_sentence_search(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = self.sentences.controller.poll() {
            match result {
                Ok(results) => self.sentences.results = Some(results),
                Err(error) => self.sentences.error = error,
            };
            changed = true;
        }
        if self.page == "sentences"
            && let (Some(results), Some(queue)) =
                (&self.sentences.results, &mut self.sentences.audition)
        {
            match queue.poll(&results.hits) {
                Ok(updated) => changed |= updated,
                Err(error) => {
                    let message = format!("{error:#}");
                    if self.sentences.error != message {
                        self.sentences.error = message;
                        changed = true;
                    }
                }
            }
            if changed && let Some(index) = queue.index {
                self.sentences.page = index / PAGE_SIZE;
            }
            // Paused and completed queues must not force continuous UI rebuilds.
            let playback = queue.snapshot();
            changed |= clarora_gpui::media::controls_changed(&self.sentences.playback, &playback);
            self.sentences.playback = playback;
        }
        changed
    }
    pub(super) fn handle_sentence_search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = event.keystroke.modifiers;
        if self.page != "sentences"
            || m.platform
            || m.control
            || m.alt
            || m.shift
            || window.has_active_dialog(cx)
            || window.focused(cx) != Some(self.focus.clone())
        {
            return false;
        }
        let command = match event.keystroke.key.as_str() {
            "left" => Command::Step(false),
            "right" => Command::Step(true),
            "space" => Command::Toggle,
            "escape" => Command::Stop,
            _ => return false,
        };
        self.handle(Action::Sentence(command), window, cx);
        true
    }

    pub(super) fn sentence_search_view(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let action = |command| Action::Sentence(command);
        let searching = self.sentences.controller.is_loading();
        let count = self.sentences.results.as_ref().map(|results| {
            if results.total == results.hits.len() {
                format!("{} {}", results.total, ui.text("条原句", "frases"))
            } else {
                format!("{} / {}", results.hits.len(), results.total)
            }
        });
        let mode = [
            (ui.text("包含短语", "Contiene"), MatchMode::Contains),
            (ui.text("句首匹配", "Al principio"), MatchMode::Prefix),
        ];
        let scopes = [
            (ui.text("全部音视频", "Audio y vídeo"), Scope::All),
            (ui.text("仅音频", "Audio"), Scope::Audio),
            (ui.text("仅视频", "Vídeo"), Scope::Video),
        ];
        let scope_menu = self.button_menu(
            "sentence-scope",
            scopes
                .iter()
                .find(|(_, scope)| *scope == self.sentences.scope)
                .map_or(scopes[0].0, |(label, _)| *label)
                .to_owned(),
            scopes
                .map(|(label, scope)| {
                    (
                        label.into(),
                        action(Command::Scope(scope)),
                        self.sentences.scope == scope,
                        false,
                    )
                })
                .into_iter()
                .collect(),
            cx,
        );
        let header = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.))
                            .child(Input::new(&self.inputs[InputKey::SentenceQuery]).large()),
                    )
                    .child(
                        self.button(
                            "sentence-submit",
                            ui.text("搜索", "Buscar"),
                            action(Command::Search),
                            cx,
                        )
                        .h(px(40.))
                        .px_5()
                        .primary(),
                    )
                    .when(searching, |row| {
                        row.child(
                            self.button(
                                "sentence-cancel",
                                ui.text("取消", "Cancelar"),
                                action(Command::Cancel),
                                cx,
                            )
                            .ghost(),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .p_1()
                            .rounded_lg()
                            .bg(cx.theme().muted)
                            .children(mode.map(|(label, mode)| {
                                self.button(
                                    format!("sentence-mode-{mode:?}"),
                                    label,
                                    action(Command::Mode(mode)),
                                    cx,
                                )
                                .ghost()
                                .selected(self.sentences.mode == mode)
                            })),
                    )
                    .child(div().flex_1())
                    .child(scope_menu)
                    .children(count.map(|count| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(count)
                    })),
            )
            .when(!self.sentences.error.is_empty(), |header| {
                header.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(self.sentences.error.clone()),
                )
            });
        let view = div()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .child(header);
        let results = self.sentences.results.as_ref();
        let Some(results) = results.filter(|results| !results.hits.is_empty()) else {
            let message = if searching {
                ui.text("正在搜索字幕…", "Buscando subtítulos…")
            } else if results.is_some() {
                ui.text(
                    "没有匹配的原句。试试更短的表达，或切换匹配方式。",
                    "No hay coincidencias. Prueba una expresión más corta u otro filtro.",
                )
            } else {
                ui.text(
                    "输入英文单词或短语，在已有字幕中找原句。",
                    "Busca una palabra o frase en tus subtítulos.",
                )
            };
            return view
                .child(
                    div()
                        .p_6()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .gap_3()
                        .when(!searching, |v| {
                            v.child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(
                                if results.is_some() {
                                    ui.text("换个表达试试", "Prueba otra expresión")
                                } else {
                                    ui.text("从一段表达开始", "Busca una expresión")
                                },
                            ))
                        })
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(message),
                        )
                        .when(!searching, |body| {
                            body.child(div().flex().flex_wrap().gap_1().children(
                                ["When is", "Why did", "What if", "take ... aback"].map(|phrase| {
                                    self.button(
                                        format!("sentence-preset-{phrase}"),
                                        phrase,
                                        action(Command::Preset(phrase.into())),
                                        cx,
                                    )
                                    .ghost()
                                }),
                            ))
                        })
                        .when_some(results, |body, results| {
                            body.child(sentence_scan_status(results, cx))
                        }),
                )
                .into_any_element();
        };
        let queue = self.sentences.audition.as_ref();
        let playing = queue.is_some_and(|q| !q.snapshot().paused && !q.finished);
        let active = queue.and_then(|q| q.index);
        let located = self.sentences.located;
        let page_count = results.hits.len().div_ceil(PAGE_SIZE);
        let matcher = clarora_gpui::learning_skills::PatternMatcher::from_patterns(
            std::slice::from_ref(&self.sentences.phrase),
        );
        let mut rows = div().flex().flex_col().flex_shrink_0();
        for (index, hit) in results
            .hits
            .iter()
            .enumerate()
            .skip(self.sentences.page * PAGE_SIZE)
            .take(PAGE_SIZE)
        {
            let selected = active == Some(index) || located == Some(index);
            let ranges = matcher.find_ranges(&hit.english);
            let meta = if hit.group.is_empty() {
                hit.label.clone()
            } else {
                format!("{} / {}", hit.group, hit.label)
            };
            let pronunciation = if active == Some(index) && playing {
                action(Command::Toggle)
            } else {
                action(Command::Play(index))
            };
            rows = rows.child(
                div()
                    .flex()
                    .items_start()
                    .flex_wrap()
                    .gap_2()
                    .px_3()
                    .py_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .when(selected, |row| row.bg(cx.theme().accent))
                    .child(
                        self.button(format!("sentence-play-{index}"), "", pronunciation, cx)
                            .icon(Icon::new(IconName::ChevronDown).path(
                                if active == Some(index) && playing {
                                    "ui/pause.svg"
                                } else {
                                    "ui/play.svg"
                                },
                            ))
                            .ghost()
                            .selected(active == Some(index) && playing)
                            .tooltip(if active == Some(index) && playing {
                                ui.text("暂停", "Pausar")
                            } else {
                                ui.text("试听原句", "Escuchar")
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(100.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_base().child(
                                crate::learning_skill_ui::highlighted_occurrence_text(
                                    &hit.english,
                                    &ranges,
                                    design::skill_accent(cx),
                                    true,
                                ),
                            ))
                            .when(!hit.translation.is_empty(), |body| {
                                body.child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(hit.translation.clone()),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{meta} · {}", clock(hit.cue.start))),
                            ),
                    )
                    .child(
                        self.button(
                            format!("sentence-locate-{index}"),
                            ui.text("定位 ›", "Ubicar ›"),
                            action(Command::Locate(index)),
                            cx,
                        )
                        .ghost(),
                    )
                    .child(self.button_menu(
                        format!("sentence-more-{index}"),
                        "…".into(),
                        vec![(
                            ui.text("复制原句", "Copiar oración").into(),
                            Action::AssistantCopy(hit.english.clone()),
                            false,
                            false,
                        )],
                        cx,
                    )),
            );
        }
        let repeats = queue.map_or(1, |q| q.repeats);
        let autoplay = queue.is_none_or(|q| q.autoplay);
        let options = [
            (ui.text("听一遍", "Una vez"), 1),
            (ui.text("每句三遍", "Tres veces"), 3),
            (ui.text("每句五遍", "Cinco veces"), 5),
            (ui.text("单句循环", "Repetir frase"), 0),
        ];
        let menu = self.button_menu(
            "sentence-repeats",
            options
                .iter()
                .find(|(_, count)| *count == repeats)
                .map_or(options[0].0, |(label, _)| *label)
                .into(),
            options
                .map(|(label, count)| {
                    (
                        label.into(),
                        action(Command::Repeats(count)),
                        repeats == count,
                        false,
                    )
                })
                .into_iter()
                .chain([(
                    ui.text("连续播放", "Reproducción continua").into(),
                    action(Command::Autoplay),
                    autoplay,
                    false,
                )])
                .collect(),
            cx,
        );
        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .child(
                self.button(
                    "sentence-first",
                    ui.text("从头播放", "Desde el inicio"),
                    action(Command::Play(0)),
                    cx,
                )
                .outline(),
            )
            .when(active.is_some(), |row| {
                row.child(
                    self.button("sentence-prev", "‹", action(Command::Step(false)), cx)
                        .disabled(active == Some(0)),
                )
                .child(
                    self.button(
                        "sentence-toggle",
                        if playing {
                            ui.text("暂停", "Pausar")
                        } else {
                            ui.text("播放", "Reproducir")
                        },
                        action(Command::Toggle),
                        cx,
                    )
                    .primary()
                    .disabled(queue.is_some_and(|q| q.is_loading())),
                )
                .child(
                    self.button("sentence-next", "›", action(Command::Step(true)), cx)
                        .disabled(active == Some(results.hits.len() - 1)),
                )
                .child(
                    self.button(
                        "sentence-stop",
                        ui.text("停止", "Detener"),
                        action(Command::Stop),
                        cx,
                    )
                    .ghost(),
                )
            })
            .child(div().flex_1())
            .child(menu);
        view.child(
            div()
                .id("sentence-result-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.sentences.scroll)
                .px_4()
                .child(rows)
                .child(sentence_scan_status(results, cx)),
        )
        .when(page_count > 1, |body| {
            body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        self.button("sentence-page-prev", "‹", action(Command::Page(-1)), cx)
                            .disabled(self.sentences.page == 0),
                    )
                    .child(format!("{} / {}", self.sentences.page + 1, page_count))
                    .child(
                        self.button("sentence-page-next", "›", action(Command::Page(1)), cx)
                            .disabled(self.sentences.page + 1 >= page_count),
                    ),
            )
        })
        .child(footer)
        .into_any_element()
    }
}

fn sentence_scan_status(results: &Results, cx: &Context<AppView>) -> Div {
    div()
        .py_2()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(format!(
            "已扫描 {} 份资料 · {} 份无字幕 · {} 份不可用",
            results.scanned, results.without_subtitles, results.unavailable
        ))
        .children(
            results
                .problems
                .iter()
                .take(3)
                .map(|message| div().text_color(cx.theme().danger).child(message.clone())),
        )
}
