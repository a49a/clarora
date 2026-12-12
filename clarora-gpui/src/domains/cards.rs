//! Cards commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    Flip,
    ReplayCard,
    Next,
    Previous,
    Grade(String),
    ReviewMode(bool),
    ReviewLoop(bool),
    ReviewAll,
    Saved(bool),
    Filter(String),
    SaveSentence,
    EditCard,
    Composer,
    SaveEditedCard,
    Favorite,
    Suspend(bool),
}
impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
        Effects {
            restore_focus: (matches!(app.page.as_str(), "discover" | "flashcard")
                && matches!(
                    self,
                    Command::Flip
                        | Command::ReplayCard
                        | Command::Next
                        | Command::Previous
                        | Command::Grade(..)
                        | Command::ReviewMode(..)
                        | Command::ReviewLoop(..)
                        | Command::ReviewAll
                        | Command::Saved(..)
                        | Command::Filter(..)
                        | Command::Favorite
                        | Command::SaveSentence
                )),
            ..Effects::default()
        }
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::Composer => {
                if app.editing.is_some() {
                    app.editing = None;
                    app.composer_open = false;
                    window.focus(&app.focus);
                } else if app.composer_open {
                    app.composer_open = false;
                    window.focus(&app.focus);
                } else {
                    app.editing = None;
                    app.composer_open = true;
                    app.set(crate::InputKey::Front, String::new(), window, cx);
                    app.set(crate::InputKey::Back, String::new(), window, cx);
                    app.page_scroll.set_offset(Point::default());
                    app.inputs[crate::InputKey::Front]
                        .update(cx, |input, cx| input.focus(window, cx));
                }
            }

            Command::Saved(saved) => {
                app.saved_only = saved;
                app.refresh();
            }

            Command::ReviewMode(due) => {
                ensure!(app.page == "flashcard", "请在闪卡复习页切换复习模式");
                if app.due == due && (app.composer_open || app.editing.is_some()) {
                    // Re-selecting the current mode must not discard a draft.
                    return Ok(());
                }
                app.save_flashcard_position()?;
                app.pending_card_focus = None;
                app.due = due;
                app.lib
                    .set_setting("flashcard_due", if due { "true" } else { "false" })?;
                app.index = 0;
                app.history.clear();
                app.revealed = false;
                app.editing = None;
                app.page_scroll.set_offset(Point::default());
                // The new scope's cards are not loaded yet. Resume its saved
                // place after the matching snapshot arrives.
                app.restore_flashcard_position = app.page == "flashcard";
                app.loads.play_pending = true;
                app.refresh();
                window.focus(&app.focus);
            }

            Command::ReviewLoop(enabled) => {
                app.review_loop = enabled;
                app.lib
                    .set_setting("review_loop", if enabled { "true" } else { "false" })?;
                app.report_status(
                    FeedbackKind::Info,
                    if enabled {
                        "已开启循环复习：最后一张后回到第一张"
                    } else {
                        "已关闭循环复习：到最后一张停止"
                    }
                    .into(),
                );
            }

            Command::ReviewAll => {
                // Explicit "review everything" starts browsing from the top;
                // keep the old scope's place, then ignore it for this action.
                app.save_flashcard_position()?;
                app.due = false;
                app.card_filter = "all".into();
                app.lib.set_setting("flashcard_due", "false")?;
                app.lib.set_setting("flashcard_filter", "all")?;
                app.index = 0;
                app.history.clear();
                app.revealed = false;
                app.editing = None;
                app.page_scroll.set_offset(Point::default());
                app.handle(Action::Page("flashcard".into()), window, cx);
                app.restore_flashcard_position = false;
                app.loads.play_pending = true;
                app.refresh();
                app.play_card();
            }

            Command::Filter(filter) => {
                if app.card_filter == filter {
                    return Ok(());
                }
                app.save_flashcard_position()?;
                app.pending_card_focus = None;
                app.card_filter = filter.clone();
                if app.page == "flashcard" || app.page == "saved" {
                    app.lib.set_setting("flashcard_filter", &filter)?;
                }
                app.index = 0;
                app.history.clear();
                app.revealed = false;
                app.editing = None;
                app.page_scroll.set_offset(Point::default());
                if app.page == "flashcard" {
                    // Restore this category's own place once its cards load.
                    app.restore_flashcard_position = true;
                    app.loads.play_pending = true;
                    app.refresh();
                } else {
                    app.restore_flashcard_position = false;
                    app.refresh();
                    app.play_card();
                }
            }

            Command::Flip => app.revealed = !app.revealed,

            Command::ReplayCard => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                let card = app.current_card().context("当前没有闪卡")?;
                if card.media.is_empty() {
                    app.report_status(FeedbackKind::Info, "这张闪卡没有可重播的音频".into());
                    return Ok(());
                }
                // Reload the current card's own range, never swap in a stale
                // preloader or merely resume whichever file the player holds.
                app.media.preloaded_index = None;
                app.play_card();
            }

            Command::Next => {
                if !app.cards.is_empty() {
                    app.history.push(app.index);
                    if app.page == "discover" {
                        app.index = if let Some(index) = app.media.preloaded_index {
                            index
                        } else {
                            let due = &app.loads.discover_due;
                            let favorites = &app.loads.discover_favorites;
                            clarora_gpui::discover::next(
                                &app.cards,
                                &app.history,
                                app.index,
                                due,
                                favorites,
                            )
                            .unwrap_or(0)
                        };
                    } else if app.index + 1 < app.cards.len() {
                        app.index += 1;
                    } else if app.review_loop {
                        app.index = 0;
                    } else {
                        app.report_status(
                            FeedbackKind::Info,
                            "已到最后一张；循环复习已关闭".into(),
                        );
                        return Ok(());
                    }
                    app.revealed = false;
                    app.save_flashcard_position()?;
                    app.play_card();
                }
            }

            Command::Previous => {
                app.index = app.history.pop().unwrap_or_else(|| {
                    if app.review_loop && app.index == 0 && !app.cards.is_empty() {
                        app.cards.len() - 1
                    } else {
                        app.index.saturating_sub(1)
                    }
                });
                app.revealed = false;
                app.save_flashcard_position()?;
                app.play_card();
            }

            Command::Grade(grade) => {
                let card = app.current_card().context("没有待复习卡片")?;
                ensure!(app.revealed, "请先翻面再评分");
                let due = app.lib.grade(&card, &grade)?;
                app.report_status(FeedbackKind::Info, format!("下次复习：{due}"));
                app.cards.remove(app.index);
                if grade == "again" {
                    app.cards.push(card);
                }
                if app.index >= app.cards.len() {
                    app.index = 0;
                }
                app.revealed = false;
                app.save_flashcard_position()?;
                app.play_card();
            }

            Command::EditCard => {
                let card = app.current_card().context("没有可编辑的卡片")?;
                app.composer_open = false;
                app.set(crate::InputKey::Front, card.front.clone(), window, cx);
                app.set(crate::InputKey::Back, card.back.clone(), window, cx);
                app.editing = Some(card);
                app.page_scroll.set_offset(Point::default());
                app.inputs[crate::InputKey::Front].update(cx, |input, cx| input.focus(window, cx));
                app.report_status(
                    FeedbackKind::Info,
                    "在下方编辑原文与翻译，然后保存修改".into(),
                );
            }

            Command::SaveEditedCard => {
                let card = app.editing.as_ref().context("请先选择编辑卡片")?;
                app.lib.update_card(
                    card,
                    &app.value(crate::InputKey::Front, cx),
                    &app.value(crate::InputKey::Back, cx),
                )?;
                app.editing = None;
                app.refresh();
                app.report_status(FeedbackKind::Info, "卡片已更新，复习进度保留".into());
            }

            Command::SaveSentence => {
                let id = documents::save_sentence(
                    &app.lib,
                    &app.value(crate::InputKey::Front, cx),
                    &app.value(crate::InputKey::Back, cx),
                )?;
                app.pending_card_focus = Some(id);
                let mut preference_error = None;
                if app.card_filter != "all" && app.card_filter != "sentence" {
                    app.card_filter = "sentence".into();
                    // The sentence is already committed. A preference failure
                    // must not leave the form open and invite a duplicate save.
                    if let Err(error) = app.lib.set_setting("flashcard_filter", "sentence") {
                        preference_error = Some(error);
                    }
                }
                app.set(crate::InputKey::Front, String::new(), window, cx);
                app.set(crate::InputKey::Back, String::new(), window, cx);
                app.composer_open = false;
                app.editing = None;
                app.media.release();
                app.page_scroll.set_offset(Point::default());
                app.loads.play_pending = true;
                app.refresh();
                window.focus(&app.focus);
                if let Some(error) = preference_error {
                    app.report_status(
                        FeedbackKind::Error,
                        format!("句子卡已保存，但保存分类偏好失败：{error:#}"),
                    );
                } else {
                    app.report_status(FeedbackKind::Info, "句子卡已保存，正在定位新卡".into());
                }
            }

            Command::Favorite => {
                let card = app.current_card().context("当前没有内容")?;
                let key = format!("{}:{}", card.kind, card.id);
                let exists = app.lib.rows(
                    "SELECT key FROM discover_favorites WHERE key=?",
                    &[key.clone().into()],
                )?;
                if exists.is_empty() {
                    app.lib.put("discover_favorites",json!({"key":key,"payload":json!({"key":key,"kind":card.kind,"front":card.front,"back":card.back,"source":"GPUI","audio":if card.media.is_empty(){Value::Null}else{json!({"uri":card.media,"startMs":card.start*1000.,"endMs":card.end*1000.})}}).to_string()}))?;
                    app.loads.discover_favorites.insert(key.clone());
                    app.media.preloaded_index = None;
                    if card.id.starts_with("segment:") {
                        let count=app.lib.rows("SELECT id FROM clip_cards WHERE audio_uri=? AND start_ms=? AND end_ms=?",&[card.media.clone().into(),(card.start*1000.).into(),(card.end*1000.).into()])?;
                        if count.is_empty() {
                            app.lib.put("clip_cards",json!({"id":card.id,"en_text":card.front,"zh_text":card.back,"audio_uri":card.media,"start_ms":card.start*1000.,"end_ms":card.end*1000.,"created_at":now()}))?;
                        }
                    }
                    app.report_status(FeedbackKind::Info, "已收藏".into());
                } else {
                    app.lib.delete("discover_favorites", &key)?;
                    app.loads.discover_favorites.remove(&key);
                    app.media.preloaded_index = None;
                    app.report_status(FeedbackKind::Info, "已取消收藏".into());
                }
            }

            Command::Suspend(suspend) => {
                let card = app.current_card().context("当前没有卡片")?;
                app.save_flashcard_position()?;
                app.lib.db()?.execute("INSERT INTO review_schedule(card_kind,card_id,suspended) VALUES(?,?,?) ON CONFLICT(card_kind,card_id) DO UPDATE SET suspended=excluded.suspended",rusqlite::params![card.kind,card.id,i32::from(suspend)])?;
                app.refresh();
                app.report_status(
                    FeedbackKind::Info,
                    if suspend {
                        "已暂停此卡复习"
                    } else {
                        "已恢复此卡复习"
                    }
                    .into(),
                );
            }
        }
        Ok(())
    }
}

pub(super) fn enter(app: &mut AppView) {
    if matches!(app.page.as_str(), "discover" | "flashcard") {
        app.play_card();
    }
}
