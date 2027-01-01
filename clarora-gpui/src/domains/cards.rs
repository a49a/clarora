//! Cards commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    Flip,
    ReplayCard,
    CardRevealText,
    CardPlayMode(clarora_gpui::flashcard_play_mode::FlashcardPlayMode),
    CardCaptions,
    CardVideoPicture,
    CardVideoMask,
    CardPlayWord(usize),
    Next,
    Previous,
    Grade(String),
    UndoGrade,
    EndReviewSession,
    WeakCardsPractice,
    CloseReviewSummary,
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
    CardNoteToggle,
    CardNoteEdit,
    CardNoteSave,
    CardNoteDelete,
    CardNoteCopy,
    CardAnnotationAdd,
    CardAnnotationFromSelection(String),
    CardAnnotationEdit(String),
    CardAnnotationCancel,
    CardAnnotationSave,
    CardAnnotationDelete(String),
    CardDeletePrompt,
    CardDeleteCancel,
    CardDeleteConfirm,
    JumpCardSource,
}
impl Command {
    pub(super) fn effects(&self, app: &AppView) -> Effects {
        Effects {
            restore_focus: (matches!(app.page.as_str(), "discover" | "flashcard")
                && matches!(
                    self,
                    Command::Flip
                        | Command::ReplayCard
                        | Command::CardRevealText
                        | Command::CardPlayMode(..)
                        | Command::CardCaptions
                        | Command::CardVideoPicture
                        | Command::CardVideoMask
                        | Command::CardPlayWord(..)
                        | Command::Next
                        | Command::Previous
                        | Command::Grade(..)
                        | Command::UndoGrade
                        | Command::EndReviewSession
                        | Command::WeakCardsPractice
                        | Command::CloseReviewSummary
                        | Command::ReviewMode(..)
                        | Command::ReviewLoop(..)
                        | Command::ReviewAll
                        | Command::Saved(..)
                        | Command::Filter(..)
                        | Command::Favorite
                        | Command::SaveSentence
                        | Command::CardNoteToggle
                        | Command::CardNoteSave
                        | Command::CardNoteDelete
                        | Command::CardNoteCopy
                        | Command::CardAnnotationCancel
                        | Command::CardAnnotationSave
                        | Command::CardAnnotationDelete(..)
                        | Command::CardDeletePrompt
                        | Command::CardDeleteCancel
                        | Command::CardDeleteConfirm
                        | Command::JumpCardSource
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
                    window.focus(&app.focus, cx);
                } else if app.composer_open {
                    app.composer_open = false;
                    window.focus(&app.focus, cx);
                } else {
                    app.editing = None;
                    app.composer_open = true;
                    app.set(crate::InputKey::Front, String::new(), window, cx);
                    app.set(crate::InputKey::Back, String::new(), window, cx);
                    app.page_scroll.set_offset(Point::default());
                    app.inputs
                        .textarea(crate::InputKey::Front)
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
                app.card_delete_confirm = false;
                app.save_flashcard_position()?;
                app.pending_card_focus = None;
                app.due = due;
                app.lib
                    .set_setting("flashcard_due", if due { "true" } else { "false" })?;
                app.review_session.reset();
                app.grade_undo = None;
                app.index = 0;
                app.history.clear();
                app.revealed = false;
                app.editing = None;
                app.page_scroll.set_offset(Point::default());
                app.reset_card_notes(window, cx);
                // The new scope's cards are not loaded yet. Resume its saved
                // place after the matching snapshot arrives.
                app.restore_flashcard_position = app.page == "flashcard";
                app.loads.play_pending = true;
                app.refresh();
                window.focus(&app.focus, cx);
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
                app.card_delete_confirm = false;
                app.save_flashcard_position()?;
                app.due = false;
                app.card_filter = "all".into();
                app.lib.set_setting("flashcard_due", "false")?;
                app.lib.set_setting("flashcard_filter", "all")?;
                app.review_session.reset();
                app.grade_undo = None;
                app.index = 0;
                app.history.clear();
                app.revealed = false;
                app.editing = None;
                app.page_scroll.set_offset(Point::default());
                app.reset_card_notes(window, cx);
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
                app.card_delete_confirm = false;
                app.save_flashcard_position()?;
                app.pending_card_focus = None;
                app.card_filter = filter.clone();
                if app.page == "flashcard" || app.page == "saved" {
                    app.lib.set_setting("flashcard_filter", &filter)?;
                }
                app.review_session.reset();
                app.grade_undo = None;
                app.index = 0;
                app.history.clear();
                app.revealed = false;
                app.editing = None;
                app.page_scroll.set_offset(Point::default());
                app.reset_card_notes(window, cx);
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

            Command::Flip => {
                app.learning_skills.open_word_popover = None;
                let chinese_first_media = app.card_play_mode.is_chinese_first()
                    && matches!(app.page.as_str(), "flashcard" | "discover")
                    && app
                        .current_card()
                        .is_some_and(|card| !card.media.is_empty() && !card.back.trim().is_empty());
                if app.revealed {
                    app.revealed = false;
                    // Collapsing ChineseFirst back to the Chinese prompt must reload
                    // the front paused and clear any active repeat, otherwise the
                    // still-playing clip keeps leaking the English answer.
                    if chinese_first_media {
                        app.media.preloaded_index = None;
                        app.play_card();
                    }
                } else {
                    app.revealed = true;
                    // ChineseFirst flips from the Chinese prompt to English:
                    // start the card clip once immediately so the answer is heard.
                    if chinese_first_media {
                        app.media.preloaded_index = None;
                        app.play_card();
                    }
                }
            }

            Command::CardRevealText => {
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(!card.media.is_empty(), "这张闪卡没有音频");
                let target = clarora_gpui::flashcard_play_mode::target_key(&card.kind, &card.id);
                if app.card_playback.target != target {
                    app.card_playback.begin(target, app.card_play_mode);
                    app.card_playback.repeat_pending = false;
                }
                app.card_playback.progress.reveal_text();
            }

            Command::CardPlayMode(mode) => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                app.card_play_mode = mode;
                app.lib
                    .set_setting("flashcard_play_mode", &mode.serialize())?;
                app.grade_undo = None;
                app.revealed = false;
                app.card_playback.repeat_pending = false;
                app.card_playback.repeat_armed = false;
                app.card_playback.repeat_start = None;
                app.play_card();
            }

            Command::CardVideoPicture => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(
                    card.kind == "video" && !card.media.is_empty(),
                    "只有视频闪卡可以隐藏画面"
                );
                app.card_video_hidden = !app.card_video_hidden;
                app.lib.set_setting(
                    "flashcard_video_hidden",
                    if app.card_video_hidden {
                        "true"
                    } else {
                        "false"
                    },
                )?;
                app.report_status(
                    FeedbackKind::Info,
                    if app.card_video_hidden {
                        "已隐藏视频画面，仅保留声音与字幕控制"
                    } else {
                        "已显示视频画面"
                    }
                    .into(),
                );
            }

            Command::CardVideoMask => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(
                    card.kind == "video" && !card.media.is_empty(),
                    "只有视频闪卡可以遮挡硬字幕"
                );
                app.card_video_mask_subtitles = !app.card_video_mask_subtitles;
                app.lib.set_setting(
                    "flashcard_video_mask_subtitles",
                    if app.card_video_mask_subtitles {
                        "true"
                    } else {
                        "false"
                    },
                )?;
                app.report_status(
                    FeedbackKind::Info,
                    if app.card_video_mask_subtitles {
                        "已遮挡视频底部硬字幕区域"
                    } else {
                        "已取消遮挡硬字幕"
                    }
                    .into(),
                );
            }

            Command::CardCaptions => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(
                    card.kind == "video" && !card.media.is_empty(),
                    "只有视频闪卡可以切换画面字幕"
                );
                let enabled = !app.card_captions_enabled;
                app.lib.set_setting(
                    "flashcard_captions_enabled",
                    if enabled { "true" } else { "false" },
                )?;
                app.card_captions_enabled = enabled;
                let message = match (app.ui_lang, enabled) {
                    (UiLang::Zh, true) => "视频画面字幕已开启",
                    (UiLang::Zh, false) => "视频画面字幕已关闭",
                    (UiLang::Es, true) => "Subtítulos de la tarjeta activados",
                    (UiLang::Es, false) => "Subtítulos de la tarjeta ocultos",
                };
                app.report_status(FeedbackKind::Info, message.into());
            }

