//! Center a cue by measuring only that row and the few rows above it.
use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Copy)]
struct Transition {
    start: Instant,
    target: ListOffset,
    distance: Pixels,
    moved: Pixels,
}

#[derive(Default)]
pub(super) struct Follow {
    focus: Cell<Option<usize>>,
    smooth: Cell<bool>,
    transition: Rc<Cell<Option<Transition>>>,
    pending: Rc<Cell<Option<usize>>>,
    viewport: Rc<Cell<Size<Pixels>>>,
}

impl Follow {
    pub fn request(&self, index: usize) {
        self.smooth.set(false);
        self.pending.set(Some(index));
    }

    pub fn advance(&self, index: usize) {
        self.request(index);
        self.smooth.set(
            self.focus
                .get()
                .is_some_and(|old| old.checked_add(1) == Some(index)),
        );
    }

    // Keep row metrics stable during selection, manual browsing and silent gaps.
    pub fn focused(&self, active: Option<usize>, follow: bool) -> Option<usize> {
        if follow && active.is_some() {
            self.focus.set(active);
        }
        self.focus.get()
    }

    pub fn animating(&self) -> bool {
        self.transition.get().is_some()
    }

    pub fn reset(&self) {
        self.pending.set(None);
        self.transition.set(None);
        self.focus.set(None);
        self.smooth.set(false);
    }
}

pub(super) fn centered_list(
    follow: &Follow,
    scroll: ListState,
    enabled: bool,
    active: Option<usize>,
    render: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> Div {
    if !enabled || follow.pending.get() != active {
        follow.pending.set(None);
    }
    if !enabled || follow.pending.get().is_some() {
        follow.transition.set(None);
    }
    let transition = follow.transition.clone();
    let smooth = follow.smooth.replace(false);
    let render = Rc::new(RefCell::new(render));
    let measure = render.clone();
    let pending = follow.pending.clone();
    let viewport = follow.viewport.clone();
    let measured_scroll = scroll.clone();
    div()
        .relative()
        .overflow_hidden()
        // Measure before the list: its state is not borrowed yet, and this
        // frame's width is known (important after resizing or changing font).
        .child(
            canvas(
                move |bounds, window, cx| {
                    if bounds.size.height <= px(0.) || bounds.size.width <= px(0.) {
                        return;
                    }
                    let resized = viewport.replace(bounds.size) != bounds.size;
                    if resized {
                        transition.set(None);
                    }
                    if let Some(mut step) = transition.take() {
                        let progress = (step.start.elapsed().as_secs_f32() / 0.28).min(1.);
                        let moved = step.distance * (1. - (1. - progress).powi(3));
                        if progress >= 1. || step.distance - moved <= px(2.) {
                            measured_scroll.scroll_to(step.target);
                        } else {
                            measured_scroll.scroll_by(moved - step.moved);
                            step.moved = moved;
                            transition.set(Some(step));
                            window.request_animation_frame();
                        }
                        return;
                    }
                    let requested = pending
                        .take()
                        .or_else(|| (enabled && resized).then_some(active).flatten());
                    let Some(index) = requested else { return };
                    if index >= measured_scroll.item_count() {
                        return;
                    }
                    let available = size(
                        AvailableSpace::Definite(bounds.size.width),
                        AvailableSpace::MinContent,
                    );
                    let mut render = measure.borrow_mut();
                    let height = render(index, window, cx)
                        .layout_as_root(available, window, cx)
                        .height;
                    let mut remaining = (bounds.size.height - height).max(px(0.)) / 2.;
                    let mut first = index;
                    let mut offset = px(0.);
                    while remaining > px(0.) && first > 0 {
                        first -= 1;
                        let height = render(first, window, cx)
                            .layout_as_root(available, window, cx)
                            .height;
                        offset = (height - remaining).max(px(0.));
                        remaining -= height;
                    }
                    // Native list layout clamps at the beginning/end. A row
                    // taller than the viewport starts at its first line.
                    let target = ListOffset {
                        item_ix: first,
                        offset_in_item: offset,
                    };
                    // Only animate a normal one-cue advance. Seeking, resizing and
                    // resuming follow should immediately show the destination.
                    if smooth
                        && !resized
                        && let Some(row) = measured_scroll.bounds_for_item(first)
                    {
                        let distance = row.top() - bounds.top() + offset;
                        if distance > px(1.) && distance < bounds.size.height {
                            transition.set(Some(Transition {
                                start: Instant::now(),
                                target,
                                distance,
                                moved: px(0.),
                            }));
                            window.request_animation_frame();
                            return;
                        }
                    }
                    measured_scroll.scroll_to(target);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(
            list(scroll, move |index, window, cx| {
                render.borrow_mut()(index, window, cx)
            })
            .size_full(),
        )
}
