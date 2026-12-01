//! A row's arrows: with a mouse, a row that scrolls sideways shows a round button at each end while
//! the pointer is over it, which moves the row on by about a screen. A mouse's vertical wheel
//! scrolls the page and not the row (as in browsers: `nsh_core::input::scroll_target`), so without
//! them only Shift + wheel, a touchpad or the keys move it. Never on a TV (the remote moves the
//! rows), and never for a finger (a touch does not hover).

use std::rc::Rc;

use nsh_core::prelude::*;
use nsh_icon_phosphor::Phosphor;

use super::button::{icon_button, Size};
use super::tokens::{is_tv, motion};

/// Room between an arrow and the row's edge.
const EDGE: f32 = 12.0;

/// The arrows of one row: its scroll view, where it is scrolled to, how wide it is and whether the
/// pointer is over it.
#[derive(Clone, Copy)]
pub struct RowArrows {
    row: ElementRef,
    offset: Signal<f32>,
    width: Signal<f32>,
    hovered: Signal<bool>,
}

impl RowArrows {
    /// The arrows of the scroll view `row`.
    pub fn new(row: ElementRef) -> RowArrows {
        RowArrows { row, offset: signal(0.0), width: signal(0.0), hovered: signal(false) }
    }

    /// What the row's scroll view calls as it scrolls.
    pub fn scrolled(self, event: &ScrollEvent) {
        if is_tv() {
            return;
        }
        let now = event.offset.x.0;
        if self.offset.with_untracked(|offset| (*offset - now).abs() >= 0.5) {
            self.offset.set(now);
        }
    }

    /// `scroll` (the row's scroll view) with its arrows over it. `content` is how long the row's
    /// content is (it grows as pages come in), `cards` where its cards are (top and height: the
    /// arrows are centred on them), `stride` a card and the gap after it: a press moves it the
    /// whole cards that fit on screen. `moved` hears where a press scrolls it to.
    pub fn around(
        self,
        scroll: impl IntoElement + 'static,
        content: impl Fn() -> f32 + Copy + 'static,
        cards: (f32, f32),
        stride: f32,
        moved: impl Fn(f32) + 'static,
    ) -> View {
        if is_tv() {
            return view().child(scroll);
        }
        let RowArrows { row, offset, width, hovered } = self;
        let end = move || (content() - width.get()).max(0.0);
        let moved = Rc::new(moved);
        let go = move |forward: bool| {
            let (now, page) = (offset.get_untracked(), width.get_untracked());
            // The whole cards that fit, from a card's edge: a card starts the row where it goes to.
            let cards = ((page - 2.0 * 24.0) / stride).floor().max(1.0);
            let target = if forward {
                (((now / stride + 0.01).floor() + cards) * stride).min(untracked(end))
            } else {
                (((now / stride - 0.01).ceil() - cards) * stride).max(0.0)
            };
            row.scroll_to(Point::new(px(target), px(0.0)), true);
            moved(target);
        };
        let arrow = |forward: bool| {
            let go = go.clone();
            let shown = move || hovered.get() && if forward { offset.get() < end() - 1.0 } else { offset.get() > 1.0 };
            let (glyph, label) = if forward { (Phosphor::CaretRight, "Scroll right") } else { (Phosphor::CaretLeft, "Scroll left") };
            view()
                .absolute()
                .top(px(cards.0))
                .h(px(cards.1))
                .when(forward, |v| v.right(px(EDGE)))
                .when(!forward, |v| v.left(px(EDGE)))
                .justify_center()
                .transition_opacity()
                .duration(motion::FAST)
                .ease_out()
                .style_when(move || !shown(), |s| s.opacity(0.0).pointer_events(PointerEvents::None))
                // Hidden, it is no stop of the keyboard's either.
                .child(icon_button(Size::Large, glyph, label, move || go(forward)).disabled(move || !shown()).shadow_lg())
        };
        view()
            .on_layout(move |bounds: &Bounds<Points>| {
                let now = bounds.size.width.0;
                if width.with_untracked(|width| *width != now) {
                    width.set(now);
                }
            })
            .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
            .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
            .child(scroll)
            .child(arrow(false))
            .child(arrow(true))
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::platform::{Idiom, Os};
    use nsh_engine::EngineConfig;
    use nsh_testing::{windowed_root, Headless};

    use super::*;

    /// Thirty cards 184 wide with 16 between them, and where the row is scrolled to.
    #[component]
    fn Row() -> impl IntoElement {
        let row = element_ref();
        let arrows = RowArrows::new(row);
        let at = signal(0.0_f32);
        let scroll = scroll()
            .element_ref(&row)
            .horizontal()
            .scrollbar(false)
            .on_scroll(move |event: &ScrollEvent| {
                arrows.scrolled(event);
                at.set(event.offset.x.0.round());
            })
            .child(view().flex_row().gap(px(16.0)).px_6().children((0..30).map(|_| view().w(px(184.0)).h(px(100.0)))));
        view()
            .child(text(move || format!("at {}", at.get())))
            .child(arrows.around(scroll, || 30.0 * 200.0 - 16.0 + 48.0, (0.0, 100.0), 200.0, |_| {}).test_id("row"))
    }

    fn start() -> Headless {
        let mut config = EngineConfig::new(windowed_root::<Row>());
        config.environment.os = Os::Web;
        config.environment.idiom = Idiom::Desktop;
        config.viewport = nsh_core::Size::new(px(1000.0), px(600.0));
        config.environment.window = config.viewport;
        Headless::start(config).unwrap()
    }

    #[test]
    fn the_arrows_move_the_row_a_screen_of_whole_cards() -> Result<(), String> {
        let mut app = start();
        app.wait_for("at 0")?;
        // Not there until the mouse is over the row.
        assert!(app.press("label:Scroll right").is_err());
        app.hover("id:row")?;
        // The four whole cards that fit past the padding (1000 - 48 points).
        app.press("label:Scroll right")?;
        app.wait_for("at 800")?;
        app.press("label:Scroll right")?;
        app.wait_for("at 1600")?;
        app.press("label:Scroll left")?;
        app.wait_for("at 800")?;
        app.press("label:Scroll left")?;
        app.wait_for("at 0")?;
        Ok(())
    }

    #[test]
    fn the_right_arrow_stops_at_the_end() -> Result<(), String> {
        let mut app = start();
        app.wait_for("at 0")?;
        app.hover("id:row")?;
        // 6032 long in 1000: it ends at 5032.
        for _ in 0..6 {
            app.press("label:Scroll right")?;
            app.wait(std::time::Duration::from_millis(600))?;
        }
        app.press("label:Scroll right")?;
        app.wait_for("at 5032")?;
        app.wait(std::time::Duration::from_millis(600))?;
        assert!(app.press("label:Scroll right").is_err());
        Ok(())
    }
}
