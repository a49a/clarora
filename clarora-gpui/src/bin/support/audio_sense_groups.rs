//! Real SQLite, FFmpeg, loopback HTTP and native-range fixtures for sense groups.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    ai,
    audio_sense_groups::{
        self as sense, BreakStrength, CommitSpec, Policy, SenseGroupSetV1, Source,
    },
    audio_sense_groups_ai as sense_ai, backup,
    data::{Library, Row, id, now, text},
    language::TargetLang,
    process, subtitles,
    subtitles::{Cue, Track},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Reply {
    status: u16,
    content_type: &'static str,
    headers: Vec<(String, String)>,
    body: String,
}
impl Reply {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            headers: vec![],
            body: value.to_string(),
        }
    }
    fn with_header(mut self, key: &str, value: &str) -> Self {
        self.headers.push((key.into(), value.into()));
        self
    }
}
#[derive(Clone, Debug)]
struct RequestRecord {
    path: String,
    headers: String,
    body: Value,
}
type Handler = Arc<dyn Fn(&RequestRecord) -> Reply + Send + Sync>;
struct Server {
    url: String,
    stop: process::Cancel,
    seen: Arc<Mutex<Vec<RequestRecord>>>,
    replies: Arc<Mutex<VecDeque<Reply>>>,
    handler: Arc<Mutex<Option<Handler>>>,
    worker: Option<thread::JoinHandle<Result<()>>>,
}
impl Server {
    fn start() -> Result<Self> {
        Self::start_with(None)
    }
    fn start_with(handler: Option<Handler>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let url = format!("http://{}", listener.local_addr()?);
        let stop = process::cancel_token();
        let flag = stop.clone();
        let seen = Arc::new(Mutex::new(vec![]));
        let seen_worker = seen.clone();
        let replies = Arc::new(Mutex::new(VecDeque::new()));
        let replies_worker = replies.clone();
        let handler = Arc::new(Mutex::new(handler));
        let handler_worker = handler.clone();
        let worker = thread::spawn(move || -> Result<()> {
            while !flag.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                };
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                let mut bytes = vec![];
                let mut buf = [0u8; 8192];
                let split = loop {
                    let read = stream.read(&mut buf)?;
                    ensure!(read > 0, "HTTP 请求头中断");
                    bytes.extend_from_slice(&buf[..read]);
                    if let Some(index) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        break index + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&bytes[..split]).to_string();
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .context("缺少 HTTP Content-Length")?;
                while bytes.len() < split + length {
                    let read = stream.read(&mut buf)?;
                    ensure!(read > 0, "HTTP 请求体中断");
                    bytes.extend_from_slice(&buf[..read]);
                }
                let body: Value = serde_json::from_slice(&bytes[split..split + length])
                    .context("请求体不是 JSON")?;
                let path = headers
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                let record = RequestRecord {
                    path: path.clone(),
                    headers: headers.clone(),
                    body,
                };
                seen_worker.lock().unwrap().push(record.clone());
                let reply = {
                    let handler = handler_worker.lock().unwrap().clone();
                    if let Some(handler) = handler {
                        handler(&record)
                    } else {
                        replies_worker
                            .lock()
                            .unwrap()
                            .pop_front()
                            .unwrap_or_else(|| {
                                Reply::json(
                                    500,
                                    json!({"error":{"message":"unexpected fixture request"}}),
                                )
                            })
                    }
                };
                let mut header = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    reply.status,
                    if (200..300).contains(&reply.status) {
                        "OK"
                    } else {
                        "ERR"
                    },
                    reply.content_type,
                    reply.body.len()
                );
                for (key, value) in &reply.headers {
                    header.push_str(&format!("{key}: {value}\r\n"));
                }
                header.push_str("\r\n");
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(reply.body.as_bytes());
            }
            Ok(())
        });
        Ok(Self {
            url,
            stop,
            seen,
            replies,
            handler,
            worker: Some(worker),
        })
    }
    fn push(&self, reply: Reply) {
        self.replies.lock().unwrap().push_back(reply);
    }
    fn set_handler(&self, handler: Option<Handler>) {
        *self.handler.lock().unwrap() = handler;
    }
    fn seen(&self) -> Vec<RequestRecord> {
        self.seen.lock().unwrap().clone()
    }
    fn clear(&self) {
        self.seen.lock().unwrap().clear();
        self.replies.lock().unwrap().clear();
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .expect("HTTP 线程异常")
                .expect("HTTP 夹具失败");
        }
    }
}

