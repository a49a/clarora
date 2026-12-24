//! Actual AppView + libmpv + isolated SQLite/SRT; not physical keyboard input.
use super::fixtures;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
pub fn run(root: &Path, results: &mut Vec<Value>) -> Result<()> {
    let workflow = "音频EOF原生按钮复播/逐句循环/定位与切页保留（助手选区为可选检查）";
    if !fixtures::require_macos_gui(workflow, results) {
        return Ok(());
    }
    let assistant = std::env::var("CLARORA_ASSISTANT_SELECTION_CHECK").as_deref() == Ok("1");
    let fixture_dir = root.join(format!("dictionary-fixture-{}", clarora_gpui::data::id()));
    crate::dictionary::write_fixture_directory(&fixture_dir)?;
    let fixture_dir = fixture_dir.to_string_lossy().into_owned();
    let run = fixtures::run_native_probe(
        root,
        "native-audio-repeat",
        "--audio-repeat-check",
        "audio-repeat-report.json",
        Duration::from_secs(180),
        move |command, _, _| {
            if assistant {
                command.env("CLARORA_ASSISTANT_SELECTION_CHECK", "1");
            }
            command.env("CLARORA_DICTIONARY_FIXTURE_DIR", &fixture_dir);
            Ok(())
        },
    )?;
    let (status, report_path, report) = (run.status, run.report_path, run.report);
    let cases = report["cases"]
        .as_array()
        .context("missing audio repeat cases")?;
    let base_cases = [
        "native audio play button starts ordinary playback",
        "native audio pause button preserves a nonzero position",
        "native audio play resumes before EOF without rewinding",
        "ordinary audio reaches natural EOF before replay click",
        "native audio play at EOF rejects mismatched material",
        "audio play at EOF rejects an empty material context",
        "audio EOF invalid-context checks restore original subtitle fixture",
        "native audio play button rewinds and resumes after natural EOF",
        "ordinary audio reaches natural EOF again after replay",
        "native audio play button replays a second natural EOF",
        "close waiting sentence card and reclaim subtitle space",
        "existing current sentence action reopens the card",
        "close active sentence card without moving playback",
        "restore sentence card after closing an active cue",
        "audio current card native double click selects a word without punctuation",
        "audio current card double clicked word floating copy writes exact OS clipboard text",
        "audio transcript native double click selects a word without punctuation",
        "audio transcript double clicked word keyboard copy writes exact OS clipboard text",
        "audio ordinary subtitle single click still seeks after double-click copy",
        "audio current card drag selects words without seeking or leaving triple repeat",
        "audio selection floating copy button writes exact OS clipboard text",
        "audio current card ask AI attaches selected words and full context without sending",
        "audio switch shortcut respects input focus",
        "next audio shortcut selects adjacent learning audio",
        "previous audio shortcut returns to adjacent learning audio",
        "first audio shortcut stops without wrapping",
        "last audio shortcut stops without wrapping",
        "audio transcript selects across cues Chinese and emoji exactly",
        "audio subtitle native keyboard copy preserves bilingual cross-cue selection",
        "audio transcript ask AI preserves exact multilingual selection",
        "audio blind mode clears selection and offers no hidden subtitle quote",
        "audio subtitle single click still seeks and retains triple repeat",
        "visible audio copy full button copies complete bilingual transcript without changing playback",
        "audio copy full follows the newly selected audio",
        "stale audio full copy action cannot copy old material",
        "blind listening hides and blocks full audio copy",
        "audio selection floating bar dictionary opens local dictionary lookup",
        "audio selection dictionary remove and settings import restore local dictionary",
        "audio selection floating bar copies selected text",
        "audio selection floating bar asks AI with selected words and full context",
        "audio selection floating bar opens annotation editor for selected words",
        "audio subtitle floating bar clip sets A-B from the selected words",
        "audio selection clip seeks to the selected start and preserves pause",
        "audio current card floating bar clip updates an active clip range",
        "audio bottom clip toggle still exits the floating bar clip range",
        "variable-height audio subtitles stay centered during normal playback and gaps",
        "manual audio subtitle scroll recenters on next active cue",
        "audio transcript selection play clears selection and restores centering",
        "audio current sentence selection play clears card lock and keeps centering",
        "toggling audio follow off scroll and on recenters and clears selection",
        "escape clearing audio subtitle selection recenters current cue",
    ];
    let assistant_cases = [
        "mouse selection and backspace edit assistant question",
        "mouse selection deletes Chinese and emoji without splitting characters",
        "mouse selection across wrapped multilingual text deletes correctly",
        "mouse selection and forward delete edit assistant question",
        "mouse selection in assistant reply can be quoted",
        "select all and delete multiline multilingual question",
        "ordinary backspace removes a complete emoji",
        "uncovered subtitle selection still offers an AI quote",
        "subtitle drag into assistant finishes with an AI quote",
        "background editor drag into assistant finishes selection",
        "narrow assistant mouse selection and backspace",
        "double click selects the entire multilingual assistant question",
        "single click still places the assistant question caret",
        "typing replaces the entire double-click selection",
        "right-click copies selected assistant reply text",
        "right-click copies selected assistant reply text in conversation mode",
        "right-click copies the full assistant reply in conversation mode",
        "right-click copy menu keeps selected-text copy disabled without selection",
        "table drag selection copies two rows across cells",
    ];
    let minimum_cases = if assistant { 80 } else { 67 };
    ensure!(
        status.success()
            && report["passed"] == true
            && cases.len() >= minimum_cases
            && base_cases
                .iter()
                .all(|name| cases.iter().any(|case| case["case"] == *name))
            && (!assistant
                || assistant_cases
                    .iter()
                    .all(|name| cases.iter().any(|case| case["case"] == *name))),
        "audio repeat failed: {}",
        report_path.display()
    );
    results.push(json!({"workflow":workflow,"passed":true,"report":report_path}));
    Ok(())
}
