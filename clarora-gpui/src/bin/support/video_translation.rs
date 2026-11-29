//! Real HTTP, subtitle cache and libmpv caption visibility workflow.
use anyhow::{Result, ensure};
use clarora_gpui::{
    blind_listening,
    data::Library,
    language::TargetLang,
    media::Player,
    process,
    subtitles::{self, Cue, Import},
    video_subtitles,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};
pub fn run(lib: &Library, video: &std::path::Path, results: &mut Vec<Value>) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let address = format!("http://{}", listener.local_addr()?);
    let stop = process::cancel_token();
    let flag = stop.clone();
    let fixture_root = lib.root.clone();
    let fixture_video = video.to_path_buf();
    let server = thread::spawn(move || -> Result<Vec<Value>> {
        let mut seen = vec![];
        while !flag.load(std::sync::atomic::Ordering::SeqCst) {
            let (mut socket, _) = match listener.accept() {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            socket.set_nonblocking(false)?;
            socket.set_read_timeout(Some(Duration::from_secs(5)))?;
            let mut bytes = vec![];
            let mut buf = [0; 8192];
            let split = loop {
                let n = socket.read(&mut buf)?;
                ensure!(n > 0, "HTTP头中断");
                bytes.extend_from_slice(&buf[..n]);
                if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
            };
            let headers = String::from_utf8_lossy(&bytes[..split]);
            let length = headers
                .lines()
                .find_map(|l| {
                    l.to_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            while bytes.len() < split + length {
                let n = socket.read(&mut buf)?;
                ensure!(n > 0, "HTTP体中断");
                bytes.extend_from_slice(&buf[..n]);
            }
            let request: Value = serde_json::from_slice(&bytes[split..split + length])?;
            let messages = request["messages"].as_array().unwrap();
            let all = serde_json::to_string(messages)?;
            ensure!(!all.contains("旧译文"), "重复翻译发出了旧中文");
            let source = messages.first().unwrap()["content"].as_str().unwrap();
            // chat_stream appends material after the user question; locate the JSON source array.
            let start = source.find("[{\"").unwrap();
            let end = source.rfind(']').unwrap();
            let cues: Vec<Value> = serde_json::from_str(&source[start..=end])?;
            let bad = request["model"] == "bad-translation"
                || (request["model"] == "partial-fail"
                    && cues[0]["text"].as_str().unwrap().contains("sentence 32"));
            if request["model"] == "stale-subtitles" {
                let changed = Library::open(fixture_root.clone())?;
                video_subtitles::save(
                    &changed,
                    &fixture_video,
                    &[Cue {
                        track: None,
                        start: 0.,
                        end: 1.,
                        text: "Newer English source".into(),
                    }],
                    &process::cancel_token(),
                )?;
            }
            let spanish = all.contains("natural Spanish") || all.contains("Español");
            let translated=cues.iter().map(|c|json!({
                "id": if bad {999} else {c["id"].as_u64().unwrap()},
                "text": if spanish { "Traducción natural al español." } else { "这是中文翻译。" }
            })).collect::<Vec<_>>();
            seen.push(json!({"model":request["model"],"cues":cues.len(),"english_only":true,"spanish":spanish}));
            let answer = serde_json::to_string(&translated)?;
            let body = format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({"choices":[{"delta":{"content":answer},"finish_reason":"stop"}]})
            );
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )?;
        }
        Ok(seen)
    });
    let run = (|| -> Result<()> {
        let english = subtitles::parse(
            "1\n00:00:00,000 --> 00:00:03,000\nFirst English line\nSecond English line\n",
        );
        let spanish =
            subtitles::parse("1\n00:00:01,000 --> 00:00:04,000\nPrimera linea\nSegunda linea\n");
        let old_chinese = subtitles::parse("1\n00:00:01,000 --> 00:00:04,000\n旧译文\n旧第二行\n");
        let imported =
            subtitles::merge_import(&english, &spanish, Import::Translation(TargetLang::Es))?;
        let reloaded = subtitles::parse(&subtitles::srt(&imported));
        ensure!(
            blind_listening::translation_hint(&english[0]).is_empty()
                && blind_listening::translation_hint(&reloaded[0]).is_empty()
                && blind_listening::translation_hint(&reloaded[2]) == spanish[0].text
                && subtitles::has_translation(&reloaded, TargetLang::Es),
            "纯原文泄漏、纯译文丢行或西语轨未标记"
        );
        let replaced = subtitles::merge_import(&reloaded, &english, Import::English)?;
        ensure!(
            replaced[1].parts()
                == (
                    "First English line\nSecond English line".into(),
                    spanish[0].text.clone()
                ),
            "重导英文破坏西语轨"
        );
        let replaced =
            subtitles::merge_import(&old_chinese, &spanish, Import::Translation(TargetLang::Es))?;
        ensure!(replaced[0].text == spanish[0].text, "旧中文被拼成英文原文");
        let bilingual = subtitles::parse(
            "1\n00:00:01,000 --> 00:00:04,000\nFirst English line\nSecond English line\n第一行\n第二行\n",
        );
        let imported = subtitles::merge_import(&[], &bilingual, Import::Bilingual(TargetLang::Zh))?;
        ensure!(
            imported[0].parts()
                == (
                    "First English line\nSecond English line".into(),
                    "第一行\n第二行".into()
                ),
            "双语导入截断"
        );
        fs::write(
            lib.root.join("subtitle-import-round-trip.srt"),
            subtitles::srt(&reloaded),
        )?;
        video_subtitles::save(lib, video, &reloaded, &process::cancel_token())?;
        ensure!(
            video_subtitles::has_translation_for_video(lib, video, TargetLang::Es),
            "缓存丢失无重音符号的西语轨"
        );
        lib.set_setting(
            "ai_config",
            &json!({"base_url":address,"model":"video-translate"}).to_string(),
        )?;
        let source = (0..35)
            .map(|i| Cue {
                track: None,
                start: i as f64,
                end: i as f64 + 0.8,
                text: format!("English sentence {i}.\nWrapped English source.\n旧译文"),
            })
            .collect::<Vec<_>>();
        let cancel = process::cancel_token();
        video_subtitles::save(lib, video, &source, &cancel)?;
        let mut progress = vec![];
        let (path, translated) =
            video_subtitles::translate_with_progress(lib, video, &source, &cancel, |stage| {
                progress.push(stage.to_owned())
            })?;
        ensure!(
            progress.first().is_some_and(|s| s.contains("0/"))
                && progress.last().is_some_and(|s| s.contains("保存")),
            "翻译阶段进度未报告"
        );
        fs::write(
            lib.root.join("subtitle-translation-stages.json"),
            serde_json::to_vec_pretty(&progress)?,
        )?;
        ensure!(translated.len() == source.len(), "翻译丢句");
        ensure!(
            translated
                .iter()
                .zip(&source)
                .all(|(a, b)| a.start == b.start
                    && a.end == b.end
                    && a.text.contains("English sentence")
                    && a.text.contains("这是中文翻译")
                    && !a.text.contains("旧译文")),
            "原文／时间轴／中文错误"
        );
        ensure!(
            video_subtitles::load(lib, video)?.len() == 35
                && fs::read_to_string(&path)?.contains("这是中文翻译"),
            "双语缓存未保存"
        );

        lib.set_setting("translation_target_lang", "es")?;
        let (es_path, es_cues) =
            video_subtitles::translate_with_progress(lib, video, &translated, &cancel, |_| {})?;
        ensure!(
            es_path != path
                && es_path.ends_with("-es.srt")
                && es_cues.iter().all(|cue| {
                    cue.text.contains("English sentence")
                        && cue.text.contains("Wrapped English source.")
                        && cue.text.contains("español")
                })
                && fs::read_to_string(&path)?.contains("这是中文翻译")
                && fs::read_to_string(&es_path)?.contains("español"),
            "西班牙语翻译未生成独立文件或覆盖中文"
        );
        lib.set_setting("translation_target_lang", "zh")?;
        video_subtitles::save(lib, video, &translated, &cancel)?;
        lib.set_setting(
            "ai_config",
            &json!({"base_url":address,"model":"bad-translation"}).to_string(),
        )?;
        ensure!(
            video_subtitles::translate(lib, video, &translated, &cancel).is_err(),
            "错误编号被保存"
        );
        let after = video_subtitles::load(lib, video)?;
        ensure!(
            after.iter().zip(&translated).all(|(a, b)| a.text == b.text),
            "失败覆盖了原缓存"
        );
        lib.set_setting(
            "ai_config",
            &json!({"base_url":address,"model":"partial-fail"}).to_string(),
        )?;
        ensure!(
            video_subtitles::translate(lib, video, &translated, &cancel).is_err(),
            "后续批次失败仍保存"
        );
        ensure!(
            video_subtitles::load(lib, video)?.len() == 35,
            "部分翻译覆盖原缓存"
        );
        lib.set_setting(
            "ai_config",
            &json!({"base_url":address,"model":"stale-subtitles"}).to_string(),
        )?;
        ensure!(
            video_subtitles::translate(lib, video, &translated, &cancel).is_err(),
            "源字幕更换后仍提交旧翻译"
        );
        ensure!(
            video_subtitles::load(lib, video)?[0].text == "Newer English source",
            "迟到翻译覆盖新字幕"
        );
        let cancelled = process::cancel_token();
        cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
        ensure!(
            video_subtitles::translate(lib, video, &source, &cancelled).is_err(),
            "取消仍翻译"
        );

        let player = Player::without_audio_device();
        player.open(video);
        player.set_subtitles_visible(false);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let p = player.snapshot();
            if p.duration > 0. && !p.primary_subtitles_visible && !p.secondary_subtitles_visible {
                break;
            }
            ensure!(Instant::now() < deadline, "关闭字幕未生效：{}", p.error);
            thread::sleep(Duration::from_millis(20));
        }
        player.set_subtitles_visible(true);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let p = player.snapshot();
            if p.secondary_subtitles_visible {
                break;
            }
            ensure!(Instant::now() < deadline, "恢复字幕未生效");
            thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    })();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let requests = server.join().unwrap()?;
    run?;
    fs::write(
        lib.root.join("video-translation-evidence.json"),
        serde_json::to_vec_pretty(
            &json!({"requests":requests,"timeline_preserved":true,"failure_preserved_cache":true,"cancelled":true,"native_subtitle_visibility_toggled":true,"spanish_separate_file":true}),
        )?,
    )?;
    results.push(json!({"workflow":"视频英文分批翻译 → 双语原子缓存 → 错误/取消保留 → libmpv字幕开关","passed":true,"evidence":"video-translation-evidence.json"}));
    Ok(())
}