fn wav(lib: &Library, duration_ms: u64, amplitude: f64) -> Result<std::path::PathBuf> {
    let path = lib.root.join(format!("{}-{}ms.wav", id(), duration_ms));
    let mut writer = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let samples = (16_000u64 * duration_ms / 1000) as usize;
    for i in 0..samples {
        let sample = if amplitude == 0. {
            0i16
        } else {
            (((i as f64) * 0.07).sin() * amplitude) as i16
        };
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(path)
}

fn cues_fixture() -> Vec<Cue> {
    let mut first = Cue::with_parts(0., 8., "Hello there.", "你好。", None);
    first.track = Some(Track {
        language: TargetLang::Zh,
        source_lines: 1,
    });
    let mut second = Cue::with_parts(8., 16., "Goodbye now.", "再见。", None);
    second.track = Some(Track {
        language: TargetLang::Zh,
        source_lines: 1,
    });
    vec![first, second]
}

fn audio_row(
    lib: &Library,
    group: &str,
    name: &str,
    duration_ms: u64,
    amplitude: f64,
    cues: Option<&[Cue]>,
) -> Result<(String, std::path::PathBuf)> {
    let wav_path = wav(lib, duration_ms, amplitude)?;
    let subtitle_path = if let Some(cues) = cues {
        let path = lib.root.join(format!("{}.srt", id()));
        fs::write(&path, subtitles::srt(cues))?;
        Some(path)
    } else {
        None
    };
    let audio_id = id();
    lib.put(
        "listening_audios",
        json!({
            "id": audio_id,
            "practice_id": group,
            "name": name,
            "audio_uri": wav_path.to_string_lossy(),
            "subtitle_uri": subtitle_path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            "created_at": now(),
        }),
    )?;
    Ok((audio_id, subtitle_path.unwrap_or_default()))
}

fn set_custom_config(lib: &Library, base: &str, model: &str) -> Result<()> {
    let config = ai::Config {
        provider: ai::PROVIDER_CUSTOM.into(),
        base_url: base.into(),
        model: model.into(),
        ..Default::default()
    };
    lib.set_setting("ai_config", &serde_json::to_string(&config)?)
}

fn set_openai_config(lib: &Library) -> Result<()> {
    let config = ai::Config {
        provider: ai::PROVIDER_CUSTOM.into(),
        base_url: "https://api.openai.com/v1".into(),
        model: "gpt-6.3-astra".into(),
        ..Default::default()
    };
    ai::save(lib, config, "fixture-key", "")?;
    Ok(())
}

fn read_row(lib: &Library, audio_id: &str) -> Result<Row> {
    lib.rows(
        "SELECT * FROM listening_audios WHERE id=?",
        &[audio_id.to_string().into()],
    )?
    .pop()
    .context("音频行缺失")
}

fn commit_spec(
    lib: &Library,
    audio_id: &str,
    token: &str,
    source: Source,
    payload: SenseGroupSetV1,
) -> Result<CommitSpec> {
    let row = read_row(lib, audio_id)?;
    let media_path = std::path::PathBuf::from(text(&row, "audio_uri"));
    let (media_sha256, media_stamp) = sense::sha256_file(&media_path)?;
    let subtitle = text(&row, "subtitle_uri");
    let subtitle_path = (!subtitle.is_empty()).then(|| std::path::PathBuf::from(&subtitle));
    let subtitle_stamp = match &subtitle_path {
        Some(path) => Some(sense::file_stamp(path)?),
        None => None,
    };
    let original_cue_sha256 = match source {
        Source::TimedCues => {
            let body = fs::read_to_string(subtitle_path.as_ref().context("缺少字幕")?)?;
            Some(sense::cues_sha256(&subtitles::parse_saved(
                &body, &subtitle,
            )))
        }
        Source::NativeAudio => None,
    };
    Ok(CommitSpec {
        audio_id: audio_id.to_string(),
        job_token: token.to_string(),
        source,
        media_sha256,
        duration_ms: sense::probe_duration_ms(&media_path, &process::cancel_token())?,
        original_cue_sha256,
        provider_label: "fixture".into(),
        model: "fixture-model".into(),
        payload,
        media_path,
        media_stamp,
        subtitle_path,
        subtitle_stamp,
    })
}

fn test_planner(results: &mut Vec<Value>) -> Result<()> {
    let cues = cues_fixture();
    let breaks = vec![(0, BreakStrength::Strong)];
    let payload =
        sense::plan_timed(&cues, 16_000, &breaks).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    sense::validate_payload(&payload, 16_000)?;
    ensure!(payload.segments.len() == 2, "16 秒应切为两段");
    ensure!(
        payload.segments[0].start_ms == 0 && payload.segments[0].end_ms == 8_000,
        "首段错误"
    );
    ensure!(
        payload.segments[1].start_ms == 8_000 && payload.segments[1].end_ms == 16_000,
        "次段错误"
    );
    ensure!(
        payload.segments[0].alignment == sense::Alignment::Anchored,
        "字幕边界应为 anchored"
    );
    ensure!(
        payload.segments[0].text == "Hello there." && payload.segments[1].text == "Goodbye now.",
        "原文归属错误"
    );
    ensure!(payload.skipped.is_empty(), "短音频不应跳过");
    results.push(json!({"workflow":"意群规划：16 秒字幕边界 DP","passed":true}));

    // 31 秒：建议断点 8/19/28 秒，28 秒后只有 3 秒，必须舍弃 28。
    let long: Vec<Cue> = vec![
        Cue::with_parts(0., 8., "One.", "", None),
        Cue::with_parts(8., 19., "Two.", "", None),
        Cue::with_parts(19., 28., "Three.", "", None),
        Cue::with_parts(28., 31., "Four.", "", None),
    ];
    let breaks = vec![
        (0, BreakStrength::Strong),
        (1, BreakStrength::Strong),
        (2, BreakStrength::Strong),
    ];
    let payload =
        sense::plan_timed(&long, 31_000, &breaks).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    sense::validate_payload(&payload, 31_000)?;
    let lens: Vec<u64> = payload
        .segments
        .iter()
        .map(|s| s.end_ms - s.start_ms)
        .collect();
    ensure!(
        lens.iter().all(|len| (5_000..=15_000).contains(len)),
        "31 秒段长越界"
    );
    ensure!(
        payload.segments.last().unwrap().end_ms == 31_000,
        "末段未覆盖尾部"
    );
    results.push(json!({"workflow":"意群规划：31 秒舍弃不合法 3 秒尾段","passed":true}));

    // 18 秒单条 cue：强制近似切分，5–15 秒内覆盖完整。
    let single = vec![Cue::with_parts(0., 18., "A long single cue.", "", None)];
    let payload = sense::plan_timed(&single, 18_000, &[]).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    sense::validate_payload(&payload, 18_000)?;
    ensure!(payload.segments.len() == 2, "18 秒须拆为两段");
    ensure!(
        payload
            .segments
            .iter()
            .all(|s| s.alignment == sense::Alignment::Approximate),
        "长 cue 强制断点应标近似"
    );
    results.push(json!({"workflow":"意群规划：18 秒无候选强制近似切分","passed":true}));

    // 70 秒两段语音，中间与头尾静音被跳过。
    let gap = vec![
        Cue::with_parts(1., 8., "First phrase.", "", None),
        Cue::with_parts(40., 48., "Second phrase.", "", None),
    ];
    let payload = sense::plan_timed(&gap, 70_000, &[]).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    sense::validate_payload(&payload, 70_000)?;
    ensure!(payload.segments.len() == 2, "两处语音应分别为段");
    ensure!(payload.skipped.len() == 3, "头尾与中间静音应跳过");
    let lens: Vec<u64> = payload
        .segments
        .iter()
        .map(|s| s.end_ms - s.start_ms)
        .collect();
    ensure!(
        lens.iter().all(|len| (5_000..=15_000).contains(len)),
        "跳段后段长越界"
    );
    results.push(json!({"workflow":"意群规划：跳过长静音且保持 5–15 秒","passed":true}));

    // 短于 5 秒与校验器拒绝。
    ensure!(
        sense::plan_timed(&[Cue::with_parts(0., 4.9, "Short.", "", None)], 4_900, &[]).is_err(),
        "短于 5 秒应拒绝"
    );
    let mut bad = payload.clone();
    bad.segments[0].end_ms = bad.segments[0].start_ms + 4_999;
    ensure!(
        sense::validate_payload(&bad, 70_000).is_err(),
        "校验器应拒绝 4.999 秒"
    );
    let mut bad = payload.clone();
    bad.segments[0].end_ms = bad.segments[0].start_ms + 15_001;
    ensure!(
        sense::validate_payload(&bad, 70_000).is_err(),
        "校验器应拒绝 15.001 秒"
    );
    // 恰好 5 秒与 15 秒边界合法。
    let five = sense::plan_timed(&[Cue::with_parts(0., 5., "Five.", "", None)], 5_000, &[])
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    sense::validate_payload(&five, 5_000)?;
    ensure!(
        five.segments.len() == 1 && five.segments[0].end_ms == 5_000,
        "恰好 5 秒应合法"
    );
    let fifteen = sense::plan_timed(
        &[Cue::with_parts(0., 15., "Fifteen.", "", None)],
        15_000,
        &[],
    )
    .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    sense::validate_payload(&fifteen, 15_000)?;
    ensure!(
        fifteen.segments.len() == 1 && fifteen.segments[0].end_ms == 15_000,
        "恰好 15 秒应合法"
    );

    // 原生规划：强制近似会被拒绝；可信模型断点可解；长静音可跳过。
    ensure!(
        sense::plan_native(
            &[sense::NativeUnit {
                start_ms: 0,
                end_ms: 18_000,
                text: "No boundary".into(),
                break_after: BreakStrength::None
            }],
            18_000
        ) == Err(sense::PlanError::NoAlignment),
        "原生路线全保底切分应拒绝"
    );
    let native = sense::plan_native(
        &[
            sense::NativeUnit {
                start_ms: 0,
                end_ms: 8_000,
                text: "First phrase.".into(),
                break_after: BreakStrength::Strong,
            },
            sense::NativeUnit {
                start_ms: 8_000,
                end_ms: 16_000,
                text: "Second phrase.".into(),
                break_after: BreakStrength::None,
            },
        ],
        16_000,
    )
    .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    sense::validate_payload(&native, 16_000)?;
    ensure!(
        native.segments.len() == 2
            && native
                .segments
                .iter()
                .all(|segment| segment.alignment == sense::Alignment::Estimated),
        "原生可信断点规划错误"
    );
    let native_gap = sense::plan_native(
        &[
            sense::NativeUnit {
                start_ms: 1_000,
                end_ms: 8_000,
                text: "First.".into(),
                break_after: BreakStrength::None,
            },
            sense::NativeUnit {
                start_ms: 40_000,
                end_ms: 48_000,
                text: "Second.".into(),
                break_after: BreakStrength::None,
            },
        ],
        70_000,
    )
    .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    sense::validate_payload(&native_gap, 70_000)?;
    ensure!(
        native_gap.segments.len() == 2 && native_gap.skipped.len() == 3,
        "原生规划应跳过静音"
    );

    // 文本折叠归一、接缝去重与冲突拒绝。
    ensure!(
        sense::folded_text("Ｈｅｌｌｏ，  World!") == "helloworld",
        "文本归一错误"
    );
    let merged = sense::merge_native_units(&[
        (0, 8_000, "Hello, world!".into(), BreakStrength::Weak, 1),
        (0, 8_000, "hello world".into(), BreakStrength::Strong, 5),
        (8_000, 16_000, "Next part.".into(), BreakStrength::None, 3),
    ])?;
    ensure!(
        merged.len() == 2
            && merged[0].break_after == BreakStrength::Strong
            && merged[0].text == "hello world",
        "接缝去重未保留更内证据/更强断点"
    );
    ensure!(
        sense::merge_native_units(&[
            (0, 8_000, "Alpha phrase.".into(), BreakStrength::Strong, 2),
            (
                4_000,
                12_000,
                "Different words.".into(),
                BreakStrength::Strong,
                2
            ),
        ])
        .is_err(),
        "接缝冲突应拒绝"
    );

    // 音频单元校验：边界夹紧、零长度丢弃、越界/倒置/空文本拒绝。
    let clamped = sense::validate_audio_proposal(
        &[(-120, 2_000, "  Hi  there. ".into(), BreakStrength::Strong)],
        4_000,
    )?;
    ensure!(
        clamped.len() == 1 && clamped[0].0 == 0 && clamped[0].2 == "Hi there.",
        "音频单元夹紧或文本归一错误"
    );
    ensure!(
        sense::validate_audio_proposal(&[(0, 2_000, "  ".into(), BreakStrength::Strong)], 4_000)
            .is_err(),
        "空文本单元应拒绝"
    );
    ensure!(
        sense::validate_audio_proposal(
            &[(0, 4_300, "Too far.".into(), BreakStrength::None)],
            4_000
        )
        .is_err(),
        "超出窗口 250ms 以上应拒绝"
    );
    ensure!(
        sense::validate_audio_proposal(
            &[(2_000, 1_000, "Reversed.".into(), BreakStrength::None)],
            4_000
        )
        .is_err(),
        "倒置单元应拒绝"
    );
    results.push(json!({"workflow":"意群规划：短音频与越界校验","passed":true}));
    Ok(())
}

fn test_timed_cues_http(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let server = Server::start()?;
    let lib = Library::open(root.join("timed"))?;
    let group = lib.practice("timed")?;
    let cues = cues_fixture();
    let (audio_id, subtitle_path) =
        audio_row(&lib, &group, "timed audio", 16_000, 8_000., Some(&cues))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    let caps = sense_ai::capabilities(&lib);
    ensure!(
        caps.configured && caps.can_text && !caps.can_audio,
        "自定义本机服务应只开放字幕路线"
    );
    let provider = caps.provider.clone().context("缺少 provider")?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    server.push(Reply::json(
        200,
        json!({"choices":[{"message":{"content":format!("<think>Considering the cues.</think>\nHere is the JSON:\n```json\n{}\n```\nDone.", json!({
            "schema_version":1,
            "chunk_id":0,
            "breaks":[{"after_cue_id":"0","strength":"strong","reason":"pause"}],
            "reason":"natural boundaries"
        })),"reasoning_content":"separate reasoning"},"finish_reason":"stop"}]}),
    ));
    let request = sense_ai::GenerationRequest {
        audio_id: audio_id.clone(),
        job_token: token.clone(),
        source: Source::TimedCues,
        provider,
    };
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("字幕路线未返回结果"),
    };
    let seen = server.seen();
    ensure!(seen.len() == 1, "字幕路线应只发一次请求");
    ensure!(seen[0].path == "/chat/completions", "字幕路线端点错误");
    let user = seen[0].body["messages"][1]["content"]
        .as_str()
        .context("缺少字幕用户提示")?;
    ensure!(
        user.contains("Hello there.") && user.contains("Goodbye now."),
        "未发送原文字幕"
    );
    ensure!(
        !user.contains("你好") && !user.contains("再见"),
        "字幕路线发送了译文"
    );
    ensure!(seen[0].body["model"] == "fixture-text", "模型未发送");
    let user: Value = serde_json::from_str(user)?;
    ensure!(
        user["output"]["schema_version"] == 1 && user["output"]["chunk_id"] == 0,
        "缺少方案版本或块编号提示"
    );
    ensure!(
        seen[0].body.get("response_format").is_none(),
        "自定义兼容接口不应被强制启用 JSON 模式"
    );
    ensure!(draft.payload.segments.len() == 2, "字幕路线段数错误");
    ensure!(draft.original_cue_sha256.is_some(), "缺少原文摘要");

    let spec = commit_spec(
        &lib,
        &audio_id,
        &token,
        Source::TimedCues,
        draft.payload.clone(),
    )?;
    let saved = sense::commit_set(&lib, &spec)?;
    ensure!(
        sense::load_job(&lib, &audio_id)?.is_none(),
        "提交后作业标记未删除"
    );
    match sense::load_set(&lib, &audio_id)? {
        sense::SetLoad::Ready(set) => ensure!(set.revision == saved.revision, "重开结果版本不一致"),
        _ => anyhow::bail!("提交结果无法读回"),
    }
    let progress =
        sense::load_progress(&lib, &audio_id, &saved.revision)?.context("缺少初始进度")?;
    ensure!(
        progress.segment_index == 0 && progress.position_ms == 0,
        "初始进度错误"
    );
    ensure!(
        !sense::save_progress(&lib, &audio_id, "wrong", 1, 9000, Policy::Loop)?,
        "旧 revision 进度未被拒绝"
    );
    ensure!(
        sense::save_progress(&lib, &audio_id, &saved.revision, 1, 9_000, Policy::Loop)?,
        "新进度写入失败"
    );
    let progress = sense::load_progress(&lib, &audio_id, &saved.revision)?.context("进度缺失")?;
    ensure!(
        progress.segment_index == 1
            && progress.position_ms == 9_000
            && progress.policy == Policy::Loop,
        "进度值错误"
    );
    // 同内容旧摘要不因译文修改而变化。
    let body = fs::read_to_string(&subtitle_path)?;
    let translated = body.replace("你好。", "您好。");
    fs::write(&subtitle_path, &translated)?;
    let new_cues = subtitles::parse_saved(&translated, &subtitle_path.to_string_lossy());
    ensure!(
        sense::cues_sha256(&cues) == sense::cues_sha256(&new_cues),
        "译文变化不应改变原文摘要"
    );
    ensure!(sense::delete_set(&lib, &audio_id).is_ok(), "删除结果失败");
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::None),
        "删除后仍存在结果"
    );

    // 中断标记在重新打开库时恢复为 interrupted。
    let interrupted = id();
    sense::create_job(&lib, &audio_id, &interrupted)?;
    drop(lib);
    let reopened = Library::open(root.join("timed"))?;
    let job = sense::load_job(&reopened, &audio_id)?.context("中断标记缺失")?;
    ensure!(
        job.state == sense::JobState::Interrupted,
        "冷启动未把 running 标为 interrupted"
    );
    results
        .push(json!({"workflow":"意群字幕路线：真实 HTTP、SQLite 提交与重开中断","passed":true}));
    Ok(())
}

