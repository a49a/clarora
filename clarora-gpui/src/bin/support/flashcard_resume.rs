//! Flashcard resume: SQLite scope persistence plus real hidden AppView flows.
// Failure scenarios specified before implementing the feature:
// - A saved position cannot be read back or survives only for one scope.
// - `due` and `browse`, or different categories, overwrite each other.
// - Corrupt JSON crashes or discards every otherwise valid entry.
// - A removed saved card jumps to the first card instead of its old slot.
// - Cold start, page returns, filter/mode switches, grading, suspension,
//   discover browsing or a newly located sentence card lose the place.
use anyhow::{Context, Result, ensure};
use clarora_gpui::{
    data::{self, Library},
    flashcard_resume::{self, Position},
};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

fn position(kind: &str, id: &str, index: usize) -> Position {
    Position {
        kind: kind.into(),
        id: id.into(),
        index,
    }
}

fn persistence(root: &Path, checks: &mut Vec<Value>) -> Result<()> {
    let lib = Library::open(root.join("library"))?;
    for n in 1..=4 {
        lib.put(
            "sentence_cards",
            json!({
                "id": format!("persist-{n}"),
                "text": format!("Persisted sentence {n}."),
                "translation": format!("持久化句子 {n}。"),
                "notes": "",
                "created_at": format!("2026-01-01T00:00:0{n}Z")
            }),
        )?;
    }
    for n in 1..=3 {
        lib.put(
            "words",
            json!({
                "word": format!("persist-word-{n}"),
                "meaning": format!("持久化单词 {n}"),
                "source": "e2e",
                "created_at": format!("2026-01-02T00:00:0{n}Z")
            }),
        )?;
    }
    let sentences = lib.cards_for_kind(false, "sentence")?;
    ensure!(
        sentences.len() == 4
            && sentences
                .iter()
                .enumerate()
                .all(|(index, card)| card.id == format!("persist-{}", index + 1)),
        "句子卡夹具顺序不稳定"
    );
    flashcard_resume::save(&lib, false, "sentence", &sentences[2], 2)?;
    ensure!(
        flashcard_resume::load(&lib, false, "sentence")
            == Some(Position {
                kind: "sentence".into(),
                id: "persist-3".into(),
                index: 2
            }),
        "保存的位置无法按作用域读回"
    );
    ensure!(
        flashcard_resume::load(&lib, true, "sentence").is_none()
            && flashcard_resume::load(&lib, false, "word").is_none(),
        "未访问的作用域出现了位置记录"
    );
    checks.push(json!({"case":"saved browsing position round-trips and other scopes stay empty","passed":true}));

    let words = lib.cards_for_kind(false, "word")?;
    flashcard_resume::save(&lib, false, "word", &words[1], 1)?;
    let due_cards = lib.cards_for_kind(true, "sentence")?;
    flashcard_resume::save(&lib, true, "sentence", &due_cards[0], 0)?;
    ensure!(
        flashcard_resume::load(&lib, false, "sentence")
            .is_some_and(|position| position.id == "persist-3" && position.index == 2)
            && flashcard_resume::load(&lib, false, "word")
                .is_some_and(|position| position.index == 1)
            && flashcard_resume::load(&lib, true, "sentence")
                .is_some_and(|position| position.id == due_cards[0].id),
        "不同复习模式或分类的位置互相覆盖"
    );
    let raw: Value = serde_json::from_str(&lib.setting(flashcard_resume::SETTING)?)?;
    ensure!(
        ["browse:sentence", "browse:word", "due:sentence"]
            .iter()
            .all(|key| raw.get(key).is_some())
            && raw.as_object().is_some_and(|map| map.len() == 3),
        "作用域键格式或持久化结构不符合约定"
    );
    checks.push(
        json!({"case":"due/browse and each category keep independent position keys","passed":true}),
    );

    lib.set_setting(flashcard_resume::SETTING, "{ definitely not json")?;
    ensure!(
        flashcard_resume::load(&lib, false, "sentence").is_none(),
        "损坏 JSON 仍然返回了位置"
    );
    checks.push(json!({"case":"fully corrupt JSON is ignored","passed":true}));

    lib.set_setting(
        flashcard_resume::SETTING,
        &json!({
            flashcard_resume::scope_key(false, "sentence"): {"kind":"sentence","id":"persist-3","index":2},
            flashcard_resume::scope_key(false, "word"): {"kind":"word"},
            "unrelated": 7
        })
        .to_string(),
    )?;
    ensure!(
        flashcard_resume::load(&lib, false, "sentence")
            == Some(Position {
                kind: "sentence".into(),
                id: "persist-3".into(),
                index: 2
            })
            && flashcard_resume::load(&lib, false, "word").is_none(),
        "部分损坏的记录污染了有效作用域"
    );
    checks.push(json!({"case":"one corrupt entry does not discard valid scopes","passed":true}));

    ensure!(
        flashcard_resume::resolve_index(&sentences, &position("sentence", "persist-2", 3)) == 1,
        "精确匹配应优先于记录的索引"
    );
    ensure!(
        flashcard_resume::resolve_index(&sentences, &position("sentence", "removed", 1)) == 1,
        "已移除卡片应回退到保存的进度槽"
    );
    ensure!(
        flashcard_resume::resolve_index(&sentences, &position("sentence", "removed", 99))
            == sentences.len() - 1,
        "越界索引应夹取到最后一张"
    );
    ensure!(
        flashcard_resume::resolve_index(&[], &position("sentence", "removed", 5)) == 0,
        "空队列应回到 0"
    );
    checks.push(
        json!({"case":"removed cards keep their progress slot and clamp safely","passed":true}),
    );
    Ok(())
}

pub fn run(output: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "闪卡复习位置：范围持久化 + 真实AppView冷启动/切页/模式/评分恢复";
    let root = output.join(format!("flashcard-resume-{}", data::id()));
    fs::create_dir_all(&root)?;
    let mut checks = vec![];
    persistence(&root, &mut checks)?;

    let mut native = Value::Null;
    let native_available = super::fixtures::gui_available();
    if native_available {
        let run = super::fixtures::run_native_probe(
            &root,
            "native-flashcard-resume",
            "--flashcard-resume-check",
            "flashcard-resume-report.json",
            Duration::from_secs(100),
            |command, _, out| {
                command.arg("--data-dir").arg(out.join("library"));
                Ok(())
            },
        )?;
        ensure!(
            run.status.success()
                && run.report["passed"] == true
                && run.report["cases"]
                    .as_array()
                    .is_some_and(|cases| cases.len() >= 15),
            "闪卡恢复原生验收失败：{}",
            run.report_path.display()
        );
        native = json!({
            "report":run.report_path,
            "cases":run.report["cases"],
            "seconds":run.elapsed.as_secs_f64()
        });
    }

    let report = root.join("flashcard-resume-e2e.json");
    fs::write(
        &report,
        serde_json::to_vec_pretty(&json!({
            "passed":true,
            "persistence":checks,
            "native":native,
            "native_skipped":!native_available,
            "isolated_library":true,
            "full_suite_run":false
        }))?,
    )
    .context("写入闪卡恢复报告失败")?;
    results.push(json!({
        "workflow":workflow,
        "passed":true,
        "skipped_native":!native_available,
        "checks":checks.len(),
        "report":report
    }));
    Ok(())
}
