//! A sheet (Remux's `Sheet`): a dark panel with its title in the middle of its top and a round close
//! button at the right, over a scrim.
//!
//! - A phone: from the bottom of the screen, its top corners rounded. NSH's `sheet` brings the
//!   slide, the swipe down, Escape and Android's back.
//! - A TV: the same panel from the bottom, in NSH's `dialog` (Escape, the remote's Back), drawn
//!   as small as the app is there (`tokens::zoomed`).
//! - A wide window (a desktop, the web, a tablet on its side): a dialog in the middle of the
//!   window, all its corners rounded, that fades in. A sheet from the bottom is for a thumb (the
//!   swipe down); as wide as a big screen it is another page, not something over this one.
//!   NSH's `dialog` brings Escape and its layer over everything; a press beside the panel closes
//!   it too.
//!
//! A sheet with pages one inside the other ([`sheet_pages`], Settings) has them as an iPhone's
//! sheets do: a page opened from another slides in over it from the right, the header has a back
//! button at the left and the page's title, and a swipe from the left edge drags the page away.

use std::rc::Rc;

use nsh_base::{ButtonElement, OpenChangeReason, SheetEvent, button, dialog, sheet as base_sheet, theme};
use nsh_core::ModalAnimation;
use nsh_core::element::Accessible;
use nsh_core::prelude::*;
use nsh_icon::labeled_icon;
use nsh_icon_phosphor::Phosphor;

use super::tokens::{is_tv, is_wide, motion, scrim, sheet as sheet_color};

/// How tall a sheet is.
#[derive(Clone, Copy, PartialEq)]
enum Size {
    /// As tall as what is in it (up to most of the screen): a short choice (a version, a device)
    /// takes no more of the screen than it needs.
    Fit,
    /// Always the same, whatever is in it: a sheet that is gone through (Settings, its pages one
    /// inside the other) or read keeps its size as what is in it changes, instead of growing and
    /// shrinking under the finger. A TV's are [`Size::Fit`], as they were.
    Full,
}

/// The share of the screen a sheet from the bottom may take, and a [`Size::Full`] one takes.
const SHARE_FIT: f32 = 0.85;
const SHARE_FULL: f32 = 0.95;
/// A dialog: its width, the share of the window it may take (and a [`Size::Full`] one takes),
/// and the most a [`Size::Full`] one is tall on a big screen.
const DIALOG_WIDTH: f32 = 600.0;
const DIALOG_SHARE: f32 = 0.8;
const DIALOG_FULL_MAX: f32 = 760.0;
/// The room around a dialog's panel, at the least.
const DIALOG_MARGIN: f32 = 24.0;

/// How long a page of a [`sheet_pages`] takes to slide in or away (as the app's pages).
const SLIDE_MS: f32 = 280.0;
/// How far a page has to be dragged to go back, of the sheet's width; or a flick this fast
/// (points a second), however short.
const COMMIT: f32 = 0.3;
const FLICK: f32 = 800.0;

/// The title in a sheet's header: the page's, in a sheet with pages.
type Title = Rc<dyn Fn() -> SharedString>;

/// A sheet's way back to the page before, in its header: whether there is one, and going there.
#[derive(Clone)]
struct Back {
    shown: Rc<dyn Fn() -> bool>,
    go: Rc<dyn Fn()>,
}

/// What is under a sheet's header, made for a panel this wide.
type Body = Rc<dyn Fn(f32) -> AnyElement>;

/// A sheet titled `title`, open while `open` is; `content` is made each time it opens. As tall as
/// its content: for a short choice.
pub fn sheet<E: IntoElement>(open: Signal<bool>, title: impl Into<SharedString>, content: impl Fn() -> E + 'static) -> impl IntoElement {
    simple(Size::Fit, open, title.into(), None, content)
}