fn responses_text(text: &str) -> Reply {
    Reply::json(
        200,
        json!({
            "object":"response",
            "status":"completed",
            "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]
        }),
    )
}

fn test_native_audio_http(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let server = Server::start()?;
    let lib = Library::open(root.join("native"))?;
    let group = lib.practice("native")?;
    let (audio_id, _) = audio_row(&lib, &group, "native audio", 16_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let caps = sense_ai::capabilities(&lib);
    ensure!(
        caps.configured && caps.can_audio && caps.can_text,
        "已知 OpenAI Responses 组合应支持音频路线"
    );
    let provider = caps.provider.clone().context("缺少 provider")?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    let answer = json!({
        "schema_version":1,
        "chunk_id":0,
        "units":[
            {"start_ms":0,"end_ms":8000,"text":"Hello world.","break_after":"strong"},
            {"start_ms":8000,"end_ms":16000,"text":"Second part.","break_after":"none"}
        ]
    });
    server.push(responses_text(&answer.to_string()));
    let request = sense_ai::GenerationRequest {
        audio_id: audio_id.clone(),
        job_token: token.clone(),
        source: Source::NativeAudio,
        provider,
    };
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("原生音频路线未返回结果"),
    };
    let seen = server.seen();
    ensure!(seen.len() == 1, "16 秒音频应只请求一个窗口");
    ensure!(seen[0].path == "/responses", "音频路线端点错误");
    ensure!(
        seen[0]
            .headers
            .to_ascii_lowercase()
            .contains("authorization: bearer fixture-key"),
        "缺少 Bearer API Key"
    );
    ensure!(seen[0].body["model"] == "gpt-6.3-astra", "音频模型错误");
    ensure!(
        seen[0].body["store"] == false && seen[0].body["stream"] == false,
        "音频请求选项错误"
    );
    ensure!(
        seen[0].body["input"][0]["content"][0]["type"] == "input_text",
        "缺少窗口参数文本"
    );
    let audio_url = seen[0].body["input"][0]["content"][1]["audio_url"]
        .as_str()
        .context("缺少 input_audio")?;
    let encoded = audio_url
        .strip_prefix("data:audio/wav;base64,")
        .context("音频 data URL 前缀错误")?;
    let decoded = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded)?;
    ensure!(
        decoded.starts_with(b"RIFF") && decoded[8..12] == *b"WAVE",
        "解码后不是 WAV"
    );
    ensure!(
        seen[0].body["text"]["format"]["schema"]["type"] == "object",
        "缺少严格输出 schema"
    );
    ensure!(draft.payload.segments.len() == 2, "原生路线段数错误");
    ensure!(
        draft.payload.segments[0].text == "Hello world."
            && draft.payload.segments[1].text == "Second part.",
        "原生文本归属错误"
    );
    ensure!(
        draft
            .payload
            .segments
            .iter()
            .all(|s| s.alignment == sense::Alignment::Estimated),
        "原生边界应为 estimated"
    );
    let spec = commit_spec(
        &lib,
        &audio_id,
        &token,
        Source::NativeAudio,
        draft.payload.clone(),
    )?;
    let saved = sense::commit_set(&lib, &spec)?;
    ensure!(saved.source == Source::NativeAudio, "保存来源错误");
    ensure!(
        sense_ai::audio_capability_status(&saved.provider_label)
            == sense_ai::AudioCapabilityStatus::Unknown,
        "能力查询键应使用 revision"
    );
    // 结构失败仅修复一次后成功。
    let retry_lib = Library::open(root.join("native-repair"))?;
    let group = retry_lib.practice("repair")?;
    let (retry_audio, _) = audio_row(&retry_lib, &group, "repair audio", 16_000, 8_000., None)?;
    set_openai_config(&retry_lib)?;
    sense_ai::diagnostic::configure(&retry_lib, &server.url)?;
    let retry_provider = sense_ai::capabilities(&retry_lib)
        .provider
        .context("缺少修复路线 provider")?;
    let retry_token = id();
    sense::create_job(&retry_lib, &retry_audio, &retry_token)?;
    server.clear();
    server.push(responses_text("not json"));
    server.push(responses_text(&answer.to_string()));
    let retry_request = sense_ai::GenerationRequest {
        audio_id: retry_audio.clone(),
        job_token: retry_token.clone(),
        source: Source::NativeAudio,
        provider: retry_provider,
    };
    let repaired =
        sense_ai::run_generation(&retry_lib, retry_request, &process::cancel_token(), |_| {})
            .map_err(|error| anyhow::anyhow!("{}", error))?;
    ensure!(
        matches!(repaired, sense_ai::GenerationResult::Ready(_)),
        "修复请求未成功"
    );
    ensure!(server.seen().len() == 2, "结构失败应只修复一次");
    ensure!(
        server.seen()[1].body["input"][0]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("repair")),
        "修复请求缺少修复说明"
    );
    results.push(
        json!({"workflow":"意群原生音频路线：真实 FFmpeg/HTTP 契约与一次修复","passed":true}),
    );
    Ok(())
}

