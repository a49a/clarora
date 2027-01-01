//! Library commands own their action effects and execution.
use super::*;
pub(super) enum Command {
    Practice(String),
    LibrarySelect {
        id: String,
        reveal: bool,
    },
    LibraryRenameAudio(String),
    LibraryCommitRename,
    LibraryCancelRename,
    LibraryTool(String),
    LibrarySaveName,
    LibraryFilter(u8),
    LibrarySort(u8),
    LibraryBatch,
    LibraryShowSources,
    LibraryStar(String),
    LibraryStudyStarred,
    LibrarySelectAll,
    LibraryReset,
    LibraryMove(String),
    LibraryDelete(Vec<String>),
    LibraryConfirmDelete(String),
    LibraryDeleteGroup,
    LibraryStudy(bool),
    MergeAudios,
    CheckAudio(String),
    ScanShortAudioMerge,
    ToggleShortAudioCandidate(String),
    SelectAllShortAudioCandidates(bool),
    DismissShortAudioMerge,
    ConfirmShortAudioMerge,
    OpenMergeManage(String),
    CloseMergeManage,
    SetMergeMemberDecision {
        id: String,
        decision: clarora_gpui::audio_tools::MergeMemberDecision,
    },
    PreviewMergeMember(String),
    AudioDiscoverOpen,
    AudioDiscoverToggle,
    DiscoverCategory(clarora_gpui::audio_discover::Category),
    DiscoverSearch,
    DiscoverClearSearch,
    DiscoverOpenFeed(String),
    DiscoverBackToShows,
    DiscoverToggleTargetGroup,
    DiscoverPreview {
        show_title: String,
        episode: Box<clarora_gpui::audio_discover::PodcastEpisode>,
    },
    DiscoverStopPreview,
    DiscoverImportEpisode {
        show_title: String,
        episode: Box<clarora_gpui::audio_discover::PodcastEpisode>,
    },
    DiscoverStudyImported,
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
            Command::Practice(key) => {
                ensure!(
                    app.audio.practices.iter().any(|r| text(r, "id") == key),
                    "练习组不存在"
                );
                app.lib.set_setting("library_group", &key)?;
                app.audio.practice_id = key;
                app.audio.note_open = false;
                app.audio.library.cancel_rename();
                app.audio.checked.clear();
                app.audio.library.selected.clear();
                app.audio.library.filter = 0;
                app.audio.library.tool.clear();
                app.audio.library.pending_delete.clear();
                app.audio.library.short_merge = None;
                app.audio.short_merge_scan = None;
                app.set(crate::InputKey::LibrarySearch, "", window, cx);
                app.refresh();
            }

            Command::LibrarySelect { id: key, reveal } => {
                ensure!(
                    app.audio
                        .audios
                        .iter()
                        .any(|r| text(r, "id") == key
                            && text(r, "practice_id") == app.audio.practice_id),
                    "音频已不存在"
                );
                if app
                    .audio
                    .library
                    .renaming
                    .as_ref()
                    .is_some_and(|target| target.id != key)
                {
                    app.audio.library.cancel_rename();
                }
                if app.audio.library.selected != key {
                    app.audio.library.preview.clear();
                    app.audio.library.subtitle_count = 0;
                }
                app.audio.library.selected = key;
                if reveal {
                    app.audio.library.tool = "detail".into();
                    app.page_scroll.set_offset(point(px(0.), px(0.)));
                }
                app.audio.library.pending_delete.clear();
                app.refresh();
            }

            Command::LibraryRenameAudio(key) => {
                ensure!(app.page == "library", "请先返回音频管理");
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let name = app.audio.library.begin_rename(
                    &app.audio.practice_id,
                    &app.audio.audios,
                    &key,
                )?;
                // Preserve the list's position when details already precede it in a narrow window.
                if app.audio.library.tool != "detail" {
                    app.audio.library.tool.clear();
                }
                app.audio.library.pending_delete.clear();
                let query = app.value(crate::InputKey::LibrarySearch, cx);
                if !app
                    .audio
                    .library
                    .visible(&app.audio.audios, &app.audio.practice_id, &query)
                    .iter()
                    .any(|r| text(r, "id") == key)
                {
                    app.audio.library.filter = 0;
                    app.set(crate::InputKey::LibrarySearch, "", window, cx);
                }
                app.refresh();
                app.set(crate::InputKey::LibraryAudioName, name, window, cx);
                app.inputs[crate::InputKey::LibraryAudioName]
                    .update(cx, |state, cx| state.focus(window, cx));
                cx.on_next_frame(window, move |this, window, cx| {
                    if this.page == "library"
                        && this
                            .audio
                            .library
                            .renaming
                            .as_ref()
                            .is_some_and(|t| t.id == key)
                    {
                        let query = this.value(crate::InputKey::LibrarySearch, cx);
                        if let Some(index) = this
                            .audio
                            .library
                            .visible(&this.audio.audios, &this.audio.practice_id, &query)
                            .iter()
                            .position(|r| text(r, "id") == key)
                        {
                            this.audio.library_scroll.scroll_to_item(index);
                        }
                        this.inputs[crate::InputKey::LibraryAudioName]
                            .update(cx, |state, cx| state.focus(window, cx));
                        window.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
                        cx.notify();
                    }
                });
            }