/// A [`sheet`] that is always the same size, whatever is in it: for one that is read (a title's
/// info).
pub fn sheet_full<E: IntoElement>(open: Signal<bool>, title: impl Into<SharedString>, content: impl Fn() -> E + 'static) -> impl IntoElement {
    simple(Size::Full, open, title.into(), None, content)
}

/// A [`sheet`] whose remote's focus starts on `first` (a menu's first choice), not on its close
/// button.
pub fn sheet_focusing<E: IntoElement>(
    open: Signal<bool>,
    title: impl Into<SharedString>,
    first: Option<ElementRef>,
    content: impl Fn() -> E + 'static,
) -> impl IntoElement {
    simple(Size::Fit, open, title.into(), first, content)
}

fn simple<E: IntoElement>(size: Size, open: Signal<bool>, title: SharedString, first: Option<ElementRef>, content: impl Fn() -> E + 'static) -> AnyElement {
    let full = size == Size::Full && !is_tv();
    let content = Rc::new(content);
    let body: Body = Rc::new(move |_| {
        let content = content.clone();
        scrolling(full, move || content().into_element()).into_element()
    });
    let label = title.clone();
    sized(size, open, label, Rc::new(move || title.clone()), None, first, body)
}

/// A sheet with pages one inside the other (Settings): `path` is the way to the page shown, the
/// first page first; a page pushed on it slides in over the one before, and back (the header's
/// button, a swipe from the left edge) slides it away. `title` and `page` make a page's title and
/// what is on it. Always the same size, as the pages change. A TV shows only the page at the end
/// of the path, with no header back button: the page itself has its way back, which a remote
/// reaches in its rows, and the remote's Back goes there too.
pub fn sheet_pages<P: Clone + PartialEq + std::hash::Hash + Eq + 'static>(
    open: Signal<bool>,
    path: Signal<Vec<P>>,
    label: impl Into<SharedString>,
    title: impl Fn(&P) -> SharedString + 'static,
    page: impl Fn(&P) -> AnyElement + 'static,
) -> impl IntoElement {
    let title = Rc::new(title);
    let page = Rc::new(page);
    let header_title: Title = {
        let title = title.clone();
        Rc::new(move || path.with(|path| path.last().map(|last| title(last)).unwrap_or_default()))
    };
    if is_tv() {
        let body: Body = Rc::new(move |_| {
            let page = page.clone();
            scrolling(false, move || path.with(|path| path.last().map(|last| page(last))).unwrap_or_else(|| view().into_element())).into_element()
        });
        // The remote's Back goes a page back, as the "Back to" row does; on the first page it
        // closes the sheet.
        let back = Back {
            shown: Rc::new(move || path.with(|path| path.len() > 1)),
            go: Rc::new(move || {
                path.update(|path| {
                    path.pop();
                })
            }),
        };
        return sized(Size::Fit, open, label.into(), header_title, Some(back), None, body);
    }
    // Where each page is, by its depth: the top one's, to slide it away.
    let offsets = stored(Vec::<AnimatedValue>::new());
    // What slides runs as long as the sheet, not as long as the button or the page that started it.
    let owner = Owner::current();
    let width = Rc::new(std::cell::Cell::new(window().width.0));
    let pop: Rc<dyn Fn(f32, f32)> = {
        let width = width.clone();
        Rc::new(move |at: f32, velocity: f32| {
            let depth = path.with_untracked(|path| path.len().saturating_sub(1));
            if depth == 0 {
                return;
            }
            let Some(offset) = offsets.with(|offsets| offsets.get(depth).copied()) else {
                path.update(|path| {
                    path.pop();
                });
                return;
            };
            let width = width.get();
            let left = (width - at).max(0.0);
            let ms = if velocity > 0.0 { (left / velocity * 1000.0).clamp(80.0, SLIDE_MS) } else { SLIDE_MS * left / width.max(1.0) };
            let gone = offset.timing(width, ms.max(80.0), Easing::EaseOut);
            owner.run(|| {
                spawn(async move {
                    gone.await;
                    // Only when it is still the top page (back twice: one page each).
                    if path.with_untracked(|path| path.len()) == depth + 1 {
                        path.update(|path| {
                            path.pop();
                        });
                    }
                })
            });
        })
    };
    let back = Back {
        shown: Rc::new(move || path.with(|path| path.len() > 1)),
        go: {
            let pop = pop.clone();
            Rc::new(move || pop(0.0, 0.0))
        },
    };
    let body: Body = Rc::new(move |panel_width| {
        width.set(panel_width);
        let page = page.clone();
        let pop = pop.clone();
        view()
            .flex_1()
            .overflow_hidden()
            .child(each(
                move || path.get().into_iter().enumerate().collect::<Vec<_>>(),
                |(depth, page): &(usize, P)| (*depth, page.clone()),
                move |item, _| {
                    let (depth, shown) = item.get_untracked();
                    let offset = animated_value(if depth == 0 { 0.0 } else { panel_width });
                    offsets.with(|offsets| {
                        offsets.truncate(depth);
                        while offsets.len() < depth {
                            offsets.push(animated_value(0.0));
                        }
                        offsets.push(offset);
                    });
                    if depth > 0 {
                        offset.timing(0.0, SLIDE_MS, Easing::EaseOut);
                    }
                    let pop = pop.clone();
                    view()
                        .absolute()
                        .inset_0()
                        .bg(sheet_color())
                        .bind_translate_x(&offset)
                        .when(depth > 0, |layer| {
                            layer
                                .pan_activation(back_swipe())
                                .pan_values(Some(&offset), None)
                                .on_pan_end(move |event: &PanEvent| {
                                    let dragged = event.translation.x.0;
                                    if !event.cancelled && (dragged > panel_width * COMMIT || (dragged > 0.0 && event.velocity_x > FLICK)) {
                                        pop(event.value_x.unwrap_or(dragged), event.velocity_x);
                                    } else {
                                        offset.timing(0.0, 180.0, Easing::EaseOut);
                                    }
                                })
                        })
                        // Only the top page and the one under it are seen; a screen reader hears
                        // only the top one.
                        .style_when(move || path.with(|path| path.len()) > depth + 2, |s| s.invisible())
                        .accessibility_elements_hidden(move || path.with(|path| path.len()) > depth + 1)
                        .child(scrolling(true, {
                            let page = page.clone();
                            move || page(&shown)
                        }))
                },
            ))
            .into_element()
    });
    sized(Size::Full, open, label.into(), header_title, Some(back), None, body)
}