fn test_native_errors_and_empty(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let server = Server::start()?;
    let lib = Library::open(root.join("unsupported"))?;
    let group = lib.practice("unsupported")?;
    let (audio_id, _) = audio_row(&lib, &group, "unsupported", 16_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let provider = sense_ai::capabilities(&lib)
        .provider
        .context("缺少 provider")?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    server.push(Reply::json(
        400,
        json!({"error":{"message":"audio input is not supported for this model","code":"unsupported_audio"}}),
    ));
    let request = sense_ai::GenerationRequest {
        audio_id: audio_id.clone(),
        job_token: token,
        source: Source::NativeAudio,
        provider,
    };
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("不支持音频应失败")?;
    ensure!(
        error.code() == "unsupported_audio",
        "错误码错误: {}",
        error.code()
    );
    ensure!(server.seen().len() == 1, "不支持音频不应重试");
    let caps = sense_ai::capabilities(&lib);
    ensure!(
        caps.audio_unsupported && !caps.can_audio,
        "不支持音频应写入能力缓存"
    );
    ensure!(
        sense::delete_job(&lib, &audio_id, "").is_ok(),
        "清理无效 token 不应出错"
    );

    // 完全静音且模型返回空数组：空结果，不写入意群。
    let quiet = Library::open(root.join("quiet"))?;
    let group = quiet.practice("quiet")?;
    let (quiet_audio, _) = audio_row(&quiet, &group, "quiet", 16_000, 0., None)?;
    set_openai_config(&quiet)?;
    sense_ai::diagnostic::configure(&quiet, &server.url)?;
    let provider = sense_ai::capabilities(&quiet)
        .provider
        .context("缺少 provider")?;
    let token = id();
    sense::create_job(&quiet, &quiet_audio, &token)?;
    server.clear();
    server.push(responses_text(
        &json!({"schema_version":1,"chunk_id":0,"units":[]}).to_string(),
    ));
    let request = sense_ai::GenerationRequest {
        audio_id: quiet_audio.clone(),
        job_token: token,
        source: Source::NativeAudio,
        provider,
    };
    let result = sense_ai::run_generation(&quiet, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    ensure!(
        matches!(result, sense_ai::GenerationResult::Empty),
        "静音应返回空结果"
    );
    ensure!(server.seen().len() == 1, "静音不应触发可疑空块重试");

    // 短音频在请求前拒绝。
    let short = Library::open(root.join("short"))?;
    let group = short.practice("short")?;
    let (short_audio, _) = audio_row(&short, &group, "short", 4_000, 0., None)?;
    set_custom_config(&short, &server.url, "fixture-text")?;
    let provider = sense_ai::capabilities(&short)
        .provider
        .context("缺少 provider")?;
    let token = id();
    sense::create_job(&short, &short_audio, &token)?;
    server.clear();
    let request = sense_ai::GenerationRequest {
        audio_id: short_audio,
        job_token: token,
        source: Source::TimedCues,
        provider,
    };
    let error = sense_ai::run_generation(&short, request, &process::cancel_token(), |_| {})
        .err()
        .context("短音频应失败")?;
    ensure!(error.code() == "too_short", "短音频错误码错误");
    ensure!(server.seen().is_empty(), "短音频不应发送请求");
    results.push(
        json!({"workflow":"意群原生错误：不支持音频缓存、静音空结果与短音频预检","passed":true}),
    );
    Ok(())
}

fn test_retry_and_limit(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let server = Server::start()?;
    let lib = Library::open(root.join("retry"))?;
    let group = lib.practice("retry")?;
    let (audio_id, _) = audio_row(&lib, &group, "retry", 16_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let provider = sense_ai::capabilities(&lib)
        .provider
        .context("缺少 provider")?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    let answer = json!({
        "schema_version":1,
        "chunk_id":0,
        "units":[
            {"start_ms":0,"end_ms":8000,"text":"First part.","break_after":"strong"},
            {"start_ms":8000,"end_ms":16000,"text":"Second part.","break_after":"none"}
        ]
    });
    server.push(
        Reply::json(429, json!({"error":{"message":"busy"}})).with_header("Retry-After", "0"),
    );
    server.push(responses_text(&answer.to_string()));
    let request = sense_ai::GenerationRequest {
        audio_id,
        job_token: token,
        source: Source::NativeAudio,
        provider,
    };
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    ensure!(
        matches!(result, sense_ai::GenerationResult::Ready(_)),
        "429 后重试应成功"
    );
    ensure!(server.seen().len() == 2, "429 应自动重试一次");

    // Retry-After 超过 30 秒时不再循环重试。
    let lib = Library::open(root.join("busy"))?;
    let group = lib.practice("busy")?;
    let (audio_id, _) = audio_row(&lib, &group, "busy", 16_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let provider = sense_ai::capabilities(&lib)
        .provider
        .context("缺少 provider")?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    server.clear();
    server.push(
        Reply::json(429, json!({"error":{"message":"busy"}})).with_header("Retry-After", "31"),
    );
    let request = sense_ai::GenerationRequest {
        audio_id,
        job_token: token,
        source: Source::NativeAudio,
        provider,
    };
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("长 Retry-After 应停止")?;
    ensure!(
        error.code() == "busy" && server.seen().len() == 1,
        "长 Retry-After 应要求手动重试"
    );
    results.push(json!({"workflow":"意群请求重试：429 重试与长 Retry-After 停止","passed":true}));
    Ok(())
}

fn chat_ok(content: &str) -> Reply {
    Reply::json(
        200,
        json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}]}),
    )
}

fn text_user_json(record: &RequestRecord) -> Value {
    let content = record.body["messages"][1]["content"]
        .as_str()
        .expect("缺少字幕路线用户提示");
    serde_json::from_str(content).expect("字幕用户提示不是 JSON")
}

fn audio_user_json(record: &RequestRecord) -> Value {
    let content = record.body["input"][0]["content"][0]["text"]
        .as_str()
        .expect("缺少音频路线用户提示");
    serde_json::from_str(content).expect("音频用户提示不是 JSON")
}

fn summaries(n: usize) -> Value {
    let mut breaks = Vec::new();
    for id in 0..n {
        breaks.push(json!({"after_cue_id": id, "strength": "strong"}));
    }
    json!({"schema_version": 1, "chunk_id": 0, "breaks": breaks})
}

fn prepare_job(
    lib: &Library,
    audio_id: &str,
    source: Source,
) -> Result<(sense_ai::GenerationRequest, String)> {
    let token = id();
    sense::create_job(lib, audio_id, &token)?;
    let provider = sense_ai::capabilities(lib)
        .provider
        .context("缺少供应商配置")?;
    Ok((
        sense_ai::GenerationRequest {
            audio_id: audio_id.to_string(),
            job_token: token.clone(),
            source,
            provider,
        },
        token,
    ))
}

