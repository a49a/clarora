//! Learning Skill library page and cached match hints.
use super::*;
use clarora_gpui::learning_skills::{self, Skill, SkillBook};
use gpui_component::StyledExt;

/// Cached library snapshot. File IO happens on page entry, reactivation and
/// explicit actions only; rendering reads this state.
pub(super) struct State {
    pub(super) book: SkillBook,
    match_cache:
        std::cell::RefCell<std::collections::HashMap<String, Vec<learning_skills::SkillMatch>>>,
    pub(super) error: String,
    pub(super) selected: Option<String>,
    pub(super) editing: bool,
    pub(super) draft_id: String,
    pub(super) draft_sources: Option<Vec<String>>,
    pub(super) confirm_delete: bool,
    pub(super) notice: String,
}

impl State {
    pub(super) fn new(lib: &Library) -> Self {
        let mut state = Self {
            book: SkillBook::default(),
            match_cache: Default::default(),
            error: String::new(),
            selected: None,
            editing: false,
            draft_id: String::new(),
            draft_sources: None,
            confirm_delete: false,
            notice: String::new(),
        };
        state.reload(lib);
        state
    }

    pub(super) fn set_book(&mut self, book: SkillBook) {
        self.book = book;
        self.match_cache.borrow_mut().clear();
    }

    pub(super) fn cached_matches(&self, text: &str) -> Vec<learning_skills::SkillMatch> {
        if self.book.skills().is_empty() || text.is_empty() {
            return Vec::new();
        }
        if let Some(cached) = self.match_cache.borrow().get(text) {
            return cached.clone();
        }
        let found = self.book.matches(text);
        let mut cache = self.match_cache.borrow_mut();
        if cache.len() >= 2048 {
            cache.clear();
        }
        cache.insert(text.to_string(), found.clone());
        found
    }

    fn reload(&mut self, lib: &Library) {
        // Keep the snapshot the draft was opened against. A save attempts
        // against this baseline, so an external edit fails the version check
        // instead of being overwritten by the surviving draft.
        if self.editing {
            return;
        }
        match SkillBook::load(&lib.root) {
            Ok(book) => {
                self.set_book(book);
                self.error.clear();
                if self
                    .selected
                    .as_deref()
                    .is_some_and(|id| !self.book.skills().iter().any(|skill| skill.id == id))
                {
                    self.selected = None;
                    self.editing = false;
                }
                if !self.editing
                    && self.selected.is_none()
                    && let Some(first) = self.book.skills().first()
                {
                    self.selected = Some(first.id.clone());
                }
            }
            Err(error) => self.error = format!("{error:#}"),
        }
    }
}

impl AppView {
    pub(super) fn reload_learning_skills(&mut self) {
        self.learning_skills.reload(&self.lib);
    }

