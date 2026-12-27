//! A titled row of cards that scrolls sideways (Remux's `GenericMediaList`, horizontal): the rows
//! of Home, and of a title's, a person's and a collection's page.

use nsh_base::theme;
use nsh_core::keyboard::{KeyCapture, KeyEvent};
use nsh_core::prelude::*;
use nsh_icon::icon;
use nsh_icon_phosphor::Phosphor;

use crate::hooks::server;
use crate::media::{CardVariant, Media};
use crate::nav::{self, Route};
use crate::server::{self as api, MediaQuery};
use crate::tv_focus;
use crate::ui::{self, tokens::is_tv};

/// The room below a row's cards, for a poster that grows with the remote's focus.
const FOCUS_ROOM: f32 = 16.0;

/// Whether rows leave out the cards far from the screen: Android's GPU (`RowsViewport`).
const WINDOWED: bool = cfg!(target_os = "android");

/// The part of a page that is on screen, for the rows on it: the page's scroll offset and height,
/// and where its rows start on it (in points). A page with many rows provides it; a row away from
/// the screen draws no cards.
///
/// PERFORMANCE: Android keeps on the GPU the picture of every view it draws, on screen or not (a
/// scroll view draws all of its children), and once those of a page are more than it keeps there
/// (about 60 posters on a 1080p TV), each frame uploads them all again: a TV went from 17 ms a
/// frame to 100 ms and more once a few rows had been scrolled through, until the app was started
/// again. A card that is not drawn (invisible) leaves its picture out; it comes back from the
/// memory cache when it shows again.
#[derive(Clone, Copy)]
pub struct RowsViewport {
    /// The page's scroll offset and height.
    pub page: Signal<(f32, f32)>,
    /// Where the rows start on the page.
    pub origin: Signal<f32>,
}

impl RowsViewport {
    /// A viewport for the page being made, provided to what it makes.
    pub fn provide() -> RowsViewport {
        let viewport = RowsViewport { page: signal((0.0, crate::ui::tokens::screen().height.0)), origin: signal(0.0) };
        provide_context(viewport);
        viewport
    }

    /// What the page's scroll view calls as it scrolls.
    pub fn on_scroll(self) -> impl Fn(&ScrollEvent) + Copy + 'static {
        move |event: &ScrollEvent| {
            let page = (event.offset.y.0, event.size.height.0);
            if self.page.with_untracked(|now| *now != page) {
                self.page.set(page);
            }
        }
    }

    /// What the view the rows are in calls as it is laid out: where they start on the page (the
    /// view's parent is the page's content).
    pub fn rows_at(self) -> impl Fn(&Bounds<Points>) + Copy + 'static {
        move |bounds: &Bounds<Points>| {
            if self.origin.with_untracked(|origin| *origin != bounds.origin.y.0) {
                self.origin.set(bounds.origin.y.0);
            }
        }
    }

    /// Whether a row at `top`, `height` high (from where the rows start), is on screen or within
    /// a quarter of a screen of it (the rows the remote goes to next are).
    fn near(self, top: f32, height: f32) -> bool {
        if !WINDOWED {
            return true;
        }
        let (offset, screen) = self.page.get();
        let top = self.origin.get() + top;
        top + height > offset - screen / 4.0 && top < offset + screen * 1.25
    }
}

/// The room between a row's title and its cards: on a TV what a focused poster grows into (6% of
/// it, about 12 points), on a phone a little.
fn top_room() -> f32 {
    if is_tv() { 12.0 } else { 6.0 }
}

/// Two rows of placeholders while what rows there are is asked for.
pub fn row_skeletons() -> impl IntoElement {
    let (width, height) = ui::card_size(CardVariant::Poster);
    view().gap_6().children((0..2).map(move |_| {
        view()
            .gap_3()
            .child(ui::skeleton_box(px(160.0).into(), px(20.0).into()).ml_6())
            .child(
                view()
                    .flex_row()
                    .gap(px(ui::card_gap()))
                    .pl_6()
                    .overflow_hidden()
                    .children((0..8).map(move |_| ui::skeleton_box(px(width).into(), px(height).into()))),
            )
    }))
}