fn test_text_errors_and_splits(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let server = Server::start()?;

    // 未知 cue id → 一次修复后成功。
    let lib = Library::open(root.join("text-repair-unknown"))?;
    let group = lib.practice("text")?;
    let (audio_id, _) = audio_row(&lib, &group, "repair", 16_000, 0., Some(&cues_fixture()))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    server.push(chat_ok(
        &json!({"schema_version":1,"chunk_id":0,"breaks":[{"after_cue_id":99,"strength":"strong"}]})
            .to_string(),
    ));
    server.push(chat_ok(&summaries(2).to_string()));
    let (request, _token) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("未知 cue 修复未返回结果"),
    };
    ensure!(server.seen().len() == 2, "未知 cue 应只修复一次");
    let repair = text_user_json(&server.seen()[1]);
    ensure!(
        repair["repair"]
            .as_str()
            .is_some_and(|note| note.contains("unknown cue id")),
        "修复请求缺少未知 cue 说明"
    );
    ensure!(draft.payload.segments.len() == 2, "修复后段数错误");

    // 同一响应内相同 cue 的矛盾强度 → 修复后成功。
    let lib = Library::open(root.join("text-repair-conflict"))?;
    let group = lib.practice("text")?;
    let (audio_id, _) = audio_row(&lib, &group, "conflict", 16_000, 0., Some(&cues_fixture()))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    server.push(chat_ok(
        &json!({"schema_version":1,"chunk_id":0,"breaks":[
            {"after_cue_id":0,"strength":"strong"},
            {"after_cue_id":0,"strength":"weak"}
        ]})
        .to_string(),
    ));
    server.push(chat_ok(&summaries(2).to_string()));
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    ensure!(
        matches!(result, sense_ai::GenerationResult::Ready(_)),
        "矛盾强度一次修复应成功"
    );
    let seen = server.seen();
    ensure!(seen.len() == 2, "矛盾强度应修复一次");
    let repair = text_user_json(&seen[1]);
    ensure!(
        repair["repair"]
            .as_str()
            .is_some_and(|note| note.contains("conflicting")),
        "修复请求缺少矛盾强度说明"
    );

    // 修复后仍矛盾 → invalid_response，且不写入结果。
    let lib = Library::open(root.join("text-conflict-fail"))?;
    let group = lib.practice("text")?;
    let (audio_id, token) = audio_row(
        &lib,
        &group,
        "conflict-fail",
        16_000,
        0.,
        Some(&cues_fixture()),
    )?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    let conflict = json!({"schema_version":1,"chunk_id":0,"breaks":[
        {"after_cue_id":0,"strength":"strong"},
        {"after_cue_id":0,"strength":"weak"}
    ]})
    .to_string();
    server.push(chat_ok(&conflict));
    server.push(chat_ok(&conflict));
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("重复矛盾强度应失败")?;
    ensure!(
        error.code() == "invalid_response",
        "矛盾失败错误码错误: {}",
        error.code()
    );
    ensure!(server.seen().len() == 2, "矛盾失败应只尝试修复一次");
    let zh = error.user_message(clarora_gpui::ui_language::UiLang::Zh);
    let es = error.user_message(clarora_gpui::ui_language::UiLang::Es);
    ensure!(
        zh.contains("字幕编号 0") && zh.contains("矛盾"),
        "中文错误未保留具体原因: {zh}"
    );
    ensure!(
        es.contains("subtítulo 0") && es.contains("contradictorias"),
        "西语错误未保留具体原因: {es}"
    );
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::None),
        "失败不应保存结果"
    );
    let _ = token;

    // 401 不重试并映射 auth。
    let lib = Library::open(root.join("text-auth"))?;
    let group = lib.practice("text")?;
    let (audio_id, _) = audio_row(&lib, &group, "auth", 16_000, 0., Some(&cues_fixture()))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    server.push(Reply::json(
        401,
        json!({"error":{"message":"invalid api key"}}),
    ));
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("401 应失败")?;
    ensure!(error.code() == "auth", "401 错误码错误: {}", error.code());
    ensure!(server.seen().len() == 1, "401 不应重试");

    // 超大响应信封 → 结构失败并只允许一次修复。
    let lib = Library::open(root.join("text-oversize"))?;
    let group = lib.practice("text")?;
    let (audio_id, _) = audio_row(&lib, &group, "oversize", 16_000, 0., Some(&cues_fixture()))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    let huge = "x".repeat(1_100_000);
    server.push(chat_ok(&huge));
    server.push(chat_ok(&huge));
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("超大响应应失败")?;
    ensure!(
        error.code() == "invalid_response",
        "超大响应错误码错误: {}",
        error.code()
    );
    ensure!(server.seen().len() == 2, "超大响应应只修复一次");

    // 空 breaks 重试一次后成功；再次为空则 no_breaks。
    let lib = Library::open(root.join("text-empty-retry"))?;
    let group = lib.practice("text")?;
    let (audio_id, _) = audio_row(
        &lib,
        &group,
        "empty-retry",
        16_000,
        0.,
        Some(&cues_fixture()),
    )?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    server.push(chat_ok(
        &json!({"schema_version":1,"chunk_id":0,"breaks":[]}).to_string(),
    ));
    server.push(chat_ok(
        &json!({"schema_version":1,"chunk_id":1,"breaks":[
            {"after_cue_id":0,"strength":"strong"},
            {"after_cue_id":1,"strength":"strong"}
        ]})
        .to_string(),
    ));
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    ensure!(
        matches!(result, sense_ai::GenerationResult::Ready(_)),
        "空 breaks 一次重试应成功"
    );
    let seen = server.seen();
    ensure!(seen.len() == 2, "空 breaks 应重试一次");
    let retry = text_user_json(&seen[1]);
    ensure!(
        retry["repair"]
            .as_str()
            .is_some_and(|note| note.contains("no breaks")),
        "空 breaks 重试缺少约束提示"
    );

    let lib = Library::open(root.join("text-no-breaks"))?;
    let group = lib.practice("text")?;
    let (audio_id, _) = audio_row(&lib, &group, "no-breaks", 16_000, 0., Some(&cues_fixture()))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    server.push(chat_ok(
        &json!({"schema_version":1,"chunk_id":0,"breaks":[]}).to_string(),
    ));
    server.push(chat_ok(
        &json!({"schema_version":1,"chunk_id":1,"breaks":[]}).to_string(),
    ));
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("两次空 breaks 应失败")?;
    ensure!(
        error.code() == "no_breaks",
        "空 breaks 错误码错误: {}",
        error.code()
    );
    ensure!(server.seen().len() == 2, "空 breaks 应只重试一次");

    // 字幕过密在发送前拒绝，且不隐式截断原文。
    let lib = Library::open(root.join("text-dense"))?;
    let group = lib.practice("text")?;
    let long_text = "word ".repeat(2600);
    let dense = vec![Cue::with_parts(0., 8., &long_text, "", None)];
    let (audio_id, _) = audio_row(&lib, &group, "dense", 16_000, 0., Some(&dense))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    server.clear();
    ensure!(long_text.len() > 12 * 1024, "过密夹具长度错误");
    let prepared = sense::prepare_timed_cues(&dense, 16_000);
    ensure!(
        prepared[0].text.split_whitespace().count() == 2600 && prepared[0].text.len() > 12 * 1024,
        "原文时间戳字幕不应被截断"
    );
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("过密字幕应失败")?;
    ensure!(
        error.code() == "too_dense",
        "过密字幕错误码错误: {}",
        error.code()
    );
    ensure!(server.seen().is_empty(), "过密字幕不应发送请求");

    results.push(
        json!({"workflow":"意群字幕路线：修复/冲突/鉴权/超大响应/空断点/过密","passed":true}),
    );
    Ok(())
}