/// The swipe that takes a page of a [`sheet_pages`] back: from the left edge, as an iPhone's. In a
/// browser on a phone the edge is the browser's own (Safari's back through its history, which a
/// page cannot stop), so there a swipe to the right from anywhere on the page goes back; a
/// vertical one is left to the page's scroll.
fn back_swipe() -> PanActivation {
    if cfg!(target_arch = "wasm32") {
        PanActivation::default().direction(PanDirection::Right).fail_offset_y(Points(12.0))
    } else {
        PanActivation::default().edge(PanEdge::Left)
    }
}

fn sized(size: Size, open: Signal<bool>, label: SharedString, title: Title, back: Option<Back>, first: Option<ElementRef>, body: Body) -> AnyElement {
    if is_tv() {
        return tv_from_below(open, label, title, back, first, body);
    }
    if is_wide() {
        return centered(size, open, label, title, back, body);
    }
    from_below(size, open, label, title, back, first, body)
}

/// The TV's sheet from the bottom: a dialog (its layer over everything, Back and Escape) with the
/// panel at its bottom, laid out and drawn as the app is (`tokens::zoomed`). Not NSH's sheet,
/// whose panel is the layer's size: only what is in it would be drawn smaller.
fn tv_from_below(open: Signal<bool>, label: SharedString, title: Title, back: Option<Back>, first: Option<ElementRef>, body: Body) -> AnyElement {
    let close = element_ref();
    // The remote's focus goes into the sheet as it opens (to its close button, at the top; down
    // goes on to the rows): what had it is under the sheet.
    effect(move || {
        if open.get() {
            set_timeout(std::time::Duration::from_millis(700), move || first.unwrap_or(close).focus());
        }
    });
    // A page of a sheet with pages opened or left: the row that had the focus is gone with the
    // page before, and a dialog does not take it back (NSH's sheet did): back to the top, from
    // where down goes on to the page's rows.
    {
        let title = title.clone();
        let last = std::cell::RefCell::new(None::<SharedString>);
        effect(move || {
            let now = title();
            if last.replace(Some(now.clone())).is_some_and(|before| before != now) && untracked(|| open.get()) {
                set_timeout(std::time::Duration::from_millis(300), move || close.focus());
            }
        });
    }
    when(
        move || open.get(),
        move || {
            let screen = super::tokens::screen();
            let limit: Length = px(screen.height.0 * SHARE_FIT).into();
            let width = screen.width.0;
            let body = body.clone();
            let back = back.clone();
            let back_key = back.clone();
            dialog()
                .animation(ModalAnimation::Slide)
                // Back and Escape only tell (`on_cancel`), they do not close it themselves: on a
                // page opened from another they go back to it; on the first page they close the
                // sheet.
                .close_on_escape(false)
                .on_cancel(move || match &back_key {
                    Some(back) if (back.shown)() => (back.go)(),
                    _ => open.set(false),
                })
                .label(label.clone())
                .child(super::tokens::zoomed(
                    view()
                        .flex_1()
                        .justify_end()
                        .child(view().absolute().inset_0().bg(scrim()).accessibility_elements_hidden(true).on_press(move || open.set(false)))
                        .child(
                            view()
                                .w_full()
                                .max_h(limit)
                                .pb(px(32.0))
                                .bg(sheet_color())
                                .rounded_t(px(26.0))
                                .border_1()
                                .border_color(theme().border)
                                .overflow_hidden()
                                .child(header(title.clone(), back, open, close))
                                .child(dynamic(move || body(width))),
                        ),
                ))
                .into_element()
        },
    )
    .into_element()
}

