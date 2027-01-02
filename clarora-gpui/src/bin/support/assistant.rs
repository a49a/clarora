//! Real HTTP / explicit selected-text / SQLite conversation workflow.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    ai,
    assistant::{self, ColumnWidth, Reference, ReferenceKind},
    chat_store,
    data::Library,
    process,
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

pub fn run(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(parent.root.join("global-assistant"))?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = format!("http://{}", listener.local_addr()?);
    let server = thread::spawn(move || -> Result<Vec<Value>> {
        let mut seen = vec![];
        for index in 0..3 {
            let (mut socket, _) = listener.accept()?;
            socket.set_read_timeout(Some(Duration::from_secs(10)))?;
            let mut bytes = vec![];
            let mut buf = [0u8; 4096];
            let header = loop {
                let count = socket.read(&mut buf)?;
                ensure!(count > 0, "HTTP header closed");
                bytes.extend_from_slice(&buf[..count]);
                if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    break end + 4;
                }
            };
            let length = String::from_utf8_lossy(&bytes[..header])
                .lines()
                .find_map(|line| {
                    line.to_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|s| s.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            while bytes.len() < header + length {
                let count = socket.read(&mut buf)?;
                ensure!(count > 0, "HTTP body closed");
                bytes.extend_from_slice(&buf[..count]);
            }
            seen.push(serde_json::from_slice(&bytes[header..header + length])?);
            let finish = if index == 2 { "length" } else { "stop" };
            let payload = format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content":format!("清晰的回答 {index}")},"finish_reason":finish}]})
            );
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            )?;
        }
        Ok(seen)
    });
    ai::save_shared(
        &lib,
        ai::Config {
            base_url: address,
            model: "text-model".into(),
            vision_model: "vision-model".into(),
            ..Default::default()
        },
        "",
    )?;
    const TITLE: &str = "Fixture-Private-Video-Title.mp4";
    let old_ref = json!({"label":format!("视频学习 · {TITLE}"),"text":"The bread is baked fresh every morning."});
    let first: Reference = serde_json::from_value(old_ref.clone())?;
    let old_video_text = format!(
        "视频：{TITLE}\n引用范围：所选一句 · 00:00–00:03\n以下仅为字幕文本，不包含画面信息：\n[00:00:00.000–00:00:03.000] The bread is baked fresh every morning."
    );
    let old_wrapped = json!({"label":format!("视频学习 · {TITLE}"),"text":old_video_text});
    let restored: Reference = serde_json::from_value(old_wrapped.clone())?;
    ensure!(
        restored.text == first.text,
        "旧草稿没有去掉自动标题／时间标记"
    );
    let new_turn = assistant::user_turn("fresh 在这里是什么意思？", std::slice::from_ref(&first));
    ensure!(
        new_turn["references"][0].get("label").is_none(),
        "新消息仍保存来源名称"
    );
    let cancel = process::cancel_token();
    let subtitle_refs: Vec<Reference> = serde_json::from_value(json!([
        {"kind":"selected_subtitle","text":first.text},
        {"kind":"transcript_background","text":"The bread is baked fresh every morning.\nWe open at eight."}
    ]))?;
    let reply = assistant::ask(
        &lib,
        "fresh 在这里是什么意思？",
        &subtitle_refs,
        &[],
        &cancel,
        |_| {},
    )?;
    ensure!(reply.answer == "清晰的回答 0", "首次回答错误");
    let mut history = vec![
        json!({"role":"user","content":"fresh 在这里是什么意思？","references":[old_wrapped]}),
        json!({"role":"assistant","content":reply.answer}),
    ];
    let picture = Reference {
        text: "I baked fresh bread this morning.\n这是鼠标选取的作答。".into(),
        ..Default::default()
    };
    let second = assistant::ask(
        &lib,
        "与这句比较一下",
        std::slice::from_ref(&picture),
        &history,
        &cancel,
        |_| {},
    )?;
    history.extend([
        assistant::user_turn("与这句比较一下", std::slice::from_ref(&picture)),
        json!({"role":"assistant","content":second.answer}),
    ]);
    chat_store::save(
        &lib,
        "global-session",
        assistant::CONTEXT,
        "跨模块对话",
        &history,
    )?;
    let reopened = Library::open(lib.root.clone())?;
    let loaded = chat_store::get(&reopened, assistant::CONTEXT, "global-session")?.unwrap();
    ensure!(loaded.messages == history, "重开丢失引用或会话");
    history.extend([
        json!({"role":"user","content":"旧会话追问","reference":old_video_text}),
        json!({"role":"assistant","content":"旧回答"}),
    ]);
    ensure!(
        assistant::ask(&lib, "这次会截断", &[], &history, &cancel, |_| {}).is_err(),
        "截断被误认成功"
    );
    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    ensure!(
        assistant::ask(&lib, "取消", &[], &history, &cancel, |_| {}).is_err(),
        "取消仍发送"
    );
    let requests = server.join().unwrap()?;
    ensure!(
        requests[0]["model"] == "text-model" && requests[1]["model"] == "text-model",
        "模型选择错误"
    );
    let content = requests[0]["messages"][1]["content"]
        .as_str()
        .unwrap_or_default();
    ensure!(
        content
            == format!(
                "fresh 在这里是什么意思？\n\n<reference group=\"1\" kind=\"selected_subtitle\">\n{}\n</reference>\n\n<reference group=\"2\" kind=\"transcript_background\">\nThe bread is baked fresh every morning.\nWe open at eight.\n</reference>",
                first.text
            ),
        "发送内容没有区分所选字幕与完整背景"
    );
    let serialized = requests[1].to_string();
    ensure!(
        serialized.contains("fresh every morning") && serialized.contains("I baked fresh bread"),
        "多轮请求遗漏原引用／新选区"
    );
    for request in &requests {
        let body = request.to_string();
        ensure!(
            !body.contains(TITLE)
                && !body.contains("source=")
                && !body.contains("视频学习")
                && !body.contains("引用范围："),
            "HTTP 请求夹带自动标题／来源：{body}"
        );
    }
    ensure!(
        assistant::messages(
            "文件名是我选取的内容",
            &[Reference {
                text: TITLE.into(),
                ..Default::default()
            }],
            &[]
        )?
        .last()
        .unwrap()["content"]
            .as_str()
            .unwrap()
            .contains(TITLE),
        "用户实际选取的文字被删除"
    );
    ensure!(
        requests[2].to_string().contains("I baked fresh bread"),
        "追问丢失引用"
    );
    ensure!(
        !serde_json::to_string(&history)?.contains("base64"),
        "数据库写入图片 base64"
    );
    ensure!(
        assistant::validate(&[Reference {
            text: "中".repeat(120001),
            ..Default::default()
        }])
        .is_err(),
        "过长引用静默截断"
    );
    ensure!(
        !requests[0].to_string().contains("I baked fresh bread"),
        "首轮误带其他模块材料"
    );
    ensure!(
        assistant::validate(
            &(0..5)
                .map(|index| Reference {
                    text: format!("material {index}"),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )
        .is_err(),
        "过多引用未拒绝"
    );
    let selected = Reference {
        text: "selected sentence".into(),
        kind: ReferenceKind::SelectedSubtitle,
        source: Some("video:A:1".into()),
        revision: Some("rev-a".into()),
        sentence: None,
    };
    let old_background = Reference {
        text: "A full material".into(),
        kind: ReferenceKind::TranscriptBackground,
        source: Some("video:A:1".into()),
        revision: Some("rev-a".into()),
        sentence: None,
    };
    let current = assistant::with_transcript_background(
        vec![selected.clone(), old_background],
        "B full material".into(),
        Some("video:B:1"),
        Some("rev-b"),
    )?;
    ensure!(
        current.len() == 3
            && current[0] == selected
            && current[1].text == "A full material"
            && current[2].text == "B full material"
            && current[2].source.as_deref() == Some("video:B:1"),
        "opening B replaced A's background or selection"
    );
    let outbound = assistant::messages("compare", &current, &[])?;
    let outbound = outbound.last().unwrap()["content"].as_str().unwrap();
    ensure!(
        outbound.contains("selected sentence")
            && outbound.contains("A full material")
            && outbound.contains("B full material")
            && !outbound.contains("video:A")
            && !outbound.contains("video:B"),
        "A/B content was not preserved without local source IDs"
    );
    ensure!(
        assistant::with_transcript_background(
            current.clone(),
            "B full material".into(),
            Some("video:B:1"),
            Some("rev-b"),
        )? == current,
        "reopening appended the same full background twice"
    );
    let cue_a = clarora_gpui::subtitles::Cue {
        track: None,
        start: 0.,
        end: 1.,
        text: "same timing".into(),
    };
    let mut cue_b = cue_a.clone();
    cue_b.text = "regenerated text".into();
    ensure!(
        assistant::subtitle_revision(std::slice::from_ref(&cue_a))
            != assistant::subtitle_revision(std::slice::from_ref(&cue_b)),
        "字幕文本变化未改变引用修订"
    );
    let regenerated = assistant::with_transcript_background(
        current.clone(),
        "A regenerated material".into(),
        Some("video:A:1"),
        Some("rev-a2"),
    )?;
    ensure!(
        regenerated.len() == 4
            && regenerated
                .iter()
                .any(|reference| reference.text == "A full material")
            && regenerated
                .iter()
                .any(|reference| reference.text == "A regenerated material"),
        "字幕重新生成后旧快照未保留"
    );
    ensure!(
        assistant::with_transcript_background(current, "x".repeat(120_001), None, None).is_err(),
        "oversized current material was accepted"
    );
    for (viewport, nav, page_min, mode, expected_width, expected_side) in [
        (900., 224., 760., ColumnWidth::Default, 360., false),
        (900., 224., 760., ColumnWidth::Wide, 360., false),
        (1280., 224., 760., ColumnWidth::Default, 460.8, true),
        (1280., 224., 760., ColumnWidth::Wide, 612.8, true),
        (1440., 224., 760., ColumnWidth::Default, 560., true),
        (1440., 224., 760., ColumnWidth::Wide, 720., true),
        (1512., 224., 760., ColumnWidth::Default, 560., true),
        (1512., 224., 760., ColumnWidth::Wide, 720., true),
        (1920., 224., 760., ColumnWidth::Default, 560., true),
        (1920., 224., 760., ColumnWidth::Wide, 720., true),
        (1280., 224., 620., ColumnWidth::Default, 560., true),
        (1280., 224., 620., ColumnWidth::Wide, 628., true),
        (1440., 224., 620., ColumnWidth::Default, 560., true),
        (1440., 224., 620., ColumnWidth::Wide, 720., true),
    ] {
        let available = viewport - nav - 32.;
        let width = assistant::column_width(available, page_min, mode);
        ensure!(
            (width - expected_width).abs() < 0.01
                && assistant::side_by_side(available, page_min, width, mode) == expected_side,
            "助手布局阈值错误：{viewport}/{page_min}/{mode:?} -> {width}/{expected_side}"
        );
    }
    ensure!(
        assistant::column_width(600., 620., ColumnWidth::Default) == assistant::MIN_COLUMN,
        "过窄窗口的助手列低于最低宽度"
    );
    ensure!(
        assistant::comparison_panel_width(assistant::DEFAULT_COLUMN) == 1148.
            && assistant::comparison_panel_width(assistant::WIDE_COLUMN) == 1468.
            && assistant::COMPARISON_MIN_WIDTH == 812.
            && assistant::side_by_side(1664., 620., 1148., ColumnWidth::Default)
            && !assistant::side_by_side(984., 620., 1148., ColumnWidth::Default),
        "双模型对比面板没有按单一模型宽度加倍或布局阈值错误"
    );
    let same_a = Reference {
        text: "same sentence".into(),
        kind: ReferenceKind::SelectedSubtitle,
        source: Some("video:A:1".into()),
        revision: Some("rev-a".into()),
        sentence: None,
    };
    let same_b = Reference {
        text: "same sentence".into(),
        kind: ReferenceKind::SelectedSubtitle,
        source: Some("video:B:1".into()),
        revision: Some("rev-b".into()),
        sentence: None,
    };
    let grouped = vec![
        same_a,
        Reference {
            text: "A background".into(),
            kind: ReferenceKind::TranscriptBackground,
            source: Some("video:A:1".into()),
            revision: Some("rev-a".into()),
            sentence: None,
        },
        same_b,
        Reference {
            text: "B background".into(),
            kind: ReferenceKind::TranscriptBackground,
            source: Some("video:B:1".into()),
            revision: Some("rev-b".into()),
            sentence: None,
        },
    ];
    let grouped_content = assistant::messages("compare", &grouped, &[])?;
    let grouped_content = grouped_content.last().unwrap()["content"].as_str().unwrap();
    ensure!(
        grouped_content.contains("<reference group=\"1\" kind=\"selected_subtitle\">")
            && grouped_content.contains("<reference group=\"1\" kind=\"transcript_background\">")
            && grouped_content.contains("<reference group=\"2\" kind=\"selected_subtitle\">")
            && grouped_content.contains("<reference group=\"2\" kind=\"transcript_background\">"),
        "同一句来自不同材料时没有按匿名组配对"
    );
    ensure!(
        assistant::group_indices(&grouped) == vec![0, 0, 1, 1],
        "预览分组与出站引用分组不一致"
    );
    let revisions = (0..5)
        .map(|index| Reference {
            text: format!("revision {index}"),
            kind: ReferenceKind::TranscriptBackground,
            source: Some("video:A:1".into()),
            revision: Some(format!("rev-{index}")),
            sentence: None,
        })
        .collect::<Vec<_>>();
    ensure!(
        assistant::validate(&revisions).is_err()
            && assistant::messages("compare revisions", &revisions, &[]).is_err(),
        "同一来源的五个修订没有按五组拒绝"
    );
    let four = revisions[..4].to_vec();
    ensure!(assistant::validate(&four).is_ok(), "四个来源修订被误拒绝");
    let old_turn = json!({
        "role": "user",
        "content": "旧会话",
        "references": revisions.clone(),
    });
    ensure!(
        assistant::messages("继续旧会话", &[], &[old_turn]).is_ok(),
        "旧会话被新的引用上限阻断"
    );
    results.push(json!({"workflow":"同一来源五个修订仅限制新草稿、旧会话仍可发送","passed":true}));
    results.push(json!({"workflow":"同一句 A/B 选句与全文按匿名组配对","passed":true}));
    results.push(
        json!({"workflow":"助手宽窄布局：900/1280/1440/1920与视频/其他模块阈值","passed":true}),
    );
    std::fs::write(
        lib.root.join("request-evidence.json"),
        serde_json::to_vec_pretty(&requests)?,
    )?;
    std::fs::write(
        lib.root.join("conversation.json"),
        serde_json::to_vec_pretty(&loaded.messages)?,
    )?;
    results.push(json!({"workflow":"global_assistant_selected_references_and_history","passed":true,"requests":requests.len(),"evidence":lib.root}));

    // Dual-model comparison schema: primary content/reasoning plus comparison
    // metadata survive SQLite and drive the next outbound context.
    let session_lib = Library::open(parent.root.join("assistant-compare-session"))?;
    let comparison = assistant::Comparison {
        primary: assistant::ComparisonSide::B,
        a: assistant::ComparisonEntry {
            model: assistant::ComparisonModel {
                id: "api:a".into(),
                name: "模型 A".into(),
                model: "model-a".into(),
            },
            content: "answer A".into(),
            reasoning: "reason A".into(),
            error: String::new(),
        },
        b: assistant::ComparisonEntry {
            model: assistant::ComparisonModel {
                id: "api:b".into(),
                name: "模型 B".into(),
                model: "model-b".into(),
            },
            content: "answer B".into(),
            reasoning: "reason B".into(),
            error: String::new(),
        },
    };
    let mut assistant_message = json!({
        "role": "assistant",
        "content": "answer B",
        "reasoning_content": "reason B"
    });
    assistant_message["comparison"] = serde_json::to_value(&comparison)?;
    let comparison_messages = vec![
        assistant::user_turn(
            "比较问题",
            &[Reference {
                text: "比较材料".into(),
                ..Default::default()
            }],
        ),
        assistant_message,
    ];
    ai::save_chat(
        &session_lib,
        "compare-session",
        assistant::CONTEXT,
        "比较问题",
        &comparison_messages,
    )?;
    let reopened = Library::open(session_lib.root.clone())?;
    let loaded = chat_store::get(&reopened, assistant::CONTEXT, "compare-session")?
        .context("comparison session missing after reopen")?;
    let parsed = assistant::Comparison::from_message(&loaded.messages[1])
        .context("comparison metadata did not round-trip")?;
    ensure!(
        parsed == comparison
            && loaded.messages[1]["content"] == "answer B"
            && loaded.messages[1]["reasoning_content"] == "reason B",
        "comparison metadata or primary mirror changed after SQLite reopen"
    );
    let outbound = assistant::messages_for(
        "下一问",
        &[],
        &loaded.messages,
        clarora_gpui::language::TargetLang::Zh,
    )?;
    let assistant_contents = outbound
        .iter()
        .filter(|message| message["role"] == "assistant")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>();
    ensure!(
        assistant_contents == vec!["answer B"],
        "outbound context did not use the selected primary answer: {assistant_contents:?}"
    );
    let preference = assistant::ComparePreference {
        enabled: true,
        a: "api:a".into(),
        b: "api:b".into(),
    };
    assistant::save_compare_preference(&reopened, &preference)?;
    ensure!(
        assistant::load_compare_preference(&Library::open(reopened.root.clone())?) == preference,
        "compare preference did not persist across reopen"
    );
    results.push(json!({
        "workflow": "双模型消息 comparison 元数据往返 SQLite 且下一轮上下文使用主回答",
        "passed": true
    }));

    // Explicit API target routing must bypass the global ChatGPT switch and
    // use the captured profile's credential/model instead of the active one.
    let route_lib = Library::open(parent.root.join("assistant-compare-route"))?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let route_address = format!("http://{}", listener.local_addr()?);
    let route_server = thread::spawn(move || -> Result<(String, String, Value)> {
        let (mut socket, _) = listener.accept()?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut bytes = vec![];
        let mut block = [0u8; 4096];
        let split = loop {
            let count = socket.read(&mut block)?;
            ensure!(count > 0, "explicit target fixture header closed");
            bytes.extend_from_slice(&block[..count]);
            if let Some(index) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                break index + 4;
            }
        };
        let headers = String::from_utf8_lossy(&bytes[..split]).into_owned();
        let length = headers
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .and_then(|value| value.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        while bytes.len() < split + length {
            let count = socket.read(&mut block)?;
            ensure!(count > 0, "explicit target fixture body closed");
            bytes.extend_from_slice(&block[..count]);
        }
        let path = headers
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("")
            .to_string();
        let authorization = headers
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.trim()
                    .eq_ignore_ascii_case("authorization")
                    .then(|| value.trim().to_string())
            })
            .unwrap_or_default();
        let body: Value = serde_json::from_slice(&bytes[split..split + length])?;
        let payload = "data: {\"choices\":[{\"delta\":{\"content\":\"explicit-target-answer\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        )?;
        Ok((path, authorization, body))
    });
    let profile_a = ai::save_profile(
        &route_lib,
        "路由模型 A",
        ai::Config {
            base_url: format!("{route_address}/a/v1"),
            model: "model-a".into(),
            ..Default::default()
        },
        "key-a",
    )?;
    let target_a = ai::ModelTarget::from_profile(&profile_a);
    ai::save_profile(
        &route_lib,
        "路由模型 B",
        ai::Config {
            base_url: format!("{route_address}/b/v1"),
            model: "model-b".into(),
            ..Default::default()
        },
        "key-b",
    )?;
    ensure!(
        ai::load_chat(&route_lib)?.0.model == "model-b",
        "second saved profile did not become the active single model"
    );
    let chatgpt_dir = route_lib.root.join("chatgpt");
    std::fs::create_dir_all(&chatgpt_dir)?;
    let chatgpt_id = "11111111-1111-4111-8111-111111111111";
    std::fs::write(
        chatgpt_dir.join("state.json"),
        json!({
            "host_id": "",
            "enabled": true,
            "active": chatgpt_id,
            "profiles": [{
                "id": chatgpt_id,
                "client_id": "fixture-client",
                "subject": "fixture-subject",
                "email": "fixture@example.invalid",
                "connected": true,
                "sharing": true,
                "model": "chatgpt-global-model",
                "models": []
            }]
        })
        .to_string(),
    )?;
    std::fs::write(
        chatgpt_dir.join(format!("{chatgpt_id}.session")),
        b"CLARORA-CGPT-VAULT-1\nfixture",
    )?;
    ensure!(
        clarora_gpui::chatgpt::enabled(&route_lib)?,
        "fixture did not enable the global ChatGPT switch"
    );
    let cancel = process::cancel_token();
    let reply = ai::chat_messages_with_target(
        &route_lib,
        &target_a,
        assistant::messages("路由问题", &[], &[])?,
        &cancel,
        |_| {},
    )?;
    let (path, authorization, body) = route_server.join().unwrap()?;
    ensure!(
        reply.answer == "explicit-target-answer"
            && path == "/a/v1/chat/completions"
            && authorization == "Bearer key-a"
            && body["model"] == "model-a"
            && body["messages"][1]["content"] == "路由问题",
        "explicit target did not bypass ChatGPT/active profile routing: path={path}, auth={authorization}, model={}",
        body["model"]
    );
    let chatgpt_profile = clarora_gpui::chatgpt::Profile {
        id: chatgpt_id.into(),
        model: "gpt-a".into(),
        reasoning_effort: "high".into(),
        models: vec![
            clarora_gpui::chatgpt::Model {
                slug: "gpt-a".into(),
                display_name: "GPT A".into(),
                reasoning_levels: vec!["high".into()],
                default_reasoning_level: "high".into(),
            },
            clarora_gpui::chatgpt::Model {
                slug: "gpt-b".into(),
                display_name: "GPT B".into(),
                reasoning_levels: vec!["low".into()],
                default_reasoning_level: "low".into(),
            },
        ],
        ..Default::default()
    };
    let target_gpt_a = ai::ModelTarget::from_chatgpt(&chatgpt_profile, &chatgpt_profile.models[0]);
    let target_gpt_b = ai::ModelTarget::from_chatgpt(&chatgpt_profile, &chatgpt_profile.models[1]);
    let round_trip: ai::ModelTarget = serde_json::from_value(serde_json::to_value(&target_gpt_a)?)?;
    ensure!(
        round_trip == target_gpt_a
            && target_gpt_a.id != target_gpt_b.id
            && target_gpt_a.model == "GPT A"
            && target_gpt_b.model == "GPT B"
            && matches!(
                &target_gpt_a.kind,
                ai::ModelTargetKind::ChatGpt {
                    profile_id,
                    model,
                    reasoning_effort,
                } if profile_id == chatgpt_id
                    && model == "gpt-a"
                    && reasoning_effort == "high"
            )
            && matches!(
                &target_gpt_b.kind,
                ai::ModelTargetKind::ChatGpt {
                    model,
                    reasoning_effort,
                    ..
                } if model == "gpt-b" && reasoning_effort.is_empty()
            ),
        "ChatGPT model targets did not snapshot account/model/effort independently: {target_gpt_a:?} {target_gpt_b:?}"
    );
    results.push(json!({
        "workflow": "显式 ModelTarget 在 ChatGPT 启用且其他配置为当前模型时仍按快照配置与凭证路由，ChatGPT 目标按账号/模型/强度快照",
        "passed": true
    }));
    Ok(())
}