fn test_text_splits(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    // 413: 60 秒核心拆为两个 30 秒核心，保持顺序与完整时间轴。
    let server = Server::start()?;
    let handler: Handler = Arc::new(|record| {
        let user = text_user_json(record);
        let chunk_id = user["chunk_id"].as_u64().unwrap_or(0) as u32;
        let core_start = user["core_start_ms"].as_u64().unwrap_or(0);
        let core_end = user["core_end_ms"].as_u64().unwrap_or(0);
        if core_start == 0 && core_end == 60_000 {
            return Reply::json(413, json!({"error":{"message":"payload too large"}}));
        }
        let duration = 130_000u64;
        let cue = user["cues"]
            .as_array()
            .and_then(|list| {
                list.iter().find(|cue| {
                    let end = cue["end_ms"].as_u64().unwrap_or(0);
                    if core_end >= duration && end == duration {
                        end >= core_start && end <= core_end
                    } else {
                        end >= core_start && end < core_end
                    }
                })
            })
            .expect("413 拆分后的核心没有归属 cue");
        let id = cue["id"].as_u64().unwrap_or(0);
        chat_ok(
            &json!({"schema_version":1,"chunk_id":chunk_id,"breaks":[{"after_cue_id":id,"strength":"strong"}]})
                .to_string(),
        )
    });
    server.set_handler(Some(handler));
    let lib = Library::open(root.join("text-split-413"))?;
    let group = lib.practice("text")?;
    let span = [0., 20., 40., 60., 80., 100., 120.];
    let cues: Vec<Cue> = span
        .iter()
        .enumerate()
        .map(|(i, start)| Cue::with_parts(*start, *start + 5., &format!("Phrase {i}."), "", None))
        .collect();
    let (audio_id, _) = audio_row(&lib, &group, "split-413", 130_000, 0., Some(&cues))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("413 拆分未返回结果"),
    };
    let cores: Vec<(u64, u64)> = server
        .seen()
        .iter()
        .map(|record| {
            let user = text_user_json(record);
            (
                user["core_start_ms"].as_u64().unwrap_or(0),
                user["core_end_ms"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    ensure!(
        cores
            == vec![
                (0, 60_000),
                (0, 30_000),
                (30_000, 60_000),
                (60_000, 120_000),
                (120_000, 130_000),
            ],
        "413 拆分核心顺序错误: {cores:?}"
    );
    sense::validate_payload(&draft.payload, 130_000)?;
    ensure!(
        draft.payload.segments.len() == 7,
        "413 拆分后段数错误: {}",
        draft.payload.segments.len()
    );

    // 输出截断：finish_reason=length 触发核心减半并重试。
    let server = Server::start()?;
    let handler: Handler = Arc::new(|record| {
        let user = text_user_json(record);
        let chunk_id = user["chunk_id"].as_u64().unwrap_or(0) as u32;
        let core_start = user["core_start_ms"].as_u64().unwrap_or(0);
        let core_end = user["core_end_ms"].as_u64().unwrap_or(0);
        if core_start == 0 && core_end == 60_000 {
            return Reply::json(200, json!({"choices":[{"finish_reason":"length"}]}));
        }
        let cue = user["cues"]
            .as_array()
            .and_then(|list| {
                list.iter().find(|cue| {
                    let end = cue["end_ms"].as_u64().unwrap_or(0);
                    if core_end >= 70_000 && end == 70_000 {
                        end >= core_start && end <= core_end
                    } else {
                        end >= core_start && end < core_end
                    }
                })
            })
            .expect("截断拆分后的核心没有归属 cue");
        let id = cue["id"].as_u64().unwrap_or(0);
        chat_ok(
            &json!({"schema_version":1,"chunk_id":chunk_id,"breaks":[{"after_cue_id":id,"strength":"strong"}]})
                .to_string(),
        )
    });
    server.set_handler(Some(handler));
    let lib = Library::open(root.join("text-split-truncated"))?;
    let group = lib.practice("text")?;
    let cues = vec![
        Cue::with_parts(0., 5., "First phrase.", "", None),
        Cue::with_parts(60., 65., "Second phrase.", "", None),
    ];
    let (audio_id, _) = audio_row(&lib, &group, "split-truncated", 70_000, 0., Some(&cues))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("截断拆分未返回结果"),
    };
    let cores: Vec<(u64, u64)> = server
        .seen()
        .iter()
        .map(|record| {
            let user = text_user_json(record);
            (
                user["core_start_ms"].as_u64().unwrap_or(0),
                user["core_end_ms"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    ensure!(
        cores == vec![(0, 60_000), (0, 30_000), (60_000, 70_000)],
        "截断拆分核心顺序错误: {cores:?}"
    );
    sense::validate_payload(&draft.payload, 70_000)?;
    ensure!(draft.payload.segments.len() == 2, "截断拆分后段数错误");
    results.push(json!({"workflow":"意群字幕路线：413 与输出截断减半重试","passed":true}));
    Ok(())
}

fn test_native_splits_seams_and_empty(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    // 可疑空块（有能量）重试一次并带修复说明。
    let server = Server::start()?;
    let lib = Library::open(root.join("native-empty-retry"))?;
    let group = lib.practice("native")?;
    let (audio_id, _) = audio_row(&lib, &group, "empty-retry", 16_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let empty = json!({"schema_version":1,"chunk_id":0,"units":[]}).to_string();
    let answer = json!({
        "schema_version":1,"chunk_id":0,
        "units":[
            {"start_ms":0,"end_ms":8000,"text":"First part.","break_after":"strong"},
            {"start_ms":8000,"end_ms":16000,"text":"Second part.","break_after":"none"}
        ]
    })
    .to_string();
    server.push(responses_text(&empty));
    server.push(responses_text(&answer));
    let (request, _) = prepare_job(&lib, &audio_id, Source::NativeAudio)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))
        .context("可疑空块")?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("可疑空块重试未返回结果"),
    };
    ensure!(server.seen().len() == 2, "可疑空块应重试一次");
    let sent = audio_user_json(&server.seen()[1]);
    ensure!(
        sent["repair"]
            .as_str()
            .is_some_and(|note| note.contains("audible signal")),
        "空块重试缺少能量修复提示"
    );
    ensure!(draft.payload.segments.len() == 2, "空块重试后段数错误");

    // 原生 413：核心减半，响应窗口与时轴仍吻合。
    let server = Server::start()?;
    let handler: Handler = Arc::new(|record| {
        let user = audio_user_json(record);
        let chunk_id = user["chunk_id"].as_u64().unwrap_or(0) as u32;
        let core_start = user["core_start_ms"].as_u64().unwrap_or(0);
        let core_end = user["core_end_ms"].as_u64().unwrap_or(0);
        if core_start == 0 && core_end == 60_000 {
            return Reply::json(413, json!({"error":{"message":"payload too large"}}));
        }
        let win_start = user["window_offset_ms"].as_u64().unwrap_or(0);
        let win_dur = user["window_duration_ms"].as_u64().unwrap_or(0);
        let win_end = win_start + win_dur;
        let mut units = Vec::new();
        let mut block = win_start.div_ceil(10_000) * 10_000;
        while block + 10_000 <= win_end {
            let n = block / 10_000;
            let rel = block - win_start;
            units.push(json!({
                "start_ms": rel,
                "end_ms": rel + 10_000,
                "text": format!("Block {n}."),
                "break_after": "strong"
            }));
            block += 10_000;
        }
        responses_text(&json!({"schema_version":1,"chunk_id":chunk_id,"units":units}).to_string())
    });
    server.set_handler(Some(handler));
    let lib = Library::open(root.join("native-split-413"))?;
    let group = lib.practice("native")?;
    let (audio_id, _) = audio_row(&lib, &group, "split-413", 130_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let (request, _) = prepare_job(&lib, &audio_id, Source::NativeAudio)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))
        .context("原生 413 拆分")?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("原生 413 拆分未返回结果"),
    };
    let cores: Vec<(u64, u64)> = server
        .seen()
        .iter()
        .map(|record| {
            let user = audio_user_json(record);
            (
                user["core_start_ms"].as_u64().unwrap_or(0),
                user["core_end_ms"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    ensure!(
        cores
            == vec![
                (0, 60_000),
                (0, 30_000),
                (30_000, 60_000),
                (60_000, 120_000),
                (120_000, 130_000),
            ],
        "原生 413 拆分核心顺序错误: {cores:?}"
    );
    sense::validate_payload(&draft.payload, 130_000)?;
    ensure!(
        draft.payload.segments.len() == 13,
        "原生 413 拆分后段数错误: {}",
        draft.payload.segments.len()
    );

    // 接缝冲突：以接缝居中窗口重试一次并替换中央 ±10 秒证据。
    let seam_handler: Handler = Arc::new(|record| {
        let user = audio_user_json(record);
        let chunk_id = user["chunk_id"].as_u64().unwrap_or(0) as u32;
        let core_start = user["core_start_ms"].as_u64().unwrap_or(0);
        let win_start = user["window_offset_ms"].as_u64().unwrap_or(0);
        let win_dur = user["window_duration_ms"].as_u64().unwrap_or(0);
        let win_end = win_start + win_dur;
        let centered = chunk_id >= 1_000_000;
        let conflict_window = !centered && core_start == 60_000;
        let mut units = Vec::new();
        let mut block = win_start.div_ceil(10_000) * 10_000;
        while block + 10_000 <= win_end {
            let n = block / 10_000;
            let rel = block - win_start;
            let text = if conflict_window {
                format!("Conflict {n}.")
            } else {
                format!("Block {n}.")
            };
            units.push(json!({
                "start_ms": rel,
                "end_ms": rel + 10_000,
                "text": text,
                "break_after": "strong"
            }));
            block += 10_000;
        }
        responses_text(&json!({"schema_version":1,"chunk_id":chunk_id,"units":units}).to_string())
    });
    let server = Server::start()?;
    server.set_handler(Some(seam_handler.clone()));
    let lib = Library::open(root.join("native-seam-retry"))?;
    let group = lib.practice("native")?;
    let (audio_id, _) = audio_row(&lib, &group, "seam-retry", 70_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let (request, _) = prepare_job(&lib, &audio_id, Source::NativeAudio)?;
    let result = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .map_err(|error| anyhow::anyhow!("{}", error))
        .context("接缝修复")?;
    let draft = match result {
        sense_ai::GenerationResult::Ready(draft) => draft,
        _ => anyhow::bail!("接缝修复未返回结果"),
    };
    let seen = server.seen();
    ensure!(
        seen.len() == 3,
        "接缝冲突应额外居中请求一次: {}",
        seen.len()
    );
    let last = audio_user_json(&seen[2]);
    ensure!(
        last["chunk_id"].as_u64().is_some_and(|id| id >= 1_000_000)
            && last["core_start_ms"].as_u64() == Some(50_000)
            && last["core_end_ms"].as_u64() == Some(70_000),
        "接缝居中窗口参数错误: {last}"
    );
    sense::validate_payload(&draft.payload, 70_000)?;
    ensure!(draft.payload.segments.len() == 7, "接缝修复后段数错误");
    ensure!(
        draft
            .payload
            .segments
            .iter()
            .all(|segment| segment.text.starts_with("Block ")),
        "接缝中央证据未被替换"
    );

    // 居中窗口仍无有效证据 → 失败并拒绝写回。
    let failing_handler: Handler = Arc::new(move |record| {
        let user = audio_user_json(record);
        let chunk_id = user["chunk_id"].as_u64().unwrap_or(0) as u32;
        if chunk_id >= 1_000_000 {
            return responses_text(
                &json!({"schema_version":1,"chunk_id":chunk_id,"units":[]}).to_string(),
            );
        }
        seam_handler(record)
    });
    let server = Server::start()?;
    server.set_handler(Some(failing_handler));
    let lib = Library::open(root.join("native-seam-fail"))?;
    let group = lib.practice("native")?;
    let (audio_id, _) = audio_row(&lib, &group, "seam-fail", 70_000, 8_000., None)?;
    set_openai_config(&lib)?;
    sense_ai::diagnostic::configure(&lib, &server.url)?;
    let (request, _) = prepare_job(&lib, &audio_id, Source::NativeAudio)?;
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("居中接缝仍空应失败")?;
    ensure!(
        error.code() == "no_alignment",
        "居中接缝失败错误码错误: {}",
        error.code()
    );
    ensure!(server.seen().len() == 4, "空居中窗口应只修复重试一次");
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::None),
        "接缝失败不应保存结果"
    );

    results
        .push(json!({"workflow":"意群原生路线：可疑空块、413 拆分与接缝居中重试","passed":true}));
    Ok(())
}

fn baseline_set(
    lib: &Library,
    audio_id: &str,
    cues: &[Cue],
    duration_ms: u64,
) -> Result<sense::SavedSet> {
    let token = id();
    sense::create_job(lib, audio_id, &token)?;
    let payload = sense::plan_timed(cues, duration_ms, &[(0, BreakStrength::Strong)])
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    let spec = commit_spec(lib, audio_id, &token, Source::TimedCues, payload)?;
    sense::commit_set(lib, &spec)
}

fn test_persistence_guards_and_backup(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(root.join("persist"))?;
    let group = lib.practice("persist")?;
    let cues = cues_fixture();
    let (audio_id, subtitle_path) =
        audio_row(&lib, &group, "persist", 16_000, 8_000., Some(&cues))?;
    let baseline = baseline_set(&lib, &audio_id, &cues, 16_000)?;
    ensure!(
        sense::save_progress(
            &lib,
            &audio_id,
            &baseline.revision,
            0,
            4_000,
            sense::Policy::Loop
        )?,
        "基线进度写入失败"
    );
    let row = read_row(&lib, &audio_id)?;
    let media_path = PathBuf::from(text(&row, "audio_uri"));

    // 进度 CAS：旧 revision 被拒绝。
    ensure!(
        !sense::save_progress(
            &lib,
            &audio_id,
            "stale-revision",
            0,
            8_000,
            sense::Policy::Stop
        )?,
        "错误 revision 进度未被拒绝"
    );
    let progress =
        sense::load_progress(&lib, &audio_id, &baseline.revision)?.context("缺少基线进度")?;
    ensure!(
        progress.segment_index == 0
            && progress.position_ms == 4_000
            && progress.policy == sense::Policy::Loop,
        "基线进度读回错误"
    );

    // 兼容性：未知 schema、损坏/超限载荷都返回 Incompatible，旧行保留。
    let original_payload = serde_json::to_string(&baseline.payload)?;
    let db = lib.db()?;
    db.execute(
        "UPDATE audio_sense_group_sets SET schema_version=99 WHERE audio_id=?",
        [&audio_id],
    )?;
    ensure!(
        matches!(
            sense::load_set(&lib, &audio_id)?,
            sense::SetLoad::Incompatible
        ),
        "未知 schema 未标记不兼容"
    );
    db.execute(
        "UPDATE audio_sense_group_sets SET schema_version=1, payload_json='{broken' WHERE audio_id=?",
        [&audio_id],
    )?;
    ensure!(
        matches!(
            sense::load_set(&lib, &audio_id)?,
            sense::SetLoad::Incompatible
        ),
        "损坏载荷未标记不兼容"
    );
    let oversized = format!(
        "{{\"segments\":[],\"skipped\":[]}}{}",
        " ".repeat(2_200_000)
    );
    db.execute(
        "UPDATE audio_sense_group_sets SET payload_json=? WHERE audio_id=?",
        rusqlite::params![oversized, &audio_id],
    )?;
    ensure!(
        matches!(
            sense::load_set(&lib, &audio_id)?,
            sense::SetLoad::Incompatible
        ),
        "超限载荷未标记不兼容"
    );
    db.execute(
        "UPDATE audio_sense_group_sets SET payload_json=? WHERE audio_id=?",
        rusqlite::params![original_payload, &audio_id],
    )?;
    drop(db);
    match sense::load_set(&lib, &audio_id)? {
        sense::SetLoad::Ready(set) => {
            ensure!(set.revision == baseline.revision, "恢复后版本不一致")
        }
        _ => anyhow::bail!("恢复后结果不可用"),
    }

    // 事务屏障：旧 token 覆盖、媒体变更、原文变更均拒绝且保留旧结果。
    let other_token = id();
    sense::create_job(&lib, &audio_id, &other_token)?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    let stale_spec = commit_spec(
        &lib,
        &audio_id,
        "old-token",
        Source::TimedCues,
        baseline.payload.clone(),
    )?;
    ensure!(
        sense::commit_set(&lib, &stale_spec).is_err(),
        "旧 job token 不应提交"
    );
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::Ready(set) if set.revision == baseline.revision),
        "旧 token 失败改动了旧结果"
    );

    let original_media = fs::read(&media_path)?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    let media_spec = commit_spec(
        &lib,
        &audio_id,
        &token,
        Source::TimedCues,
        baseline.payload.clone(),
    )?;
    fs::write(&media_path, b"changed media bytes")?;
    ensure!(
        sense::commit_set(&lib, &media_spec).is_err(),
        "媒体变更后仍能提交"
    );
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::Ready(set) if set.revision == baseline.revision),
        "媒体变更失败改动了旧结果"
    );
    fs::write(&media_path, &original_media)?;

    let original_subtitle = fs::read_to_string(&subtitle_path)?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    let original_spec = commit_spec(
        &lib,
        &audio_id,
        &token,
        Source::TimedCues,
        baseline.payload.clone(),
    )?;
    let edited_original = original_subtitle.replace("Hello there.", "Hello changed.");
    fs::write(&subtitle_path, &edited_original)?;
    ensure!(
        sense::commit_set(&lib, &original_spec).is_err(),
        "原文变更后仍能提交"
    );
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::Ready(set) if set.revision == baseline.revision),
        "原文变更失败改动了旧结果"
    );
    fs::write(&subtitle_path, &original_subtitle)?;

    // 仅译文更新不改变原文摘要，提交成功并迁移进度到新 revision。
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    let translated_spec = commit_spec(
        &lib,
        &audio_id,
        &token,
        Source::TimedCues,
        baseline.payload.clone(),
    )?;
    let edited_translation = original_subtitle.replace("你好。", "您好。");
    fs::write(&subtitle_path, &edited_translation)?;
    let saved = sense::commit_set(&lib, &translated_spec).context("仅译文更新不应阻止提交")?;
    ensure!(saved.revision != baseline.revision, "新提交应生成新版本");
    ensure!(
        sense::load_job(&lib, &audio_id)?.is_none(),
        "提交后作业标记未删除"
    );
    let progress =
        sense::load_progress(&lib, &audio_id, &saved.revision)?.context("迁移进度缺失")?;
    ensure!(
        progress.segment_index == 0
            && progress.position_ms == 4_000
            && progress.policy == sense::Policy::Loop,
        "迁移后的进度错误: {progress:?}"
    );
    ensure!(
        !sense::save_progress(
            &lib,
            &audio_id,
            &baseline.revision,
            0,
            0,
            sense::Policy::Stop
        )?,
        "旧 revision 在提交后仍能写入"
    );
    fs::write(&subtitle_path, &original_subtitle)?;

    // 媒体在请求期间变更：worker 返回 stale 且保留旧结果。
    let server = Server::start()?;
    let changed_path = media_path.clone();
    let handler: Handler = Arc::new(move |_record| {
        fs::write(&changed_path, b"changed mid flight").expect("写入变更媒体失败");
        chat_ok(&summaries(2).to_string())
    });
    server.set_handler(Some(handler));
    set_custom_config(&lib, &server.url, "fixture-text")?;
    let (request, _) = prepare_job(&lib, &audio_id, Source::TimedCues)?;
    let error = sense_ai::run_generation(&lib, request, &process::cancel_token(), |_| {})
        .err()
        .context("请求期间媒体变更应失败")?;
    ensure!(
        error.code() == "stale",
        "媒体变更错误码错误: {}",
        error.code()
    );
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::Ready(set) if set.revision == saved.revision),
        "stale 失败改动了旧结果"
    );
    fs::write(&media_path, &original_media)?;

    // 普通 ZIP / 清单明确排除意群表；导入新库后没有意群数据。
    let (manifest, _) = backup::collect(&lib)?;
    ensure!(
        manifest
            .data
            .keys()
            .all(|table| !table.starts_with("audio_sense_group_")),
        "备份清单携带了意群表"
    );
    let archive = lib.root.join("persist-backup.zip");
    backup::export_local(&lib, &archive)?;
    let mut zip = zip::ZipArchive::new(fs::File::open(&archive)?)?;
    for index in 0..zip.len() {
        let name = zip.by_index(index)?.name()?.to_string();
        ensure!(
            !name.contains("audio_sense_group"),
            "备份 ZIP 携带了意群条目: {name}"
        );
    }
    let restored = Library::open(root.join("persist-restored"))?;
    backup::import_local(&restored, &archive)?;
    let restored_sets: i64 =
        restored
            .db()?
            .query_row("SELECT COUNT(*) FROM audio_sense_group_sets", [], |row| {
                row.get(0)
            })?;
    ensure!(restored_sets == 0, "导入备份恢复了意群表");

    // 删除结果级联清理进度与中断标记。
    sense::create_job(&lib, &audio_id, &id())?;
    drop(lib);
    let lib = Library::open(root.join("persist"))?;
    ensure!(
        matches!(sense::load_job(&lib, &audio_id)?, Some(job) if job.state == sense::JobState::Interrupted),
        "冷启动未标记中断任务"
    );
    sense::delete_set(&lib, &audio_id)?;
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::None),
        "删除后仍有结果"
    );
    ensure!(
        sense::load_progress(&lib, &audio_id, &saved.revision)?.is_none(),
        "删除后仍有进度"
    );
    ensure!(
        sense::load_job(&lib, &audio_id)?.is_none(),
        "删除后仍有中断标记"
    );
    results.push(json!({"workflow":"意群持久化屏障：incompatible/旧 token/媒体与字幕变更/进度迁移/备份排除/删除","passed":true}));
    Ok(())
}

