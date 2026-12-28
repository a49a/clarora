//! Real libmpv sentence repeat workflow, with the failure scenarios recorded first.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    data::Library,
    media::{Playback, Player},
    process,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn observation(stage: &str, start: Instant, state: &Playback) -> Value {
    json!({
        "stage": stage,
        "elapsed_ms": start.elapsed().as_millis(),
        "path": state.path,
        "position": state.position,
        "duration": state.duration,
        "paused": state.paused,
        "eof": state.eof,
        "frame": state.frame.is_some(),
        "error": state.error,
        "repeat": state.sentence_repeat.as_ref().map(|r| json!({
            "request_id": r.request_id, "path": r.path, "start": r.start, "end": r.end,
            "total_plays": r.total_plays, "current_play": r.current_play,
            "finished": r.finished,
        })),
    })
}

fn wait(
    player: &Player,
    stage: &str,
    timeout: Duration,
    traces: &mut Vec<Value>,
    predicate: impl Fn(&Playback) -> bool,
) -> Result<Playback> {
    let started = Instant::now();
    let mut previous = Value::Null;
    loop {
        let state = player.snapshot();
        let entry = observation(stage, started, &state);
        // The worker publishes asynchronously; retain each distinct observation.
        let mut signature = entry.clone();
        signature.as_object_mut().unwrap().remove("elapsed_ms");
        if signature != previous {
            previous = signature;
            traces.push(entry.clone());
        }
        ensure!(state.error.is_empty(), "{stage}: {}", state.error);
        if predicate(&state) {
            return Ok(state);
        }
        ensure!(
            started.elapsed() < timeout,
            "{stage}: 超时，末次快照 {entry}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn observe_for(
    player: &Player,
    stage: &str,
    duration: Duration,
    traces: &mut Vec<Value>,
    predicate: impl Fn(&Playback) -> bool,
) -> Result<()> {
    let started = Instant::now();
    let mut previous = Value::Null;
    loop {
        let state = player.snapshot();
        let entry = observation(stage, started, &state);
        let mut signature = entry.clone();
        signature.as_object_mut().unwrap().remove("elapsed_ms");
        if signature != previous {
            previous = signature;
            traces.push(entry.clone());
        }
        ensure!(state.error.is_empty(), "{stage}: {}", state.error);
        ensure!(predicate(&state), "{stage}: 不满足持续状态 {entry}");
        if started.elapsed() >= duration {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn ready(player: &Player, path: &Path, traces: &mut Vec<Value>) -> Result<Playback> {
    let expected = path.to_string_lossy();
    player.open_range(path, 0., 0., true);
    wait(
        player,
        "媒体解码就绪",
        Duration::from_secs(8),
        traces,
        |s| s.path == expected && s.duration > 2.9 && s.frame.is_some() && s.paused,
    )
}

fn finished(
    player: &Player,
    stage: &str,
    request_id: u64,
    start: f64,
    end: f64,
    traces: &mut Vec<Value>,
) -> Result<Playback> {
    finished_times(player, stage, request_id, start, end, 3, traces)
}

fn finished_times(
    player: &Player,
    stage: &str,
    request_id: u64,
    start: f64,
    end: f64,
    total: u32,
    traces: &mut Vec<Value>,
) -> Result<Playback> {
    let state = wait(player, stage, Duration::from_secs(12), traces, |s| {
        s.sentence_repeat.as_ref().is_some_and(|r| {
            r.request_id == request_id
                && r.finished
                && r.total_plays == Some(total)
                && (r.start - start).abs() < 0.001
                && (r.end - end).abs() < 0.001
        })
    })?;
    let repeat = state
        .sentence_repeat
        .as_ref()
        .context("完成时丢失本句状态")?;
    ensure!(state.paused, "{stage}: 完成态没有在同一快照发布暂停");
    ensure!(repeat.current_play == total, "{stage}: {total} 遍计数错误");
    ensure!(
        (state.position - repeat.end).abs() < 0.09,
        "{stage}: 未停在句尾，position={} end={}",
        state.position,
        repeat.end
    );
    ensure!(!state.eof, "{stage}: 本句完成不应发布自然 EOF");
    Ok(state)
}

fn save_frame(path: &Path, state: &Playback) -> Result<()> {
    let frame = state.frame.as_ref().context("libmpv 没有实际解码帧")?;
    let mut bytes = frame.as_bytes(0).context("解码帧像素不存在")?.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let size = frame.size(0);
    image::save_buffer(
        path,
        &bytes,
        u32::from(size.width),
        u32::from(size.height),
        image::ColorType::Rgba8,
    )?;
    Ok(())
}

fn sequence(
    player: &Player,
    video: &Path,
    root: &Path,
    traces: &mut Vec<Value>,
    checks: &mut Vec<Value>,
) -> Result<()> {
    use clarora_gpui::{
        subtitles::Cue,
        video_repeat::{Session, Transition},
    };
    let duration = ready(player, video, traces)?.duration;
    let cues = vec![
        Cue {
            track: None,
            start: 0.3,
            end: 0.65,
            text: "First".into(),
        },
        Cue {
            track: None,
            start: 0.8,
            end: 0.8,
            text: "Invalid".into(),
        },
        Cue {
            track: None,
            start: 0.9,
            end: 0.94,
            text: "Short second".into(),
        },
        Cue {
            track: None,
            start: 2.55,
            end: duration + 0.08,
            text: "Last".into(),
        },
        Cue {
            track: None,
            start: duration + 1.,
            end: duration + 2.,
            text: "Outside video".into(),
        },
    ];
    ensure!(
        clarora_gpui::video_repeat::blind_plays(4) == 2
            && clarora_gpui::video_repeat::blind_plays(6) == 3
            && clarora_gpui::video_repeat::blind_plays(3) == 0
            && clarora_gpui::video_repeat::blind_plays(5) == 0,
        "blind repeat halves are wrong"
    );
    {
        use clarora_gpui::video_repeat::{
            RepeatLeadMode, RepeatPhase, lead_caption_hint, lead_plays, repeat_phase,
        };
        for mode in [
            RepeatLeadMode::ShowAll,
            RepeatLeadMode::BlindFirst,
            RepeatLeadMode::ChineseFirst,
        ] {
            ensure!(
                RepeatLeadMode::parse(mode.serialize()) == Some(mode),
                "RepeatLeadMode roundtrip failed for {mode:?}"
            );
        }
        ensure!(
            RepeatLeadMode::parse("invalid").is_none()
                && RepeatLeadMode::effective(4, None, true) == RepeatLeadMode::BlindFirst
                && RepeatLeadMode::effective(3, None, true) == RepeatLeadMode::ShowAll
                && RepeatLeadMode::effective(4, None, false) == RepeatLeadMode::ShowAll
                && RepeatLeadMode::effective(3, Some(RepeatLeadMode::ChineseFirst), true)
                    == RepeatLeadMode::ChineseFirst
                && RepeatLeadMode::effective(4, Some(RepeatLeadMode::ShowAll), true)
                    == RepeatLeadMode::ShowAll,
            "RepeatLeadMode effective resolution failed"
        );
        ensure!(
            lead_plays(1, RepeatLeadMode::ChineseFirst) == 0
                && lead_plays(3, RepeatLeadMode::ChineseFirst) == 1
                && lead_plays(4, RepeatLeadMode::ChineseFirst) == 2
                && lead_plays(5, RepeatLeadMode::ChineseFirst) == 2
                && lead_plays(6, RepeatLeadMode::ChineseFirst) == 3
                && lead_plays(6, RepeatLeadMode::ShowAll) == 0,
            "lead_plays counts are wrong"
        );
        // Uninitialized snapshot (None) must mask immediately to prevent a
        // 1-frame English flash on sentence advance; finished never masks.
        ensure!(
            repeat_phase(4, None, false, RepeatLeadMode::ChineseFirst)
                == RepeatPhase::LeadChinese {
                    current: 1,
                    lead: 2
                }
                && repeat_phase(4, Some(2), false, RepeatLeadMode::ChineseFirst)
                    == RepeatPhase::LeadChinese {
                        current: 2,
                        lead: 2
                    }
                && repeat_phase(4, Some(3), false, RepeatLeadMode::ChineseFirst)
                    == RepeatPhase::Reveal {
                        current: 3,
                        total: 4,
                        mode: RepeatLeadMode::ChineseFirst
                    }
                && repeat_phase(4, Some(2), true, RepeatLeadMode::ChineseFirst)
                    == RepeatPhase::Normal,
            "repeat_phase transitions failed"
        );
        let bilingual_cue = Cue {
            track: None,
            start: 0.,
            end: 1.,
            text: "Take it easy.\n放轻松。".into(),
        };
        let english_only_cue = Cue {
            track: None,
            start: 0.,
            end: 1.,
            text: "Take it easy.".into(),
        };
        let lead_zh = RepeatPhase::LeadChinese {
            current: 1,
            lead: 2,
        };
        let bilingual_hint = lead_caption_hint(Some(&bilingual_cue), lead_zh, true)
            .context("bilingual zh-first hint missing")?;
        ensure!(
            bilingual_hint == "放轻松。" && !bilingual_hint.contains("Take"),
            "bilingual zh-first leaked English: {bilingual_hint:?}"
        );
        let fallback_hint = lead_caption_hint(Some(&english_only_cue), lead_zh, true)
            .context("english-only zh-first fallback missing")?;
        ensure!(
            fallback_hint.contains("暂无中文") && !fallback_hint.contains("Take"),
            "english-only zh-first leaked English: {fallback_hint:?}"
        );
        ensure!(
            lead_caption_hint(
                Some(&bilingual_cue),
                RepeatPhase::Reveal {
                    current: 3,
                    total: 4,
                    mode: RepeatLeadMode::ChineseFirst
                },
                true
            )
            .is_none(),
            "reveal phase should not override full bilingual caption"
        );
    }
    checks.push(json!({"scenario":"每句 3/4/5/6 遍支持始终显示 / 先盲听 / 先中文再英中，无英文首帧闪露与纯英降级不泄词","passed":true}));

    let padded = Session::start_padded(player, video, &cues, 0, Some(3), duration, 0.5)?;
    ensure!(
        padded.range.1 >= cues[0].end + 0.2
            && padded.range.1 <= cues[0].end + 0.5 + 0.001
            && padded.range.1 < cues[2].start,
        "自定义逐句尾音未按字幕间隙裁切: {:?}",
        padded.range
    );
    checks.push(json!({"scenario":"可配置逐句尾音按 0.5 秒扩展且不越过下一条字幕","passed":true}));

    let mut session = Session::start(player, video, &cues, 0, Some(3), duration)?;
    for (index, next) in [(0, 2), (2, 3)] {
        let old_request = session.request_id;
        let completed = finished(
            player,
            "自动序列当前句严格三遍",
            old_request,
            session.range.0,
            session.range.1,
            traces,
        )?;
        ensure!(session.index == index, "自动序列跳句");
        ensure!(
            session.poll(player, video, &cues, &completed)? == Transition::Advanced,
            "完成三遍未自动进入下一句"
        );
        ensure!(
            session.index == next && session.total.is_some() && session.request_id != old_request,
            "新句未保留三次模式/未跳过无效字幕"
        );
        let new_request = session.request_id;
        ensure!(
            session.poll(player, video, &cues, &completed)? == Transition::Unchanged
                && session.request_id == new_request,
            "旧完成快照误触发下一次推进"
        );
    }
    let completed = finished(
        player,
        "自动序列末句严格三遍",
        session.request_id,
        session.range.0,
        session.range.1,
        traces,
    )?;
    ensure!(
        session.poll(player, video, &cues, &completed)? == Transition::Completed,
        "末句没有结束序列"
    );
    ensure!(
        session.poll(player, video, &cues, &completed)? == Transition::Unchanged,
        "末句重复发布完成"
    );
    observe_for(
        player,
        "末句完成不跳分P",
        Duration::from_millis(180),
        traces,
        |s| s.paused && !s.eof && s.path == video.to_string_lossy(),
    )?;
    save_frame(&root.join("sequence-last-frame.png"), &completed)?;
    checks.push(json!({"scenario":"逐句自动各三遍/40ms短句/跳过无效字幕/旧请求隔离/末句暂停","passed":true}));

    let mut five = Session::start(player, video, &cues, 0, Some(5), duration)?;
    let five_request = five.request_id;
    let five_done = finished_times(
        player,
        "每句五遍严格计数",
        five_request,
        five.range.0,
        five.range.1,
        5,
        traces,
    )?;
    ensure!(
        five.total == Some(5)
            && five.poll(player, video, &cues, &five_done)? == Transition::Advanced
            && five.index == 2
            && five.total == Some(5),
        "五遍完成后未保留五遍模式或未进入下一有效句"
    );
    checks.push(json!({"scenario":"每句五遍严格计数后自动下一句","passed":true}));

    let mut four = Session::start(player, video, &cues, 0, Some(4), duration)?;
    let four_request = four.request_id;
    let four_done = finished_times(
        player,
        "每句四遍严格计数",
        four_request,
        four.range.0,
        four.range.1,
        4,
        traces,
    )?;
    ensure!(
        four.total == Some(4)
            && four.poll(player, video, &cues, &four_done)? == Transition::Advanced
            && four.index == 2
            && four.total == Some(4),
        "四遍完成后未保留四遍模式或未进入下一有效句"
    );
    checks.push(json!({"scenario":"每句四遍严格计数后自动下一句","passed":true}));

    session = Session::start(player, video, &cues, 0, Some(3), duration)?;
    let first_id = session.request_id;
    ensure!(
        !session.step(player, video, &cues, false, duration)? && session.request_id == first_id,
        "首句向左越界或重置计数"
    );
    ensure!(
        session.step(player, video, &cues, true, duration)? && session.index == 2,
        "向右未定位下一有效句"
    );
    let stale = player.snapshot();
    ensure!(
        session.step(player, video, &cues, true, duration)? && session.index == 3,
        "快速向右未按选中索引定位"
    );
    ensure!(
        session.step(player, video, &cues, false, duration)? && session.index == 2,
        "向左未定位上一有效句"
    );
    ensure!(
        session.total.is_some() && session.request_id != first_id,
        "切句丢失三次模式"
    );
    let newest = session.request_id;
    session.poll(player, video, &cues, &stale)?;
    ensure!(
        session.request_id == newest && session.index == 2,
        "旧快照覆盖快速切句"
    );
    finished(
        player,
        "左右切句后新句从第一遍完整三遍",
        session.request_id,
        session.range.0,
        session.range.1,
        traces,
    )?;
    checks
        .push(json!({"scenario":"首句左边界/连续左右切句保留三次/新句独立完整三遍","passed":true}));

    session = Session::start(player, video, &cues, 3, Some(3), duration)?;
    let last_id = session.request_id;
    ensure!(
        !session.step(player, video, &cues, true, duration)? && session.request_id == last_id,
        "末句向右越界"
    );
    let completed = finished(
        player,
        "末句手动选择后三遍",
        last_id,
        session.range.0,
        session.range.1,
        traces,
    )?;
    session.poll(player, video, &cues, &completed)?;
    ensure!(
        session.step(player, video, &cues, false, duration)? && session.index == 2,
        "已完成后向左不能恢复三次"
    );
    finished(
        player,
        "完成后向左仍完整三遍",
        session.request_id,
        session.range.0,
        session.range.1,
        traces,
    )?;
    checks.push(json!({"scenario":"末句右边界/完成后向左恢复三次","passed":true}));

    session = Session::start(player, video, &cues, 0, Some(3), duration)?;
    let running = wait(
        player,
        "序列暂停前第二遍",
        Duration::from_secs(4),
        traces,
        |s| {
            s.sentence_repeat.as_ref().is_some_and(|r| {
                r.request_id == session.request_id && r.current_play == 2 && !r.finished
            }) && !s.paused
        },
    )?;
    player.set("pause", "yes");
    let paused = wait(
        player,
        "序列暂停就绪",
        Duration::from_secs(2),
        traces,
        |s| s.paused,
    )?;
    ensure!(
        session.poll(player, video, &cues, &paused)? == Transition::Unchanged,
        "暂停时误自动切句"
    );
    observe_for(
        player,
        "序列暂停保留句子和遍数",
        Duration::from_millis(200),
        traces,
        |s| {
            s.paused
                && s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == session.request_id
                        && !r.finished
                        && r.current_play == running.sentence_repeat.as_ref().unwrap().current_play
                })
        },
    )?;
    player.set("pause", "no");
    let completed = finished(
        player,
        "序列恢复余下次数",
        session.request_id,
        session.range.0,
        session.range.1,
        traces,
    )?;
    ensure!(
        session.poll(player, video, &cues, &completed)? == Transition::Advanced,
        "暂停恢复后不再自动切句"
    );
    checks.push(json!({"scenario":"序列暂停保留遍数/继续后自动下一句","passed":true}));

    let mut changed = cues.clone();
    changed[session.index].start += 0.01;
    ensure!(
        session
            .poll(player, video, &changed, &player.snapshot())
            .is_err(),
        "字幕时间轴变化仍沿用旧序列"
    );
    player.clear_sentence_repeat();
    session = Session::start(player, video, &cues, 0, None, duration)?;
    let infinite = wait(
        player,
        "序列无限模式保持本句",
        Duration::from_secs(5),
        traces,
        |s| {
            s.sentence_repeat
                .as_ref()
                .is_some_and(|r| r.request_id == session.request_id && r.current_play >= 4)
        },
    )?;
    ensure!(
        session.poll(player, video, &cues, &infinite)? == Transition::Unchanged
            && session.index == 0,
        "无限模式错误自动切句"
    );
    player.clear_sentence_repeat();
    checks.push(json!({"scenario":"改时间轴拒绝旧序列/无限重复不自动推进","passed":true}));
    Ok(())
}

fn ordinary_navigation(
    player: &Player,
    video: &Path,
    root: &Path,
    traces: &mut Vec<Value>,
    checks: &mut Vec<Value>,
) -> Result<()> {
    use clarora_gpui::{subtitles::Cue, video_repeat::adjacent};
    let duration = ready(player, video, traces)?.duration;
    let cues = vec![
        Cue {
            track: None,
            start: 0.3,
            end: 0.65,
            text: "First".into(),
        },
        Cue {
            track: None,
            start: 0.8,
            end: 0.8,
            text: "Invalid".into(),
        },
        Cue {
            track: None,
            start: 0.9,
            end: 0.94,
            text: "Short".into(),
        },
        Cue {
            track: None,
            start: 2.55,
            end: duration,
            text: "Last".into(),
        },
        Cue {
            track: None,
            start: duration + 1.,
            end: duration + 2.,
            text: "Outside".into(),
        },
    ];
    let cases = [
        (0.5, false, None),
        (0.5, true, Some(2)),
        (0.92, false, Some(0)),
        (0.92, true, Some(3)),
        (2.9, false, Some(2)),
        (2.9, true, None),
        (0.7, false, Some(0)),
        (0.7, true, Some(2)),
        (0.1, false, None),
        (0.1, true, Some(0)),
        (duration, false, Some(3)),
        (duration, true, None),
    ];
    for (position, next, expected) in cases {
        ensure!(
            adjacent(&cues, position, next, duration) == expected,
            "邻句索引错误：position={position}, next={next}"
        );
    }
    ensure!(
        adjacent(&[], 0.5, true, duration).is_none()
            && adjacent(&cues, f64::NAN, true, duration).is_none()
            && adjacent(&cues, -1., true, duration).is_none(),
        "空/无效位置未拒绝"
    );
    checks.push(json!({"scenario":"普通邻句索引/当前句向左严格上一句/40ms短句/间隙/首尾/无效目标", "passed":true}));
    for (position, next, target) in [(0.92, false, 0.3), (0.5, true, 0.9), (0.92, true, 2.55)] {
        let index = adjacent(&cues, position, next, duration).context("缺少导航目标")?;
        player.command([
            "seek".into(),
            cues[index].start.to_string(),
            "absolute+exact".into(),
        ]);
        wait(
            player,
            "暂停时精确跳到邻句开头",
            Duration::from_secs(4),
            traces,
            |s| s.paused && s.frame.is_some() && (s.position - target).abs() < 0.03,
        )?;
    }
    save_frame(
        &root.join("subtitle-navigation-frame.png"),
        &player.snapshot(),
    )?;
    player.set("pause", "no");
    player.command(["seek", "0.3", "absolute+exact"]);
    wait(
        player,
        "播放中邻句定位保持播放",
        Duration::from_secs(4),
        traces,
        |s| !s.paused && s.position >= 0.3 && s.position < 0.65,
    )?;
    checks.push(json!({"scenario":"真实libmpv邻句句首exact定位/暂停保持/播放保持", "passed":true}));
    fs::write(
        root.join("subtitle-navigation-cases.json"),
        serde_json::to_vec_pretty(&json!({"passed":true,"cases":cases}))?,
    )?;
    {
        use clarora_gpui::{
            subtitles::is_non_speech_cue,
            video_repeat::{Session, at_or_next, first},
        };
        for cue in [
            "(bell chimes)",
            "(bell chimes)\n（铃声响）",
            "[Music]",
            "【掌声】",
            "*beep*",
            "♪",
            "- (bell chimes).",
        ] {
            ensure!(is_non_speech_cue(cue), "应识别为非人声字幕: {cue}");
        }
        for cue in [
            "Yes (of course) I will.",
            "(1) First, read the book.",
            "[inaudible] then he left.",
            "♪ Never gonna give you up ♪",
            "(bell chimes)\nWhen you're finished reading.",
            "*Really?*",
            "*I know.*",
            "*What a great idea*",
            "",
            "...",
        ] {
            ensure!(!is_non_speech_cue(cue), "不应误判人声字幕: {cue}");
        }
        let mixed = vec![
            Cue {
                track: None,
                start: 0.1,
                end: 0.25,
                text: "[Music]".into(),
            },
            Cue {
                track: None,
                start: 0.3,
                end: 1.0,
                text: "First spoken line.".into(),
            },
            Cue {
                track: None,
                start: 1.15,
                end: 1.6,
                text: "(bell chimes)\n（铃声响）".into(),
            },
        ];
        ensure!(
            first(&mixed, duration) == Some(1)
                && adjacent(&mixed, 0.5, true, duration).is_none()
                && adjacent(&mixed, 0.5, false, duration).is_none()
                && at_or_next(&mixed, 1.3, duration) == Some(1)
                && at_or_next(&mixed, 0.15, duration) == Some(1),
            "非人声提示句未在复读与切句中被跳过"
        );
        ensure!(
            Session::start_padded(player, video, &mixed, 2, Some(3), duration, 0.35).is_err(),
            "直接对非人声提示句启动复读应被拒绝"
        );
        let session = Session::start_padded(player, video, &mixed, 1, Some(3), duration, 0.35)?;
        ensure!(
            session.range.1 <= 1.15 - 0.03 + 0.001,
            "末句尾音未在后续铃声前截断: {:?}",
            session.range
        );
        player.clear_sentence_repeat();
        checks.push(json!({"scenario":"非人声提示句跳过复读/切句与尾音截断", "passed":true}));
    }
    Ok(())
}

fn precise_sentence_seek(
    player: &Player,
    video: &Path,
    second: &Path,
    traces: &mut Vec<Value>,
    checks: &mut Vec<Value>,
) -> Result<()> {
    ready(player, video, traces)?;
    let request = player.repeat_sentence(video, 0.3, 2.2, Some(3))?;
    wait(
        player,
        "句内精确定位前进入第二遍",
        Duration::from_secs(5),
        traces,
        |s| {
            s.sentence_repeat
                .as_ref()
                .is_some_and(|r| r.request_id == request && r.current_play == 2 && !r.finished)
        },
    )?;
    player.set("pause", "yes");
    wait(
        player,
        "句内精确定位前暂停第二遍",
        Duration::from_secs(2),
        traces,
        |s| {
            s.paused
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == request && r.current_play == 2)
        },
    )?;
    player.seek_sentence_repeat(video, request, 1.4)?;
    wait(
        player,
        "第二遍暂停时从点击点精确定位",
        Duration::from_secs(3),
        traces,
        |s| {
            s.paused
                && (s.position - 1.4).abs() < 0.03
                && s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == request
                        && r.start == 0.3
                        && r.end == 2.2
                        && r.current_play == 2
                        && r.total_plays == Some(3)
                        && !r.finished
                })
        },
    )?;
    checks.push(json!({"scenario":"三次第二遍句内精确定位保留请求/范围/暂停/遍数", "passed":true}));
    for position in [1.1, 1.8, 1.25] {
        player.seek_sentence_repeat(video, request, position)?;
    }
    wait(
        player,
        "连续定位最终点生效",
        Duration::from_secs(3),
        traces,
        |s| {
            s.paused
                && (s.position - 1.25).abs() < 0.03
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == request && r.current_play == 2)
        },
    )?;
    checks.push(json!({"scenario":"同句连续不同定位采用最后点击点且不重计", "passed":true}));
    player.seek_sentence_repeat(video, request, -20.)?;
    wait(
        player,
        "句前位置吸附当前句首",
        Duration::from_secs(3),
        traces,
        |s| {
            s.paused
                && (s.position - 0.3).abs() < 0.03
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == request && r.current_play == 2)
        },
    )?;
    player.seek_sentence_repeat(video, request, 100.)?;
    let tail = clarora_gpui::media::sentence_seek_target(0.3, 2.2, 100.)?;
    wait(
        player,
        "句后位置吸附当前句尾可播放位置",
        Duration::from_secs(3),
        traces,
        |s| {
            s.paused
                && (s.position - tail).abs() < 0.015
                && s.position < 2.2
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == request && r.current_play == 2 && r.end == 2.2)
        },
    )?;
    observe_for(
        player,
        "暂停在句尾吸附点不结束循环",
        Duration::from_millis(150),
        traces,
        |s| {
            s.paused
                && (s.position - tail).abs() < 0.015
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == request && r.current_play == 2 && !r.finished)
        },
    )?;
    checks.push(json!({"scenario":"句外点击只吸附当前句首尾/不改句/不提前完成", "passed":true}));
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        ensure!(
            player
                .seek_sentence_repeat(video, request, invalid)
                .is_err(),
            "非法精确定位未同步拒绝"
        );
    }
    ensure!(
        player
            .seek_sentence_repeat(Path::new(""), request, 1.)
            .is_err(),
        "空媒体路径未同步拒绝"
    );
    player.seek_sentence_repeat(video, request + 100, 0.4)?;
    player.seek_sentence_repeat(second, request, 0.4)?;
    observe_for(
        player,
        "非法或迟到定位不改变有效循环",
        Duration::from_millis(180),
        traces,
        |s| {
            s.paused
                && (s.position - tail).abs() < 0.015
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == request && r.current_play == 2 && !r.finished)
        },
    )?;
    checks.push(json!({"scenario":"非法时间拒绝/旧request与异媒体seek安全忽略", "passed":true}));
    player.set("pause", "no");
    finished(
        player,
        "第二遍定位后自然只完成剩余第三遍",
        request,
        0.3,
        2.2,
        traces,
    )?;
    player.seek_sentence_repeat(video, request, 1.1)?;
    observe_for(
        player,
        "完成请求的精确定位不重新播放",
        Duration::from_millis(180),
        traces,
        |s| {
            s.paused
                && (s.position - 2.2).abs() < 0.09
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == request && r.current_play == 3 && r.finished)
        },
    )?;
    checks.push(json!({"scenario":"定位后保持三遍总数/完成请求不因迟到seek复活", "passed":true}));
    let immediate = player.repeat_sentence(video, 0.3, 2.2, Some(3))?;
    player.seek_sentence_repeat(video, immediate, 1.3)?;
    player.set("pause", "yes");
    wait(
        player,
        "新循环请求紧随定位按消息顺序生效",
        Duration::from_secs(3),
        traces,
        |s| {
            s.paused
                && (s.position - 1.3).abs() < 0.04
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == immediate && r.current_play == 1)
        },
    )?;
    player.set("pause", "no");
    player.seek_sentence_repeat(video, immediate, 1.1)?;
    wait(
        player,
        "播放中精确定位保持继续播放",
        Duration::from_secs(3),
        traces,
        |s| {
            !s.paused
                && s.position >= 1.1
                && s.position < 1.4
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == immediate && r.current_play == 1)
        },
    )?;
    let next = player.repeat_sentence(video, 0.9, 1.5, Some(3))?;
    player.seek_sentence_repeat(video, immediate, 2.)?;
    player.set("pause", "yes");
    wait(
        player,
        "新句不受旧定位影响",
        Duration::from_secs(3),
        traces,
        |s| {
            s.paused
                && (s.position - 0.9).abs() < 0.03
                && s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == next && r.start == 0.9 && r.end == 1.5 && r.current_play == 1
                })
        },
    )?;
    checks.push(json!({"scenario":"新request立即定位及快速换句的旧消息隔离", "passed":true}));
    player.clear_sentence_repeat();
    player.seek_sentence_repeat(video, next, 1.4)?;
    wait(
        player,
        "clear后迟到定位没有重建循环",
        Duration::from_secs(2),
        traces,
        |s| s.paused && s.sentence_repeat.is_none(),
    )?;
    let cleared = player.snapshot().position;
    observe_for(
        player,
        "clear后原位置保持",
        Duration::from_millis(150),
        traces,
        |s| s.paused && (s.position - cleared).abs() < 0.03 && s.sentence_repeat.is_none(),
    )?;
    let short = player.repeat_sentence(video, 0.9, 0.94, Some(3))?;
    player.set("pause", "yes");
    player.seek_sentence_repeat(video, short, 20.)?;
    let short_tail = clarora_gpui::media::sentence_seek_target(0.9, 0.94, 20.)?;
    wait(
        player,
        "40ms短句的尾部夹取",
        Duration::from_secs(3),
        traces,
        |s| {
            s.paused
                && (s.position - short_tail).abs() < 0.015
                && s.position < 0.94
                && s.sentence_repeat
                    .as_ref()
                    .is_some_and(|r| r.request_id == short && r.current_play == 1 && !r.finished)
        },
    )?;
    player.set("pause", "no");
    finished(player, "短句精确定位后准确三遍", short, 0.9, 0.94, traces)?;
    checks.push(json!({"scenario":"停止后定位无效/40ms短句尾部安全及三遍完成", "passed":true}));
    let before_switch = player.repeat_sentence(video, 0.3, 2.2, Some(3))?;
    player.open_range(second, 0., 0., true);
    player.seek_sentence_repeat(video, before_switch, 0.55)?;
    wait(
        player,
        "换媒体后的迟到精确定位不串文件",
        Duration::from_secs(4),
        traces,
        |s| {
            s.paused
                && s.path == second.to_string_lossy()
                && s.position < 0.1
                && s.sentence_repeat.is_none()
        },
    )?;
    checks.push(json!({"scenario":"换媒体后的精确定位消息不控制新文件", "passed":true}));
    Ok(())
}

