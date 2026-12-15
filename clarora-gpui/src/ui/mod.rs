//! Page-level UI modules extracted from the root page router.

mod flashcard;
mod media_study_panel;
mod ocr;
pub(crate) mod video_page;

/// Clamp a chip label so one long saved name cannot push a 340px settings
/// column past its width. CJK characters count as two columns.
pub(crate) fn chip_label(text: &str) -> String {
    const MAX_UNITS: usize = 36;
    let mut units = 0;
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        let width = if ch.is_ascii() { 1 } else { 2 };
        if units + width > MAX_UNITS {
            break;
        }
        units += width;
        end = index + ch.len_utf8();
    }
    if end < text.len() {
        format!("{}…", &text[..end])
    } else {
        text.to_string()
    }
}
