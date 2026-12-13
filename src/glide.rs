//! Scrolls on a TV that glide as Apple TV's do: a move takes ~700 ms and eases out on a quartic
//! curve, quick at first and settling slowly. Android's own animated scroll (`smoothScrollTo`, what
//! NSH's `scroll_to` with `animated` uses) takes 250 ms and stops short, which felt abrupt from row
//! to row. Measured from a recording of Apple TV's app on the projector: 536 points down in about
//! 700 ms, at 24, 48, 65, 76, 85, 90, 94 and 96% of the way every 50 ms, which `1 - (1 - t)^4`
//! matches.
//!
//! The app moves the scroll view itself, a frame at a time ([`next_frame`]).

use nsh_core::prelude::*;

/// How long a move takes, in ms.
const DURATION: f32 = 700.0;

/// Where a move is at `t` (0 to 1) of its time: an ease out, quartic.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(4)
}

#[derive(Default)]
struct State {
    /// Where it is scrolled to, along its axis.
    offset: f32,
    /// How long its content is, and its view (0 until it has scrolled once: then not bounded).
    content: f32,
    view: f32,
    /// The move running: a new one ends it.
    run: u64,
}

/// The glides of one scroll view.
#[derive(Clone, Copy)]
pub struct Glide {
    view: ElementRef,
    horizontal: bool,
    state: Stored<State>,
}

impl Glide {
    /// The glides of the scroll view `view` (`horizontal`: along x), under the current owner.
    pub fn new(view: ElementRef, horizontal: bool) -> Glide {
        Glide { view, horizontal, state: stored(State::default()) }
    }

    /// What the scroll view calls as it scrolls: where it is, and how long it is.
    pub fn scrolled(self, event: &ScrollEvent) {
        let (offset, content, view) = if self.horizontal {
            (event.offset.x.0, event.content_size.width.0, event.size.width.0)
        } else {
            (event.offset.y.0, event.content_size.height.0, event.size.height.0)
        };
        self.state.with(|state| {
            state.offset = offset;
            state.content = content;
            state.view = view;
        });
    }

    /// Where it is scrolled to.
    pub fn offset(self) -> f32 {
        self.state.with(|state| state.offset)
    }

    /// The furthest it scrolls, when known.
    fn end(self) -> Option<f32> {
        self.state.with(|state| (state.content > 0.0).then(|| (state.content - state.view).max(0.0)))
    }

    fn scroll(self, at: f32) {
        let point = if self.horizontal { Point::new(px(at), px(0.0)) } else { Point::new(px(0.0), px(at)) };
        self.view.scroll_to(point, false);
    }

    /// Glides to `target` (within how far it scrolls), from where it is: a move running goes on
    /// from where it got to.
    pub fn to(self, target: f32) {
        let to = match self.end() {
            Some(end) => target.clamp(0.0, end),
            None => target.max(0.0),
        };
        let (from, run) = self.state.with(|state| {
            state.run += 1;
            (state.offset, state.run)
        });
        if (to - from).abs() < 0.5 {
            return;
        }
        if reduce_motion() {
            self.scroll(to);
            return;
        }
        let glide = self;
        spawn(async move {
            let start = next_frame().await;
            loop {
                let now = next_frame().await;
                if glide.state.with(|state| state.run) != run {
                    return;
                }
                let t = (now.duration_since(start).as_secs_f32() * 1000.0 / DURATION).min(1.0);
                let at = from + (to - from) * ease(t);
                glide.state.with(|state| state.offset = at);
                glide.scroll(at);
                if t >= 1.0 {
                    return;
                }
            }
        });
    }

    /// Back at `from` at once, a move running ended: what Android scrolled at once as the focus
    /// moved (into view), undone in the same frame so that a glide goes from where it was.
    pub fn center_undo(self, from: f32) {
        self.state.with(|state| {
            state.run += 1;
            state.offset = from;
        });
        self.scroll(from);
    }

    /// Glides so that `target` (a view in it) is in the middle of it. Called just after the focus
    /// went to `target` (`center_undo`).
    pub fn center(self, target: ElementRef) {
        let from = self.offset();
        self.center_undo(from);
        let glide = self;
        spawn(async move {
            let (Some(view), Some(item)) = (glide.view.measure().await, target.measure().await) else { return };
            let (view_start, view_size, item_start, item_size) = if glide.horizontal {
                (view.page.x.0, view.frame.size.width.0, item.page.x.0, item.frame.size.width.0)
            } else {
                (view.page.y.0, view.frame.size.height.0, item.page.y.0, item.frame.size.height.0)
            };
            // Where they are on the screen is drawn at the zoom (`tokens::zoom`, on a TV); their
            // sizes and the scroll are in the layout's points.
            let apart = (item_start - view_start) / crate::ui::tokens::zoom();
            glide.to(glide.offset() + apart + item_size / 2.0 - view_size / 2.0);
        });
    }

    /// A row of cards `width` wide and `gap` apart, after `padding`, with the remote's focus on
    /// the card at `at` of `count`: glides so the card after it shows whole too (and the one
    /// before it, going back), not only once the focus is on the last one on screen. Android only
    /// brings the focused card itself on screen.
    pub fn show_neighbours(self, at: usize, count: usize, width: f32, gap: f32, padding: f32) {
        let stride = width + gap;
        let left = padding + at as f32 * stride;
        let now = self.offset();
        let screen = self.state.with(|state| state.view).max(0.0);
        let screen = if screen > 0.0 { screen } else { crate::ui::tokens::screen().width.0 };
        let next_end = left + stride + width + padding;
        let previous_start = left - stride - padding;
        if at + 1 < count && next_end > now + screen {
            self.to(next_end - screen);
        } else if previous_start < now {
            self.to(previous_start.max(0.0));
        }
    }
}
