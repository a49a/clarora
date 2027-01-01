//! Hidden-window author self-check of the actual AppView handlers and InputState.
//! This is not mouse/keyboard, visual, sound-device, or independent review evidence.
use crate::*;
use clarora_gpui::chat_store;
use sha2::{Digest, Sha256};

const AUDIO_A: &str = "probe-audio-a";
const AUDIO_B: &str = "probe-audio-b";
const GROUP_A: &str = "probe-group-a";
const GROUP_B: &str = "probe-group-b";
const DRAFT_A: &str = "A 的问题草稿 — material A";
const DRAFT_B: &str = "B 的问题草稿 — material B";
const SELECTED_TEXT: &str = "Fresh examples help us learn.\n原生选区 🌱";
const LAST_DRAFT: &str = "关闭前最后输入 — 不等待 debounce";
fn context(audio: &str) -> String {
    hex::encode(Sha256::digest(format!("listening:{audio}").as_bytes()))
}

fn check_ai_error_and_model_helpers() -> Result<()> {
    use clarora_gpui::ai;
    ensure!(
        clarora_gpui::extract_error_detail(br#"{"error":{"message":"Invalid API  key\n"}}"#)
            == Some("Invalid API key".into()),
        "JSON error.message 未折叠空白或按优先级提取"
    );
    ensure!(
        clarora_gpui::extract_error_detail(
            br#"{"error":{"message":"Model not found","code":"model_not_found","type":"invalid_request_error"}}"#
        ) == Some(
            "Model not found（code: model_not_found, type: invalid_request_error）".into()
        ),
        "JSON error.code/error.type 未附加到错误原因"
    );
    ensure!(
        clarora_gpui::extract_error_detail(br#"{"error":"rate limited"}"#)
            == Some("rate limited".into())
            && clarora_gpui::extract_error_detail(br#"{"detail":"upstream timeout"}"#)
                == Some("upstream timeout".into()),
        "JSON error 字符串或 detail 未提取"
    );
    ensure!(
        clarora_gpui::extract_error_detail(b"upstream exploded\n  please retry")
            == Some("upstream exploded please retry".into())
            && clarora_gpui::extract_error_detail(b" \n\t ").is_none()
            && clarora_gpui::extract_error_detail(br#"{"error":{"message":"  "}}"#).is_none(),
        "纯文本错误未折叠换行与连续空白，或空串未返回 None"
    );
    ensure!(
        clarora_gpui::extract_error_detail(b"<!DOCTYPE html><html>denied</html>").is_none()
            && clarora_gpui::extract_error_detail(b"  <HTML><body>denied</body></HTML>").is_none(),
        "HTML 错误页未被忽略"
    );
    let long = [b'a'; 200];
    let long_detail = clarora_gpui::extract_error_detail(&long)
        .ok_or_else(|| anyhow::anyhow!("超长纯文本错误未提取"))?;
    ensure!(
        long_detail.chars().count() == 160 && long_detail.ends_with('…'),
        "超长错误未按字符数截断至 160 字"
    );
    let secret = clarora_gpui::extract_error_detail(
        br#"{"error":{"message":"bad Bearer abc123, bearer=xyz789 and key=sk-live-987654321"}}"#,
    )
    .ok_or_else(|| anyhow::anyhow!("含密钥错误未提取"))?;
    ensure!(
        secret.contains("[redacted]")
            && !secret.contains("abc123")
            && !secret.contains("xyz789")
            && !secret.contains("sk-live-987654321")
            && secret.contains("Bearer"),
        "错误原因回显了 Bearer 或 sk- 密钥片段"
    );
    const GO: &str = ai::PROVIDER_OPENCODE_GO;
    const DEEPSEEK: &str = ai::PROVIDER_DEEPSEEK;
    const CUSTOM: &str = ai::PROVIDER_CUSTOM;
    ensure!(
        ai::sync_provider_model(CUSTOM, GO, "gpt-4o") == Some("deepseek-v4.1-flash")
            && ai::sync_provider_model(CUSTOM, GO, "") == Some("deepseek-v4.1-flash")
            && ai::sync_provider_model(CUSTOM, GO, "deepseek-chat") == Some("deepseek-v4.1-flash"),
        "切到 OpenCode Go 未同步推荐模型"
    );
    ensure!(
        ai::sync_provider_model(GO, GO, "glm-5.3").is_none()
            && ai::sync_provider_model(GO, GO, "kimi-k3").is_none()
            && ai::sync_provider_model(GO, GO, "deepseek-v4.1-flash").is_none()
            && ai::sync_provider_model(GO, GO, "  ") == Some("deepseek-v4.1-flash")
            && ai::sync_provider_model(GO, GO, "deepseek-reasoner") == Some("deepseek-v4.1-flash"),
        "OpenCode Go 自定义模型被覆盖或空模型未回退"
    );
    ensure!(
        ai::sync_provider_model(CUSTOM, DEEPSEEK, "gpt-4o") == Some("deepseek-flash")
            && ai::sync_provider_model(GO, DEEPSEEK, "glm-5.3") == Some("deepseek-flash")
            && ai::sync_provider_model(DEEPSEEK, DEEPSEEK, "deepseek-v4-pro").is_none()
            && ai::sync_provider_model(DEEPSEEK, DEEPSEEK, "deepseek-v4.1-flash")
                == Some("deepseek-flash")
            && ai::sync_provider_model(DEEPSEEK, DEEPSEEK, " ") == Some("deepseek-flash"),
        "切到 DeepSeek 未同步推荐模型或覆盖自定义模型"
    );
    ensure!(
        ai::sync_provider_model(GO, CUSTOM, "glm-5.3").is_none()
            && ai::sync_provider_model(DEEPSEEK, CUSTOM, "deepseek-flash").is_none(),
        "切到自定义服务不应改写模型"
    );
    Ok(())
}

pub(crate) fn prepare(out: &Path) -> Result<Library> {
    fs::create_dir_all(out)?;
    let lib = Library::open(out.join("library"))?;
    video_resume_probe::prepare(&lib)?;
    lib.put(
        "listening_practices",
        json!({"id":GROUP_A,"name":"原生探针 A"}),
    )?;
    lib.put(
        "listening_practices",
        json!({"id":GROUP_B,"name":"原生探针 B"}),
    )?;
    for (audio, group, marker) in [(AUDIO_A, GROUP_A, "A"), (AUDIO_B, GROUP_B, "B")] {
        let wav = lib.root.join("media").join(format!("{audio}.wav"));
        let mut writer = hound::WavWriter::create(
            &wav,
            hound::WavSpec {
                channels: 1,
                sample_rate: 16000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for _ in 0..128_000 {
            writer.write_sample(0i16)?;
        }
        writer.finalize()?;
        let srt = lib.root.join("media").join(format!("{audio}.srt"));
        fs::write(
            &srt,
            format!(
                "1\n00:00:00,000 --> 00:00:03,000\n{marker} first sentence.\n{marker} 的第一句。\n\n2\n00:00:03,000 --> 00:00:07,000\n{marker} second sentence.\n{marker} 的第二句。\n"
            ),
        )?;
        lib.put("listening_audios",json!({"id":audio,"practice_id":group,"name":format!("探针 {marker}"),"audio_uri":wav.to_string_lossy(),"subtitle_uri":srt.to_string_lossy()}))?;
        chat_store::save(
            &lib,
            &format!("session-{marker}"),
            &context(audio),
            &format!("会话 {marker}"),
            &[
                json!({"role":"user","content":format!("question {marker}")}),
                json!({"role":"assistant","content":format!("answer {marker}")}),
            ],
        )?;
    }
    clarora_gpui::speaking::create_group(&lib, "原生探针口语")?;
    lib.put("sentence_cards",json!({"id":"native-probe-card","text":"Native controller card.","translation":"原生控制器卡片。","notes":""}))?;
    lib.set_setting(
        &format!("key_points_{AUDIO_A}"),
        &json!([{"text":"A first","translation":"A的第一句"}]).to_string(),
    )?;
    lib.set_setting("library_group", GROUP_A)?;
    lib.set_setting("last_page", "flashcard")?;
    if let Some(directory) = std::env::var_os("CLARORA_DICTIONARY_FIXTURE_DIR") {
        let info = clarora_gpui::dictionary::import_directory(Path::new(&directory))?;
        clarora_gpui::dictionary::save_info(&lib, &info)?;
    }
    // No network service is part of this probe; the send-during-load guard must prevent a task.
    lib.set_setting("ai_config",&json!({"engine":"compatible","base_url":"http://127.0.0.1:9/v1","model":"native-probe","local_model":"base.en"}).to_string())?;
    Ok(lib)
}

/// TextView parses appended Markdown asynchronously. Keep the base layout
/// measurement across frames so the same-ID streamed row can be measured after
/// its background parse commits.
struct WideTableStreamCheck {
    base: Option<Size<Pixels>>,
    started: Instant,
}
pub(crate) struct Probe {
    out: PathBuf,
    started: Instant,
    stage: usize,
    stage_started: Instant,
    cases: Vec<Value>,
    closing: bool,
    global_quit: bool,
    fault_observed: Option<Instant>,
    highlights_revision: Option<u64>,
    clipboard_before: Option<ClipboardItem>,
    video_resume: video_resume_probe::Probe,
    chatgpt_layout_result: Option<std::result::Result<Vec<Value>, String>>,
    chatgpt_only: bool,
    flashcard_only: bool,
    flashcard_flow: flashcard_shortcut_probe::Flow,
    flashcard_started: bool,
    finished: bool,
}
impl Probe {
    fn clipboard_matches(before: &Option<ClipboardItem>, after: Option<ClipboardItem>) -> bool {
        // GPUI has no clear-clipboard API: restoring an absent clipboard writes
        // an empty string. Preserve exact equality whenever an item existed.
        if before.is_none() {
            after.as_ref().is_none_or(|item| {
                item.text().as_deref() == Some("")
                    && item
                        .entries()
                        .iter()
                        .all(|e| matches!(e, ClipboardEntry::String(_)))
            })
        } else {
            *before == after
        }
    }
    fn draw_after_update(window: &Window, cx: &mut Context<AppView>) {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
            });
        });
    }
    pub(crate) fn new(out: &Path) -> Self {
        let chatgpt_only = std::env::var("CLARORA_CHATGPT_SETTINGS_CHECK").as_deref() == Ok("1");
        Self {
            out: out.to_path_buf(),
            started: Instant::now(),
            stage: if chatgpt_only { 25 } else { 0 },
            stage_started: Instant::now(),
            cases: vec![],
            closing: false,
            global_quit: false,
            fault_observed: None,
            highlights_revision: None,
            clipboard_before: None,
            video_resume: video_resume_probe::Probe::new(out),
            chatgpt_layout_result: None,
            chatgpt_only,
            flashcard_only: std::env::var("CLARORA_FLASHCARD_KEYS_CHECK").as_deref() == Ok("1"),
            flashcard_flow: flashcard_shortcut_probe::Flow::new(out),
            flashcard_started: false,
            finished: false,
        }
    }
    pub(crate) fn with_global_quit(mut self, enabled: bool) -> Self {
        self.global_quit = enabled;
        self
    }
    fn report(&self, passed: Option<bool>, error: Option<String>) -> Result<()> {
        fs::write(
            self.out.join("ui-controller-report.json"),
            serde_json::to_vec_pretty(&json!({
                "passed":passed,"error":error,"stage":self.stage,"elapsed_ms":self.started.elapsed().as_millis(),
                "cases":self.cases,"library":self.out.join("library"),"hidden_native_window":true,
                "actual_handlers":true,"actual_input_state":true,"mouse_keyboard_visual_verified":false,
                "independent_review":false,"global_quit_action":self.global_quit,
                "flashcard_shortcut_report":self.out.join("flashcard-shortcut-report.json")
            }))?,
        )?;
        Ok(())
    }
    fn note(&mut self, name: &str, app: &AppView) -> Result<()> {
        self.cases.push(json!({"case":name,"passed":true,"elapsed_ms":self.started.elapsed().as_millis(),"page":app.page,"practice":app.audio.practice_id,"current_audio":app.audio.current_id,"management_selected":app.audio.library.selected,"cue_count":app.audio.cues.len(),"chat_context":app.chat.context,"chat_session":app.chat.id}));
        self.report(None, None)
    }
    fn advance(&mut self) {
        self.stage += 1;
        self.stage_started = Instant::now();
    }
    fn chat_ready(app: &AppView, cx: &App) -> bool {
        !app.chat.is_loading() && app.chat.context == app.chat_context_key(cx)
    }
    fn cues_are(app: &AppView, marker: &str) -> bool {
        app.audio.cues.len() == 2
            && app
                .audio
                .cues
                .iter()
                .all(|cue| cue.text.starts_with(marker))
    }
    fn step(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        // Flashcards and video run independent multi-step probes. In particular,
        // video already checks each playback step against its own deadline.
        let stage_limit = match self.stage {
            0 => 50,
            14 => 180,
            _ => 20,
        };
        ensure!(
            self.stage_started.elapsed() < Duration::from_secs(stage_limit),
            "原生控制器探针超时，stage={}，阶段耗时={:?}，总耗时={:?}，status={}",
            self.stage,
            self.stage_started.elapsed(),
            self.started.elapsed(),
            app.status
        );
        match self.stage {
            0 => {
                if !self.flashcard_started
                    && (!app.cards_ready()
                        || !app.cards.iter().any(|c| c.id == "native-probe-card"))
                {
                    return Ok(());
                }
                self.flashcard_started = true;
                if !self.flashcard_flow.step(app, window, cx)? {
                    return Ok(());
                }
                self.cases.extend(self.flashcard_flow.cases());
                if self.flashcard_only {
                    self.report(Some(true), None)?;
                    self.finished = true;
                    return Ok(());
                }
                // The normal player API and AppView's real clock are exercised without a sound device.
                app.media.player = Player::without_audio_device();
                app.media.preloader = Player::without_audio_device();
                self.note("初始闪卡异步快照接受/cards_ready", app)?;
                let card = app.current_card().context("初始闪卡不存在")?;
                let favorite_key = format!("{}:{}", card.kind, card.id);
                app.handle(Action::Favorite, window, cx);
                ensure!(
                    app.loads.discover_favorites.contains(&favorite_key),
                    "收藏成功未更新推荐缓存"
                );
                ensure!(
                    app.lib
                        .list("discover_favorites")?
                        .iter()
                        .any(|row| text(row, "key") == favorite_key),
                    "收藏未保存至SQLite"
                );
                app.handle(Action::Favorite, window, cx);
                ensure!(
                    !app.loads.discover_favorites.contains(&favorite_key),
                    "取消收藏未更新推荐缓存"
                );
                ensure!(
                    !app.lib
                        .list("discover_favorites")?
                        .iter()
                        .any(|row| text(row, "key") == favorite_key),
                    "取消收藏未更新SQLite"
                );
                self.note("真实Favorite收藏/取消同步更新SQLite与推荐缓存", app)?;
                app.handle(Action::Page("library".into()), window, cx);
                self.advance();
            }
            1 => {
                if app.page != "library" || app.audio.audios.len() != 2 {
                    return Ok(());
                }
                app.handle(Action::Practice(GROUP_A.into()), window, cx);
                app.handle(
                    Action::LibrarySelect {
                        id: AUDIO_A.into(),
                        reveal: true,
                    },
                    window,
                    cx,
                );
                self.advance();
            }
            2 => {
                if app.audio.practice_id != GROUP_A
                    || app.audio.library.selected != AUDIO_A
                    || app.audio.library.preview.len() != 2
                {
                    return Ok(());
                }
                ensure!(
                    app.audio.library.preview[0].text.starts_with('A'),
                    "管理预览串材料"
                );
                self.note("原生Page/Practice/LibrarySelect与后台预览", app)?;
                app.handle(Action::Audio(AUDIO_A.into()), window, cx);
                ensure!(app.chat.is_loading(), "材料切换未提交异步会话请求");
                app.set(crate::InputKey::Question, "读取中不应发送", window, cx);
                app.handle(Action::Chat, window, cx);
                ensure!(
                    !app.chat.running && !app.tasks.foreground.is_running(),
                    "读取中发送handler启动了旧材料请求"
                );
                self.note("会话读取中发送handler保护", app)?;
                app.set(crate::InputKey::Question, "", window, cx);
                self.advance();
            }
            3 => {
                if app.audio.current_id != AUDIO_A
                    || !Self::cues_are(app, "A")
                    || app.media.snapshot.duration < 7.
                    || app.audio.key_points.len() != 1
                {
                    return Ok(());
                }
                ensure!(
                    app.audio.key_points[0].text == "A first",
                    "A音频重点缓存错材料"
                );
                app.handle(Action::AudioNote, window, cx);
                ensure!(
                    app.audio.note_open && !app.audio.note_preview,
                    "空音频笔记应以编辑态打开"
                );
                app.set(crate::InputKey::AudioNote, "原生音频笔记", window, cx);
                app.handle(Action::AudioNoteSave, window, cx);
                ensure!(
                    app.audio.note_open
                        && app.lib.list("listening_audios")?.iter().any(|row| {
                            text(row, "id") == AUDIO_A && text(row, "note") == "原生音频笔记"
                        }),
                    "音频笔记保存后应落盘并保持面板打开"
                );
                app.handle(Action::AudioNotePreview(true), window, cx);
                ensure!(app.audio.note_preview, "音频笔记未切换到阅读模式");
                app.handle(Action::AudioNoteInsertTimestamp, window, cx);
                ensure!(
                    !app.audio.note_preview
                        && app.value(crate::InputKey::AudioNote, cx).contains("[00:"),
                    "插入时间戳未切回编辑态或未写入"
                );
                app.handle(Action::AudioNote, window, cx);
                ensure!(
                    !app.audio.note_open
                        && app.lib.list("listening_audios")?.iter().any(|row| {
                            text(row, "id") == AUDIO_A && text(row, "note").contains("[00:")
                        }),
                    "收起音频笔记时未自动保存未提交修改"
                );
                app.handle(Action::AudioNote, window, cx);
                ensure!(
                    app.audio.note_open && app.audio.note_preview,
                    "已有内容的音频笔记应默认以阅读模式打开"
                );
                app.handle(Action::AudioNote, window, cx);
                ensure!(!app.audio.note_open, "音频笔记面板未收起");
                self.note("原生音频笔记打开/保存/预览/插入时间戳/自动保存收起", app)?;
                self.highlights_revision = Some(app.data.revision);
                app.handle(Action::Refresh, window, cx);
                app.handle(Action::ClearHighlights, window, cx);
                if !app.media.snapshot.paused {
                    app.handle(Action::Play, window, cx);
                }
                self.advance();
            }
            4 => {
                if !app.media.snapshot.paused
                    || self.stage_started.elapsed() < Duration::from_millis(300)
                    || self
                        .highlights_revision
                        .is_none_or(|revision| app.data.revision <= revision)
                {
                    return Ok(());
                }
                ensure!(
                    app.media.snapshot.error.is_empty(),
                    "有效PCM播放失败：{}",
                    app.media.snapshot.error
                );
                ensure!(app.audio.key_points.is_empty(), "在途旧快照复活已清空重点");
                ensure!(
                    app.lib.setting(&format!("key_points_{AUDIO_A}"))? == "[]",
                    "清空重点未写入SQLite"
                );
                self.note(
                    "Refresh在途后ClearHighlights/新快照接受仍为空且SQLite=[]",
                    app,
                )?;
                self.note("音频字幕接受与真实播放器暂停确认", app)?;
                let status = app.status.clone();
                app.handle(Action::AudioBlind(true), window, cx);
                ensure!(app.status == status, "开启盲听重复弹出提示");
                let cue = app.audio.cues[0].clone();
                app.handle(Action::AudioBlindRevealCue(AUDIO_A.into(), cue), window, cx);
                self.advance();
            }
            5 => {
                if app.audio.blind.revealed.is_none() {
                    return Ok(());
                }
                ensure!(
                    app.audio
                        .blind
                        .revealed
                        .as_ref()
                        .is_some_and(|r| r.cue.text.starts_with('A')),
                    "盲听揭示错材料"
                );
                self.note("盲听handler确认暂停后揭示", app)?;
                let status = app.status.clone();
                let cue = app.audio.cues[0].clone();
                app.handle(Action::AudioBlindRow(AUDIO_A.into(), cue, None), window, cx);
                ensure!(
                    app.status == status && app.audio.blind.revealed.is_none(),
                    "盲听点击定位应隐藏文字且无需提示"
                );
                self.note("盲听模式切换及点击定位不重复提示", app)?;
                for id in [AUDIO_B, AUDIO_A, AUDIO_B] {
                    app.handle(Action::Audio(id.into()), window, cx);
                }
                ensure!(
                    app.audio.blind.revealed.is_none() && app.audio.blind_pending.is_none(),
                    "快速切音频残留旧盲听揭示/请求"
                );
                self.advance();
            }
            6 => {
                if app.audio.current_id != AUDIO_B
                    || !Self::cues_are(app, "B")
                    || app.audio.library.selected != AUDIO_B
                {
                    return Ok(());
                }
                ensure!(
                    app.audio.practice_id == GROUP_B
                        && app.audio.blind.revealed.is_none()
                        && app.audio.blind_pending.is_none(),
                    "旧响应覆盖了B音频/练习组/盲听状态"
                );
                self.note("A/B/A/B快速切换与字幕/音频选择/盲听隔离", app)?;
                app.handle(Action::AudioBlind(false), window, cx);
                self.advance();
            }
            7 => {
                if !Self::chat_ready(app, cx) || app.chat.context != context(AUDIO_B) {
                    return Ok(());
                }
                app.set(crate::InputKey::Question, DRAFT_B, window, cx);
                app.handle(Action::Audio(AUDIO_A.into()), window, cx);
                self.advance();
            }
            8 => {
                if !Self::chat_ready(app, cx) || app.chat.context != context(AUDIO_A) {
                    return Ok(());
                }
                app.set(crate::InputKey::Question, DRAFT_A, window, cx);
                app.handle(Action::ChatSession(String::new()), window, cx);
                app.handle(Action::SaveAnswer, window, cx);
                ensure!(
                    app.lib.list("ai_cards")?.is_empty(),
                    "会话切换中把旧回答存为问答卡"
                );
                self.note("会话切换中禁止保存旧回答", app)?;
                self.advance();
            }
            9 => {
                if !Self::chat_ready(app, cx)
                    || !app.chat.id.is_empty()
                    || !app.value(crate::InputKey::Question, cx).is_empty()
                {
                    return Ok(());
                }
                self.note("InputState输入后新建会话异步清空", app)?;
                app.handle(Action::ChatSession("session-A".into()), window, cx);
                self.advance();
            }
            10 => {
                if !Self::chat_ready(app, cx) || app.chat.id != "session-A" {
                    return Ok(());
                }
                ensure!(
                    app.chat.output == "answer A",
                    "选择已有会话未恢复原材料回答"
                );
                self.note("选择已有材料会话异步恢复", app)?;
                app.set(crate::InputKey::Question, DRAFT_A, window, cx);
                app.handle(Action::Audio(AUDIO_B.into()), window, cx);
                self.advance();
            }
            11 => {
                if !Self::chat_ready(app, cx) || app.chat.context != context(AUDIO_B) {
                    return Ok(());
                }
                ensure!(
                    app.value(crate::InputKey::Question, cx) == DRAFT_B,
                    "InputState B草稿切回未恢复/串材料：{}",
                    app.value(crate::InputKey::Question, cx)
                );
                self.note("真实InputState材料B草稿恢复", app)?;
                app.lib.db()?.execute_batch(
                    "ALTER TABLE ai_records RENAME TO probe_ai_records_unavailable",
                )?;
                app.handle(Action::Audio(AUDIO_A.into()), window, cx);
                self.advance();
            }
            12 => {
                if app.chat.is_loading() || app.chat.error.is_empty() {
                    return Ok(());
                }
                ensure!(
                    app.chat.context == context(AUDIO_B),
                    "会话读取失败覆盖了原材料"
                );
                self.fault_observed = Some(Instant::now());
                app.lib.db()?.execute_batch(
                    "ALTER TABLE probe_ai_records_unavailable RENAME TO ai_records",
                )?;
                app.handle(Action::Refresh, window, cx);
                ensure!(
                    self.fault_observed.unwrap().elapsed() < Duration::from_secs(3),
                    "手动刷新已错过backoff窗口"
                );
                self.advance();
            }
            13 => {
                if !Self::chat_ready(app, cx) || app.chat.context != context(AUDIO_A) {
                    return Ok(());
                }
                ensure!(
                    app.value(crate::InputKey::Question, cx) == DRAFT_A,
                    "InputState A草稿切回未恢复/串材料：{}",
                    app.value(crate::InputKey::Question, cx)
                );
                ensure!(self.fault_observed.is_some(), "未触发故障/backoff验证");
                self.note(
                    "SQLite故障后backoff内Refresh/无再次点击自动恢复材料A草稿",
                    app,
                )?;
                self.advance();
            }
            14 => {
                if !self.video_resume.step(app, window, cx)? {
                    return Ok(());
                }
                self.note("真实视频切页进度/快速切换/同源片段恢复", app)?;
                app.handle(Action::Audio(AUDIO_A.into()), window, cx);
                self.advance();
            }
            15 => {
                if !Self::chat_ready(app, cx) || app.chat.context != context(AUDIO_A) {
                    return Ok(());
                }
                app.open_assistant(window, cx);
                self.advance();
            }
            16 => {
                if !Self::chat_ready(app, cx)
                    || app.chat.context != clarora_gpui::assistant::CONTEXT
                {
                    return Ok(());
                }
                app.add_assistant_reference(
                    clarora_gpui::assistant::Reference {
                        text: "The bread is baked fresh every morning.".into(),
                        ..Default::default()
                    },
                    window,
                    cx,
                )?;
                app.set(crate::InputKey::Question, "解释 fresh 的用法", window, cx);
                app.handle(Action::Chat, window, cx);
                ensure!(app.chat.running, "全局问答没有启动");
                app.handle(Action::Page("pdf".into()), window, cx);
                ensure!(
                    app.tasks
                        .foreground
                        .cancel_token()
                        .is_some_and(|cancel| !cancel.load(Ordering::SeqCst)),
                    "切页取消了全局问答"
                );
                self.note("全局问答真实发送/切页保留请求和选区", app)?;
                self.advance();
            }
            17 => {
                if !Self::chat_ready(app, cx) || app.chat.running || app.assistant.error.is_empty()
                {
                    return Ok(());
                }
                ensure!(
                    app.chat.context == clarora_gpui::assistant::CONTEXT
                        && app.value(crate::InputKey::Question, cx) == "解释 fresh 的用法",
                    "切页丢失全局草稿"
                );
                ensure!(
                    app.assistant
                        .pending
                        .as_ref()
                        .is_some_and(|(question, refs)| question == "解释 fresh 的用法"
                            && refs.len() == 1
                            && refs[0].text.ends_with("fresh every morning.")),
                    "失败后本次问题和引用不可见"
                );
                ensure!(app.chat.history.is_empty(), "失败问答被存为成功");
                app.handle(Action::Page("video".into()), window, cx);
                self.note("请求失败可见且不伪造历史/选区快照跨模块保留", app)?;
                self.advance();
            }
            18 => {
                if !Self::chat_ready(app, cx) {
                    return Ok(());
                }
                ensure!(
                    app.chat.context == clarora_gpui::assistant::CONTEXT
                        && app.assistant.references.len() == 1,
                    "视频切页替换了全局会话或引用"
                );
                // Same entry point as mouse-up / selection shortcut, outside paint.
                app.offer_assistant_selection(point(px(400.), px(160.)), window, cx);
                app.handle(Action::ChatSession(String::new()), window, cx);
                self.advance();
            }
            19 => {
                if !Self::chat_ready(app, cx) || !app.chat.id.is_empty() {
                    return Ok(());
                }
                ensure!(
                    app.assistant.references.is_empty()
                        && app.value(crate::InputKey::Question, cx).is_empty()
                        && app.assistant.pending.is_none(),
                    "新对话未清理旧问题或引用"
                );
                self.note("全局新对话清理/旧材料会话仍可恢复", app)?;
                if app.assistant_open {
                    app.handle(Action::Assistant, window, cx);
                }
                app.handle(Action::Page("speaking".into()), window, cx);
                app.set(
                    crate::InputKey::SpeakingAnswerDraft,
                    SELECTED_TEXT,
                    window,
                    cx,
                );
                app.inputs
                    .textarea(crate::InputKey::SpeakingAnswerDraft)
                    .update(cx, |state, cx| state.focus(window, cx));
                Self::draw_after_update(window, cx);
                self.advance();
            }
            20 => {
                if self.stage_started.elapsed() < Duration::from_millis(200) {
                    return Ok(());
                }
                window.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
                Self::draw_after_update(window, cx);
                self.advance();
            }
            21 => {
                if self.stage_started.elapsed() < Duration::from_millis(100) {
                    return Ok(());
                }
                let selection = app
                    .inputs
                    .textarea(crate::InputKey::SpeakingAnswerDraft)
                    .update(cx, |state, cx| state.selected_text_range(false, window, cx));
                ensure!(
                    selection.as_ref().is_some_and(|s| !s.range.is_empty()),
                    "原生 SelectAll 未建立选择：{selection:?}"
                );
                self.clipboard_before = cx.read_from_clipboard();
                app.offer_assistant_selection(point(px(450.), px(240.)), window, cx);
                self.advance();
            }
            22 => {
                if self.stage_started.elapsed() < Duration::from_millis(200) {
                    return Ok(());
                }
                let (reference, _) = app
                    .assistant
                    .offer
                    .clone()
                    .context("原生文字选区未产生问 AI 入口")?;
                ensure!(
                    reference.text == SELECTED_TEXT,
                    "原生选区文字不准确：{}",
                    reference.text
                );
                ensure!(
                    Self::clipboard_matches(&self.clipboard_before, cx.read_from_clipboard()),
                    "选区交接未恢复剪贴板"
                );
                app.handle(Action::AssistantQuote(reference), window, cx);
                ensure!(
                    app.assistant
                        .references
                        .last()
                        .is_some_and(|r| r.text == SELECTED_TEXT),
                    "原生选区未固定到引用区"
                );
                self.note(
                    "非绘制回调选区交接/UTF-8实际InputState复制/固定引用/剪贴板还原",
                    app,
                )?;
                app.set(crate::InputKey::Question, "No selection here.", window, cx);
                app.assistant.offer = None;
                app.inputs
                    .textarea(crate::InputKey::Question)
                    .update(cx, |state, cx| state.focus(window, cx));
                self.advance();
            }
            23 => {
                if self.stage_started.elapsed() < Duration::from_millis(100) {
                    return Ok(());
                }
                self.clipboard_before = cx.read_from_clipboard();
                app.offer_assistant_selection(point(px(450.), px(240.)), window, cx);
                self.advance();
            }
            24 => {
                if self.stage_started.elapsed() < Duration::from_millis(200) {
                    return Ok(());
                }
                ensure!(app.assistant.offer.is_none(), "未选中文字仍使用了旧引用");
                ensure!(
                    Self::clipboard_matches(&self.clipboard_before, cx.read_from_clipboard()),
                    "空选区修改剪贴板"
                );
                self.note("空选区安全返回/不误引旧剪贴板", app)?;
                app.offer_assistant_selection(point(px(450.), px(240.)), window, cx);
                app.handle(Action::Page("settings".into()), window, cx);
                self.advance();
            }
            25 => {
                if self.stage_started.elapsed() < Duration::from_millis(200) {
                    return Ok(());
                }
                let Some(layouts) = self.chatgpt_layout_result.take() else {
                    Self::draw_after_update(window, cx);
                    return Ok(());
                };
                let layouts = layouts.map_err(anyhow::Error::msg)?;
                ensure!(app.assistant.offer.is_none(), "切页后出现旧选区入口");
                if !self.chatgpt_only {
                    self.note("选区延迟回调在切页后安全失效", app)?;
                }
                // Signed-out users must be able to inspect either panel; switching
                // tabs is view state and never an error, even with no account.
                let saved_snapshot = app.chatgpt.snapshot.clone();
                let saved_tab = app.chatgpt.view_tab_chatgpt;
                let saved_error = app.chatgpt.error.clone();
                let saved_status = app.chatgpt.status.clone();
                app.chatgpt.snapshot = clarora_gpui::chatgpt::Snapshot::default();
                app.chatgpt.view_tab_chatgpt = false;
                app.chatgpt.error.clear();
                app.handle(
                    Action::ChatGpt(chatgpt_ui::Command::SelectTab(true)),
                    window,
                    cx,
                );
                ensure!(
                    app.chatgpt.view_tab_chatgpt && app.chatgpt.error.is_empty(),
                    "未登录切到 ChatGPT 会员面板时误报错误或未切换"
                );
                app.handle(
                    Action::ChatGpt(chatgpt_ui::Command::SelectTab(false)),
                    window,
                    cx,
                );
                ensure!(!app.chatgpt.view_tab_chatgpt, "切回自定义 API 面板失败");
                app.chatgpt.snapshot = saved_snapshot;
                app.chatgpt.view_tab_chatgpt = saved_tab;
                app.chatgpt.error = saved_error;
                app.chatgpt.status = saved_status;
                fs::write(
                    self.out.join("chatgpt-settings-layouts.json"),
                    serde_json::to_vec_pretty(
                        &json!({"passed":true,"layouts":layouts,"signed_out_tab_switch":true,"real_oauth_verified":false}),
                    )?,
                )?;
                self.note(
                    "ChatGPT设置：两面板互斥/未登录切标签/账户/模型/未授权/等待/错误的深浅色窄宽布局",
                    app,
                )?;
                if self.chatgpt_only {
                    app.handle(
                        Action::ChatGpt(chatgpt_ui::Command::Login(None)),
                        window,
                        cx,
                    );
                    ensure!(app.chatgpt.busy(), "ChatGPT login handler did not start");
                    app.handle(Action::ChatGpt(chatgpt_ui::Command::Cancel), window, cx);
                    app.handle(Action::Page("listening".into()), window, cx);
                    self.advance();
                    return Ok(());
                }
                app.assistant.enabled = false;
                app.assistant_open = false;
                app.handle(Action::Page("listening".into()), window, cx);
                app.handle(Action::Audio(AUDIO_A.into()), window, cx);
                self.advance();
            }
            26 => {
                if self.chatgpt_only {
                    if app.chatgpt.busy() {
                        return Ok(());
                    }
                    ensure!(
                        app.chatgpt.error.contains("取消")
                            && app.page == "listening"
                            && app.chatgpt.snapshot.current().is_none(),
                        "ChatGPT cancel or module navigation failed"
                    );
                    self.note("原生ChatGPT登录取消/切栏目/不打开浏览器与不激活账户", app)?;
                    self.report(Some(true), None)?;
                    self.finished = true;
                    return Ok(());
                }
                if !Self::chat_ready(app, cx) || app.chat.context != context(AUDIO_A) {
                    return Ok(());
                }
                app.set(crate::InputKey::Question, LAST_DRAFT, window, cx);
                self.closing = true;
                self.advance();
                if self.global_quit {
                    // Menu/global actions originate outside an entity update. Dispatch
                    // after this lease ends so the global WeakEntity handler can update it.
                    cx.defer(|cx| cx.dispatch_action(&Quit));
                } else {
                    app.prepare_close(cx);
                    ensure!(app.chat_closing.is_some(), "原生关闭未等待异步flush");
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn chatgpt_layouts(
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<Option<Vec<Value>>> {
        use clarora_gpui::chatgpt::{Model, Profile, Snapshot};
        let saved = app.chatgpt.snapshot.clone();
        let saved_ai = app.data.saved_ai.clone();
        let saved_ai_profiles = app.data.ai_profiles.clone();
        let saved_active_ai_profile = app.data.active_ai_profile.clone();
        let status = app.chatgpt.status.clone();
        let error = app.chatgpt.error.clone();
        let view_tab = app.chatgpt.view_tab_chatgpt;
        let advanced_open = app.chatgpt.custom_advanced_open;
        let save_as_open = app.chatgpt.save_as_open;
        let theme = cx.theme().mode;
        let result = (|| -> Result<Option<Vec<Value>>> {
            check_ai_error_and_model_helpers()?;
            ensure!(
                clarora_gpui::ai::key_hint("sk-live-12345678") == "…5678"
                    && clarora_gpui::ai::key_hint("  sk-live-12345678  ") == "…5678"
                    && clarora_gpui::ai::key_hint("sk-1234").is_empty()
                    && clarora_gpui::ai::key_hint("   ").is_empty(),
                "API Key 脱敏尾号未按长度阈值生成"
            );
            let named = |name: &str| clarora_gpui::ai::Profile {
                id: name.into(),
                name: name.into(),
                config: Default::default(),
            };
            let deepseek_base = "DeepSeek · deepseek-flash";
            ensure!(
                clarora_gpui::ai::suggest_profile_name(
                    clarora_gpui::ai::PROVIDER_CUSTOM,
                    "gpt-4o",
                    &[]
                ) == "自定义 OpenAI 兼容 · gpt-4o"
                    && clarora_gpui::ai::suggest_profile_name(
                        clarora_gpui::ai::PROVIDER_OPENCODE_GO,
                        "   ",
                        &[]
                    ) == "OpenCode Go"
                    && clarora_gpui::ai::suggest_profile_name(
                        clarora_gpui::ai::PROVIDER_DEEPSEEK,
                        " deepseek-flash ",
                        &[]
                    ) == deepseek_base
                    && clarora_gpui::ai::suggest_profile_name(
                        clarora_gpui::ai::PROVIDER_DEEPSEEK,
                        "deepseek-flash",
                        &[named(deepseek_base)]
                    ) == "DeepSeek · deepseek-flash 2"
                    && clarora_gpui::ai::suggest_profile_name(
                        clarora_gpui::ai::PROVIDER_DEEPSEEK,
                        "deepseek-flash",
                        &[
                            named("DeepSeek · deepseek-flash"),
                            named("deepseek · DEEPSEEK-FLASH 2"),
                        ]
                    ) == "DeepSeek · deepseek-flash 3",
                "配置名称建议未按默认拼接、空模型降级或重名递增生成"
            );
            let readable =
                |id: &str, name: &str, provider: &str, model: &str| clarora_gpui::ai::Profile {
                    id: id.into(),
                    name: name.into(),
                    config: clarora_gpui::ai::Config {
                        provider: provider.into(),
                        model: model.into(),
                        ..Default::default()
                    },
                };
            ensure!(
                clarora_gpui::ai::display_profile_name(&readable(
                    "deepseek-default",
                    "当前配置",
                    clarora_gpui::ai::PROVIDER_DEEPSEEK,
                    " deepseek-flash "
                )) == "DeepSeek · deepseek-flash"
                    && clarora_gpui::ai::display_profile_name(&readable(
                        "opencode-default",
                        "当前配置",
                        clarora_gpui::ai::PROVIDER_OPENCODE_GO,
                        "   "
                    )) == "OpenCode Go"
                    && clarora_gpui::ai::display_profile_name(&readable(
                        "blank-name",
                        "  ",
                        clarora_gpui::ai::PROVIDER_CUSTOM,
                        ""
                    )) == "自定义 OpenAI 兼容"
                    && clarora_gpui::ai::display_profile_name(&readable(
                        "custom-name",
                        "我的工作配置",
                        clarora_gpui::ai::PROVIDER_DEEPSEEK,
                        "deepseek-flash"
                    )) == "我的工作配置",
                "默认配置名未按服务商与模型转换为可读名称，或自定义名称被改写"
            );
            let storage =
                |name: &str, provider: &str, bucket: &str| clarora_gpui::backup::StorageProfile {
                    id: name.into(),
                    name: name.into(),
                    config: clarora_gpui::backup::StorageConfig {
                        provider: provider.into(),
                        bucket: bucket.into(),
                        ..Default::default()
                    },
                };
            ensure!(
                clarora_gpui::backup::display_storage_profile_name(&storage(
                    "当前存储",
                    "oss",
                    " clarora-backups "
                )) == "OSS · clarora-backups"
                    && clarora_gpui::backup::display_storage_profile_name(&storage(
                        "当前存储",
                        "s3",
                        ""
                    )) == "S3 默认存储"
                    && clarora_gpui::backup::display_storage_profile_name(&storage(
                        "当前存储",
                        "",
                        ""
                    )) == "默认存储"
                    && clarora_gpui::backup::display_storage_profile_name(&storage(
                        "家庭备份",
                        "s3",
                        "clarora-backups"
                    )) == "家庭备份",
                "默认存储名未按存储类型与 Bucket 转换为可读名称，或自定义名称被改写"
            );
            let mut layouts = vec![];
            let mut key_statuses = std::collections::BTreeSet::new();
            // Render the saved-profile chips in every layout case: two legacy
            // default names plus a custom name, so 340px wrapping and the
            // custom-name passthrough are measured together.
            app.data.ai_profiles = vec![
                readable(
                    "ai-fixture-default",
                    "当前配置",
                    clarora_gpui::ai::PROVIDER_OPENCODE_GO,
                    "deepseek-v4.1-flash",
                ),
                readable(
                    "ai-fixture-custom",
                    "家庭多语言学习配置",
                    clarora_gpui::ai::PROVIDER_DEEPSEEK,
                    "deepseek-flash",
                ),
                readable(
                    "ai-fixture-default-2",
                    "当前配置",
                    clarora_gpui::ai::PROVIDER_CUSTOM,
                    "gpt-4o-mini-with-a-rather-long-model-identifier",
                ),
            ];
            app.data.active_ai_profile = "ai-fixture-default".into();
            for mode in [ThemeMode::Light, ThemeMode::Dark] {
                Theme::change(mode, None, cx);
                design::apply(cx);
                for width in [340., 620., 1000.] {
                    for (case_index, case) in [
                        "signed-out",
                        "connected",
                        "permission-required",
                        "waiting-error",
                        "pending-registration",
                        "exchange-forbidden",
                        "legacy-keychain",
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let pending = matches!(case, "pending-registration" | "exchange-forbidden");
                        let profile = Profile {
                            id: uuid::Uuid::new_v4().to_string(),
                            client_id: "fixture-client".into(),
                            subject: if pending {
                                String::new()
                            } else {
                                "fixture-subject".into()
                            },
                            email: "fixture-account@example.invalid".into(),
                            connected: !pending && case != "legacy-keychain",
                            sharing: case != "permission-required",
                            model: "fixture-model".into(),
                            models: vec![Model {
                                slug: "fixture-model".into(),
                                display_name: "Fixture model".into(),
                                reasoning_levels: vec![
                                    "low".into(),
                                    "medium".into(),
                                    "high".into(),
                                    "xhigh".into(),
                                ],
                                default_reasoning_level: "medium".into(),
                            }],
                            models_updated_at: 0,
                            reasoning_effort: if case == "connected" {
                                "xhigh".into()
                            } else {
                                String::new()
                            },
                        };
                        app.chatgpt.snapshot = if case == "signed-out" {
                            Snapshot::default()
                        } else {
                            Snapshot {
                                enabled: !pending,
                                active: if case == "pending-registration" {
                                    String::new()
                                } else {
                                    profile.id.clone()
                                },
                                profiles: vec![profile],
                                needs_legacy_import: case == "legacy-keychain",
                                ..Default::default()
                            }
                        };
                        app.chatgpt.status = if case == "waiting-error" {
                            "正在等待浏览器授权，可以继续切换栏目学习。".into()
                        } else {
                            String::new()
                        };
                        app.chatgpt.error = if case == "exchange-forbidden" {
                            "换取登录凭证失败（HTTP 403）：OpenAI 拒绝了本次登录请求，具体限制尚无法确定。请复制错误详情进一步排查。\n诊断：code=unsupported_country_region_territory; response=error_object; request=fixture-request".into()
                        } else if case == "waiting-error" {
                            "ChatGPT 会员使用额度已达上限，请到设置查看用量。".into()
                        } else {
                            String::new()
                        };
                        // Both mutually exclusive panels must fit, and the custom
                        // form must not overflow when the visual-model field or
                        // the inline save-as card unfolds. The API Key badge is
                        // exercised in all three states so the 340px measurement
                        // covers the masked-tail, re-entry and unconfigured labels.
                        let draft_provider = app.value(crate::InputKey::AiProvider, cx);
                        let draft_url = app.value(crate::InputKey::BaseUrl, cx);
                        let fixture = |base_url: String| clarora_gpui::ai::Config {
                            provider: draft_provider.clone(),
                            base_url,
                            model: "fixture-model".into(),
                            credential_id: "fixture-credential".into(),
                            key_hint: "…9f2c".into(),
                            ..Default::default()
                        };
                        let (saved_ai, expected_key) = match case_index % 3 {
                            0 => (
                                Some(fixture(draft_url.clone())),
                                clarora_gpui::ai::KeyStatus::Configured {
                                    hint: "…9f2c".into(),
                                },
                            ),
                            1 => (
                                Some(fixture(format!(
                                    "{}/switched",
                                    draft_url.trim_end_matches('/')
                                ))),
                                clarora_gpui::ai::KeyStatus::NeedsReentry,
                            ),
                            _ => (None, clarora_gpui::ai::KeyStatus::Missing),
                        };
                        let key_status = clarora_gpui::ai::key_status(
                            saved_ai.as_ref(),
                            &draft_provider,
                            &draft_url,
                        );
                        ensure!(
                            key_status == expected_key,
                            "API Key 状态与草稿不匹配：{case}，{key_status:?} != {expected_key:?}"
                        );
                        let key_label = match key_status {
                            clarora_gpui::ai::KeyStatus::Configured { .. } => "configured",
                            clarora_gpui::ai::KeyStatus::NeedsReentry => "needs-reentry",
                            clarora_gpui::ai::KeyStatus::Missing => "missing",
                        };
                        app.data.saved_ai = saved_ai;
                        for (tab, advanced, save_as) in [
                            (true, false, false),
                            (false, false, false),
                            (false, true, false),
                            (false, false, true),
                        ] {
                            app.chatgpt.view_tab_chatgpt = tab;
                            app.chatgpt.custom_advanced_open = advanced;
                            app.chatgpt.save_as_open = save_as;
                            let mut panel = app.chatgpt_settings(cx);
                            let measured = panel.layout_as_root(
                                size(
                                    AvailableSpace::Definite(px(width)),
                                    AvailableSpace::MaxContent,
                                ),
                                window,
                                cx,
                            );
                            ensure!(
                                f32::from(measured.width) <= width + 1.
                                    && f32::from(measured.height) > 100.
                                    && f32::from(measured.height) < 2000.,
                                "ChatGPT settings layout overflow: {case}, {mode:?}, {width}, tab={tab}, advanced={advanced}, save_as={save_as}, {measured:?}"
                            );
                            if !tab {
                                key_statuses.insert(key_label);
                            }
                            layouts.push(json!({"case":case,"theme":format!("{mode:?}"),"width":width,"tab":if tab {"chatgpt"} else {"custom"},"advanced":advanced,"save_as_open":save_as,"key_status":key_label,"measured_width":f32::from(measured.width),"height":f32::from(measured.height)}));
                        }
                    }
                }
            }
            ensure!(
                ["configured", "needs-reentry", "missing"]
                    .iter()
                    .all(|label| key_statuses.contains(label)),
                "API Key 三种状态未全部进入布局检查：{key_statuses:?}"
            );
            // Verify native Markdown table rendering with horizontal scroll:
            // 1. Table style explicitly enables Overflow::Scroll on x-axis.
            // 2. On the SAME TextView ID, streaming a new table row (without
            //    any unrelated code block) increases height while staying
            //    bounded within the 340px narrow sidebar.
            // 3. Fenced pipe-table code blocks also render cleanly at 340px.
            ensure!(
                assistant_history_ui::answer_table_style().overflow.x == Some(Overflow::Scroll),
                "assistant Markdown table style must enable horizontal scrolling"
            );
            let wide_table_base = "\
| 英文例句 | 中文释义 | 词性 | 路径示例 | 转义竖线 |
| --- | --- | --- | --- | --- |
| Visitors **will be directed** to the main entrance. | 会有人指引访客去正门。 | 被动语态 | C:\\Temp\\tool | a\\|b |";
            let wide_table_streamed = format!(
                "{wide_table_base}\n| New students **will be directed** to the desk. | 新生会被指引去前台。 | 被动语态 | D:\\Data\\notes | c\\|d |"
            );
            let table_check =
                window.use_keyed_state("probe-wide-table-stream-check", cx, |_, _| {
                    WideTableStreamCheck {
                        base: None,
                        started: Instant::now(),
                    }
                });
            let base_measured = if let Some(base) = table_check.read(cx).base {
                base
            } else {
                let mut base_el = assistant_history_ui::render_answer_markdown(
                    "probe-wide-table-stream",
                    wide_table_base,
                    UiLang::Zh,
                );
                let base_measured = base_el.layout_as_root(
                    size(
                        AvailableSpace::Definite(px(340.)),
                        AvailableSpace::MaxContent,
                    ),
                    window,
                    cx,
                );
                // Kick off the same-ID append; TextView commits appended
                // Markdown on the background parser's next turn.
                let mut streamed_el = assistant_history_ui::render_answer_markdown(
                    "probe-wide-table-stream",
                    &wide_table_streamed,
                    UiLang::Zh,
                );
                let _ = streamed_el.layout_as_root(
                    size(
                        AvailableSpace::Definite(px(340.)),
                        AvailableSpace::MaxContent,
                    ),
                    window,
                    cx,
                );
                table_check.update(cx, |check, _| check.base = Some(base_measured));
                return Ok(None);
            };
            let mut streamed_el = assistant_history_ui::render_answer_markdown(
                "probe-wide-table-stream",
                &wide_table_streamed,
                UiLang::Zh,
            );
            let streamed_measured = streamed_el.layout_as_root(
                size(
                    AvailableSpace::Definite(px(340.)),
                    AvailableSpace::MaxContent,
                ),
                window,
                cx,
            );
            if !(f32::from(base_measured.width) <= 341.
                && f32::from(base_measured.height) > 40.
                && f32::from(streamed_measured.width) <= 341.
                && f32::from(streamed_measured.height) > f32::from(base_measured.height) + 16.)
            {
                if table_check.read(cx).started.elapsed() < Duration::from_secs(2) {
                    return Ok(None);
                }
                anyhow::bail!(
                    "narrow assistant wide Markdown table failed same-id streaming layout check: base={base_measured:?}, streamed={streamed_measured:?}"
                );
            }
            let fenced_table = "```\n| not | a | table |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n```";
            let mut fenced_el = assistant_history_ui::render_answer_markdown(
                "probe-fenced-table",
                fenced_table,
                UiLang::Zh,
            );
            let fenced_measured = fenced_el.layout_as_root(
                size(
                    AvailableSpace::Definite(px(340.)),
                    AvailableSpace::MaxContent,
                ),
                window,
                cx,
            );
            ensure!(
                f32::from(fenced_measured.width) <= 341. && f32::from(fenced_measured.height) > 24.,
                "fenced table code block failed 340px layout check: {fenced_measured:?}"
            );
            Ok(Some(layouts))
        })();
        app.chatgpt.snapshot = saved;
        app.data.saved_ai = saved_ai;
        app.data.ai_profiles = saved_ai_profiles;
        app.data.active_ai_profile = saved_active_ai_profile;
        app.chatgpt.status = status;
        app.chatgpt.error = error;
        app.chatgpt.view_tab_chatgpt = view_tab;
        app.chatgpt.custom_advanced_open = advanced_open;
        app.chatgpt.save_as_open = save_as_open;
        cx.notify();
        Theme::change(theme, None, cx);
        design::apply(cx);
        result
    }
}

impl AppView {
    /// Layout APIs must run inside Render, never from a timer/worker callback.
    pub(crate) fn capture_chatgpt_settings_layouts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.diagnostic.as_ref().is_some_and(|d| d.needs_layouts())
            && let Some(result) = Probe::chatgpt_layouts(self, window, cx)
                .map_err(|e| format!("{e:#}"))
                .transpose()
            && let Some(diagnostic) = &mut self.diagnostic
        {
            diagnostic.layouts_ready(result);
        }
    }
}
impl diagnostics::Probe for Probe {
    fn tick(
        &mut self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<bool> {
        self.step(app, window, cx)?;
        Ok(self.finished)
    }
    fn failed(&mut self, error: String) -> Result<()> {
        self.report(Some(false), Some(error))
    }
    fn cleanup(&mut self, _app: &mut AppView, _window: &mut Window, cx: &mut Context<AppView>) {
        if let Some(previous) = self.clipboard_before.take() {
            cx.write_to_clipboard(previous);
        }
    }
    fn needs_layouts(&self) -> bool {
        self.stage == 25 && self.chatgpt_layout_result.is_none()
    }
    fn layouts_ready(&mut self, result: Result<Vec<Value>, String>) {
        self.chatgpt_layout_result = Some(result);
    }
    fn closing(&mut self, app: &mut AppView) -> Result<()> {
        ensure!(self.closing && self.stage == 27, "探针未完成所有检查即关闭");
        ensure!(
            app.lib
                .setting(&format!("chat_draft_{}", context(AUDIO_A)))?
                == LAST_DRAFT,
            "立即关闭丢失最后一笔InputState输入"
        );
        ensure!(
            app.lib
                .setting(&format!("chat_draft_{}", context(AUDIO_B)))?
                == DRAFT_B,
            "关闭写入覆盖了材料B草稿"
        );
        self.note(
            if self.global_quit {
                "真实全局Quit action异步flush确认/SQLite保留最后输入"
            } else {
                "真实原生关闭异步flush确认/SQLite保留最后输入"
            },
            app,
        )?;
        self.report(Some(true), None)
    }
}