            Command::LibraryCommitRename => {
                ensure!(app.page == "library", "请先返回音频管理");
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let name = app.value(crate::InputKey::LibraryAudioName, cx);
                app.audio
                    .library
                    .save_rename(&app.lib, &app.audio.practice_id, &name)?;
                app.refresh();
                window.focus(&app.focus, cx);
                app.report_status(FeedbackKind::Info, "名称已保存".into());
            }

            Command::LibraryCancelRename => {
                app.audio.library.cancel_rename();
                window.focus(&app.focus, cx);
            }

            Command::LibraryTool(tool) => {
                app.audio.library.cancel_rename();
                app.audio.library.pending_delete.clear();
                let name = match tool.as_str() {
                    "group-new" => audio_library::default_practice_name(
                        &app.audio.practices,
                        chrono::Local::now().date_naive(),
                    ),
                    "group-rename" => app
                        .audio
                        .practices
                        .iter()
                        .find(|r| text(r, "id") == app.audio.practice_id)
                        .map(|r| text(r, "name"))
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                app.set(crate::InputKey::LibraryName, name, window, cx);
                app.audio.library.tool = tool;
                app.page_scroll.set_offset(point(px(0.), px(0.)));
                let field = if app.audio.library.tool == "tts" {
                    Some(crate::InputKey::TtsText)
                } else if ["group-new", "group-rename"].contains(&app.audio.library.tool.as_str()) {
                    Some(crate::InputKey::LibraryName)
                } else {
                    None
                };
                if let Some(field) = field {
                    app.inputs.focus(field, window, cx);
                }
            }

            Command::LibrarySaveName => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let name = app.value(crate::InputKey::LibraryName, cx);
                match app.audio.library.tool.as_str() {
                    "group-new" => {
                        ensure!(
                            !name.trim().is_empty() && name.chars().count() <= 120,
                            "名称需为 1–120 字"
                        );
                        ensure!(
                            !app.audio
                                .practices
                                .iter()
                                .any(|r| text(r, "name").trim().eq_ignore_ascii_case(name.trim())),
                            "已有同名练习组，请直接选择或换一个名称"
                        );
                        app.audio.practice_id = app.lib.practice(name.trim())?;
                        app.audio.checked.clear();
                        app.audio.library.selected.clear();
                        app.audio.library.filter = 0;
                        app.set(crate::InputKey::LibrarySearch, "", window, cx);
                    }
                    "group-rename" => app.lib.rename_practice(&app.audio.practice_id, &name)?,
                    _ => anyhow::bail!("请重新打开练习组设置"),
                }
                app.lib
                    .set_setting("library_group", &app.audio.practice_id)?;
                app.audio.library.tool.clear();
                app.refresh();
                app.report_status(FeedbackKind::Info, "练习组已保存".into());
            }

            Command::LibraryFilter(filter) => {
                app.audio.library.filter = filter;
            }

            Command::LibrarySort(sort) => {
                app.audio.library.sort = sort;
            }

            Command::LibraryBatch => {
                app.audio.library.batch = !app.audio.library.batch;
                app.audio.checked.clear();
                app.audio.library.pending_delete.clear();
            }

            Command::LibraryShowSources => {
                app.audio.library.show_sources = !app.audio.library.show_sources;
                app.audio.library.cancel_rename();
                app.audio.checked.clear();
                app.refresh();
            }