            Command::CardPlayWord(word_index) => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(
                    !card.media.is_empty() && card.kind != "video",
                    "这张闪卡不是音频闪卡"
                );
                ensure!(!app.card_blind_active_for(&card), "盲听阶段不能点字幕播放");
                ensure!(
                    !(app.card_play_mode.is_chinese_first()
                        && !app.revealed
                        && !card.back.trim().is_empty()),
                    "请先翻面显示英文，再点字幕播放"
                );
                let snapshot = app.media.player.snapshot();
                let target_key =
                    clarora_gpui::flashcard_play_mode::target_key(&card.kind, &card.id);
                let session_matches = matches!(
                    app.media.session.owner(),
                    Some(PlaybackOwner::Card { kind, id })
                        if card.kind == kind.as_str() && card.id == id.as_str()
                ) && app.media.session.path.as_ref().is_some_and(|path| {
                    clarora_gpui::video_progress::same_media_path(path, Path::new(&card.media))
                });
                let loaded = session_matches
                    && app.media.matches_snapshot(&snapshot)
                    && snapshot.duration > 0.
                    && snapshot.error.is_empty();
                let duration = if loaded { snapshot.duration } else { 0. };
                let spans = clip_marks::audio_card_word_spans(&app.lib, &card, duration);
                let span = spans.get(word_index).context("字幕位置已失效")?;
                let card_start = card.start.max(0.);
                let card_end = if card.end > card.start {
                    card.end
                } else if duration > card_start {
                    duration
                } else {
                    span.end.max(span.start)
                };
                let mut target = span.start.max(0.);
                if card_end > card_start {
                    target = target.clamp(card_start, (card_end - 0.05).max(card_start));
                }
                if duration > 0. {
                    target = target.min((duration - 0.02).max(0.));
                }
                app.media.preloaded_index = None;
                app.media.apply_playback_volume();
                app.media.player.set("speed", app.media.rate);
                let mode = app.card_play_mode;
                let is_repeating_word_loop = matches!(
                    mode,
                    clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Loop
                        | clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirstLoop
                        | clarora_gpui::flashcard_play_mode::FlashcardPlayMode::ChineseFirstPasses(
                            _
                        )
                        | clarora_gpui::flashcard_play_mode::FlashcardPlayMode::Passes(_)
                );
                // Clicking the same anchor word again exits local phrase loop
                // and restores full-card playback.
                if is_repeating_word_loop
                    && app.card_playback.target == target_key
                    && app.card_playback.focus_anchor == Some(word_index)
                {
                    app.media.preloaded_index = None;
                    app.play_card_manual();
                    return Ok(());
                }
                if is_repeating_word_loop
                    && let Some(win) = clip_marks::contextual_word_window(
                        &card.front,
                        &spans,
                        word_index,
                        card_start,
                        card_end,
                    )
                {
                    let mut win_start = win.start.max(0.);
                    let mut win_end = win.end.max(win_start + 0.05);
                    if duration > 0. {
                        win_start = win_start.min((duration - 0.05).max(0.));
                        win_end = win_end.min(duration).max((win_start + 0.05).min(duration));
                    }
                    app.card_playback.prepare_word_loop(
                        &target_key,
                        mode,
                        win_start,
                        win_end,
                        (win.word_start, win.word_end),
                        word_index,
                    );
                    if loaded {
                        // Let poll_card_playback install one fresh bounded repeat
                        // over [win_start, win_end].
                        app.media.session.end_handled = false;
                        return Ok(());
                    }
                    let path = PathBuf::from(&card.media);
                    app.media.open(
                        PlaybackOwner::Card {
                            kind: card.kind,
                            id: card.id,
                        },
                        path,
                        win_start,
                        win_end,
                        false,
                        PlaybackMode::Normal,
                    );
                    app.media.session.end_handled = false;
                    return Ok(());
                }
                let active_repeat = snapshot.sentence_repeat.as_ref().filter(|repeat| {
                    !repeat.finished
                        && clarora_gpui::video_progress::same_media_path(
                            Path::new(&repeat.path),
                            Path::new(&card.media),
                        )
                });
                if loaded
                    && matches!(
                        mode,
                        clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal { .. }
                    )
                    && !snapshot.eof
                    && let Some(repeat) = active_repeat
                    && app
                        .media
                        .player
                        .seek_sentence_repeat(Path::new(&card.media), repeat.request_id, target)
                        .is_ok()
                {
                    app.media.player.set("pause", "no");
                    app.media.session.end_handled = false;
                    return Ok(());
                }
                app.card_playback.prepare_seek(&target_key, mode, target);
                if loaded && is_repeating_word_loop {
                    // Let poll_card_playback install one fresh repeat at repeat_start;
                    // issuing a direct seek here would be followed by a second seek.
                    app.media.session.end_handled = false;
                    return Ok(());
                }
                if loaded
                    && !snapshot.eof
                    && !matches!(
                        mode,
                        clarora_gpui::flashcard_play_mode::FlashcardPlayMode::BlindThenReveal { .. }
                    )
                {
                    app.media.player.command([
                        "seek".into(),
                        target.to_string(),
                        "absolute+exact".into(),
                    ]);
                    if card.end > card.start && card.end > target {
                        app.media.player.set("end", card.end.to_string());
                    }
                    app.media.player.set("pause", "no");
                    app.media.session.end_handled = false;
                    return Ok(());
                }
                // Inactive/loading cards, EOF, and finished or absent
                // BlindThenReveal repeats reopen the bounded card range from the
                // clicked word so mpv cannot run past card.end.
                let path = PathBuf::from(&card.media);
                let end = if card.end > target { card.end } else { 0. };
                app.media.open(
                    PlaybackOwner::Card {
                        kind: card.kind,
                        id: card.id,
                    },
                    path,
                    target,
                    end,
                    false,
                    PlaybackMode::Normal,
                );
                app.media.session.end_handled = false;
            }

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
                app.play_card_manual();
            }

            Command::Next => {
                app.card_delete_confirm = false;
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
                    app.page_scroll.set_offset(Point::default());
                    app.save_flashcard_position()?;
                    app.play_card();
                    // Notes follow the card identity, not the list position.
                    app.sync_card_notes(window, cx);
                }
            }

            Command::Previous => {
                app.card_delete_confirm = false;
                app.index = app.history.pop().unwrap_or_else(|| {
                    if app.review_loop && app.index == 0 && !app.cards.is_empty() {
                        app.cards.len() - 1
                    } else {
                        app.index.saturating_sub(1)
                    }
                });
                app.revealed = false;
                app.page_scroll.set_offset(Point::default());
                app.save_flashcard_position()?;
                app.play_card();
                app.sync_card_notes(window, cx);
            }

            Command::Grade(grade) => {
                ensure!(
                    app.page == "flashcard" && app.due,
                    "只有在计划复习中才能评分"
                );
                let card = app.current_card().context("没有待复习卡片")?;
                ensure!(app.revealed, "请先翻面再评分");
                let original_index = app.index;
                let (due, undo) = app.lib.grade_undoable(&card, &grade)?;
                app.grade_undo = Some(app_state::GradeUndoState {
                    undo,
                    card: card.clone(),
                    index: original_index,
                    grade: grade.clone(),
                    at: Instant::now(),
                });
                app.review_session.record(&card, &grade);
                app.cards.remove(app.index);
                // A forgotten card is scheduled 10 minutes out by its real
                // due_at; it must not be pushed back into this same queue.
                if app.index >= app.cards.len() {
                    app.index = 0;
                }
                app.revealed = false;
                app.page_scroll.set_offset(Point::default());
                app.save_flashcard_position()?;
                if app.cards.is_empty() {
                    app.review_session.finish();
                }
                app.play_card();
                app.sync_card_notes(window, cx);
                app.report_status(
                    FeedbackKind::Info,
                    format!(
                        "已评分 · 下次复习：{} · 短时可按 Cmd/Ctrl+Z 撤销",
                        local_due_label(&due)
                    ),
                );
            }

            Command::UndoGrade => {
                ensure!(
                    app.page == "flashcard" && app.due && app.cards_ready(),
                    "评分范围已变化，无法撤销"
                );
                let Some(mut state) = app.grade_undo.take() else {
                    return Ok(());
                };
                if state.at.elapsed() > Duration::from_secs(10) {
                    ensure!(false, "撤销时间已过，请重新评分");
                }
                let card = state.card.clone();
                let grade = state.grade.clone();
                if let Err(error) = app.lib.undo_grade(&mut state.undo) {
                    if !state.undo.undone
                        && !error.to_string().contains("已被修改")
                        && !error.to_string().contains("已撤销")
                    {
                        app.grade_undo = Some(state);
                    }
                    return Err(error);
                }
                app.cards
                    .retain(|item| !(item.kind == card.kind && item.id == card.id));
                let index = state.index.min(app.cards.len());
                app.cards.insert(index, card.clone());
                app.index = index;
                app.revealed = true;
                app.history.clear();
                app.review_session.undo_record(&card, &grade);
                app.review_session.finished = false;
                app.review_session.summary_open = false;
                app.page_scroll.set_offset(Point::default());
                app.save_flashcard_position()?;
                app.play_card();
                app.sync_card_notes(window, cx);
                app.report_status(FeedbackKind::Info, "已撤销上一评分".into());
            }

            Command::EndReviewSession => {
                ensure!(app.page == "flashcard", "请先打开闪卡复习");
                app.review_session.finish();
                app.report_status(
                    FeedbackKind::Info,
                    "本轮复习已结束，可查看总结或再练薄弱卡".into(),
                );
            }

            Command::WeakCardsPractice => {
                ensure!(app.page == "flashcard", "请先打开闪卡复习");
                let weak = app.review_session.weak.clone();
                ensure!(!weak.is_empty(), "本轮没有薄弱卡需要再练");
                app.grade_undo = None;
                app.cards = weak;
                app.index = 0;
                app.history.clear();
                app.revealed = false;
                app.page_scroll.set_offset(Point::default());
                app.review_session.reset();
                app.review_session.start();
                app.reset_card_notes(window, cx);
                app.sync_card_notes(window, cx);
                app.play_card();
                app.report_status(
                    FeedbackKind::Info,
                    format!("开始再练 {} 张薄弱卡", app.cards.len()),
                );
            }

            Command::CloseReviewSummary => {
                app.review_session.summary_open = false;
                app.review_session.reset();
                app.report_status(FeedbackKind::Info, "本轮复习已结束".into());
            }

            Command::EditCard => {
                let card = app.current_card().context("没有可编辑的卡片")?;
                app.composer_open = false;
                app.audio.clip_draft_source = None;
                app.set(crate::InputKey::Front, card.front.clone(), window, cx);
                app.set(crate::InputKey::Back, card.back.clone(), window, cx);
                app.editing = Some(card);
                app.page_scroll.set_offset(Point::default());
                app.inputs
                    .textarea(crate::InputKey::Front)
                    .update(cx, |input, cx| input.focus(window, cx));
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
                app.audio.clip_draft_source = None;
                app.set(crate::InputKey::Front, String::new(), window, cx);
                app.set(crate::InputKey::Back, String::new(), window, cx);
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
                window.focus(&app.focus, cx);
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

            Command::CardNoteToggle => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                if app.card_notes.open {
                    app.card_notes.open = false;
                    app.card_notes.adding_annotation = false;
                    app.card_notes.editing_annotation = None;
                    app.card_notes.scroll_request = None;
                    app.card_notes.scroll_armed = false;
                    *app.card_notes.panel_bounds.borrow_mut() = None;
                    app.clear_card_annotation_form(window, cx);
                } else {
                    let card = app.current_card().context("当前没有闪卡")?;
                    ensure!(
                        app.revealed && !app.card_blind_active_for(&card),
                        "请先翻面再查看笔记"
                    );
                    app.reload_card_notes(window, cx);
                    app.card_notes.open = true;
                    app.reveal_card_notes_panel(window, cx, false);
                }
            }

            Command::CardNoteEdit => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(
                    app.revealed && !app.card_blind_active_for(&card),
                    "请先翻面再查看笔记"
                );
                app.reload_card_notes(window, cx);
                app.card_notes.open = true;
                app.reveal_card_notes_panel(window, cx, false);
                let focus = app
                    .inputs
                    .textarea(crate::InputKey::CardNote)
                    .read(cx)
                    .focus_handle(cx);
                window.focus(&focus, cx);
            }

            Command::CardNoteSave => {
                let card = app.current_card().context("当前没有闪卡")?;
                let note = app.value(crate::InputKey::CardNote, cx);
                clarora_gpui::annotations::save_card_note(&app.lib, &card.kind, &card.id, &note)?;
                let note = note.trim().to_string();
                app.card_notes.loaded_target = Some(clarora_gpui::annotations::card_target_id(
                    &card.kind, &card.id,
                ));
                app.card_notes.note = note.clone();
                app.set(crate::InputKey::CardNote, note.clone(), window, cx);
                window.focus(&app.focus, cx);
                app.report_status(
                    FeedbackKind::Info,
                    if note.is_empty() {
                        "已清空本卡笔记".into()
                    } else {
                        "本卡笔记已保存".into()
                    },
                );
            }

            Command::CardNoteDelete => {
                ensure!(
                    matches!(app.page.as_str(), "flashcard" | "discover"),
                    "请先打开闪卡"
                );
                let card = app.current_card().context("当前没有闪卡")?;
                clarora_gpui::annotations::save_card_note(&app.lib, &card.kind, &card.id, "")?;
                app.card_notes.loaded_target = Some(clarora_gpui::annotations::card_target_id(
                    &card.kind, &card.id,
                ));
                app.card_notes.note.clear();
                app.set(crate::InputKey::CardNote, String::new(), window, cx);
                window.focus(&app.focus, cx);
                app.report_status(FeedbackKind::Info, "已删除本卡笔记".into());
            }

            Command::CardNoteCopy => {
                let card = app.current_card().context("当前没有闪卡")?;
                let note = if app.card_notes.open {
                    app.value(crate::InputKey::CardNote, cx)
                } else {
                    app.card_notes.note.clone()
                };
                // ChineseFirst hides the English front before reveal; copied
                // notes must not leak it (nor annotations quoting it).
                let zh_front_active = app.card_play_mode.is_chinese_first()
                    && !app.revealed
                    && !card.back.trim().is_empty();
                let body = clarora_gpui::annotations::export_card_markdown(
                    if zh_front_active { "" } else { &card.front },
                    &card.back,
                    &note,
                    if zh_front_active {
                        &[]
                    } else {
                        &app.card_notes.annotations
                    },
                    app.ui_lang,
                );
                cx.write_to_clipboard(ClipboardItem::new_string(body));
                app.report_status(FeedbackKind::Info, "已复制本卡笔记与批注 Markdown".into());
            }

            Command::CardAnnotationAdd => {
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(
                    app.revealed && !app.card_blind_active_for(&card),
                    "请先翻面再添加批注"
                );
                let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
                if app.card_notes.loaded_target.as_deref() != Some(target.as_str()) {
                    app.sync_card_notes(window, cx);
                }
                if app.card_notes.adding_annotation && app.card_notes.editing_annotation.is_none() {
                    // Second press collapses the inline form without saving.
                    app.card_notes.adding_annotation = false;
                    app.clear_card_annotation_form(window, cx);
                    window.focus(&app.focus, cx);
                    return Ok(());
                }
                app.card_notes.open = true;
                app.card_notes.adding_annotation = true;
                app.card_notes.editing_annotation = None;
                app.clear_card_annotation_form(window, cx);
                // Prefer a live selection on the card front; fall back to a
                // copied fragment of this card's front so the user doesn't
                // have to retype the phrase.
                let selected = app
                    .subtitle_text
                    .borrow()
                    .card_selection()
                    .or_else(|| {
                        cx.read_from_clipboard()
                            .and_then(|item| item.text())
                            .map(|text| text.trim().to_string())
                    })
                    .filter(|text| !text.is_empty() && text.chars().count() <= 200)
                    .and_then(|text| {
                        clarora_gpui::annotations::quote_byte_range(&card.front, &text)
                            .map(|range| card.front[range].to_string())
                    });
                let focus = match &selected {
                    Some(quote) => {
                        app.set(
                            crate::InputKey::CardAnnotationQuote,
                            quote.clone(),
                            window,
                            cx,
                        );
                        app.inputs
                            .textarea(crate::InputKey::CardAnnotationNote)
                            .read(cx)
                            .focus_handle(cx)
                    }
                    None => app.inputs[crate::InputKey::CardAnnotationQuote]
                        .read(cx)
                        .focus_handle(cx),
                };
                window.focus(&focus, cx);
                app.reveal_card_notes_panel(window, cx, true);
            }

            Command::CardAnnotationFromSelection(raw) => {
                let card = app.current_card().context("当前没有闪卡")?;
                ensure!(
                    app.revealed && !app.card_blind_active_for(&card),
                    "请先翻面再添加批注"
                );
                let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
                if app.card_notes.loaded_target.as_deref() != Some(target.as_str()) {
                    app.sync_card_notes(window, cx);
                }
                app.assistant.offer = None;
                app.subtitle_text.borrow_mut().clear();
                let trimmed = raw.trim();
                let quote = clarora_gpui::annotations::quote_byte_range(&card.front, trimmed)
                    .map(|range| card.front[range].to_string())
                    .unwrap_or_else(|| trimmed.to_string());
                ensure!(!quote.is_empty(), "请先选中要批注的单词或短语");
                app.card_notes.open = true;
                app.card_notes.adding_annotation = true;
                let existing = app
                    .card_notes
                    .annotations
                    .iter()
                    .find(|annotation| annotation.quote.trim().eq_ignore_ascii_case(&quote))
                    .cloned();
                match existing {
                    Some(annotation) => {
                        app.card_notes.editing_annotation = Some(annotation.id);
                        app.set(
                            crate::InputKey::CardAnnotationQuote,
                            annotation.quote,
                            window,
                            cx,
                        );
                        app.set(
                            crate::InputKey::CardAnnotationNote,
                            annotation.note,
                            window,
                            cx,
                        );
                    }
                    None => {
                        app.card_notes.editing_annotation = None;
                        app.set(crate::InputKey::CardAnnotationQuote, quote, window, cx);
                        app.set(
                            crate::InputKey::CardAnnotationNote,
                            String::new(),
                            window,
                            cx,
                        );
                    }
                }
                let focus = app
                    .inputs
                    .textarea(crate::InputKey::CardAnnotationNote)
                    .read(cx)
                    .focus_handle(cx);
                window.focus(&focus, cx);
                app.reveal_card_notes_panel(window, cx, true);
            }

            Command::CardAnnotationEdit(id) => {
                let card = app.current_card().context("当前没有闪卡")?;
                let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
                if app.card_notes.loaded_target.as_deref() != Some(target.as_str()) {
                    app.sync_card_notes(window, cx);
                }
                let annotation = app
                    .card_notes
                    .annotations
                    .iter()
                    .find(|annotation| annotation.id == id)
                    .cloned()
                    .context("批注已不存在；请重新添加")?;
                app.card_notes.open = true;
                app.card_notes.adding_annotation = true;
                app.card_notes.editing_annotation = Some(annotation.id.clone());
                app.set(
                    crate::InputKey::CardAnnotationQuote,
                    annotation.quote,
                    window,
                    cx,
                );
                app.set(
                    crate::InputKey::CardAnnotationNote,
                    annotation.note,
                    window,
                    cx,
                );
                let focus = app.inputs[crate::InputKey::CardAnnotationQuote]
                    .read(cx)
                    .focus_handle(cx);
                window.focus(&focus, cx);
                app.reveal_card_notes_panel(window, cx, true);
            }

            Command::CardAnnotationCancel => {
                app.card_notes.adding_annotation = false;
                app.card_notes.editing_annotation = None;
                app.clear_card_annotation_form(window, cx);
                window.focus(&app.focus, cx);
            }

            Command::CardAnnotationSave => {
                let card = app.current_card().context("当前没有闪卡")?;
                let target = clarora_gpui::annotations::card_target_id(&card.kind, &card.id);
                ensure!(
                    app.card_notes.loaded_target.as_deref() == Some(target.as_str()),
                    "卡片已切换，请重新编辑批注"
                );
                let quote = app
                    .value(crate::InputKey::CardAnnotationQuote, cx)
                    .trim()
                    .to_string();
                let note = app
                    .value(crate::InputKey::CardAnnotationNote, cx)
                    .trim()
                    .to_string();
                ensure!(!quote.is_empty(), "请填写重点短语或词块");
                ensure!(!note.is_empty(), "请填写这条短语的批注");
                let mut annotation = match app.card_notes.editing_annotation.clone() {
                    Some(id) => {
                        // Editing keeps the row's original target and timeline
                        // anchor: a legacy card note merged into a linked card
                        // stays card-scoped, and a media note stays on media.
                        let mut annotation = app
                            .card_notes
                            .annotations
                            .iter()
                            .find(|annotation| annotation.id == id)
                            .cloned()
                            .context("批注已不存在；请重新添加")?;
                        // The source may have disappeared since this row was
                        // cached (restore or external cleanup). Keep the note
                        // by falling back to the card target instead of
                        // recreating an invisible media annotation.
                        if annotation.target_kind != clarora_gpui::annotations::CARD
                            && !matches!(
                                clarora_gpui::annotations::resolve_card_target(
                                    &app.lib, &card.kind, &card.id,
                                )?,
                                clarora_gpui::annotations::CardAnnotationTarget::LinkedMedia { .. }
                            )
                        {
                            annotation.target_kind = clarora_gpui::annotations::CARD.into();
                            annotation.target_id = target.clone();
                            annotation.start = 0.;
                            annotation.end = 0.;
                        }
                        annotation.quote = quote;
                        annotation.note = note;
                        annotation.updated_at = clarora_gpui::data::now();
                        annotation
                    }
                    None => match clarora_gpui::annotations::resolve_card_target(
                        &app.lib, &card.kind, &card.id,
                    )? {
                        clarora_gpui::annotations::CardAnnotationTarget::LinkedMedia {
                            target_kind,
                            target_id,
                            start,
                            end,
                        } => clarora_gpui::annotations::Annotation::new(
                            &target_kind,
                            &target_id,
                            &clarora_gpui::annotations::Anchor {
                                start,
                                end,
                                quote: quote.clone(),
                                cue_text: card.front.trim().into(),
                            },
                            &note,
                        ),
                        clarora_gpui::annotations::CardAnnotationTarget::CardOnly { .. } => {
                            clarora_gpui::annotations::Annotation::new(
                                clarora_gpui::annotations::CARD,
                                &target,
                                &clarora_gpui::annotations::Anchor {
                                    start: 0.,
                                    end: 0.,
                                    quote: quote.clone(),
                                    cue_text: card.front.trim().into(),
                                },
                                &note,
                            )
                        }
                    },
                };
                annotation.updated_at = clarora_gpui::data::now();
                clarora_gpui::annotations::save(&app.lib, &annotation)?;
                refresh_media_annotation_cache(app, &annotation.target_kind, &annotation.target_id);
                app.card_notes.adding_annotation = false;
                app.card_notes.editing_annotation = None;
                app.clear_card_annotation_form(window, cx);
                app.reload_card_annotations();
                window.focus(&app.focus, cx);
                app.report_status(FeedbackKind::Info, "短语批注已保存".into());
            }

            Command::CardAnnotationDelete(id) => {
                let deleted = app
                    .card_notes
                    .annotations
                    .iter()
                    .find(|annotation| annotation.id == id)
                    .cloned();
                clarora_gpui::annotations::delete(&app.lib, &id)?;
                if let Some(annotation) = deleted {
                    refresh_media_annotation_cache(
                        app,
                        &annotation.target_kind,
                        &annotation.target_id,
                    );
                }
                if app.card_notes.editing_annotation.as_deref() == Some(id.as_str()) {
                    app.card_notes.adding_annotation = false;
                    app.card_notes.editing_annotation = None;
                    app.clear_card_annotation_form(window, cx);
                }
                app.reload_card_annotations();
                window.focus(&app.focus, cx);
                app.report_status(FeedbackKind::Info, "短语批注已删除".into());
            }

            Command::CardDeletePrompt => {
                ensure!(app.current_card().is_some(), "当前没有闪卡");
                ensure!(app.page != "discover", "随便学学中不能删除闪卡");
                app.card_delete_confirm = true;
            }

            Command::CardDeleteCancel => {
                app.card_delete_confirm = false;
            }

            Command::CardDeleteConfirm => {
                let card = app.current_card().context("当前没有闪卡")?;
                app.card_delete_confirm = false;
                // Stop the card clip before removing the row and exported file.
                app.card_playback.clear();
                app.media.release();
                app.lib.delete_card(&card)?;
                app.clip_catalog = clip_marks::Catalog::load(&app.lib)?;
                app.refresh_saved_ranges();
                let removed = app.index;
                if removed < app.cards.len() {
                    app.cards.remove(removed);
                }
                app.history.retain(|index| *index != removed);
                for index in &mut app.history {
                    if *index > removed {
                        *index -= 1;
                    }
                }
                if app.cards.is_empty() {
                    app.index = 0;
                } else if app.index >= app.cards.len() {
                    app.index = app.cards.len() - 1;
                }
                app.revealed = false;
                app.editing = None;
                app.card_context = app_state::CardContextState::default();
                app.reset_card_notes(window, cx);
                app.save_flashcard_position()?;
                app.loads.play_pending = true;
                app.refresh();
                app.play_card();
                app.sync_card_notes(window, cx);
                app.report_status(FeedbackKind::Info, "已删除闪卡并取消收藏".into());
            }

            Command::JumpCardSource => {
                let source = app
                    .card_context
                    .source
                    .clone()
                    .context("这张闪卡没有可跳转的原文")?;
                let from_delete_confirm = app.card_delete_confirm;
                app.card_delete_confirm = false;
                match source {
                    app_state::CardSourceLink::Audio {
                        audio_id,
                        practice_id,
                        start,
                    } => {
                        let rows = app.lib.rows(
                            "SELECT id,practice_id,audio_uri FROM listening_audios WHERE id=?",
                            &[audio_id.clone().into()],
                        )?;
                        let Some(row) = rows.first().cloned() else {
                            app.report_status(
                                FeedbackKind::Error,
                                "原音频已不在音频库中，无法跳转原文".into(),
                            );
                            return Ok(());
                        };
                        let path = PathBuf::from(text(&row, "audio_uri"));
                        if !path.is_file() {
                            app.report_status(
                                FeedbackKind::Error,
                                "原音频文件已不存在，无法跳转原文".into(),
                            );
                            return Ok(());
                        }
                        app.lib.set_setting("library_group", &practice_id)?;
                        app.audio.practice_id = practice_id;
                        app.handle(Action::Page("listening".into()), window, cx);
                        stamp_jump_history_confirm(app, from_delete_confirm);
                        app.open_audio(&row);
                        app.audio.pending_repeat_pause = Some(true);
                        app.audio.pending_repeat_position = Some(start);
                        app.media.player.set("pause", "yes");
                        app.media.player.command([
                            "seek".into(),
                            start.to_string(),
                            "absolute+exact".into(),
                        ]);
                        app.report_status(FeedbackKind::Info, "已定位到原文音频片段".into());
                    }
                    app_state::CardSourceLink::Video { path, start } => {
                        let videos = video_library::Collection::load_read_only(&app.lib)?;
                        let Some(path) = videos.resolve_media_path(&path) else {
                            app.report_status(
                                FeedbackKind::Error,
                                "原视频已不在视频库中，无法跳转原文".into(),
                            );
                            return Ok(());
                        };
                        if !path.is_file() {
                            app.report_status(
                                FeedbackKind::Error,
                                "原视频文件已不存在，无法跳转原文".into(),
                            );
                            return Ok(());
                        }
                        app.handle(Action::Page("video".into()), window, cx);
                        stamp_jump_history_confirm(app, from_delete_confirm);
                        if app.open_at(path, start, true) {
                            app.video.tools_open = false;
                            app.report_status(FeedbackKind::Info, "已定位到原文视频片段".into());
                        }
                    }
                }
            }

            Command::Suspend(suspend) => {
                let card = app.current_card().context("当前没有卡片")?;
                app.save_flashcard_position()?;
                app.lib.db()?.execute("INSERT INTO review_schedule(card_kind,card_id,suspended) VALUES(?,?,?) ON CONFLICT(card_kind,card_id) DO UPDATE SET suspended=excluded.suspended",rusqlite::params![card.kind,card.id,i32::from(suspend)])?;
                app.card_context.suspended = suspend;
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

/// `JumpCardSource` dismisses the delete panel before navigating. The history
/// entry is created inside `navigate`, so stamp the pre-jump state afterwards;
/// coming back then restores the card and its open confirmation.
fn stamp_jump_history_confirm(app: &mut AppView, from_delete_confirm: bool) {
    if let Some(entry) = app
        .nav_history
        .last_mut()
        .filter(|entry| entry.page == "flashcard")
    {
        entry.card_delete_confirm = from_delete_confirm;
    }
}

/// Convert the UTC timestamp stored in `review_schedule.due_at` to a local
/// display label. Never show the raw UTC database string to the learner.
fn local_due_label(raw: &str) -> String {
    let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw.trim(), "%Y-%m-%d %H:%M:%S") else {
        return raw.to_string();
    };
    let local = naive.and_utc().with_timezone(&chrono::Local);
    let today = chrono::Local::now().date_naive();
    let date = local.date_naive();
    if date == today {
        format!("今天 {}", local.format("%H:%M"))
    } else if Some(date) == today.succ_opt() {
        format!("明天 {}", local.format("%H:%M"))
    } else if some_year(date) == some_year(today) {
        local.format("%m-%d %H:%M").to_string()
    } else {
        local.format("%Y-%m-%d %H:%M").to_string()
    }
}

fn some_year(date: chrono::NaiveDate) -> i32 {
    use chrono::Datelike;
    date.year()
}

/// Keep an open audio/video note cache in step with a card-side edit.
fn refresh_media_annotation_cache(app: &mut AppView, target_kind: &str, target_id: &str) {
    if target_kind == clarora_gpui::annotations::AUDIO && app.audio.current_id == target_id {
        app.reload_annotations();
    }
    if target_kind == clarora_gpui::annotations::VIDEO && app.video.annotation_instance == target_id
    {
        app.refresh_video_annotations();
    }
}

pub(super) fn enter(app: &mut AppView) {
    if matches!(app.page.as_str(), "discover" | "flashcard") {
        app.play_card();
    }
}
