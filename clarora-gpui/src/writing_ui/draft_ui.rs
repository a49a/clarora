//! Shared draft editor primitives for both Writing Practice and Speaking Drafts.
use super::*;

/// Shared debounce delay before auto-saving draft edits to SQLite.
pub(crate) const DRAFT_AUTOSAVE_DELAY: Duration = Duration::from_millis(650);

/// Deterministic prefill payload used when upgrading a draft selection or AI
/// review revision into a reusable Learning Skill without requiring an LLM call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SkillPrefill {
    pub title: String,
    pub summary: String,
    pub examples: Vec<String>,
    pub patterns: Vec<String>,
    pub source: String,
}

fn truncate_chars(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}

/// Build a local-first Skill prefill from text selected inside a writing or
/// speaking draft.
pub(crate) fn skill_prefill_from_selection(selected: &str, source: String) -> SkillPrefill {
    let clean = selected.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = truncate_chars(&clean, 48);
    let pattern = truncate_chars(&clean, 48);
    let patterns = if !pattern.is_empty() && clean.chars().count() <= 48 {
        vec![pattern]
    } else {
        Vec::new()
    };
    let examples = if !clean.is_empty() {
        vec![truncate_chars(&clean, 180)]
    } else {
        Vec::new()
    };
    SkillPrefill {
        title,
        summary: String::new(),
        examples,
        patterns,
        source,
    }
}

/// Build a Skill prefill from one structured line-edit revision (`original -> replacement`).
pub(crate) fn skill_prefill_from_revision(
    edit: &writing::Revision,
    source: String,
) -> SkillPrefill {
    let target = if edit.replacement.trim().is_empty() {
        edit.original.trim()
    } else {
        edit.replacement.trim()
    };
    let clean_target = target.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = truncate_chars(&clean_target, 48);
    let patterns = if !clean_target.is_empty() && clean_target.chars().count() <= 48 {
        vec![clean_target.clone()]
    } else {
        Vec::new()
    };
    let mut summary = edit.reason.trim().to_owned();
    if !edit.original.trim().is_empty() && !edit.replacement.trim().is_empty() {
        let diff_line = format!("{} → {}", edit.original.trim(), edit.replacement.trim());
        if summary.is_empty() {
            summary = diff_line;
        } else {
            summary = format!("{summary}\n{diff_line}");
        }
    }
    let examples = if !clean_target.is_empty() {
        vec![truncate_chars(&clean_target, 180)]
    } else {
        Vec::new()
    };
    SkillPrefill {
        title,
        summary: truncate_chars(&summary, 500),
        examples,
        patterns,
        source,
    }
}

/// Build a Skill prefill from a whole AI review card.
pub(crate) fn skill_prefill_from_review(review: &Review, source: String) -> SkillPrefill {
    if let Some(first) = review.edits.as_deref().and_then(|edits| edits.first()) {
        return skill_prefill_from_revision(first, source);
    }
    let first_line = review
        .feedback
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("表达积累")
        .trim_start_matches('#')
        .trim();
    SkillPrefill {
        title: truncate_chars(first_line, 48),
        summary: truncate_chars(&review.feedback, 500),
        examples: review
            .answer
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| vec![truncate_chars(line, 180)])
            .unwrap_or_default(),
        patterns: Vec::new(),
        source,
    }
}

/// Shared word-count & target progress label used by both writing and speaking drafts.
pub(crate) fn word_status_text(words: usize, target: Option<usize>) -> String {
    match target {
        Some(minimum) if words < minimum => {
            format!("{words} / {minimum} 词 · 还差 {} 词", minimum - words)
        }
        Some(minimum) => format!("{words} / {minimum} 词 · 已达标"),
        None => format!("{words} 词"),
    }
}

/// Shared word-count pill; highlights with primary accent once the target is met.
pub(crate) fn word_status_badge(
    id: impl Into<SharedString>,
    words: usize,
    target: Option<usize>,
    cx: &App,
) -> Stateful<Div> {
    let met = target.is_some_and(|minimum| words >= minimum);
    div()
        .id(id.into())
        .rounded_md()
        .px_2()
        .py_0p5()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .bg(if met {
            cx.theme().primary.opacity(0.14)
        } else {
            cx.theme().accent
        })
        .text_color(if met {
            cx.theme().primary
        } else {
            cx.theme().foreground
        })
        .child(word_status_text(words, target))
}

/// Shared character-count indicator that turns red past the limit.
pub(crate) fn char_count_text(label: &str, chars: usize, limit: usize, cx: &App) -> Div {
    let text = if label.is_empty() {
        format!("{chars} / {limit} 字符")
    } else {
        format!("{label} {chars} / {limit} 字符")
    };
    div()
        .flex_shrink_0()
        .text_xs()
        .text_color(if chars > limit {
            cx.theme().danger
        } else {
            cx.theme().muted_foreground
        })
        .child(text)
}

/// Shared auto-save status bar with a one-click error copy button on failure.
pub(crate) fn save_status_row<T: 'static>(
    status: String,
    failed: bool,
    dirty: bool,
    copy_id: &'static str,
    copy_error: Option<String>,
    cx: &Context<T>,
) -> Div {
    div()
        .flex_1()
        .min_w(px(140.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_xs()
                .text_color(if failed {
                    cx.theme().danger
                } else if dirty {
                    cx.theme().muted_foreground
                } else {
                    cx.theme().primary
                })
                .child(status),
        )
        .when_some(copy_error, |row, error| {
            row.child(
                Button::new(copy_id)
                    .small()
                    .outline()
                    .label("复制错误")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(error.clone()));
                    })),
            )
        })
}