fn test_cancel_in_flight(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(root.join("cancel"))?;
    let group = lib.practice("cancel")?;
    let cues = cues_fixture();
    let (audio_id, _) = audio_row(&lib, &group, "cancel", 16_000, 0., Some(&cues))?;
    let baseline = baseline_set(&lib, &audio_id, &cues, 16_000)?;
    let handler: Handler = Arc::new(|_record| {
        thread::sleep(Duration::from_millis(400));
        chat_ok(&summaries(2).to_string())
    });
    let server = Server::start_with(Some(handler))?;
    set_custom_config(&lib, &server.url, "fixture-text")?;
    let cancel = process::cancel_token();
    let cancel_thread = cancel.clone();
    let lib_thread = lib.clone();
    let provider = sense_ai::capabilities(&lib)
        .provider
        .context("缺少供应商")?;
    let token = id();
    sense::create_job(&lib, &audio_id, &token)?;
    let request = sense_ai::GenerationRequest {
        audio_id: audio_id.clone(),
        job_token: token,
        source: Source::TimedCues,
        provider,
    };
    let worker = thread::spawn(move || {
        sense_ai::run_generation(&lib_thread, request, &cancel_thread, |_| {})
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while server.seen().is_empty() {
        ensure!(Instant::now() < deadline, "取消测试请求未发出");
        thread::sleep(Duration::from_millis(10));
    }
    cancel.store(true, Ordering::SeqCst);
    let result = worker.join().expect("取消线程异常");
    let error = result.err().context("取消后仍返回成功")?;
    ensure!(
        error.code() == "cancelled",
        "取消错误码错误: {}",
        error.code()
    );
    ensure!(
        matches!(sense::load_set(&lib, &audio_id)?, sense::SetLoad::Ready(set) if set.revision == baseline.revision),
        "取消改动了旧结果"
    );
    results.push(json!({"workflow":"意群取消：慢响应中断且保留旧结果","passed":true}));
    Ok(())
}

fn test_native_range_player(root: &Path) -> Result<()> {
    use clarora_gpui::media::Player;
    let lib = Library::open(root.join("range-player"))?;
    let path = wav(&lib, 10_000, 8_000.)?;
    let player = Player::without_audio_device();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !player.snapshot().initialized {
        ensure!(std::time::Instant::now() < deadline, "libmpv 未初始化");
        thread::sleep(Duration::from_millis(20));
    }
    let before = player.snapshot().load_revision;
    player.set("pause", "yes");
    player.set("speed", "1");
    player.open_range_requested(&path, 0., 5., true, 42);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let snap = loop {
        let snap = player.snapshot();
        if snap.load_revision > before && !snap.error.is_empty() {
            anyhow::bail!("原生范围加载失败：{}", snap.error);
        }
        if snap.load_revision > before && snap.range_request_id == 42 {
            break snap;
        }
        ensure!(
            std::time::Instant::now() < deadline,
            "原生范围请求未确认: rev={} rid={} path={} err={}",
            snap.load_revision,
            snap.range_request_id,
            snap.path,
            snap.error
        );
        thread::sleep(Duration::from_millis(20));
    };
    ensure!(snap.paused && !snap.eof, "范围应加载并暂停");
    ensure!(snap.position < 0.5, "范围起点错误: {}", snap.position);
    let loaded_revision = snap.load_revision;
    player.set("pause", "no");
    let deadline = std::time::Instant::now() + Duration::from_secs(6);
    let ended = loop {
        let snap = player.snapshot();
        if snap.eof {
            break snap;
        }
        ensure!(
            std::time::Instant::now() < deadline,
            "原生范围未在 end 处结束: pos={} dur={} eof={} paused={} err={}",
            snap.position,
            snap.duration,
            snap.eof,
            snap.paused,
            snap.error
        );
        thread::sleep(Duration::from_millis(30));
    };
    ensure!(
        ended.load_revision == loaded_revision,
        "范围结束发生意外重载"
    );
    ensure!(ended.range_request_id == 42, "范围请求身份丢失");
    ensure!(
        ended.position >= 4.75 && ended.position <= 5.1,
        "范围结束位置错误: {}",
        ended.position
    );
    // 同一路径连续重载必须按 request_id 区分。
    player.set("pause", "yes");
    player.open_range_requested(&path, 5., 10., true, 43);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let second = loop {
        let snap = player.snapshot();
        if snap.load_revision > ended.load_revision && !snap.error.is_empty() {
            anyhow::bail!("同路径第二次范围加载失败：{}", snap.error);
        }
        if snap.load_revision > ended.load_revision && snap.range_request_id == 43 {
            break snap;
        }
        ensure!(
            std::time::Instant::now() < deadline,
            "同路径第二次范围请求未确认: rev={} rid={} pos={} err={}",
            snap.load_revision,
            snap.range_request_id,
            snap.position,
            snap.error
        );
        thread::sleep(Duration::from_millis(20));
    };
    ensure!(
        !second.eof && second.position >= 4.8 && second.position <= 5.2,
        "第二次范围起点错误: {}",
        second.position
    );
    Ok(())
}

pub fn run(parent: &Library, results: &mut Vec<Value>) -> Result<()> {
    sense_ai::clear_capability_cache();
    test_planner(results)?;
    let root = parent.root.join("audio-sense-group-fixtures");
    fs::create_dir_all(&root)?;
    test_timed_cues_http(&root, results)?;
    test_text_errors_and_splits(&root, results)?;
    test_text_splits(&root, results)?;
    test_persistence_guards_and_backup(&root, results)?;
    test_cancel_in_flight(&root, results)?;
    if process::tool("ffprobe").is_ok() && process::tool("ffmpeg").is_ok() {
        test_native_audio_http(&root, results)?;
        test_native_splits_seams_and_empty(&root, results)?;
        match test_native_range_player(&root) {
            Ok(()) => {
                results
                    .push(json!({"workflow":"原生 libmpv 范围/request_id 与 end","passed":true}));
            }
            Err(error) => {
                results.push(json!({"workflow":"原生 libmpv 范围/request_id 与 end","passed":false,"error":format!("{error:#}")}));
                return Err(error);
            }
        }
        test_native_errors_and_empty(&root, results)?;
        test_retry_and_limit(&root, results)?;
    } else {
        results.push(
            json!({"workflow":"意群原生音频路线：FFmpeg 缺失跳过","passed":true,"skipped":true}),
        );
    }
    Ok(())
}