/// The sheet from the bottom of the screen: a phone's, a TV's.
fn from_below(size: Size, open: Signal<bool>, label: SharedString, title: Title, back: Option<Back>, first: Option<ElementRef>, body: Body) -> AnyElement {
    let full = size == Size::Full && !is_tv();
    let window = window();
    let limit: Length = px(window.height.0 * if full { SHARE_FULL } else { SHARE_FIT }).into();
    let width = window.width.0;
    // The keys' focus goes into the sheet as it opens (to its close button, at the top; down
    // goes on to the rows): what had it is under the sheet, or gone. Not for a finger or a mouse.
    let close = element_ref();
    effect(move || {
        if open.get() && crate::ui::tokens::keys_now() {
            set_timeout(std::time::Duration::from_millis(700), move || first.unwrap_or(close).focus());
        }
    });
    // Android's back button (and Escape) on a page opened from another goes back to it, as the
    // app's pages do; on the first page it closes the sheet.
    let back_key = back.clone();
    base_sheet()
        .open(move || Some(open.get()))
        .on_open_change(move |event: &SheetEvent| {
            if let SheetEvent::OpenChange(next, reason) = event {
                if !*next
                    && *reason == OpenChangeReason::Cancel
                    && let Some(back) = &back_key
                    && (back.shown)()
                {
                    (back.go)();
                    return;
                }
                open.set(*next);
            }
        })
        .close_on_swipe(true)
        .accessibility_label(label)
        .backdrop_style(|s| s.bg(scrim()))
        .popup_style(move |s| {
            let s = s.bg(sheet_color()).rounded_t(px(26.0)).border_1().border_color(theme().border);
            if full { s.h(limit) } else { s.max_h(limit) }
        })
        .child(
            view()
                .when(full, |v| v.h(limit))
                .when(!full, |v| v.max_h(limit))
                .pb_safe_area_plus(px(32.0))
                .child(header(title, back, open, close))
                .child(dynamic(move || body(width))),
        )
        .into_element()
}