/// Failure modes recorded before implementation:
/// - a trailing prompt such as `(bell chimes)` makes the auto-next gate wait
///   for the literal media EOF instead of the end of the last spoken line;
/// - `spoken_tail_end` returns the prompt's end, or the raw cue end without
///   the configured tail;
/// - a speech-only track, or one whose last cue precedes an uncaptioned
///   chime/blank tail, never reports an end; all-prompt or subtitle-less media
///   reports an early end;
/// - the completion gate ignores the paused state or a real EOF;
/// - the real player cannot cross the spoken end while `eof` is still false;
/// - the last finite sentence repeat finishes without `Transition::Completed`.
fn auto_advance_boundary(
    player: &Player,
    video: &Path,
    traces: &mut Vec<Value>,
    checks: &mut Vec<Value>,
) -> Result<()> {
    use clarora_gpui::{
        subtitles::Cue,
        video_repeat::{Session, Transition, content_finished, spoken_tail_end},
    };
    let duration = ready(player, video, traces)?.duration;
    let speech = |start, end, text: &str| Cue {
        track: None,
        start,
        end,
        text: text.into(),
    };
    let cues = vec![
        speech(0.3, 1.0, "Last spoken line."),
        speech(1.15, 1.6, "(bell chimes)"),
    ];
    let end = spoken_tail_end(&cues, duration, 0.35).context("末尾提示句未给出行人声结束点")?;
    ensure!(
        (end - 1.12).abs() < 0.001,
        "人声结束点未在提示句前截断: {end}"
    );
    let speech_only_end =
        spoken_tail_end(&cues[..1], duration, 0.35).context("纯人声字幕未给出最后一句的结束点")?;
    ensure!(
        (speech_only_end - 1.35).abs() < 0.001,
        "纯人声字幕未按最后一句人声加尾音结束: {speech_only_end}"
    );
    ensure!(
        spoken_tail_end(&[speech(0.3, 1.6, "[Music]")], duration, 0.35).is_none(),
        "没有有效人声时不应提前连播"
    );
    ensure!(
        spoken_tail_end(&[], duration, 0.35).is_none()
            && spoken_tail_end(&cues, f64::NAN, 0.35).is_none(),
        "空字幕或无效时长未回退到媒体 EOF"
    );
    let two_spoken = vec![
        speech(0.3, 0.6, "First."),
        speech(0.75, 1.0, "Last spoken."),
        speech(1.15, 1.6, "(bell chimes)"),
    ];
    ensure!(
        spoken_tail_end(&two_spoken, duration, 0.35) == spoken_tail_end(&cues, duration, 0.35),
        "多句字幕未以最后一句人声作为结束点"
    );
    ensure!(
        content_finished(&cues, end + 0.1, duration, 0.35, false, false)
            && !content_finished(&cues, end - 0.1, duration, 0.35, false, false)
            && !content_finished(&cues, end + 0.1, duration, 0.35, true, false)
            && content_finished(&cues, 0., duration, 0.35, true, true),
        "内容结束判定未尊重暂停/EOF/提示句边界"
    );
    // The subtitle track may already have the trailing prompt filtered out (or
    // never had one) while the media still plays a chime/blank tail. The last
    // meaningful spoken sentence must end the learning content by itself.
    ensure!(
        content_finished(
            &cues[..1],
            speech_only_end + 0.01,
            duration,
            0.35,
            false,
            false
        ) && !content_finished(
            &cues[..1],
            speech_only_end - 0.01,
            duration,
            0.35,
            false,
            false
        ) && !content_finished(
            &cues[..1],
            speech_only_end + 0.01,
            duration,
            0.35,
            true,
            false
        ),
        "无末尾提示句时最后一句人声后未立即结束或暂停仍连播"
    );
    checks.push(json!({"scenario":"末尾提示句与纯人声均在最后一句人声后结束/全提示句与空字幕回退EOF/暂停不连播","passed":true}));

    // Normal playback: cross the spoken end while the prompt and the media
    // EOF are still ahead. The old EOF-only gate stayed blocked here.
    player.open_range(video, cues[0].start, 0., false);
    let crossed = wait(
        player,
        "末尾提示句前越过人声结束点",
        Duration::from_secs(4),
        traces,
        |s| !s.paused && !s.eof && s.position >= end,
    )?;
    ensure!(
        crossed.position < duration,
        "人声结束点越过媒体时长: {}",
        crossed.position
    );
    player.set("pause", "yes");
    let seek_end = (end + 0.05).to_string();
    player.command(["seek".into(), seek_end, "absolute+exact".into()]);
    let at_end = wait(
        player,
        "人声结束点后仍停在提示句范围内",
        Duration::from_secs(3),
        traces,
        |s| s.paused && (s.position - (end + 0.05)).abs() < 0.03,
    )?;
    ensure!(
        !at_end.eof
            && at_end.position < cues[1].end
            && content_finished(&cues, at_end.position, duration, 0.35, false, false),
        "真实播放器在人声结束点后未判定结束或提示句已播完: {}",
        at_end.position
    );
    checks.push(json!({
        "scenario":"真实libmpv在人声结束点即可连播且未到EOF/提示句未播完",
        "passed":true
    }));

    // Same gate when the track has no trailing prompt at all: the media keeps
    // playing an uncaptioned chime/blank tail past the final subtitle.
    player.open_range(video, cues[0].start, 0., false);
    let spoken_crossed = wait(
        player,
        "无末尾提示句时越过最后一句人声结束点",
        Duration::from_secs(4),
        traces,
        |s| !s.paused && !s.eof && s.position >= speech_only_end,
    )?;
    ensure!(
        spoken_crossed.position < duration
            && content_finished(
                &cues[..1],
                spoken_crossed.position,
                duration,
                0.35,
                false,
                false,
            ),
        "无末尾提示句的真实播放未在最后一句人声后结束: position={}",
        spoken_crossed.position
    );
    player.set("pause", "yes");
    checks.push(json!({
        "scenario":"末尾无提示句且仍有片尾空白时最后一句人声后立即连播",
        "passed":true
    }));

    let mut session = Session::start_padded(player, video, &cues, 0, Some(3), duration, 0.35)?;
    ensure!(
        (session.range.1 - end).abs() < 0.001,
        "逐句复读与自动连播使用了不同的人声结束点"
    );
    let completed = finished(
        player,
        "末尾提示句前末句三遍",
        session.request_id,
        session.range.0,
        session.range.1,
        traces,
    )?;
    ensure!(
        session.poll(player, video, &cues, &completed)? == Transition::Completed,
        "末句三遍完成未给出自动连播信号"
    );
    ensure!(
        session.poll(player, video, &cues, &completed)? == Transition::Unchanged,
        "末句完成重复触发自动连播"
    );
    player.clear_sentence_repeat();
    checks.push(
        json!({"scenario":"逐句复读末句Completed仅触发一次且与提示句边界一致","passed":true}),
    );
    Ok(())
}