/// A row's title: with `all`, a press opens the page with everything the row is of. For a finger or
/// the mouse only: the keys and the remote go from row to row by the cards, past the titles.
fn row_title(title: String, all: Option<Route>) -> AnyElement {
    let label = text(title.clone()).text_xl().font_weight(FontWeight::SEMIBOLD).text_color(theme().foreground);
    let Some(all) = all else {
        return label.px_6().into_element();
    };
    view()
        .self_start()
        .max_w(relative(1.0))
        .px_6()
        .flex_row()
        .items_center()
        .gap_1()
        .focusable(false)
        .role(AccessibilityRole::Link)
        .label(title)
        .test_id("row-title")
        .cursor_pointer()
        .hover(|s| s.opacity(0.8))
        .active(|s| s.opacity(0.6))
        .on_press(move || nav::push(all.clone()))
        .child(label.flex_shrink(1.0).min_w(px(0.0)).number_of_lines(1))
        // What says it can be pressed; not on a TV, whose remote cannot.
        .child((!is_tv()).then(|| icon(Phosphor::CaretRight).size(px(16.0)).text_color(theme().muted_foreground)))
        .into_element()
}

/// A titled row of the items of `query`, in cards of `variant`: gone once it turns out to have
/// nothing. `place` is its place among the rows of a page, for the remote (`None`: no stop of its
/// own). `caption` puts the name and year under each card (music has them always).
pub fn media_row(title: String, query: MediaQuery, variant: CardVariant, place: Option<usize>, caption: bool, all: Option<Route>, on_open: impl Fn(Media) + Copy + 'static) -> View {
    let (width, height) = ui::card_size(variant);
    let focus = tv_focus::Scope::current();
    // The pages loaded so far: `None` until the first is in.
    let items = signal(None::<Vec<Media>>);
    let more = stored(true);
    let loading = stored(false);
    let page = query.limit;
    let load = move || {
        if loading.with(|loading| *loading) || !more.with(|more| *more) {
            return;
        }
        loading.with(|loading| *loading = true);
        let offset = items.with_untracked(|items| items.as_ref().map_or(0, Vec::len)) as u32;
        let query = MediaQuery { offset, ..query.clone() };
        spawn(async move {
            let found = api::get_media_cached(server(), &query).await.unwrap_or_default();
            more.with(|more| *more = found.len() as u32 >= page && page > 0);
            loading.with(|loading| *loading = false);
            items.update(|items| items.get_or_insert_with(Vec::new).extend(found));
        });
    };
    load();
    let count = move || items.with(|items| items.as_ref().map_or(0, Vec::len));
    let caption = caption || variant == CardVariant::Square;
    let loaded = move || items.with(|items| items.is_some());
    // The first card on screen, the card with the focus, and where the row is on its page (top and
    // height): the cards far from the screen and from the focus are not drawn (`RowsViewport`). The
    // focus's: a held arrow goes faster than the row scrolls, and a card not drawn takes no focus.
    let first = signal(0usize);
    let focused = signal(0usize);
    let frame = signal(None::<(f32, f32)>);
    let viewport = use_context::<RowsViewport>();
    let row_near = move || match (viewport, frame.get()) {
        (Some(viewport), Some((top, height))) => viewport.near(top, height),
        _ => true,
    };
    let on_screen = ((crate::ui::tokens::screen().width.0 / (width + ui::card_gap())).ceil() as usize).max(1);
    // How many cards past those on screen are drawn, on each side: a remote moves one at a time,
    // a finger flings past several in a frame.
    let drawn_past = if is_tv() { 2 } else { on_screen };
    let card_drawn = move |at: usize| {
        if !WINDOWED {
            return true;
        }
        let (first, focused) = (first.get(), focused.get());
        let on_screen_now = at + drawn_past >= first && at <= first + on_screen + drawn_past;
        // A screen either way of the focus: where it goes next is drawn before the row scrolls.
        let near_focus = at + on_screen + drawn_past >= focused && at <= focused + on_screen + drawn_past;
        // The first is where up and down go to (`tv_focus`), from wherever the row is.
        at == 0 || on_screen_now || near_focus
    };
    // The row's scroll view and where it is scrolled to.
    let row = element_ref();
    let offset = stored(0.0_f32);
    let arrows = ui::RowArrows::new(row);
    // On a TV the row glides to the next card (`glide`), as the page does from row to row.
    let glide = crate::glide::Glide::new(row, true);
    // The card at `at` has the remote's focus: the cards on either side of it show whole too.
    let show_neighbours = move |at: usize| glide.show_neighbours(at, count(), width, ui::card_gap(), 24.0);
    view()
        .style_when(move || loaded() && count() == 0, |s| s.hidden())
        .on_layout(move |bounds: &Bounds<Points>| {
            let now = Some((bounds.origin.y.0, bounds.size.height.0));
            if frame.with_untracked(|frame| *frame != now) {
                frame.set(now);
            }
        })
        // Up and down go to the first card of the row above or below (or Play above the first),
        // not to the card nearest to the one with the focus. Right on the last card stays there
        // (Android would go on to whatever is nearest, in the row above), and asks for the next
        // page if there is one. On every device: a keyboard's arrows do the same.
        .capture_keys({
            let up_down = place.is_some();
            move || {
                let last = focused.get() + 1 >= count();
                match (up_down, last) {
                    (true, true) => tv_focus::capture(&["up", "down", "right"]),
                    (true, false) => tv_focus::capture(&["up", "down"]),
                    (false, true) => tv_focus::capture(&["right"]),
                    (false, false) => KeyCapture::None,
                }
            }
        })
        .on_key_down({
            let load = load.clone();
            move |event: &KeyEvent| match (event.key.as_ref(), place) {
                ("ArrowDown", Some(place)) => {
                    focus.to_row_after(Some(place));
                }
                ("ArrowUp", Some(place)) => {
                    focus.to_row_before(place);
                }
                ("ArrowRight", _) => load(),
                _ => {}
            }
        })
        .child(row_title(title, all))
        .child(
            when(move || !loaded(), move || {
                view()
                    .flex_row()
                    .gap(px(ui::card_gap()))
                    .pl_6()
                    .pt(px(top_room())).pb(px(FOCUS_ROOM))
                    .overflow_hidden()
                    .children((0..8).map(move |_| ui::skeleton_box(px(width).into(), px(height).into())))
            })
            .otherwise(move || {
                // A plain scroll view with the cards of the row (a page of them, as in Remux), not
                // a `list`: the remote goes to a row's first card, which a list that
                // reuses its cells for other items has no fixed view of.
                let load = load.clone();
                let stride = width + ui::card_gap();
                let length = move || count() as f32 * stride - ui::card_gap() + 2.0 * 24.0;
                // More cards when an arrow moves the row near its end, as when it comes to rest.
                let moved = {
                    let load = load.clone();
                    move |to: f32| {
                        if to + 3.0 * crate::ui::tokens::screen().width.0 >= length() {
                            load();
                        }
                    }
                };
                let scroll = scroll()
                    .element_ref(&row)
                    .horizontal()
                    .scrollbar(false)
                    .on_scroll(move |event: &ScrollEvent| {
                        offset.with(|offset| *offset = event.offset.x.0);
                        arrows.scrolled(event);
                        glide.scrolled(event);
                        let now = (event.offset.x.0.max(0.0) / (width + ui::card_gap())) as usize;
                        if first.with_untracked(|first| *first != now) {
                            first.set(now);
                        }
                    })
                    .style_when(move || !row_near(), |s| s.invisible())
                    // More cards when the row comes to rest within two screens of its end (Remux
                    // asks for the next page while scrolling).
                    .on_scroll_end(move |at: &Point<Points>| {
                        let length = count() as f32 * (width + ui::card_gap());
                        if at.x.0 + 3.0 * crate::ui::tokens::screen().width.0 >= length {
                            load();
                        }
                    })
                    .h(px(height + top_room() + FOCUS_ROOM + if caption { 44.0 } else { 0.0 }))
                    .child(
                        view()
                            .flex_row()
                            .gap(px(ui::card_gap()))
                            .px_6()
                            .pt(px(top_room())).pb(px(FOCUS_ROOM))
                            .child(each(
                                move || items.get().unwrap_or_default(),
                                |media: &Media| media.id,
                                move |media, at| {
                                    // The row's first card is where the remote comes in.
                                    let me = element_ref();
                                    if let (Some(place), 0) = (place, at.get_untracked()) {
                                        focus.set_row(place, me);
                                    }
                                    // The name and year under the picture (Remux's `caption`).
                                    let card = if caption {
                                        ui::captioned_card(me, move || Some(media.get()), variant, on_open)
                                    } else {
                                        ui::media_card(me, move || Some(media.get()), variant, on_open)
                                    };
                                    card.on_focus(move || {
                                        let now = at.get_untracked();
                                        if focused.with_untracked(|focused| *focused != now) {
                                            focused.set(now);
                                        }
                                        if is_tv() {
                                            show_neighbours(now);
                                        } else if crate::ui::tokens::keys_now() {
                                            // The keys went there: in view (a click is already).
                                            me.reveal(RevealOptions::default().horizontal(ScrollAlignment::Nearest).vertical(ScrollAlignment::Nearest));
                                        }
                                    })
                                    .style_when(move || !card_drawn(at.get()), |s| s.invisible())
                                },
                            )),
                    );
                arrows.around(scroll, length, (top_room(), height), stride, moved)
            }),
        )
}
