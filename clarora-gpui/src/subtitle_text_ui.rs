//! Native character hit-testing over existing subtitle word cells; all cells share one selection.
use super::*;
use clarora_gpui::subtitle_selection::{Document, Selection};
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Surface {
    Audio,
    Focus,
    Video,
    VideoCaption,
    Card,
}
#[derive(Clone)]
struct Fragment {
    surface: Surface,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    layout: TextLayout,
}
pub(super) struct State {
    pub focus: FocusHandle,
    audio: Arc<Document>,
    video: Arc<Document>,
    card: Arc<Document>,
    selection: Selection,
    pub block_click: bool,
    surface: Surface,
    press: Point<Pixels>,
    layouts: Vec<Fragment>,
    #[cfg(feature = "probes")]
    pub(super) probe_audio_copy: Option<Bounds<Pixels>>,
}
impl State {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            audio: Arc::new(Document::new(String::new(), &[])),
            video: Arc::new(Document::new(String::new(), &[])),
            card: Arc::new(Document::from_plain(String::new(), "")),
            selection: Default::default(),
            block_click: false,
            surface: Surface::Audio,
            press: Point::default(),
            layouts: vec![],
            #[cfg(feature = "probes")]
            probe_audio_copy: None,
        }
    }
    pub fn documents(&mut self, audio: Document, video: Document) {
        let changed_audio = *self.audio != audio;
        let changed_video = *self.video != video;
        if (changed_audio && matches!(self.surface, Surface::Audio | Surface::Focus))
            || (changed_video && matches!(self.surface, Surface::Video | Surface::VideoCaption))
        {
            self.clear();
        }
        if changed_audio {
            self.audio = Arc::new(audio);
        }
        if changed_video {
            self.video = Arc::new(video);
        }
    }
    pub fn card_document(&mut self, card: Document) {
        if *self.card != card {
            if self.surface == Surface::Card {
                self.clear();
            }
            self.card = Arc::new(card);
        }
    }
    pub fn card_word_ranges(&self) -> Vec<Range<usize>> {
        self.card
            .cues
            .first()
            .map(|cue| cue.words.clone())
            .unwrap_or_default()
    }
    pub(super) fn card_selection(&self) -> Option<String> {
        if self.surface != Surface::Card || !self.selection.has_selection() {
            return None;
        }
        let quote = self.selection.text().trim().to_string();
        (!quote.is_empty()).then_some(quote)
    }
    /// Extract the sentence around the current subtitle/card selection.
    pub(super) fn selection_sentence(&self) -> Option<String> {
        if !self.selection.has_selection() {
            return None;
        }
        let document = self.doc(self.surface);
        let range = self.selection.range();
        match self.surface {
            Surface::Card => {
                clarora_gpui::assistant::extract_enclosing_sentence(&document.text, range)
            }
            Surface::Audio | Surface::Focus | Surface::Video | Surface::VideoCaption => {
                self.subtitle_selection_sentence(&document, range)
            }
        }
    }
    fn subtitle_selection_sentence(
        &self,
        document: &Document,
        range: Range<usize>,
    ) -> Option<String> {
        let overlaps = |cue: &clarora_gpui::subtitle_selection::CueText| {
            let start = cue.original.start.min(cue.translation.start);
            let end = cue.original.end.max(cue.translation.end);
            start < end && range.start < end && range.end > start
        };
        let first = document.cues.iter().position(overlaps)?;
        let last = document.cues.iter().rposition(overlaps)?;
        let use_original = document.cues[first..=last].iter().any(|cue| {
            let start = range.start.max(cue.original.start);
            let end = range.end.min(cue.original.end);
            start < end
        });
        let window_start = first.saturating_sub(2);
        let window_end = (last + 2).min(document.cues.len().saturating_sub(1));
        let mut window = String::new();
        let mut selected_start: Option<usize> = None;
        let mut selected_end = 0usize;
        for (index, cue) in document
            .cues
            .iter()
            .enumerate()
            .skip(window_start)
            .take(window_end.saturating_sub(window_start) + 1)
        {
            let track = if use_original {
                &cue.original
            } else {
                &cue.translation
            };
            let Some(piece) = document.text.get(track.clone()) else {
                continue;
            };
            if piece.is_empty() {
                continue;
            }
            let base = if window.is_empty() {
                0
            } else {
                window.push(' ');
                window.len()
            };
            window.push_str(piece);
            if index >= first && index <= last {
                let start = range.start.max(track.start);
                let end = range.end.min(track.end);
                if start < end {
                    let local_start = base + (start - track.start);
                    let local_end = base + (end - track.start);
                    selected_start =
                        Some(selected_start.map_or(local_start, |value| value.min(local_start)));
                    selected_end = selected_end.max(local_end);
                }
            }
        }
        let start = selected_start?;
        if start >= selected_end || window.get(start..selected_end).is_none() {
            return None;
        }
        clarora_gpui::assistant::extract_enclosing_sentence(&window, start..selected_end)
    }
    pub fn clear(&mut self) {
        self.selection.clear();
        self.block_click = false;
    }
    pub fn has_selection(&self) -> bool {
        self.selection.has_selection()
    }
    pub fn dragged(&self) -> bool {
        self.block_click
    }
    pub fn selection_text(&self) -> String {
        self.selection.text()
    }
    pub fn selection_matches(&self, key: &str, text: &str) -> bool {
        self.selection
            .document
            .as_ref()
            .is_some_and(|doc| doc.key == key)
            && self.selection_text() == text
    }
    pub fn selection_from_press(&self, press: Option<Point<Pixels>>) -> bool {
        self.selection.has_selection() && press.is_some_and(|p| p == self.press)
    }
    /// Snap the selected original-language words to an A–B range using the
    /// same character-time interpolation as word seeking. Translation-only
    /// selections have no clip range.
    pub(super) fn selection_clip_range(&self, cues: &[Cue]) -> Option<(f64, f64)> {
        if !matches!(self.surface, Surface::Audio | Surface::Focus)
            || !self.selection.has_selection()
        {
            return None;
        }
        let document = self.doc(self.surface);
        let range = self.selection.range();
        let mut bounds: Option<(f64, f64)> = None;
        for (index, cue_text) in document.cues.iter().enumerate() {
            let Some(cue) = cues.get(index) else {
                break;
            };
            let Some(original) = document.text.get(cue_text.original.clone()) else {
                continue;
            };
            let total = original.chars().count();
            let duration = cue.end - cue.start;
            if total == 0 || !duration.is_finite() || duration <= 0. {
                continue;
            }
            for word in &cue_text.words {
                if word.end <= range.start || word.start >= range.end {
                    continue;
                }
                let char_offset = |at: usize| {
                    at.checked_sub(cue_text.original.start)
                        .and_then(|offset| original.get(..offset))
                        .map(|text| text.chars().count())
                };
                let (Some(local_start), Some(local_end)) =
                    (char_offset(word.start), char_offset(word.end))
                else {
                    continue;
                };
                let start = cue.start + duration * local_start as f64 / total as f64;
                let end = cue.start + duration * local_end as f64 / total as f64;
                if end <= start {
                    continue;
                }
                match &mut bounds {
                    Some((_, last)) => *last = end,
                    None => bounds = Some((start, end)),
                }
            }
        }
        bounds
    }
    /// Audio selection across one or more cues, for creating a timeline annotation.
    /// Returns `(first_cue, last_cue, quoted_phrase, combined_cue_text)` using only
    /// original-language segments (interleaved translations are excluded).
    pub(super) fn annotation_selection(&self) -> Option<(usize, usize, String, String)> {
        if !matches!(self.surface, Surface::Audio | Surface::Focus)
            || !self.selection.has_selection()
        {
            return None;
        }
        self.annotation_selection_in(self.surface)
    }

    /// Video subtitle selection across one or more cues, so annotating a word or
    /// phrase starts from exactly what the user highlighted. The audio and
    /// video documents are separate, so the surface must be checked first.
    pub(super) fn annotation_selection_video(&self) -> Option<(usize, usize, String, String)> {
        if !matches!(self.surface, Surface::Video | Surface::VideoCaption)
            || !self.selection.has_selection()
        {
            return None;
        }
        self.annotation_selection_in(self.surface)
    }

    fn annotation_selection_in(&self, surface: Surface) -> Option<(usize, usize, String, String)> {
        let range = self.selection.range();
        let document = self.doc(surface);
        let mut first_idx = None;
        let mut last_idx = 0usize;
        let mut quote_parts = Vec::new();
        let mut cue_parts = Vec::new();
        for (index, cue) in document.cues.iter().enumerate() {
            if range.start >= cue.original.end || range.end <= cue.original.start {
                continue;
            }
            let start = range.start.max(cue.original.start);
            let end = range.end.min(cue.original.end);
            if start >= end {
                continue;
            }
            let piece = document.text.get(start..end)?.trim();
            if piece.is_empty() {
                continue;
            }
            if first_idx.is_none() {
                first_idx = Some(index);
            }
            last_idx = index;
            quote_parts.push(piece);
            if let Some(orig) = document.text.get(cue.original.clone()).map(str::trim)
                && !orig.is_empty()
            {
                cue_parts.push(orig);
            }
        }
        let first_idx = first_idx?;
        let quote = quote_parts.join(" ");
        let cue_text = cue_parts.join(" ");
        (!quote.is_empty()).then_some((first_idx, last_idx, quote, cue_text))
    }
    pub(super) fn selecting_video(&self) -> bool {
        self.selection.selecting && matches!(self.surface, Surface::Video | Surface::VideoCaption)
    }

    pub(super) fn selecting_audio(&self) -> bool {
        self.selection.selecting && self.surface == Surface::Audio
    }

    #[cfg(feature = "probes")]
    pub(super) fn select_doc_range(&mut self, surface: Surface, start: usize, end: usize) {
        let document = self.doc(surface);
        self.selection.begin(document, start);
        self.selection.extend(end, true);
        self.selection.finish();
        self.surface = surface;
    }

    #[cfg(feature = "probes")]
    pub(super) fn set_probe_selection(
        &mut self,
        surface: Surface,
        text: &str,
        start: usize,
        end: usize,
        press: Point<Pixels>,
    ) {
        let document = Arc::new(Document::new(
            "probe-video".into(),
            &[Cue {
                track: None,
                start: 0.,
                end: 1.,
                text: text.into(),
            }],
        ));
        self.selection.begin(document, start);
        self.selection.extend(end, true);
        self.selection.finish();
        self.surface = surface;
        self.press = press;
    }

    pub fn begin_frame(&mut self) {
        self.layouts.clear();
        #[cfg(feature = "probes")]
        {
            self.probe_audio_copy = None;
        }
    }
    pub fn begin_non_video_frame(&mut self) {
        self.layouts
            .retain(|fragment| fragment.surface == Surface::Video);
        #[cfg(feature = "probes")]
        {
            self.probe_audio_copy = None;
        }
    }
    pub fn begin_surface(&mut self, surface: Surface) {
        self.layouts.retain(|fragment| fragment.surface != surface);
    }
    #[cfg(feature = "probes")]
    pub(super) fn probe_audio_bounds(&self) -> Vec<Bounds<Pixels>> {
        self.layouts
            .iter()
            .filter(|fragment| fragment.surface == Surface::Audio)
            .map(|fragment| fragment.bounds)
            .collect()
    }
    #[cfg(feature = "probes")]
    pub(super) fn probe_fragments(&self, surface: Surface) -> Vec<(Range<usize>, Bounds<Pixels>)> {
        self.layouts
            .iter()
            .filter(|f| f.surface == surface)
            .map(|f| (f.range.clone(), f.bounds))
            .collect()
    }
    #[cfg(feature = "probes")]
    pub(super) fn probe_point(
        &self,
        surface: Surface,
        index: usize,
        visible: Bounds<Pixels>,
    ) -> Option<Point<Pixels>> {
        for fragment in &self.layouts {
            if fragment.surface != surface
                || index < fragment.range.start
                || index > fragment.range.end
            {
                continue;
            }
            let bounds = fragment.bounds;
            if let Some(caret) = fragment
                .layout
                .position_for_index(index - fragment.range.start)
            {
                let p = caret + point(px(0.5), px(1.));
                let local = fragment
                    .layout
                    .index_for_position(p)
                    .unwrap_or_else(|i| i)
                    .min(fragment.range.len());
                if visible.contains(&p)
                    && (bounds.contains(&p) || index == fragment.range.end)
                    && fragment.range.start + local == index
                {
                    return Some(p);
                }
            }
            for y in (f32::from(bounds.top().max(visible.top())).ceil() as i32)
                ..(f32::from(bounds.bottom().min(visible.bottom())).floor() as i32)
            {
                for x in (f32::from(bounds.left().max(visible.left())).ceil() as i32)
                    ..(f32::from(bounds.right().min(visible.right())).floor() as i32)
                {
                    let p = point(px(x as f32), px(y as f32));
                    let local = fragment
                        .layout
                        .index_for_position(p)
                        .unwrap_or_else(|i| i)
                        .min(fragment.range.len());
                    if fragment.range.start + local == index {
                        return Some(p);
                    }
                }
            }
        }
        None
    }
    fn doc(&self, surface: Surface) -> Arc<Document> {
        match surface {
            Surface::Video | Surface::VideoCaption => self.video.clone(),
            Surface::Card => self.card.clone(),
            Surface::Audio | Surface::Focus => self.audio.clone(),
        }
    }
    fn nearest(&self, position: Point<Pixels>) -> Option<usize> {
        self.nearest_with(position, |surface| surface == self.surface)
    }
    fn nearest_with(
        &self,
        position: Point<Pixels>,
        include: impl Fn(Surface) -> bool,
    ) -> Option<usize> {
        let vertical_dist = |f: &Fragment| {
            f32::from(
                (f.bounds.top() - position.y)
                    .max(px(0.))
                    .max(position.y - f.bounds.bottom()),
            )
        };
        let horizontal_dist = |f: &Fragment| {
            f32::from(
                (f.bounds.left() - position.x)
                    .max(px(0.))
                    .max(position.x - f.bounds.right()),
            )
        };
        self.layouts
            .iter()
            .filter(|f| include(f.surface))
            .min_by(|a, b| {
                // Always prefer the vertically closest visual line first so
                // dragging into empty space past the end of a short line never
                // jumps onto an adjacent line.
                let dy_a = vertical_dist(a);
                let dy_b = vertical_dist(b);
                if (dy_a - dy_b).abs() > 2.0 {
                    dy_a.total_cmp(&dy_b)
                } else {
                    horizontal_dist(a)
                        .total_cmp(&horizontal_dist(b))
                        .then_with(|| dy_a.total_cmp(&dy_b))
                }
            })
            .map(|f| {
                let local = if position.x <= f.bounds.left() {
                    0
                } else if position.x >= f.bounds.right() {
                    f.range.len()
                } else {
                    let clamped_y = position.y.clamp(
                        f.bounds.top() + px(1.),
                        (f.bounds.bottom() - px(1.)).max(f.bounds.top()),
                    );
                    f.layout
                        .index_for_position(point(position.x, clamped_y))
                        .unwrap_or_else(|i| i)
                        .min(f.range.len())
                };
                f.range.start + local
            })
    }
    /// Map a pointer position on the audio transcript (including the current
    /// sentence card) to the cue time used by that character offset. The text
    /// document and `words()` share the same character interpolation.
    pub(super) fn audio_time_at(&self, position: Point<Pixels>, cues: &[Cue]) -> Option<f64> {
        let index = self.nearest_with(position, |surface| {
            matches!(surface, Surface::Audio | Surface::Focus)
        })?;
        let doc = self.doc(Surface::Audio);
        for (i, cue_text) in doc.cues.iter().enumerate() {
            let end = cue_text.translation.end.max(cue_text.original.end);
            if index > end {
                continue;
            }
            let cue = cues.get(i)?;
            let original = &cue_text.original;
            let local = if index <= original.start {
                0
            } else {
                doc.text
                    .get(original.start..index.min(original.end))
                    .map(|text| text.chars().count())
                    .unwrap_or(0)
            };
            let total = doc
                .text
                .get(original.clone())
                .map(|text| text.chars().count())
                .unwrap_or(0);
            return Some(if total == 0 {
                cue.start
            } else {
                cue.start + (cue.end - cue.start) * local as f64 / total as f64
            });
        }
        None
    }
}
pub(super) struct SelectableText {
    text: StyledText,
    document: Arc<Document>,
    range: Range<usize>,
    surface: Surface,
    state: Rc<RefCell<State>>,
    view: WeakEntity<AppView>,
}
impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let (layout, _) = self.text.request_layout(id, inspector, window, cx);
        (layout, ())
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.text
            .prepaint(id, inspector, bounds, &mut (), window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .paint(id, inspector, bounds, &mut (), &mut (), window, cx);
        let layout = self.text.layout().clone();
        self.state.borrow_mut().layouts.push(Fragment {
            surface: self.surface,
            range: self.range.clone(),
            bounds,
            layout: layout.clone(),
        });
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        let state = self.state.clone();
        let view = self.view.clone();
        let range = self.range.clone();
        let document = self.document.clone();
        let surface = self.surface;
        let hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left || !hitbox.is_hovered(window) {
                return;
            }
            let allowed = view
                .update(cx, |this, _| match surface {
                    Surface::Video | Surface::VideoCaption => this.page == "video",
                    Surface::Card => matches!(this.page.as_str(), "flashcard" | "discover"),
                    Surface::Audio | Surface::Focus => {
                        this.page == "listening" && !this.audio.blind.enabled
                    }
                })
                .unwrap_or(false);
            if !allowed || !Arc::ptr_eq(&state.borrow().doc(surface), &document) {
                return;
            }
            let index = layout
                .index_for_position(event.position)
                .unwrap_or_else(|i| i)
                .min(range.len());
            let word = (event.click_count == 2)
                .then(|| document.word_at(range.clone(), range.start + index))
                .flatten();
            let selected_word = word.is_some();
            let focus = {
                let mut state = state.borrow_mut();
                let doc = state.doc(surface);
                state.surface = surface;
                state.press = event.position;
                if let Some(word) = word {
                    state.selection.begin(doc, word.start);
                    state.selection.extend(word.end, true);
                    state.selection.finish();
                    state.block_click = true;
                } else {
                    state.selection.begin(doc, range.start + index);
                }
                state.focus.clone()
            };
            window.focus(&focus, cx);
            window.prevent_default();
            if selected_word {
                // Keep the second click from reaching the word's seek action
                // or the parent's ordinary mouse-down selection reset.
                cx.stop_propagation();
            }
            let _ = view.update(cx, |this, cx| {
                if selected_word {
                    this.media.player.set("pause", "yes");
                    // The root's release handler offers Copy / Ask AI for this
                    // selection even though the pointer has not been dragged.
                    this.assistant.dragging = true;
                }
                cx.notify();
            });
        });
        let state = self.state.clone();
        let view = self.view.clone();
        // Capture release after a drag so no word/cue click can seek or alter A/B.
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if !phase.capture() || event.button != MouseButton::Left {
                return;
            }
            let mut state = state.borrow_mut();
            if state.selection.selecting {
                let dragged = state.selection.dragged;
                state.selection.finish();
                drop(state);
                if dragged {
                    cx.stop_propagation();
                }
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        });
    }
}
impl AppView {
    pub(super) fn selected_focus_cue(&self) -> Option<usize> {
        let state = self.subtitle_text.borrow();
        if state.surface != Surface::Focus
            || (!state.selection.selecting && !state.selection.has_selection())
        {
            return None;
        }
        let anchor = state.selection.anchor;
        state
            .audio
            .cues
            .iter()
            .position(|cue| cue.original.start <= anchor && anchor <= cue.translation.end)
    }
    pub(super) fn selected_video_caption_cue(&self) -> Option<usize> {
        let state = self.subtitle_text.borrow();
        if state.surface != Surface::VideoCaption
            || (!state.selection.selecting && !state.selection.has_selection())
        {
            return None;
        }
        let anchor = state.selection.anchor;
        state
            .video
            .cues
            .iter()
            .position(|cue| cue.original.start <= anchor && anchor <= cue.translation.end)
    }
    pub(super) fn subtitle_fragment(
        &self,
        surface: Surface,
        cue: usize,
        word: Option<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = self.subtitle_text.borrow();
        let doc = state.doc(surface);
        let range = doc
            .cues
            .get(cue)
            .and_then(|c| {
                if let Some(word) = word {
                    c.words.get(word).cloned()
                } else {
                    Some(c.translation.clone())
                }
            })
            .unwrap_or(0..0);
        let mut text = StyledText::new(doc.text[range.clone()].to_string());
        if state.surface == surface && state.selection.has_selection() {
            let selected = state.selection.range();
            let start = selected.start.max(range.start);
            let end = selected.end.min(range.end);
            if start < end {
                text = text.with_highlights([(
                    start - range.start..end - range.start,
                    HighlightStyle {
                        background_color: Some(cx.theme().selection),
                        ..Default::default()
                    },
                )]);
            }
        }
        SelectableText {
            text,
            document: doc,
            range,
            surface,
            state: self.subtitle_text.clone(),
            view: cx.entity().downgrade(),
        }
        .into_any_element()
    }
    pub(super) fn subtitle_drag_update(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.audio.text_edge_drag.is_some() {
            return;
        }
        let mut state = self.subtitle_text.borrow_mut();
        if !event.dragging() || !state.selection.selecting {
            return;
        }
        let moved = (event.position - state.press).magnitude() >= 4.;
        let started = moved && !state.selection.dragged;
        if let Some(index) = state.nearest(event.position) {
            state.selection.extend(index, moved);
            state.block_click |= moved;
        }
        drop(state);
        if started {
            self.media.player.set("pause", "yes");
        }
        cx.notify();
    }
    pub(super) fn subtitle_copy_anchor(&self, cx: &Context<Self>) -> Div {
        let focus = self.subtitle_text.borrow().focus.clone();
        div()
            .absolute()
            .size(px(1.))
            .track_focus(&focus)
            .key_context("SubtitleText")
            .on_action(cx.listener(|this, _: &CopySubtitleSelection, _, cx| {
                let selected = this.subtitle_text.borrow().selection.text();
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &ClearSubtitleSelection, window, cx| {
                if this.video.part_confirmation.is_some() {
                    this.handle(Action::VideoCancelPart, window, cx);
                    return;
                }
                this.subtitle_text.borrow_mut().clear();
                this.assistant.offer = None;
                this.dictionary.close_lookup();
                if this.page == "listening" && this.audio.follow {
                    if let Some(i) = this.audio.active {
                        this.audio.center.request(i);
                    }
                } else if this.page == "video"
                    && this.video.follow
                    && let Some(i) = this.video.active
                {
                    this.video.center.request(i);
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }))
    }
    pub(super) fn subtitle_dragged(&self) -> bool {
        self.subtitle_text.borrow().dragged()
    }
    pub(super) fn has_subtitle_selection(&self) -> bool {
        self.subtitle_text.borrow().has_selection()
    }
}