/// Failure modes recorded before implementation:
/// - automatic next-video playback opens the next collection video through its
///   saved progress item, whose `sentence_repeat` is `None`, so "three plays
///   per sentence" silently falls back to normal playback;
/// - the next video resumes at a saved position or loop mode instead of its
///   first valid cue, first play, with the retained number of plays;
/// - clearing the loop range (`LoopMode(0)`) or toggling auto-next discards the
///   sentence-repeat mode even though neither changes the repeated range.
fn auto_next_preserves_repeat(
    player: &Player,
    second: &Path,
    root: &Path,
    traces: &mut Vec<Value>,
    checks: &mut Vec<Value>,
) -> Result<()> {
    use clarora_gpui::{
        subtitles::Cue,
        video_progress::{records_completed, same_media_path, sentence_repeat_on_open},
        video_repeat::{
            Session, Transition, auto_next_continues_finished_sentence, first,
            fresh_download_without_subtitles_clears, loop_mode_clears_sentence,
        },
    };
    // V-001 contract: auto-advance keeps the mode being practised; a manual
    // open still uses that video's own saved mode (never another file's).
    ensure!(
        sentence_repeat_on_open(None, Some(3), true) == Some(3)
            && sentence_repeat_on_open(None, Some(5), true) == Some(5)
            && sentence_repeat_on_open(None, None, true).is_none()
            && sentence_repeat_on_open(Some(4), Some(3), false) == Some(4)
            && sentence_repeat_on_open(None, Some(3), false).is_none(),
        "自动连播/手动打开的字幕遍数继承规则错误"
    );
    // V-004 contract: only range-owning loop modes leave sentence repeat.
    ensure!(
        !loop_mode_clears_sentence(0)
            && loop_mode_clears_sentence(1)
            && loop_mode_clears_sentence(2)
            && !loop_mode_clears_sentence(3),
        "关闭循环错误退出逐句复读，或冲突循环模式未退出"
    );
    // V-002 contract: a video finished by its final repeated sentence stays
    // completed when auto-advance saves progress before switching away, while
    // a repeat still running at EOF is not a completion.
    ensure!(
        records_completed(true, false, false, Some(3))
            && records_completed(true, false, true, None)
            && !records_completed(false, true, false, Some(3))
            && !records_completed(false, false, true, None)
            && records_completed(false, true, true, None),
        "逐句复读完成后保存进度错误地丢掉完成标记"
    );
    checks.push(json!({
        "scenario":"自动连播保留逐句遍数/关闭循环与播完自动连播不退出逐句复读/复读完成保留完成标记",
        "passed":true
    }));

    // Round 3 contracts: a part switch or auto-next never clears the mode just
    // because the next file has no subtitles yet; only a first-time standalone
    // download keeps the old fallback. Enabling auto-next after the last
    // sentence completed must continue immediately instead of waiting for the
    // next Play to clear the mode.
    ensure!(
        fresh_download_without_subtitles_clears(true, false, false, Some(3))
            && !fresh_download_without_subtitles_clears(true, true, false, Some(3))
            && !fresh_download_without_subtitles_clears(false, false, false, Some(3))
            && !fresh_download_without_subtitles_clears(true, false, true, Some(3))
            && !fresh_download_without_subtitles_clears(true, false, false, None),
        "下载无字幕时清除逐句复读的条件错误（分P/自动连播不应清除）"
    );
    ensure!(
        auto_next_continues_finished_sentence(true, true, true)
            && !auto_next_continues_finished_sentence(false, true, true)
            && !auto_next_continues_finished_sentence(true, false, true)
            && !auto_next_continues_finished_sentence(true, true, false),
        "末句完成后开启播完自动连播没有立即连播"
    );
    let target = root.join("same-media-target.mp4");
    fs::copy(second, &target)?;
    #[cfg(unix)]
    {
        use clarora_gpui::media::{Playback, SentenceRepeat};
        let link = root.join("same-media-link.mp4");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&target, &link)?;
        ensure!(
            same_media_path(&target, &link),
            "符号链接指向同一视频却比较为不同路径"
        );
        // The player may report the resolved path while the session keeps the
        // symlinked one. `poll` used a raw string comparison, so the final
        // sentence never reported `Completed` and auto-next never fired.
        let linked_cues = vec![Cue {
            track: None,
            start: 0.3,
            end: 0.65,
            text: "Only spoken sentence.".into(),
        }];
        let mut linked = Session::start(player, &link, &linked_cues, 0, Some(3), 3.)?;
        let linked_snapshot = Playback {
            duration: 3.,
            path: target.to_string_lossy().into_owned(),
            sentence_repeat: Some(SentenceRepeat {
                request_id: linked.request_id,
                path: target.to_string_lossy().into_owned(),
                start: 0.3,
                end: 0.65,
                total_plays: Some(3),
                current_play: 3,
                finished: true,
            }),
            ..Playback::default()
        };
        ensure!(
            linked.poll(player, &link, &linked_cues, &linked_snapshot)? == Transition::Completed,
            "符号链接路径下末句完成未触发自动连播"
        );
        player.clear_sentence_repeat();
    }
    ensure!(
        same_media_path(&target, &target)
            && !same_media_path(&target, second)
            && !same_media_path(
                Path::new("/var/does-not-exist"),
                Path::new("/private/var/does-not-exist")
            ),
        "同一媒体路径比较错误"
    );
    checks.push(json!({
        "scenario":"分P/自动连播缺字幕保留逐句复读/末句完成开启自动连播立即续播/符号链接路径末句Completed与路径归一",
        "passed":true
    }));

    // The retained mode must really start the next file at its first valid
    // cue, first play, then keep the same number of plays per sentence.
    let duration = ready(player, second, traces)?.duration;
    let cues = vec![
        Cue {
            track: None,
            start: 0.2,
            end: 0.24,
            text: "(bell chimes)".into(),
        },
        Cue {
            track: None,
            start: 0.3,
            end: 0.65,
            text: "First sentence of the next video.".into(),
        },
        Cue {
            track: None,
            start: 1.2,
            end: 1.24,
            text: "Last sentence of the next video.".into(),
        },
    ];
    let index = first(&cues, duration).context("下一视频没有首个有效句")?;
    ensure!(index == 1, "自动连播未跳过非人声提示从首个有效句开始");
    let total = sentence_repeat_on_open(None, Some(3), true);
    ensure!(total == Some(3), "下一视频丢失了保留的三遍模式");
    let mut session = Session::start_padded(player, second, &cues, index, total, duration, 0.35)?;
    let started = wait(
        player,
        "自动连播新视频从首句第一遍开始",
        Duration::from_secs(4),
        traces,
        |s| {
            s.path == second.to_string_lossy()
                && !s.paused
                && s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == session.request_id
                        && r.total_plays == Some(3)
                        && r.current_play == 1
                        && !r.finished
                        && (r.start - 0.3).abs() < 0.001
                })
        },
    )?;
    ensure!(
        started.position >= 0.29 && started.position < session.range.1,
        "自动连播新视频第一遍没有落在首句范围：position={}",
        started.position
    );
    let done = finished_times(
        player,
        "自动连播新视频首句严格三遍",
        session.request_id,
        session.range.0,
        session.range.1,
        3,
        traces,
    )?;
    ensure!(
        session.poll(player, second, &cues, &done)? == Transition::Advanced
            && session.index == 2
            && session.total == Some(3),
        "自动连播新视频切句后丢失保留的三遍模式"
    );
    let last = finished_times(
        player,
        "自动连播新视频末句严格三遍",
        session.request_id,
        session.range.0,
        session.range.1,
        3,
        traces,
    )?;
    ensure!(
        session.poll(player, second, &cues, &last)? == Transition::Completed
            && session.is_completed(),
        "自动连播新视频末句三遍完成后未给出完成信号"
    );
    ensure!(
        session.poll(player, second, &cues, &last)? == Transition::Unchanged,
        "自动连播新视频末句重复发布完成信号"
    );
    player.clear_sentence_repeat();
    checks.push(json!({
        "scenario":"自动连播下一视频首句第一遍起按保留遍数逐句复读直至完成",
        "passed":true
    }));
    Ok(())
}