            Command::LibraryStar(key) => {
                ensure!(
                    app.audio
                        .audios
                        .iter()
                        .any(|r| text(r, "id") == key
                            && text(r, "practice_id") == app.audio.practice_id),
                    "音频不属于当前练习组"
                );
                let starred = app.lib.toggle_audio_star(&key)?;
                app.refresh();
                app.report_status(
                    FeedbackKind::Info,
                    if starred {
                        "已加星标，可用“星标”筛选或“复习星标”".into()
                    } else {
                        "已取消星标".into()
                    },
                );
            }

            Command::LibraryStudyStarred => {
                app.audio.library.filter = 3;
                app.set(crate::InputKey::LibrarySearch, "", window, cx);
                let first = app
                    .audio
                    .library
                    .visible(&app.audio.audios, &app.audio.practice_id, "")
                    .first()
                    .map(|r| text(r, "id"));
                ensure!(
                    first.is_some(),
                    "当前练习组还没有星标音频；先点音频左侧的 ☆"
                );
                app.audio.starred_review = true;
                app.handle(Action::Audio(first.unwrap()), window, cx);
            }

            Command::LibraryReset => {
                app.audio.library.filter = 0;
                app.set(crate::InputKey::LibrarySearch, "", window, cx);
            }

            Command::LibrarySelectAll => {
                let ids = app
                    .audio
                    .library
                    .visible(
                        &app.audio.audios,
                        &app.audio.practice_id,
                        &app.value(crate::InputKey::LibrarySearch, cx),
                    )
                    .into_iter()
                    .map(|r| text(r, "id"))
                    .collect::<Vec<_>>();
                if !ids.is_empty() && ids.iter().all(|id| app.audio.checked.contains(id)) {
                    for id in ids {
                        app.audio.checked.remove(&id);
                    }
                } else {
                    app.audio.checked.extend(ids);
                }
                app.audio.library.pending_delete.clear();
            }

            Command::LibraryMove(destination) => {
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let ids = audio_library::scoped_ids(
                    &app.audio.audios,
                    &app.audio.practice_id,
                    &app.audio.checked,
                );
                app.lib
                    .move_audio_records(&app.audio.practice_id, &destination, &ids)?;
                app.audio.checked.clear();
                app.audio.library.tool.clear();
                app.refresh();
                app.report_status(FeedbackKind::Info, format!("已移动 {} 条音频", ids.len()));
            }

            Command::LibraryDelete(ids) => {
                app.open_audio_remove_dialog(ids, window, cx)?;
            }

            Command::LibraryConfirmDelete(group) => {
                ensure!(window.has_active_dialog(cx), "请先打开音频移除确认弹框");
                ensure!(
                    app.page == "library" && app.audio.practice_id == group,
                    "练习组已切换，请取消后重新选择音频"
                );
                ensure!(!app.tasks.foreground.is_running(), "请等待当前任务完成");
                let ids = app.audio.library.pending_delete.clone();
                app.lib.delete_audio_records(&group, &ids)?;
                // A card linked to a deleted source falls back to card-scoped
                // annotations; re-resolve instead of keeping the media target.
                app.card_notes.loaded_target = None;
                app.audio.checked.clear();
                app.audio.library.pending_delete.clear();
                app.audio.library.tool.clear();
                app.refresh();
                app.report_status(
                    FeedbackKind::Info,
                    format!("已移除 {} 条记录，附件文件保留", ids.len()),
                );
            }

            Command::LibraryDeleteGroup => {
                app.open_audio_group_delete_dialog(window, cx)?;
            }

            Command::LibraryStudy(paused) => {
                app.audio.starred_review = false;
                let key = app.audio.library.selected.clone();
                ensure!(
                    app.audio
                        .audios
                        .iter()
                        .any(|r| text(r, "id") == key
                            && text(r, "practice_id") == app.audio.practice_id),
                    "请先选择音频"
                );
                app.audio.blind.enabled = false;
                app.handle(Action::Audio(key), window, cx);
                if paused {
                    app.media.player.set("pause", "yes");
                }
            }

            Command::CheckAudio(key) => {
                ensure!(
                    app.audio
                        .audios
                        .iter()
                        .any(|r| text(r, "id") == key
                            && text(r, "practice_id") == app.audio.practice_id),
                    "音频不属于当前组"
                );
                app.audio.library.pending_delete.clear();
                if !app.audio.checked.insert(key.clone()) {
                    app.audio.checked.remove(&key);
                }
            }