/// The dialog in the middle of a wide window: there while `open` is.
fn centered(size: Size, open: Signal<bool>, label: SharedString, title: Title, back: Option<Back>, body: Body) -> AnyElement {
    let full = size == Size::Full;
    when(
        move || open.get(),
        move || {
            let window = window();
            let room = (window.height.0 - 2.0 * DIALOG_MARGIN).max(0.0);
            let tall = (window.height.0 * DIALOG_SHARE).min(room);
            let limit: Length = px(if full { tall.min(DIALOG_FULL_MAX) } else { tall }).into();
            let width = DIALOG_WIDTH.min(window.width.0 - 2.0 * DIALOG_MARGIN);
            let close = element_ref();
            let body = body.clone();
            dialog()
                .animation(ModalAnimation::Fade)
                .close_on_escape(true)
                .on_cancel(move || open.set(false))
                .label(label.clone())
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        // The scrim, under the panel: a press on it closes the dialog.
                        .child(view().absolute().inset_0().bg(scrim()).accessibility_elements_hidden(true).on_press(move || open.set(false)))
                        .child(
                            view()
                                .w(px(width))
                                .when(full, |v| v.h(limit))
                                .when(!full, |v| v.max_h(limit))
                                .pb(px(24.0))
                                .bg(sheet_color())
                                .rounded(px(26.0))
                                .border_1()
                                .border_color(theme().border)
                                .overflow_hidden()
                                .child(header(title.clone(), back.clone(), open, close))
                                .child(dynamic(move || body(width))),
                        ),
                )
                .into_element()
        },
    )
    .into_element()
}

/// A round button of a sheet's header.
fn round_button(glyph: nsh_icon::Icon, label: &'static str, on_press: impl Fn() + 'static) -> ButtonElement {
    button()
        .size(px(40.0))
        .rounded_full()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(theme().border)
        .bg(scrim())
        .text_color(theme().foreground)
        .accessibility_label(label)
        .transition_transform()
        .duration(motion::FAST)
        .active(|s| s.scale(motion::ICON_PRESS_SCALE))
        .focus_visible(|s| s.bg(theme().primary).text_color(theme().primary_foreground))
        .on_press(on_press)
        .child(labeled_icon(glyph, label).size(px(22.0)))
}

/// The top of a sheet: the way back at the left (in a page opened from another), its title in the
/// middle, the close button at the right.
fn header(title: Title, back: Option<Back>, open: Signal<bool>, close: ElementRef) -> View {
    view()
        .h(px(64.0))
        .flex_row()
        .items_center()
        .justify_center()
        // Room for the buttons at either side: a long title stops before them.
        .px(px(64.0))
        // Not on a TV: there the way back is the page's first row, which the remote reaches.
        .child(back.filter(|_| !is_tv()).map(|back| {
            let shown = back.shown.clone();
            let go = back.go.clone();
            when(move || shown(), move || {
                let go = go.clone();
                round_button(Phosphor::CaretLeft, "Back", move || go()).test_id("sheet-back").absolute().left(px(16.0))
            })
        }))
        .child(text(move || title()).number_of_lines(1).text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(theme().foreground))
        .child(round_button(Phosphor::X, "Close", move || open.set(false)).element_ref(&close).absolute().right(px(16.0)))
}

/// What is in a sheet: what does not fit scrolls, and follows a remote's focus down. In a sheet of
/// a fixed height it takes all the room under the title.
fn scrolling(full: bool, content: impl Fn() -> AnyElement + 'static) -> Scroll {
    scroll()
        .flex_shrink(1.0)
        .when(full, |v| v.flex_1())
        .child(view().px_4().gap_4().child(dynamic(move || content())))
}