pub fn run(lib: &Library, results: &mut Vec<Value>) -> Result<()> {
    let root = lib.root.join("video-repeat");
    fs::create_dir_all(&root)?;
    let video = root.join("sentence-fixture.mp4");
    let second = root.join("another-video.mp4");
    let ffmpeg = process::tool("ffmpeg")?;
    let spec = [
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=120",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
        "-t",
        "3",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-g",
        "1",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
    ];
    let mut args = spec.map(String::from).to_vec();
    args.push(video.to_string_lossy().into_owned());
    let mut traces = vec![];
    let mut checks = vec![];
    let outcome = (|| -> Result<()> {
        crate::fixtures::ffmpeg_fixture(&spec, &video, Duration::from_secs(30))?;
        fs::copy(&video, &second)?;
        fs::write(
            video.with_extension("srt"),
            "1\n00:00:00,300 --> 00:00:00,650\nRepeat this sentence.\n\n2\n00:00:00,900 --> 00:00:00,940\nShort sentence.\n\n3\n00:00:02,550 --> 00:00:03,000\nLast sentence.\n",
        )?;
        let player = Player::without_audio_device();
        let initial = ready(&player, &video, &mut traces)?;
        save_frame(&root.join("decoded-first-frame.png"), &initial)?;

        let infinite_request = player.repeat_sentence(&video, 0.3, 0.65, None)?;
        wait(
            &player,
            "无限模式至少四遍",
            Duration::from_secs(5),
            &mut traces,
            |s| {
                s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == infinite_request
                        && r.total_plays.is_none()
                        && r.current_play >= 4
                        && !r.finished
                }) && !s.paused
                    && !s.eof
            },
        )?;
        observe_for(
            &player,
            "无限模式保持同句",
            Duration::from_millis(500),
            &mut traces,
            |s| {
                s.path == video.to_string_lossy()
                    && !s.eof
                    && !s.paused
                    && s.position >= 0.25
                    && s.position <= 0.72
                    && s.sentence_repeat
                        .as_ref()
                        .is_some_and(|r| r.request_id == infinite_request && !r.finished)
            },
        )?;
        checks.push(json!({"scenario":"无限重复超过三遍且不越句/不EOF","passed":true}));

        let triple_request = player.repeat_sentence(&video, 0.3, 0.65, Some(3))?;
        let complete = finished(
            &player,
            "三遍后暂停",
            triple_request,
            0.3,
            0.65,
            &mut traces,
        )?;
        observe_for(
            &player,
            "三遍完成后保持暂停",
            Duration::from_millis(250),
            &mut traces,
            |s| {
                s.paused
                    && !s.eof
                    && (s.position - complete.position).abs() < 0.03
                    && s.sentence_repeat.as_ref().is_some_and(|r| {
                        r.request_id == triple_request && r.current_play == 3 && r.finished
                    })
            },
        )?;
        save_frame(&root.join("three-plays-paused.png"), &complete)?;
        checks.push(json!({"scenario":"切换三遍从句首重计并精确暂停句尾","passed":true}));

        player.set("pause", "no");
        let continued = wait(
            &player,
            "三遍完成后直接继续",
            Duration::from_secs(2),
            &mut traces,
            |s| !s.paused && s.sentence_repeat.is_none(),
        )?;
        ensure!(
            continued.position >= complete.position - 0.03,
            "完成后继续错误跳回句首或媒体开头"
        );
        wait(
            &player,
            "完成后继续越过原句尾",
            Duration::from_secs(2),
            &mut traces,
            |s| !s.paused && s.sentence_repeat.is_none() && s.position > 0.9,
        )?;
        checks.push(json!({"scenario":"三遍完成后直接继续从句尾向后播放","passed":true}));

        let before_reselect_request = player.repeat_sentence(&video, 0.3, 1.4, Some(3))?;
        wait(
            &player,
            "同模式重选前第二遍",
            Duration::from_secs(3),
            &mut traces,
            |s| {
                s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == before_reselect_request
                        && r.start == 0.3
                        && r.end == 1.4
                        && r.current_play == 2
                        && !r.finished
                })
            },
        )?;
        let reselect_request = player.repeat_sentence(&video, 0.3, 1.4, Some(3))?;
        wait(
            &player,
            "同模式重选归第一遍",
            Duration::from_secs(2),
            &mut traces,
            |s| {
                !s.paused
                    && s.position < 0.6
                    && s.sentence_repeat.as_ref().is_some_and(|r| {
                        r.request_id == reselect_request
                            && r.start == 0.3
                            && r.end == 1.4
                            && r.current_play == 1
                            && !r.finished
                    })
            },
        )?;
        checks.push(json!({"scenario":"同一句同模式重选从句首重计第一遍","passed":true}));
        wait(
            &player,
            "新句第一遍中段",
            Duration::from_secs(3),
            &mut traces,
            |s| {
                !s.paused
                    && s.position > 0.65
                    && s.position < 1.1
                    && s.sentence_repeat.as_ref().is_some_and(|r| {
                        r.request_id == reselect_request && r.current_play == 1 && !r.finished
                    })
            },
        )?;
        player.set("pause", "yes");
        let paused = wait(
            &player,
            "本句中途暂停",
            Duration::from_secs(2),
            &mut traces,
            |s| s.paused,
        )?;
        let paused_count = paused
            .sentence_repeat
            .as_ref()
            .context("暂停丢失重复状态")?
            .current_play;
        observe_for(
            &player,
            "暂停不计遍数",
            Duration::from_millis(350),
            &mut traces,
            |s| {
                s.paused
                    && (s.position - paused.position).abs() < 0.03
                    && s.sentence_repeat.as_ref().is_some_and(|r| {
                        r.request_id == reselect_request
                            && r.current_play == paused_count
                            && !r.finished
                    })
            },
        )?;
        player.set("pause", "no");
        finished(
            &player,
            "恢复并完成剩余三遍",
            reselect_request,
            0.3,
            1.4,
            &mut traces,
        )?;
        checks.push(json!({"scenario":"切句重计/暂停不计数/恢复完成","passed":true}));

        let manual_seek_request = player.repeat_sentence(&video, 0.3, 1.4, Some(3))?;
        wait(
            &player,
            "手动后退前第一遍",
            Duration::from_secs(3),
            &mut traces,
            |s| {
                !s.paused
                    && s.position > 0.65
                    && s.position < 1.1
                    && s.sentence_repeat
                        .as_ref()
                        .is_some_and(|r| r.request_id == manual_seek_request && r.current_play == 1)
            },
        )?;
        player.set("pause", "yes");
        wait(
            &player,
            "手动后退前暂停",
            Duration::from_secs(2),
            &mut traces,
            |s| s.paused,
        )?;
        player.command(["seek", "0.4", "absolute+exact"]);
        wait(
            &player,
            "手动后退退出重复",
            Duration::from_secs(2),
            &mut traces,
            |s| s.paused && (s.position - 0.4).abs() < 0.05 && s.sentence_repeat.is_none(),
        )?;
        checks.push(json!({"scenario":"手动负向定位退出重复且不误计成完成","passed":true}));

        let short_request = player.repeat_sentence(&video, 0.9, 0.94, Some(3))?;
        finished(
            &player,
            "40ms短句总三遍",
            short_request,
            0.9,
            0.94,
            &mut traces,
        )?;
        checks.push(json!({"scenario":"短于UI采样的40ms句子准确三遍","passed":true}));

        let eof_request = player.repeat_sentence(&video, 2.55, initial.duration, Some(3))?;
        finished(
            &player,
            "媒体物理末句总三遍",
            eof_request,
            2.55,
            initial.duration,
            &mut traces,
        )?;
        checks.push(json!({"scenario":"物理EOF末句三遍后暂停且不产生分集EOF","passed":true}));
        // This clamps to the same target. Match the returned request token,
        // never accept the previous request's finished snapshot.
        let clamped_request =
            player.repeat_sentence(&video, 2.55, initial.duration + 0.08, Some(3))?;
        let clamped = finished(
            &player,
            "字幕末句轻微超过媒体长度",
            clamped_request,
            2.55,
            initial.duration,
            &mut traces,
        )?;
        ensure!(
            clamped.sentence_repeat.as_ref().unwrap().end <= initial.duration + 0.001,
            "字幕超长边界没有收敛到媒体长度"
        );
        checks.push(json!({"scenario":"字幕结束略超媒体时长仍可三遍","passed":true}));

        let clear_request = player.repeat_sentence(&video, 0.3, 0.65, None)?;
        wait(
            &player,
            "清除前无限重复已生效",
            Duration::from_secs(3),
            &mut traces,
            |s| {
                s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == clear_request && r.total_plays.is_none() && !r.finished
                }) && !s.paused
            },
        )?;
        player.clear_sentence_repeat();
        wait(
            &player,
            "清除本句状态",
            Duration::from_secs(2),
            &mut traces,
            |s| s.sentence_repeat.is_none(),
        )?;
        player.command(["seek", "0.4", "absolute+exact"]);
        player.set("pause", "no");
        wait(
            &player,
            "清除后越过原句尾",
            Duration::from_secs(3),
            &mut traces,
            |s| s.position > 0.95 && s.sentence_repeat.is_none() && !s.eof,
        )?;
        checks.push(json!({"scenario":"清除同时移除底层AB边界并向外播放","passed":true}));

        let media_switch_request = player.repeat_sentence(&video, 0.3, 0.65, None)?;
        wait(
            &player,
            "跨媒体前本句状态",
            Duration::from_secs(3),
            &mut traces,
            |s| {
                s.sentence_repeat.as_ref().is_some_and(|r| {
                    r.request_id == media_switch_request && r.path == video.to_string_lossy()
                })
            },
        )?;
        ready(&player, &second, &mut traces)?;
        observe_for(
            &player,
            "切媒体复位不串路径",
            Duration::from_millis(250),
            &mut traces,
            |s| s.path == second.to_string_lossy() && s.sentence_repeat.is_none() && s.paused,
        )?;
        player.set("pause", "no");
        wait(
            &player,
            "新媒体不受旧句边界限制",
            Duration::from_secs(3),
            &mut traces,
            |s| {
                s.path == second.to_string_lossy()
                    && s.position > 0.95
                    && s.sentence_repeat.is_none()
            },
        )?;
        checks.push(json!({"scenario":"切媒体清除旧状态和底层循环且路径一致","passed":true}));
        drop(player);

        // These are public worker commands against libmpv, not controller-only tests.
        let invalid = Player::without_audio_device();
        ready(&invalid, &video, &mut traces)?;
        let invalid_preserved_request = invalid.repeat_sentence(&video, 0.3, 1.4, None)?;
        wait(
            &invalid,
            "非法输入前有效重复",
            Duration::from_secs(2),
            &mut traces,
            |s| {
                !s.paused
                    && s.position >= 0.3
                    && s.position < 1.4
                    && s.sentence_repeat
                        .as_ref()
                        .is_some_and(|r| r.request_id == invalid_preserved_request)
            },
        )?;
        invalid.set("pause", "yes");
        let preserved = wait(
            &invalid,
            "非法输入前暂停",
            Duration::from_secs(2),
            &mut traces,
            |s| s.paused,
        )?;
        for (label, start, end, total) in [
            ("NaN", f64::NAN, 1., Some(3)),
            ("Infinity", 0.2, f64::INFINITY, Some(3)),
            ("负数", -0.1, 1., Some(3)),
            ("倒序", 1., 0.5, Some(3)),
            ("零长", 0.5, 0.5, Some(3)),
            ("零遍", 0.2, 0.5, Some(0)),
            ("过大遍数", 0.2, 0.5, Some(u32::MAX)),
        ] {
            let error = invalid
                .repeat_sentence(&video, start, end, total)
                .err()
                .with_context(|| format!("非法范围 {label} 未拒绝"))?;
            traces.push(
                json!({"stage": "非法范围同步拒绝", "case": label, "error": error.to_string()}),
            );
        }
        observe_for(
            &invalid,
            "非法参数保持原有效配置",
            Duration::from_millis(200),
            &mut traces,
            |s| {
                s.paused
                    && (s.position - preserved.position).abs() < 0.03
                    && s.sentence_repeat.as_ref().is_some_and(|r| {
                        r.request_id == invalid_preserved_request
                            && r.start == 0.3
                            && r.end == 1.4
                            && r.total_plays.is_none()
                            && !r.finished
                    })
            },
        )?;
        ensure!(
            invalid
                .repeat_sentence(Path::new(""), 0.2, 0.5, Some(3))
                .is_err(),
            "空媒体路径没有同步拒绝"
        );
        invalid.repeat_sentence(&second, 0.2, 0.5, Some(3))?;
        let rejected_path_started = Instant::now();
        loop {
            let state = invalid.snapshot();
            if !state.error.is_empty() {
                ensure!(
                    state.path == video.to_string_lossy()
                        && state
                            .sentence_repeat
                            .as_ref()
                            .is_some_and(|r| r.request_id == invalid_preserved_request
                                && r.path == video.to_string_lossy()),
                    "迟到的异媒体请求覆盖了当前循环"
                );
                traces.push(observation(
                    "异媒体重复请求拒绝并保持当前配置",
                    rejected_path_started,
                    &state,
                ));
                break;
            }
            ensure!(
                rejected_path_started.elapsed() < Duration::from_secs(2),
                "异媒体重复请求没有失败反馈"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let no_media = Player::without_audio_device();
        no_media.repeat_sentence(&video, 0.2, 0.5, Some(3))?;
        let started = Instant::now();
        loop {
            let state = no_media.snapshot();
            if !state.error.is_empty() {
                ensure!(state.sentence_repeat.is_none(), "无媒体留下重复状态");
                traces.push(observation("无媒体拒绝", started, &state));
                break;
            }
            ensure!(
                started.elapsed() < Duration::from_secs(3),
                "无媒体重复没有失败反馈"
            );
            thread::sleep(Duration::from_millis(10));
        }
        checks
            .push(json!({"scenario":"无媒体/异媒体失败反馈与非法时间/遍数原子拒绝","passed":true}));
        let navigation_player = Player::without_audio_device();
        ordinary_navigation(&navigation_player, &video, &root, &mut traces, &mut checks)?;
        let sequence_player = Player::without_audio_device();
        sequence(&sequence_player, &video, &root, &mut traces, &mut checks)?;
        let precise_player = Player::without_audio_device();
        precise_sentence_seek(&precise_player, &video, &second, &mut traces, &mut checks)?;
        let auto_advance_player = Player::without_audio_device();
        auto_advance_boundary(&auto_advance_player, &video, &mut traces, &mut checks)?;
        let auto_next_player = Player::without_audio_device();
        auto_next_preserves_repeat(&auto_next_player, &second, &root, &mut traces, &mut checks)?;
        Ok(())
    })();
    fs::write(
        root.join("repeat-evidence.json"),
        serde_json::to_vec_pretty(&json!({
            "passed": outcome.is_ok(),
            "error": outcome.as_ref().err().map(|e| format!("{e:#}")),
            "clock": "real libmpv with null audio output", "fixture_fps": 120,
            "fixture": video, "ffmpeg": ffmpeg, "ffmpeg_args": args,
            "checks": checks, "observations": traces,
            "frames": ["decoded-first-frame.png", "three-plays-paused.png", "sequence-last-frame.png"],
        }))?,
    )?;
    outcome?;
    results.push(json!({
        "workflow": "真实视频逐句无限/三、四、五、六遍重复、短句与EOF、暂停恢复与清除、切媒体复位、自动连播保留遍数",
        "passed": true,
        "checks": checks.len(),
        "evidence": root.join("repeat-evidence.json"),
    }));
    Ok(())
}
