//! Directed E2E coverage for the three Skill iteration loops: relaxed parsing
//! and append safety limits, exemplar persistence, feedback promotion and the
//! real mock-HTTP extract / rewrite / optimize request contracts.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    data::{self, Library},
    learning_skill_extract::{self, Source, SourceKind},
    learning_skills::{Skill, SkillBook},
    process,
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

struct MockAi {
    host: String,
    address: String,
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<Value>>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl MockAi {
    fn start(responses: Vec<String>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?.to_string();
        let host = format!("http://{address}");
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (end, records) = (stop.clone(), seen.clone());
        let worker = thread::spawn(move || {
            for response in responses {
                let deadline = Instant::now() + Duration::from_secs(20);
                let (mut stream, _) = loop {
                    if end.load(Ordering::SeqCst) {
                        return;
                    }
                    match listener.accept() {
                        Ok(pair) => break pair,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            if Instant::now() >= deadline {
                                return;
                            }
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                let mut input = Vec::new();
                let mut block = [0u8; 16384];
                let split = loop {
                    let n = match stream.read(&mut block) {
                        Ok(0) | Err(_) => break None,
                        Ok(count) => count,
                    };
                    input.extend_from_slice(&block[..n]);
                    if input.len() > 4 * 1024 * 1024 {
                        break None;
                    }
                    if let Some(index) = input.windows(4).position(|part| part == b"\r\n\r\n") {
                        break Some(index + 4);
                    }
                };
                let Some(split) = split else { return };
                let headers = String::from_utf8_lossy(&input[..split]).into_owned();
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while input.len() < split + length {
                    match stream.read(&mut block) {
                        Ok(0) | Err(_) => return,
                        Ok(count) => input.extend_from_slice(&block[..count]),
                    }
                }
                let request: Value = match serde_json::from_slice(&input[split..split + length]) {
                    Ok(value) => value,
                    Err(_) => return,
                };
                records.lock().unwrap().push(request);
                let body = json!({
                    "choices": [{
                        "message": {"content": response},
                        "finish_reason": "stop"
                    }]
                })
                .to_string();
                if write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .is_err()
                {
                    return;
                }
                let _ = stream.flush();
            }
        });
        Ok(Self {
            host,
            address,
            stop,
            seen,
            worker: Some(worker),
        })
    }

    fn configure(&self, lib: &Library) -> Result<()> {
        lib.set_setting(
            "ai_config",
            &json!({
                "engine": "compatible",
                "base_url": self.host,
                "model": "iteration-fixture"
            })
            .to_string(),
        )?;
        Ok(())
    }

    fn seen(&self) -> Vec<Value> {
        self.seen.lock().unwrap().clone()
    }

    fn finish(mut self) -> Result<Vec<Value>> {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("iteration mock worker panicked"))?;
        }
        Ok(self.seen())
    }
}

impl Drop for MockAi {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(&self.address);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn message_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .map(|messages| {
            messages
                .iter()
                .filter_map(|message| message["content"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn system_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .and_then(|messages| messages.first())
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default()
        .to_string()
}

fn user_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .and_then(|messages| messages.get(1))
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default()
        .to_string()
}

fn skill(id: &str, title: &str, summary: &str, pattern: &str) -> Skill {
    Skill {
        id: id.into(),
        title: title.into(),
        summary: summary.into(),
        examples: vec![format!("{title} example.")],
        patterns: vec![pattern.into()],
        sources: vec![format!("{title} source")],
        enabled: true,
        ..Default::default()
    }
}

pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(root.join(format!("skill-iteration-{}", data::id())))?;
    let cancel = process::cancel_token();
    let sources = vec![Source::new(
        SourceKind::Note,
        "note:iteration",
        "Iteration note",
        "Our reference desk helps students find books. Please return the form to the reference desk.",
    )];

    // 1. Reloaded parsing boundaries under the widened safety limits.
    let overlong_example = "x".repeat(learning_skill_extract::MAX_EXAMPLE_CHARS + 1);
    let long_examples = vec![
        "Example one is short.".to_string(),
        "Example two with café.".to_string(),
        overlong_example,
        String::new(),
        "Example three.".to_string(),
        "Example four.".to_string(),
        "Example five.".to_string(),
        "Example six should be cut.".to_string(),
        "Example seven should be cut.".to_string(),
    ];
    let long_patterns = (1..=10)
        .map(|index| format!("pattern-{index}"))
        .chain(std::iter::once(
            "p".repeat(learning_skill_extract::MAX_PATTERN_CHARS + 1),
        ))
        .collect::<Vec<_>>();
    let long_summary = format!("简要说明。\n{}", "乙".repeat(600));
    let max_title = "T".repeat(learning_skill_extract::MAX_TITLE_CHARS);
    let long_budget_examples = (0..learning_skill_extract::MAX_EXAMPLES)
        .map(|index| {
            format!(
                "E{index}{}",
                "e".repeat(learning_skill_extract::MAX_EXAMPLE_CHARS - 2)
            )
        })
        .collect::<Vec<_>>();
    let long_budget_patterns = (0..learning_skill_extract::MAX_PATTERNS)
        .map(|index| {
            format!(
                "P{index}{}",
                "p".repeat(learning_skill_extract::MAX_PATTERN_CHARS - 2)
            )
        })
        .collect::<Vec<_>>();
    let responses = vec![
        serde_json::to_string(&json!([{
            "title": "zero examples and patterns",
            "summary": "第一行说明  \n\n\n  第二行说明；\n\n 第三行补充。",
            "examples": [],
            "patterns": [],
            "sources": [1]
        }]))?,
        serde_json::to_string(&json!([{
            "title": "missing optional lists",
            "summary": "只有用法说明。",
            "sources": [1]
        }]))?,
        serde_json::to_string(&json!([{
            "title": "bounded lists",
            "summary": long_summary,
            "examples": long_examples,
            "patterns": long_patterns,
            "sources": [1]
        }]))?,
        serde_json::to_string(&json!([{
            "title": max_title,
            "summary": "说明".repeat(learning_skill_extract::MAX_SUMMARY_CHARS / 2),
            "examples": long_budget_examples,
            "patterns": long_budget_patterns,
            "sources": [1]
        }]))?,
        serde_json::to_string(&json!([{
            "title": "T".repeat(learning_skill_extract::MAX_TITLE_CHARS + 1),
            "summary": "标题过长",
            "sources": [1]
        }]))?,
        // 5: extract contract
        serde_json::to_string(&json!([{
            "title": "iteration extracted",
            "summary": "提炼结果说明。",
            "examples": ["A desk can help."],
            "patterns": ["iteration desk"],
            "sources": [1]
        }]))?,
        // 6: rewrite contract
        serde_json::to_string(&json!({
            "title": "REWRITTEN-TITLE",
            "summary": "REWRITTEN-SUMMARY",
            "examples": ["改写例句 1"],
            "patterns": ["rewritten pattern"],
            "sources": ["Iteration note"]
        }))?,
        // 7: optimize contract
        serde_json::to_string(&json!({
            "title": "OPTIMIZED-TITLE",
            "summary": "OPTIMIZED-SUMMARY",
            "examples": ["优化例句 1", "优化例句 2"],
            "patterns": ["optimized pattern"]
        }))?,
        // 8: optimize with directed user feedback contract
        serde_json::to_string(&json!({
            "title": "DIRECTED-OPTIMIZED-TITLE",
            "summary": "DIRECTED-OPTIMIZED-SUMMARY",
            "examples": ["定向例句 1"],
            "patterns": ["expand on"]
        }))?,
    ];
    let mock = MockAi::start(responses)?;
    mock.configure(&lib)?;

    let zero = learning_skill_extract::extract(&lib, &sources, &cancel)?;
    ensure!(zero.len() == 1, "zero-list candidate was rejected");
    ensure!(
        zero[0].examples.is_empty() && zero[0].patterns.is_empty(),
        "empty examples/patterns were not accepted: {:?}",
        zero[0]
    );
    ensure!(
        zero[0].summary == "第一行说明\n\n第二行说明；\n\n第三行补充。",
        "multiline summary did not preserve line breaks: {:?}",
        zero[0].summary
    );

    let missing = learning_skill_extract::extract(&lib, &sources, &cancel)?;
    ensure!(
        missing.len() == 1 && missing[0].examples.is_empty() && missing[0].patterns.is_empty(),
        "missing example/pattern fields were not treated as empty lists: {:?}",
        missing
    );

    let bounded = learning_skill_extract::extract(&lib, &sources, &cancel)?;
    ensure!(bounded.len() == 1, "bounded candidate missing");
    let bounded = &bounded[0];
    ensure!(
        bounded.examples.len() == learning_skill_extract::MAX_EXAMPLES
            && bounded.examples[0] == "Example one is short."
            && bounded.examples[1] == "Example two with café."
            && bounded.examples[2] == "Example three."
            && bounded.examples[4] == "Example five."
            && bounded
                .examples
                .iter()
                .all(|example| example.chars().count() <= learning_skill_extract::MAX_EXAMPLE_CHARS),
        "example safety bounds mismatch: {:?}",
        bounded.examples
    );
    ensure!(
        bounded.patterns.len() == learning_skill_extract::MAX_PATTERNS
            && bounded.patterns[0] == "pattern-1"
            && bounded.patterns[7] == "pattern-8",
        "pattern safety bounds mismatch: {:?}",
        bounded.patterns
    );
    ensure!(
        bounded.summary.chars().count() <= learning_skill_extract::MAX_SUMMARY_CHARS
            && bounded.summary.contains('\n'),
        "long summary was not bounded while preserving newline: {:?}",
        bounded.summary
    );

    let budgeted = learning_skill_extract::extract(&lib, &sources, &cancel)?;
    ensure!(budgeted.len() == 1, "budget candidate missing");
    ensure!(
        learning_skill_extract::skill_content_chars(&budgeted[0])
            <= learning_skill_extract::MAX_SKILL_CHARS,
        "total Skill content exceeded safety budget: {}",
        learning_skill_extract::skill_content_chars(&budgeted[0])
    );

    ensure!(
        learning_skill_extract::extract(&lib, &sources, &cancel).is_err(),
        "overlong title was accepted"
    );

    // append() boundary: multiline summary, max examples/patterns and deduped sources.
    let mut target = Skill {
        id: "append-target".into(),
        title: "append target".into(),
        summary: "第一行说明\n\n第二行说明。".into(),
        examples: (0..learning_skill_extract::MAX_EXAMPLES - 1)
            .map(|index| format!("existing example {index}"))
            .collect(),
        patterns: (0..learning_skill_extract::MAX_PATTERNS - 1)
            .map(|index| format!("existing pattern {index}"))
            .collect(),
        sources: vec!["keep source".into(), "dup source".into()],
        enabled: false,
        ..Default::default()
    };
    let mut draft = Skill {
        id: String::new(),
        title: "draft title ignored".into(),
        summary: "第二行说明。\n\n\n新增第三行说明。".into(),
        examples: vec![
            "new example 0".into(),
            "new example 1".into(),
            "new example 2".into(),
        ],
        patterns: vec![
            "new pattern 0".into(),
            "new pattern 1".into(),
            "new pattern 2".into(),
        ],
        sources: vec!["dup source".into(), "new source".into()],
        enabled: true,
        ..Default::default()
    };
    let merged = learning_skill_extract::append(&target, &draft)?;
    ensure!(
        merged.title == target.title
            && !merged.enabled
            && merged.summary == "第一行说明\n\n第二行说明。\n新增第三行说明。"
            && merged.examples.len() == learning_skill_extract::MAX_EXAMPLES
            && merged.examples[learning_skill_extract::MAX_EXAMPLES - 1] == "new example 0"
            && merged.patterns.len() == learning_skill_extract::MAX_PATTERNS
            && merged.patterns[learning_skill_extract::MAX_PATTERNS - 1] == "new pattern 0"
            && merged.sources == ["keep source", "dup source", "new source"],
        "append boundary mismatch: {:?}",
        merged
    );
    target.enabled = true;
    draft.summary = "第二行说明。".into();
    let unchanged = learning_skill_extract::append(&target, &draft)?;
    ensure!(
        unchanged.summary.starts_with("第一行说明\n\n第二行说明。"),
        "append lost multiline structure: {:?}",
        unchanged.summary
    );
    results.push(json!({
        "workflow": "Skill 迭代：放宽后的解析与 append 边界（0–5 例句、0–8 写法、多行用法、安全上限）",
        "passed": true
    }));

    // 2. Exemplar persistence, cap, stale cleanup and self exclusion.
    let mut book = SkillBook::load(&lib.root)?;
    let mut exemplar_ids = Vec::new();
    for (title, summary, pattern) in [
        (
            "EXEMPLAR-ALPHA-TITLE",
            "EXEMPLAR-STYLE-SUMMARY",
            "EXEMPLAR-PATTERN-ONE",
        ),
        ("EXEMPLAR-BETA-TITLE", "Beta summary", "beta pattern"),
        ("EXEMPLAR-GAMMA-TITLE", "Gamma summary", "gamma pattern"),
        ("EXEMPLAR-DELTA-TITLE", "Delta summary", "delta pattern"),
    ] {
        let before = book.skills().len();
        book = book.upsert(&lib.root, &skill("", title, summary, pattern))?;
        ensure!(
            book.skills().len() == before + 1,
            "exemplar fixture skill was not appended"
        );
        exemplar_ids.push(
            book.skills()
                .last()
                .map(|skill| skill.id.clone())
                .context("exemplar fixture missing id")?,
        );
    }
    let (id_a, id_b, id_c, id_d) = (
        exemplar_ids[0].clone(),
        exemplar_ids[1].clone(),
        exemplar_ids[2].clone(),
        exemplar_ids[3].clone(),
    );
    ensure!(
        learning_skill_extract::load_exemplar_ids(&lib).is_empty(),
        "new library unexpectedly has exemplars"
    );
    ensure!(
        learning_skill_extract::toggle_exemplar(&lib, &id_a, book.skills())?,
        "adding first exemplar failed"
    );
    ensure!(
        learning_skill_extract::toggle_exemplar(&lib, &id_b, book.skills())?,
        "adding second exemplar failed"
    );
    ensure!(
        learning_skill_extract::toggle_exemplar(&lib, &id_c, book.skills())?,
        "adding third exemplar failed"
    );
    ensure!(
        learning_skill_extract::load_exemplar_ids(&lib)
            == [id_a.clone(), id_b.clone(), id_c.clone()],
        "exemplar order did not persist"
    );
    let fourth = learning_skill_extract::toggle_exemplar(&lib, &id_d, book.skills());
    ensure!(
        fourth.as_ref().is_err_and(
            |error| format!("{error:#}").contains("最多设置 3 条风格范例，请先取消一条")
        ) && learning_skill_extract::load_exemplar_ids(&lib)
            == [id_a.clone(), id_b.clone(), id_c.clone()],
        "fourth exemplar was not rejected with a friendly error: {fourth:?}"
    );
    ensure!(
        !learning_skill_extract::toggle_exemplar(&lib, &id_b, book.skills())?,
        "toggling an existing exemplar did not remove it"
    );
    ensure!(
        learning_skill_extract::toggle_exemplar(&lib, &id_d, book.skills())?,
        "adding after removal failed"
    );
    ensure!(
        learning_skill_extract::load_exemplar_ids(&lib)
            == [id_a.clone(), id_c.clone(), id_d.clone()],
        "exemplar IDs mismatch after remove/add"
    );
    book = book.delete(&lib.root, &id_d)?;
    ensure!(
        learning_skill_extract::toggle_exemplar(&lib, &id_b, book.skills())?,
        "toggle after deleting a skill failed"
    );
    let cleaned = learning_skill_extract::load_exemplar_ids(&lib);
    ensure!(
        cleaned == [id_a.clone(), id_c.clone(), id_b.clone()]
            && !cleaned.iter().any(|id| id == &id_d),
        "stale deleted exemplar ID was not cleaned: {cleaned:?}"
    );
    // Keep just A and C for the request-injection checks.
    learning_skill_extract::save_exemplar_ids(&lib, &[id_a.clone(), id_c.clone()])?;
    let reopened = Library::open(lib.root.clone())?;
    ensure!(
        learning_skill_extract::load_exemplar_ids(&reopened) == [id_a.clone(), id_c.clone()],
        "exemplar persistence failed after reopen"
    );
    let collected = learning_skill_extract::collect_exemplars(&lib, book.skills(), None);
    ensure!(
        collected
            .iter()
            .map(|skill| skill.id.as_str())
            .collect::<Vec<_>>()
            == [id_a.as_str(), id_c.as_str()],
        "collect_exemplars order/content mismatch: {:?}",
        collected.iter().map(|skill| &skill.id).collect::<Vec<_>>()
    );
    let excluding = learning_skill_extract::collect_exemplars(&lib, book.skills(), Some(&id_a));
    ensure!(
        excluding
            .iter()
            .map(|skill| skill.id.as_str())
            .collect::<Vec<_>>()
            == [id_c.as_str()],
        "collect_exemplars did not exclude requested id"
    );
    results.push(json!({
        "workflow": "Skill 迭代：风格范例持久化、3 条上限、删除清理与排除自身",
        "passed": true
    }));

    // 3. Feedback promotion to constraints: dedupe, persistence and length guard.
    learning_skill_extract::save_constraints(&lib, "BASE-RULE-MARKER：保持精炼。")?;
    let promoted = learning_skill_extract::append_feedback_to_constraints(&lib, "  例句带中文  ")?;
    ensure!(
        promoted == "BASE-RULE-MARKER：保持精炼。\n- 例句带中文",
        "feedback promotion text mismatch: {promoted:?}"
    );
    ensure!(
        lib.setting(learning_skill_extract::CONSTRAINTS_SETTING_KEY)? == promoted,
        "promoted constraints were not persisted"
    );
    let duplicate = learning_skill_extract::append_feedback_to_constraints(&lib, "例句带中文")?;
    ensure!(
        duplicate == promoted
            && duplicate
                .lines()
                .filter(|line| *line == "- 例句带中文")
                .count()
                == 1,
        "feedback promotion duplicated an existing rule: {duplicate:?}"
    );
    let overlong_feedback = "长".repeat(learning_skill_extract::MAX_CONSTRAINTS_CHARS);
    ensure!(
        learning_skill_extract::append_feedback_to_constraints(&lib, &overlong_feedback).is_err()
            && learning_skill_extract::load_constraints(&lib) == promoted,
        "overlong feedback promotion was accepted or corrupted stored rules"
    );
    results.push(json!({
        "workflow": "Skill 迭代：修改意见沉淀进默认规则（去重、持久化、超长拦截）",
        "passed": true
    }));

    // 4. Real loopback HTTP contracts for extract / rewrite / optimize.
    learning_skill_extract::save_constraints(
        &lib,
        "CUSTOM-ITERATION-CONSTRAINT-MARKER：优先补充固定搭配。",
    )?;
    let extracted = learning_skill_extract::extract(&lib, &sources, &cancel)?;
    ensure!(
        extracted.len() == 1 && extracted[0].title == "iteration extracted",
        "extract contract response mismatch: {extracted:?}"
    );
    let requests = mock.seen();
    let extract_request = requests
        .get(5)
        .context("extract request missing from mock server")?;
    let extract_system = system_text(extract_request);
    ensure!(
        extract_system.contains("CUSTOM-ITERATION-CONSTRAINT-MARKER")
            && extract_system.contains("EXEMPLAR-ALPHA-TITLE")
            && extract_system.contains("EXEMPLAR-STYLE-SUMMARY")
            && extract_system.contains("EXEMPLAR-PATTERN-ONE")
            && extract_system.contains("模仿范例的颗粒度")
            && extract_system.contains("不得照抄范例本身"),
        "extract request missing custom rules or few-shot exemplars: {extract_system}"
    );

    let draft = Skill {
        id: "draft-iteration-id".into(),
        title: "DRAFT-ORIGINAL-TITLE".into(),
        summary: "DRAFT-ORIGINAL-SUMMARY".into(),
        examples: vec!["DRAFT-ORIGINAL-EXAMPLE".into()],
        patterns: vec!["draft pattern".into()],
        sources: vec!["Iteration note".into()],
        enabled: true,
        ..Default::default()
    };
    let target_existing = Skill {
        id: "target-existing-id".into(),
        title: "TARGET-SKILL-TITLE".into(),
        summary: "TARGET-EXISTING-SUMMARY".into(),
        examples: vec!["TARGET-EXAMPLE".into()],
        patterns: vec!["target pattern".into()],
        sources: vec!["Target source".into()],
        enabled: true,
        ..Default::default()
    };
    let rewrite_exemplars = learning_skill_extract::collect_exemplars(&lib, book.skills(), None);
    let rewritten = learning_skill_extract::rewrite_draft(
        &lib,
        &draft,
        Some(&target_existing),
        &sources,
        "例句带中文，并补上动词变形",
        &rewrite_exemplars,
        &cancel,
    )?;
    ensure!(
        rewritten.title == "REWRITTEN-TITLE"
            && rewritten.summary == "REWRITTEN-SUMMARY"
            && rewritten.examples == ["改写例句 1"]
            && rewritten.patterns == ["rewritten pattern"]
            && rewritten.sources == ["Iteration note"]
            && rewritten.id == draft.id
            && rewritten.enabled == draft.enabled,
        "rewrite_draft response mismatch: {rewritten:?}"
    );
    let requests = mock.seen();
    let rewrite_request = requests
        .get(6)
        .context("rewrite request missing from mock server")?;
    let rewrite_system = system_text(rewrite_request);
    let rewrite_user = user_text(rewrite_request);
    ensure!(
        rewrite_system.contains("CUSTOM-ITERATION-CONSTRAINT-MARKER")
            && rewrite_system.contains("EXEMPLAR-ALPHA-TITLE")
            && rewrite_user.contains("DRAFT-ORIGINAL-TITLE")
            && rewrite_user.contains("DRAFT-ORIGINAL-SUMMARY")
            && rewrite_user.contains("TARGET-SKILL-TITLE")
            && rewrite_user.contains("TARGET-EXISTING-SUMMARY")
            && !rewrite_user.contains("Target source")
            && rewrite_user.contains("target_skill")
            && rewrite_user.contains("例句带中文，并补上动词变形")
            && rewrite_user.contains("Our reference desk helps students find books"),
        "rewrite request missing draft/feedback/target/exemplar content: system={rewrite_system} user={rewrite_user}"
    );

    let optimize_skill = Skill {
        id: "optimize-skill-id".into(),
        title: "OLD-SKILL-TITLE".into(),
        summary: "OLD-SKILL-SUMMARY".into(),
        examples: vec!["OLD-EXAMPLE".into()],
        patterns: vec!["old pattern".into()],
        sources: vec!["Source A".into(), "Source B".into(), "Source A".into()],
        enabled: false,
        ..Default::default()
    };
    let optimize_exemplars = vec![
        optimize_skill.clone(),
        skill(
            "optimize-exemplar-other",
            "ITERATION-EXEMPLAR-STYLE",
            "ITERATION-EXEMPLAR-SUMMARY",
            "ITERATION-EXEMPLAR-PATTERN",
        ),
    ];
    let samples = (1..=7)
        .map(|index| format!("SAMPLE-OCC-{index}"))
        .collect::<Vec<_>>();
    let optimized = learning_skill_extract::optimize_skill(
        &lib,
        &optimize_skill,
        &samples,
        &optimize_exemplars,
        &cancel,
    )?;
    ensure!(
        optimized.id == "optimize-skill-id"
            && !optimized.enabled
            && optimized.sources == ["Source A", "Source B"]
            && optimized.title == "OPTIMIZED-TITLE"
            && optimized.summary == "OPTIMIZED-SUMMARY"
            && optimized.examples == ["优化例句 1", "优化例句 2"]
            && optimized.patterns == ["optimized pattern"],
        "optimize_skill response/source preservation mismatch: {optimized:?}"
    );
    let requests = mock.seen();
    let optimize_request = requests
        .get(7)
        .context("optimize request missing from mock server")?;
    let optimize_system = system_text(optimize_request);
    let optimize_user = user_text(optimize_request);
    ensure!(
        optimize_system.contains("CUSTOM-ITERATION-CONSTRAINT-MARKER")
            && optimize_system.contains("ITERATION-EXEMPLAR-STYLE")
            && optimize_system.contains("ITERATION-EXEMPLAR-SUMMARY")
            && !optimize_system.contains("OLD-SKILL-TITLE"),
        "optimize request did not inject other exemplars or leaked self exemplar: {optimize_system}"
    );
    ensure!(
        optimize_user.contains("OLD-SKILL-TITLE")
            && optimize_user.contains("OLD-SKILL-SUMMARY")
            && optimize_user.contains("SAMPLE-OCC-1")
            && optimize_user.contains("SAMPLE-OCC-5")
            && !optimize_user.contains("SAMPLE-OCC-6")
            && !optimize_user.contains("SAMPLE-OCC-7"),
        "optimize request missing old skill or bounded local samples: {optimize_user}"
    );

    ensure!(
        learning_skill_extract::is_custom_constraints(&lib),
        "custom constraints flag should be true after save_constraints"
    );
    let directed = learning_skill_extract::optimize_skill_with_feedback(
        &lib,
        &optimize_skill,
        &samples,
        &optimize_exemplars,
        Some("不要把单个 extend 写进 patterns"),
        &cancel,
    )?;
    ensure!(
        directed.id == "optimize-skill-id"
            && directed.title == "DIRECTED-OPTIMIZED-TITLE"
            && directed.patterns == ["expand on"],
        "optimize_skill_with_feedback mismatch: {directed:?}"
    );
    let requests = mock.seen();
    let directed_request = requests
        .get(8)
        .context("directed optimize request missing from mock server")?;
    let directed_user = user_text(directed_request);
    ensure!(
        directed_user.contains("user_feedback")
            && directed_user.contains("不要把单个 extend 写进 patterns"),
        "directed optimize request did not include user_feedback: {directed_user}"
    );
    ensure!(
        learning_skill_extract::optimize_skill_with_feedback(
            &lib,
            &optimize_skill,
            &samples,
            &optimize_exemplars,
            Some(&"长".repeat(301)),
            &cancel,
        )
        .is_err(),
        "overlong optimize feedback should be rejected"
    );

    let requests = mock.finish()?;
    ensure!(
        requests.len() == 9
            && message_text(&requests[5]).contains("Our reference desk helps students find books"),
        "unexpected mock request count/content: {}",
        requests.len()
    );
    results.push(json!({
        "workflow": "Skill 迭代：回环 mock HTTP 校验 extract / rewrite_draft / optimize_skill 请求体与结果",
        "passed": true,
        "requests": requests.len()
    }));
    Ok(())
}