            Command::MergeAudios => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再合并"
                );
                let rows = app.audio.library.ordered_checked(
                    &app.audio.audios,
                    &app.audio.practice_id,
                    &app.audio.checked,
                );
                ensure!(rows.len() >= 2, "请至少勾选两条音频");
                let group = app.audio.practice_id.clone();
                app.begin_scoped(
                    TaskScope::Application,
                    "正在合并音频与字幕…",
                    move |lib, cancel, _| {
                        Ok(Outcome::AudioMerged(clarora_gpui::audio_tools::merge(
                            &lib, &rows, &group, &cancel,
                        )?))
                    },
                );
            }

            Command::ScanShortAudioMerge => {
                ensure!(!app.audio.practice_id.is_empty(), "请先选择练习组");
                let group = app.audio.practice_id.clone();
                app.start_short_merge_scan(&group, true);
                app.report_status(FeedbackKind::Info, "正在扫描组内短音频（≤ 10 秒）…".into());
            }

            Command::ToggleShortAudioCandidate(id) => {
                if let Some(suggestion) = app.audio.library.short_merge.as_mut()
                    && suggestion.group == app.audio.practice_id
                    && suggestion.items.iter().any(|item| item.id == id)
                    && !suggestion.selected.insert(id.clone())
                {
                    suggestion.selected.remove(&id);
                }
            }

            Command::SelectAllShortAudioCandidates(select_all) => {
                if let Some(suggestion) = app.audio.library.short_merge.as_mut()
                    && suggestion.group == app.audio.practice_id
                {
                    suggestion.selected.clear();
                    if select_all {
                        suggestion.selected.extend(
                            suggestion
                                .items
                                .iter()
                                .take(500)
                                .map(|item| item.id.clone()),
                        );
                    }
                }
            }

            Command::DismissShortAudioMerge => {
                if let Some(suggestion) = app.audio.library.short_merge.as_mut() {
                    suggestion.dismissed = true;
                }
                if app.audio.library.tool == "merge-suggest" {
                    app.audio.library.tool.clear();
                }
            }

            Command::ConfirmShortAudioMerge => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再合并"
                );
                let group = app.audio.practice_id.clone();
                let suggestion = app
                    .audio
                    .library
                    .short_merge
                    .as_ref()
                    .filter(|s| s.group == group)
                    .context("当前组没有待核对的短音频合并方案")?;
                let rows = suggestion
                    .items
                    .iter()
                    .filter(|item| suggestion.selected.contains(&item.id))
                    .filter_map(|item| {
                        app.audio
                            .audios
                            .iter()
                            .find(|r| text(r, "id") == item.id && text(r, "practice_id") == group)
                            .cloned()
                    })
                    .collect::<Vec<_>>();
                ensure!(
                    (2..=500).contains(&rows.len()),
                    "请勾选 2–500 条短音频后再合并"
                );
                app.begin_scoped(
                    TaskScope::Application,
                    "正在合并短音频与字幕…",
                    move |lib, cancel, _| {
                        Ok(Outcome::AudioMerged(clarora_gpui::audio_tools::merge(
                            &lib, &rows, &group, &cancel,
                        )?))
                    },
                );
            }

            Command::OpenMergeManage(target_id) => {
                ensure!(
                    app.audio.library.merges.source_count(&target_id) > 0,
                    "所选音频不是合并音频"
                );
                let row = app
                    .audio
                    .audios
                    .iter()
                    .find(|r| text(r, "id") == target_id)
                    .cloned()
                    .context("合并音频已不存在")?;
                let group = text(&row, "practice_id");
                let target_name = text(&row, "name");
                // Capture current playback timestamp if this merged audio is currently loaded.
                let active_time = if app.audio.current_id == target_id
                    && app.media.session.is_audio(&target_id)
                {
                    let pos = app.media.player.snapshot().position;
                    (pos.is_finite() && pos >= 0.).then_some(pos)
                } else {
                    None
                };
                app.stop_merge_member_preview();
                if app.audio.practice_id != group {
                    app.audio.practice_id = group.clone();
                }
                if app.page != "library" {
                    app.page = "library".into();
                }
                app.audio.library.selected = target_id.clone();
                app.audio.library.tool = "merge-manage".into();
                app.audio.library.merge_manage = None;
                app.start_merge_manage_scan(&target_id, &target_name, &group, active_time);
            }

            Command::CloseMergeManage => {
                app.stop_merge_member_preview();
                app.audio.merge_manage_scan = None;
                app.audio.library.merge_manage = None;
                if app.audio.library.tool == "merge-manage" {
                    app.audio.library.tool.clear();
                }
            }

            Command::SetMergeMemberDecision { id, decision } => {
                if decision == clarora_gpui::audio_tools::MergeMemberDecision::Keep {
                    if let Some(manage) = app.audio.library.merge_manage.as_mut() {
                        manage.pending_action = None;
                    }
                    return Ok(());
                }
                let confirmed = app
                    .audio
                    .library
                    .merge_manage
                    .as_ref()
                    .is_some_and(|m| m.is_pending(&id, decision));
                if !confirmed {
                    if let Some(manage) = app.audio.library.merge_manage.as_mut() {
                        manage.pending_action = Some((id, decision));
                    }
                    return Ok(());
                }
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再操作"
                );
                let (target_id, group, keep_ids, delete_ids) = {
                    let manage = app
                        .audio
                        .library
                        .merge_manage
                        .as_mut()
                        .context("当前未打开合并片段管理")?;
                    manage.pending_action = None;
                    let keep_ids: Vec<String> = manage
                        .items
                        .iter()
                        .filter(|item| item.id != id)
                        .map(|item| item.id.clone())
                        .collect();
                    let delete_ids = if decision
                        == clarora_gpui::audio_tools::MergeMemberDecision::DeletePermanently
                    {
                        vec![id]
                    } else {
                        vec![]
                    };
                    (
                        manage.target_id.clone(),
                        manage.group.clone(),
                        keep_ids,
                        delete_ids,
                    )
                };
                app.stop_merge_member_preview();
                if app.media.session.is_audio(&target_id) {
                    app.media.player.command(["stop"]);
                    app.media.release();
                }
                let label = if keep_ids.len() >= 2 {
                    if delete_ids.is_empty() {
                        "正在移出该片段并重新合并…"
                    } else {
                        "正在彻底删除该片段并重新合并…"
                    }
                } else {
                    "正在解散合并并更新音频…"
                };
                app.begin_scoped(TaskScope::Application, label, move |lib, cancel, _| {
                    Ok(Outcome::AudioMergeRecomposed(
                        clarora_gpui::audio_tools::recompose_merge(
                            &lib,
                            &target_id,
                            &group,
                            &keep_ids,
                            &delete_ids,
                            &cancel,
                        )?,
                    ))
                });
            }

            Command::PreviewMergeMember(member_id) => {
                let (target_id, already_previewing, item) = {
                    let manage = app
                        .audio
                        .library
                        .merge_manage
                        .as_ref()
                        .context("当前未打开合并片段管理")?;
                    let already = manage.previewing_id.as_deref() == Some(member_id.as_str());
                    let item = manage
                        .items
                        .iter()
                        .find(|i| i.id == member_id)
                        .cloned()
                        .context("找不到该子音频")?;
                    (manage.target_id.clone(), already, item)
                };
                if already_previewing {
                    app.stop_merge_member_preview();
                    return Ok(());
                }
                app.stop_merge_member_preview();
                app.media.preloaded_index = None;
                app.media.apply_playback_volume();
                app.media.player.set("speed", app.media.rate);
                if item.file_exists {
                    app.media.open(
                        PlaybackOwner::AudioPreview,
                        PathBuf::from(&item.audio_uri),
                        0.0,
                        0.0,
                        false,
                        PlaybackMode::Normal,
                    );
                } else if let (Some(start), Some(end)) = (item.merged_start, item.merged_end)
                    && let Some(merged_row) =
                        app.audio.audios.iter().find(|r| text(r, "id") == target_id)
                {
                    app.media.open(
                        PlaybackOwner::AudioPreview,
                        PathBuf::from(text(merged_row, "audio_uri")),
                        start,
                        end,
                        false,
                        PlaybackMode::Normal,
                    );
                } else {
                    anyhow::bail!("原音频文件缺失，无法试听");
                }
                app.media.session.end_handled = false;
                if let Some(manage) = app.audio.library.merge_manage.as_mut() {
                    manage.previewing_id = Some(member_id);
                }
            }

            Command::AudioDiscoverOpen => {
                if app.page != "listening" {
                    app.handle(Action::Page("listening".into()), window, cx);
                }
                app.audio.discover.open = true;
                app.ensure_discover_visible_covers();
                app.inputs
                    .focus(crate::InputKey::AudioDiscoverSearch, window, cx);
            }

            Command::AudioDiscoverToggle => {
                app.audio.discover.open = !app.audio.discover.open;
                if app.audio.discover.open {
                    app.ensure_discover_visible_covers();
                    app.inputs
                        .focus(crate::InputKey::AudioDiscoverSearch, window, cx);
                } else {
                    window.focus(&app.focus, cx);
                }
            }

            Command::DiscoverCategory(category) => {
                app.set(crate::InputKey::AudioDiscoverSearch, "", window, cx);
                app.audio.discover.home_expanded = false;
                app.audio.discover.category = category;
                app.audio.discover.search_results = None;
                app.audio.discover.active_feed = None;
                app.audio.discover.error = None;
                app.audio.discover.loading_label = None;
                app.audio.discover.worker = None;
                if app.audio.discover.open || app.audio.current_id.is_empty() {
                    app.ensure_discover_visible_covers();
                }
            }

            Command::DiscoverSearch => {
                let query = app.value(crate::InputKey::AudioDiscoverSearch, cx);
                let trimmed = query.trim();
                if trimmed.is_empty() {
                    app.audio.discover.search_results = None;
                    app.audio.discover.active_feed = None;
                    app.audio.discover.error = None;
                    app.audio.discover.loading_label = None;
                    app.audio.discover.worker = None;
                } else if clarora_gpui::audio_discover::looks_like_url(trimmed) {
                    app.start_discover_feed(trimmed.to_string());
                } else {
                    app.start_discover_search(trimmed.to_string());
                }
            }

            Command::DiscoverClearSearch => {
                app.set(crate::InputKey::AudioDiscoverSearch, "", window, cx);
                app.audio.discover.search_results = None;
                app.audio.discover.active_feed = None;
                app.audio.discover.error = None;
                app.audio.discover.loading_label = None;
                app.audio.discover.worker = None;
                app.ensure_discover_visible_covers();
            }

            Command::DiscoverOpenFeed(feed_url) => {
                app.start_discover_feed(feed_url);
            }

            Command::DiscoverBackToShows => {
                app.audio.discover.active_feed = None;
                app.audio.discover.error = None;
                app.audio.discover.loading_label = None;
                app.audio.discover.worker = None;
            }

            Command::DiscoverToggleTargetGroup => {
                app.audio.discover.import_to_current_group =
                    !app.audio.discover.import_to_current_group;
                app.audio.discover.import_target_customized = true;
            }

            Command::DiscoverPreview {
                show_title,
                episode,
            } => {
                app.audio.discover.open = true;
                app.toggle_discover_preview(&show_title, *episode)?;
            }

            Command::DiscoverStopPreview => {
                app.stop_discover_preview_and_restore();
            }

            Command::DiscoverImportEpisode {
                show_title,
                episode,
            } => {
                ensure!(
                    !app.tasks.foreground.is_running(),
                    "请完成或取消当前任务后再导入"
                );
                app.stop_discover_preview();
                app.audio.discover.open = true;
                let target_group = if app.audio.discover.import_to_current_group
                    && !app.audio.practice_id.is_empty()
                {
                    Some(app.audio.practice_id.clone())
                } else {
                    None
                };
                let label = format!("正在下载播客单集「{}」…", episode.title);
                let episode_data = *episode;
                app.begin_scoped(TaskScope::Application, &label, move |lib, cancel, _| {
                    let result = clarora_gpui::audio_discover::import_episode(
                        &lib,
                        &show_title,
                        target_group.as_deref(),
                        &episode_data,
                        &cancel,
                    )?;
                    Ok(Outcome::PodcastEpisodeImported(result))
                });
            }

            Command::DiscoverStudyImported => {
                app.stop_discover_preview();
                app.audio.discover.open = false;
                app.audio.library.tool.clear();
                if let Some((group_id, audio_id)) = app.audio.discover.last_imported_audio.clone() {
                    app.audio.practice_id = group_id;
                    let _ = app.lib.set_setting("library_group", &app.audio.practice_id);
                    app.audio.library.selected = audio_id.clone();
                    app.audio.blind.enabled = false;
                    app.handle(Action::Audio(audio_id), window, cx);
                }
            }
        }
        Ok(())
    }
}

pub(super) fn leave(app: &mut AppView) {
    app.audio.library.cancel_rename();
    app.audio.library.pending_delete.clear();
    if app.audio.library.tool == "delete" {
        app.audio.library.tool.clear();
    }
}
pub(super) fn enter(app: &mut AppView) -> Result<()> {
    if app.page == "library" {
        let group = app.lib.setting("library_group")?;
        if app.audio.practices.iter().any(|r| text(r, "id") == group) {
            app.audio.practice_id = group;
        }
    }
    Ok(())
}