    pub(super) fn learning_skill_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.learning_skills.selected = None;
        self.learning_skills.draft_id.clear();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = true;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.set(InputKey::SkillTitle, "", window, cx);
        self.set(InputKey::SkillBody, "", window, cx);
        self.set(InputKey::SkillExamples, "", window, cx);
        self.set(InputKey::SkillPatterns, "", window, cx);
        cx.notify();
    }

    pub(super) fn learning_skill_select(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.learning_skills.selected = Some(id.to_string());
        self.learning_skills.editing = false;
        self.learning_skills.draft_sources = None;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        if let Some(skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        {
            self.load_learning_skill_fields(&skill, window, cx);
        }
        cx.notify();
    }

    pub(super) fn learning_skill_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.learning_skills.selected.clone() else {
            return;
        };
        let Some(skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            return;
        };
        self.learning_skills.draft_id = skill.id.clone();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = true;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice.clear();
        self.load_learning_skill_fields(&skill, window, cx);
        cx.notify();
    }

    pub(super) fn learning_skill_cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.learning_skills.editing = false;
        self.learning_skills.draft_id.clear();
        self.learning_skills.draft_sources = None;
        self.learning_skills.confirm_delete = false;
        // The draft is being discarded, so it is safe to pick up an external
        // file change that was intentionally held back while editing.
        self.reload_learning_skills();
        cx.notify();
    }

    fn load_learning_skill_fields(
        &self,
        skill: &Skill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set(InputKey::SkillTitle, skill.title.clone(), window, cx);
        self.set(InputKey::SkillBody, skill.summary.clone(), window, cx);
        self.set(
            InputKey::SkillExamples,
            skill.examples.join("\n"),
            window,
            cx,
        );
        self.set(
            InputKey::SkillPatterns,
            skill.patterns.join("\n"),
            window,
            cx,
        );
    }

    fn draft_skill(&self, cx: &Context<Self>) -> Skill {
        let lines = |value: String| {
            value
                .lines()
                .map(|line| line.trim().trim_start_matches("- ").trim())
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        Skill {
            id: self.learning_skills.draft_id.clone(),
            title: self.value(InputKey::SkillTitle, cx).trim().to_string(),
            summary: self.value(InputKey::SkillBody, cx).trim().to_string(),
            examples: lines(self.value(InputKey::SkillExamples, cx)),
            patterns: lines(self.value(InputKey::SkillPatterns, cx)),
            sources: Vec::new(),
            enabled: true,
        }
    }

    pub(super) fn learning_skill_save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let is_new = self.learning_skills.draft_id.is_empty();
        let mut skill = self.draft_skill(cx);
        if !is_new
            && let Some(existing) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|existing| existing.id == skill.id)
        {
            skill.sources = existing.sources.clone();
            skill.enabled = existing.enabled;
        }
        if let Some(sources) = self.learning_skills.draft_sources.clone() {
            skill.sources = sources;
        }
        let saved = self.learning_skills.book.upsert(&self.lib.root, &skill)?;
        let selected = if is_new {
            saved.skills().last().map(|skill| skill.id.clone())
        } else {
            Some(skill.id.clone())
        };
        self.learning_skills.set_book(saved);
        self.learning_skills.selected = selected;
        self.learning_skills.draft_id.clear();
        self.learning_skills.draft_sources = None;
        self.learning_skills.editing = false;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice = self.ui_lang.text("已保存", "Guardado").into();
        if let Some(id) = self.learning_skills.selected.clone()
            && let Some(saved) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|skill| skill.id == id)
                .cloned()
        {
            self.load_learning_skill_fields(&saved, window, cx);
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_toggle_enabled(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(id) = self.learning_skills.selected.clone() else {
            return Ok(());
        };
        self.learning_skill_toggle_enabled_by_id(&id, cx)
    }

    pub(super) fn learning_skill_toggle_enabled_by_id(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(mut skill) = self
            .learning_skills
            .book
            .skills()
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            return Ok(());
        };
        skill.enabled = !skill.enabled;
        let enabled = skill.enabled;
        let saved = self.learning_skills.book.upsert(&self.lib.root, &skill)?;
        self.learning_skills.set_book(saved);
        self.learning_skills.notice = if enabled {
            self.ui_lang.text("已恢复标记", "Marcas activadas")
        } else {
            self.ui_lang.text("已暂停标记", "Marcas pausadas")
        }
        .into();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_delete_prompt(&mut self, cx: &mut Context<Self>) {
        self.learning_skills.confirm_delete = true;
        cx.notify();
    }

    pub(super) fn learning_skill_delete(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let Some(id) = self.learning_skills.selected.clone() else {
            return Ok(());
        };
        let saved = self.learning_skills.book.delete(&self.lib.root, &id)?;
        self.learning_skills.set_book(saved);
        self.learning_skills.selected = None;
        self.learning_skills.editing = false;
        self.learning_skills.confirm_delete = false;
        self.learning_skills.notice = self.ui_lang.text("已删除", "Eliminado").into();
        cx.notify();
        Ok(())
    }

    pub(super) fn learning_skill_open_markdown(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let path = self.lib.root.join(learning_skills::FILE_NAME);
        if !path.exists() {
            std::fs::write(&path, "# 我的学习 Skill\n")
                .with_context(|| format!("failed to create {}", path.display()))?;
            self.reload_learning_skills();
        }
        #[cfg(target_os = "macos")]
        let mut opener = std::process::Command::new("open");
        #[cfg(target_os = "windows")]
        let mut opener = std::process::Command::new("explorer");
        #[cfg(all(unix, not(target_os = "macos")))]
        let mut opener = std::process::Command::new("xdg-open");
        opener
            .arg(&path)
            .spawn()
            .with_context(|| format!("failed to open {}", path.display()))?;
        cx.notify();
        Ok(())
    }

    /// Byte ranges of Skill matches in `text` for precise inline underlines.
    pub(super) fn skill_match_ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        self.learning_skills
            .cached_matches(text)
            .into_iter()
            .map(|hit| hit.range)
            .collect()
    }

    /// One flag per whitespace-separated word, aligned with `subtitles::words`
    /// and `annotations::word_byte_spans`, for purple Skill underlines on
    /// word-rendered audio/video subtitle cells.
    pub(super) fn skill_word_matches(&self, text: &str) -> Vec<bool> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let spans = clarora_gpui::annotations::word_byte_spans(text);
        let matches = self.learning_skills.cached_matches(text);
        if matches.is_empty() {
            return vec![false; spans.len()];
        }
        spans
            .iter()
            .map(|span| {
                matches
                    .iter()
                    .any(|hit| hit.range.start < span.end && hit.range.end > span.start)
            })
            .collect()
    }

    /// One clickable Skill label for a material line. Matching uses the cached
    /// book so rendering never reads the Markdown file.
    pub(super) fn learning_skill_hint(
        &self,
        location: &str,
        original: &str,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let matches = self.learning_skills.cached_matches(original);
        let mut seen = std::collections::HashSet::new();
        let mut ids = Vec::new();
        let mut phrase_seen = std::collections::HashSet::new();
        let mut matched_phrases = Vec::new();
        for hit in &matches {
            if seen.insert(hit.id.clone()) {
                ids.push(hit.id.clone());
            }
            if let Some(phrase) = original.get(hit.range.clone()) {
                let phrase = phrase.trim();
                if !phrase.is_empty() && phrase_seen.insert(phrase.to_lowercase()) {
                    matched_phrases.push(phrase.to_string());
                }
            }
        }
        let skills = ids
            .iter()
            .filter_map(|id| {
                self.learning_skills
                    .book
                    .skills()
                    .iter()
                    .find(|skill| &skill.id == id)
                    .cloned()
            })
            .collect::<Vec<_>>();
        if skills.is_empty() {
            return None;
        }

        let ui = self.ui_lang;
        let hint_key = format!("skill-hint-{location}-{}", ids.join("-"));
        let indigo = design::skill_accent(cx);
        let label = if ids.len() > 1 {
            format!("✦ {} Skills", ids.len())
        } else {
            let title = skills[0].title.trim();
            if title.is_empty() {
                ui.text("Skill", "Skill").to_string()
            } else {
                let short = title.chars().take(14).collect::<String>();
                format!("✦ {short}")
            }
        };
        let trigger = Button::new(SharedString::from(format!("{hint_key}-trigger")))
            .label(label)
            .small()
            .tab_stop(true)
            .custom(
                ButtonCustomVariant::new(cx)
                    .foreground(indigo)
                    .hover(cx.theme().accent)
                    .active(cx.theme().muted),
            );
        let view = cx.entity().downgrade();
        let popover_id = hint_key.clone();
        Some(
            div()
                .id(SharedString::from(hint_key.clone()))
                .flex_none()
                // Opening, focusing or clicking a hint must not reach the
                // host's playback/shortcut handlers; underlines stay owned by
                // the material renderer.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .child(
                    Popover::new(SharedString::from(popover_id))
                        .anchor(gpui::Anchor::TopLeft)
                        .trigger(trigger)
                        .content(move |_, _, cx| {
                            let popover_muted = cx.theme().muted;
                            let popover_muted_fg = cx.theme().muted_foreground;
                            let mut content = div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .min_w(px(280.))
                                .max_w(px(420.))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(indigo)
                                        .child(format!(
                                            "{} Skill{}",
                                            skills.len(),
                                            if skills.len() == 1 { "" } else { "s" }
                                        )),
                                );
                            if !matched_phrases.is_empty() {
                                content = content.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(popover_muted_fg)
                                                .child(ui.text("命中短语", "Coincidencias")),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap_1p5()
                                                .children(matched_phrases.iter().map(|phrase| {
                                                    div()
                                                        .px_2()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(indigo.opacity(0.14))
                                                        .text_xs()
                                                        .text_color(indigo)
                                                        .child(phrase.clone())
                                                })),
                                        ),
                                );
                            }
                            content.children(skills.iter().map(|skill| {
                                let id = skill.id.clone();
                                let pause_id = skill.id.clone();
                                let view = view.clone();
                                let pause_view = view.clone();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .p_2()
                                    .rounded_md()
                                    .bg(popover_muted)
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .child(skill.title.clone()),
                                    )
                                    .when(!skill.summary.is_empty(), |row| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(popover_muted_fg)
                                                .child(skill.summary.clone()),
                                        )
                                    })
                                    .when(!skill.examples.is_empty(), |row| {
                                        row.child(
                                            div().flex().flex_col().gap_1().children(
                                                skill.examples.iter().take(2).map(|example| {
                                                    div()
                                                        .text_xs()
                                                        .text_color(popover_muted_fg)
                                                        .child(format!("· {example}"))
                                                }),
                                            ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "{hint_key}-details-{id}"
                                                )))
                                                .label(ui.text("查看详情", "Ver detalle"))
                                                .small()
                                                .on_click(move |_, window, cx| {
                                                    if let Some(view) = view.upgrade() {
                                                        view.update(cx, |this, cx| {
                                                            this.handle(
                                                                Action::Skill(
                                                                    crate::domains::skills::Command::Open(
                                                                        id.clone(),
                                                                    ),
                                                                ),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                    }
                                                }),
                                            )
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "{hint_key}-pause-{pause_id}"
                                                )))
                                                .label(if skill.enabled {
                                                    ui.text("暂停标记", "Pausar marcas")
                                                } else {
                                                    ui.text("恢复标记", "Activar marcas")
                                                })
                                                .small()
                                                .ghost()
                                                .on_click(move |_, window, cx| {
                                                    if let Some(view) = pause_view.upgrade() {
                                                        view.update(cx, |this, cx| {
                                                            this.handle(
                                                                Action::Skill(
                                                                    crate::domains::skills::Command::ToggleEnabledById(
                                                                        pause_id.clone(),
                                                                    ),
                                                                ),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                    }
                                                }),
                                            ),
                                    )
                            }))
                        }),
                )
                .into_any_element(),
        )
    }

    pub(super) fn learning_skill_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let query = self.value(InputKey::SkillSearch, cx).to_lowercase();
        let selected_id = self.learning_skills.selected.clone();
        let editing = self.learning_skills.editing;
        let confirm_delete = self.learning_skills.confirm_delete;
        let error = self.learning_skills.error.clone();
        let notice = self.learning_skills.notice.clone();
        let skills = self
            .learning_skills
            .book
            .skills()
            .iter()
            .filter(|skill| {
                query.is_empty()
                    || skill.title.to_lowercase().contains(&query)
                    || skill.summary.to_lowercase().contains(&query)
                    || skill
                        .patterns
                        .iter()
                        .any(|pattern| pattern.to_lowercase().contains(&query))
            })
            .cloned()
            .collect::<Vec<_>>();

        let header = panel(cx)
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_semibold()
                                    .child(ui.text("学习 Skill", "Skills de estudio")),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(ui.text(
                                        "精简记录单词、短语和意群的用法，每个 Skill 只配 3 个简短例句。",
                                        "Resume el uso de palabras, frases y bloques de sentido, con solo 3 ejemplos breves por Skill.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                self.button(
                                    "skill-extract",
                                    ui.text("从资料提炼", "Extraer de materiales"),
                                    Action::Skill(crate::domains::skills::Command::StartMaterials),
                                    cx,
                                )
                                .primary(),
                            )
                            .child(self.button(
                                "skill-new",
                                ui.text("新建", "Nueva"),
                                Action::Skill(crate::domains::skills::Command::New),
                                cx,
                            ))
                            .child(self.button(
                                "skill-open-markdown",
                                ui.text("打开 Markdown", "Abrir Markdown"),
                                Action::Skill(crate::domains::skills::Command::OpenMarkdown),
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(520.))
                    .child(Input::new(&self.inputs[InputKey::SkillSearch])),
            );

        let mut list = div().flex().flex_col().gap_1().w_full();
        if skills.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if query.is_empty() {
                        ui.text(
                            "还没有 Skill。点击「新建」开始。",
                            "Aún no hay Skills. Pulsa «Nueva».",
                        )
                    } else {
                        ui.text("没有匹配的 Skill。", "No hay Skills que coincidan.")
                    }),
            );
        }
        for skill in &skills {
            let id = skill.id.clone();
            let selected = selected_id.as_deref() == Some(skill.id.as_str());
            list = list.child(
                div()
                    .id(SharedString::from(format!("skill-row-{id}")))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |row| row.bg(cx.theme().muted))
                    .hover(|row| row.bg(cx.theme().accent))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().min_w_0().truncate().text_sm().font_semibold().child(
                                if skill.title.is_empty() {
                                    ui.text("未命名", "Sin título").to_string()
                                } else {
                                    skill.title.clone()
                                },
                            ))
                            .when(!skill.enabled, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(ui.text("已暂停", "Pausada")),
                                )
                            }),
                    )
                    .when(!skill.patterns.is_empty(), |row| {
                        row.child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(skill.patterns.join(" · ")),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.handle(
                            Action::Skill(crate::domains::skills::Command::Select(id.clone())),
                            window,
                            cx,
                        );
                    })),
            );
        }

        let left = panel(cx)
            .w(px(280.))
            .flex_none()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} · {}",
                        ui.text("Skill", "Skills"),
                        self.learning_skills.book.skills().len()
                    )),
            )
            .child(
                div()
                    .id("skill-list")
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .child(list),
            );

        let detail = if editing {
            self.learning_skill_editor(window, cx)
        } else if let Some(id) = &selected_id {
            if let Some(skill) = self
                .learning_skills
                .book
                .skills()
                .iter()
                .find(|skill| &skill.id == id)
                .cloned()
            {
                self.learning_skill_detail(&skill, confirm_delete, cx)
            } else {
                panel(cx)
                    .child(ui.text("Skill 不存在。", "La Skill no existe."))
                    .into_any_element()
            }
        } else {
            panel(cx)
                .items_center()
                .p_8()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(ui.text(
                    "从左侧选择一个 Skill，或新建一条。",
                    "Elige una Skill a la izquierda o crea una nueva.",
                ))
                .into_any_element()
        };

        let mut page = div().flex().flex_col().gap_4().child(header).child(
            div()
                .flex()
                .items_start()
                .gap_4()
                .child(left)
                .child(div().flex_1().min_w_0().child(detail)),
        );
        if !error.is_empty() {
            page = page.child(
                panel(cx)
                    .text_color(cx.theme().danger)
                    .child(format!("Markdown 读取失败：{error}")),
            );
        }
        if !notice.is_empty() {
            page = page.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(notice),
            );
        }
        page.into_any_element()
    }

    fn learning_skill_detail(
        &self,
        skill: &Skill,
        confirm_delete: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let list = |title: &str, values: &[String]| {
            let mut block = div().flex().flex_col().gap_1().child(
                div()
                    .text_xs()
                    .font_semibold()
                    .text_color(cx.theme().muted_foreground)
                    .child(title.to_string()),
            );
            if values.is_empty() {
                block = block.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("—"),
                );
            }
            for value in values {
                block = block.child(div().text_sm().child(value.clone()));
            }
            block
        };
        panel(cx)
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xl().font_semibold().child(skill.title.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if skill.enabled {
                                        ui.text("标记已启用", "Marcas activas")
                                    } else {
                                        ui.text("标记已暂停", "Marcas pausadas")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.button(
                                "skill-edit",
                                ui.text("编辑", "Editar"),
                                Action::Skill(crate::domains::skills::Command::Edit),
                                cx,
                            ))
                            .child(self.button(
                                "skill-toggle",
                                if skill.enabled {
                                    ui.text("暂停标记", "Pausar marcas")
                                } else {
                                    ui.text("恢复标记", "Activar marcas")
                                },
                                Action::Skill(crate::domains::skills::Command::ToggleEnabled),
                                cx,
                            ))
                            .child(self.button(
                                "skill-delete",
                                if confirm_delete {
                                    ui.text("确认删除", "Confirmar eliminación")
                                } else {
                                    ui.text("删除", "Eliminar")
                                },
                                Action::Skill(if confirm_delete {
                                    crate::domains::skills::Command::DeleteConfirm
                                } else {
                                    crate::domains::skills::Command::DeletePrompt
                                }),
                                cx,
                            ))
                            .when(confirm_delete, |buttons| {
                                buttons.child(self.button(
                                    "skill-delete-cancel",
                                    ui.text("取消", "Cancelar"),
                                    Action::Skill(crate::domains::skills::Command::CancelEdit),
                                    cx,
                                ))
                            }),
                    ),
            )
            .when(confirm_delete, |view| {
                view.child(div().text_sm().text_color(cx.theme().danger).child(ui.text(
                    "确认删除这条 Skill？来源资料不会被删除。",
                    "¿Eliminar esta Skill? Los materiales de origen no se eliminarán.",
                )))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("用法", "Uso")),
                    )
                    .child(if skill.summary.is_empty() {
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("—")
                    } else {
                        div().text_sm().child(skill.summary.clone())
                    }),
            )
            .child(list(ui.text("例句", "Ejemplos"), &skill.examples))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .child(ui.text("匹配写法", "Formas de coincidencia")),
                    )
                    .child(if skill.patterns.is_empty() {
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("—")
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(skill.patterns.iter().map(|pattern| {
                                div()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_full()
                                    .bg(cx.theme().accent)
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(pattern.clone())
                            }))
                            .into_any_element()
                    }),
            )
            .child(list(ui.text("来源", "Fuentes"), &skill.sources))
            .into_any_element()
    }

    fn learning_skill_editor(&self, _window: &mut Window, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let patterns_empty = self.value(InputKey::SkillPatterns, cx).trim().is_empty();
        panel(cx)
            .gap_3()
            .child(div().text_xl().font_semibold().child(
                if self.learning_skills.draft_id.is_empty() {
                    ui.text("新建 Skill", "Nueva Skill")
                } else {
                    ui.text("编辑 Skill", "Editar Skill")
                },
            ))
            .child(self.field(InputKey::SkillTitle, ui.text("标题", "Título")))
            .child(self.field(
                InputKey::SkillBody,
                ui.text("用法", "Uso"),
            ))
            .child(self.field(
                InputKey::SkillExamples,
                ui.text("例句（3 条，每行一条）", "Ejemplos (3, uno por línea)"),
            ))
            .child(self.field(
                InputKey::SkillPatterns,
                ui.text(
                    "匹配写法，每行一条（仅这些参与标记）",
                    "Formas de coincidencia, una por línea (solo estas se marcan)",
                ),
            ))
            .when(patterns_empty, |editor| {
                editor.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(ui.text(
                            "未填写匹配写法，保存后不会在学习材料中自动提示",
                            "Sin formas de coincidencia; no se avisará automáticamente en los materiales de estudio",
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        self.button(
                            "skill-save",
                            ui.text("保存", "Guardar"),
                            Action::Skill(crate::domains::skills::Command::Save),
                            cx,
                        )
                        .primary(),
                    )
                    .child(self.button(
                        "skill-cancel",
                        ui.text("取消", "Cancelar"),
                        Action::Skill(crate::domains::skills::Command::CancelEdit),
                        cx,
                    )),
            )
            .into_any_element()
    }
}
