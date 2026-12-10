//! What a title's page tells about it (Remux's `MediaInfo`, `TagsDisplay`, `ExternalLinks`,
//! `CastRow`): the story and the facts around it, its pages elsewhere, and its cast.

use nsh_base::{button, link, theme};
use nsh_core::prelude::*;

use crate::hooks::server;
use crate::media::{ImageType, Media, MediaType, PersonKind};
use crate::nav::{self, Route};
use crate::tv_focus;
use crate::ui::tokens::{group, is_tv, is_wide, motion, secondary_text};

/// Distinct names of the people of one kind, in the order they appear in.
fn names_of(item: &Media, kind: PersonKind) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for person in item.people_of(kind) {
        if !names.contains(&person.name) {
            names.push(person.name.clone());
        }
    }
    names
}

fn plural(count: usize, noun: &str) -> String {
    if count > 1 { format!("{noun}s") } else { noun.to_string() }
}

/// A fact: what it is, and its value.
fn fact(label: String, value: String) -> View {
    view()
        .gap_1()
        .min_w(px(140.0))
        // Sharing a wrapping row's width; not `flex_1`, whose height of 0 to start from made a
        // column of them shorter than their text (the last line of a long one drawn under it).
        .flex_grow(1.0)
        .child(text(label.to_uppercase()).text_xs().text_color(theme().muted_foreground))
        .child(text(value).text_sm().text_color(theme().foreground))
}

/// A round label (a genre, a link).
fn pill(label: String) -> View {
    view().px_3().py_1().rounded_full().bg(theme().accent).child(text(label).text_xs().font_weight(FontWeight::MEDIUM).text_color(theme().foreground))
}

/// Where else a title is on the web: IMDb, TMDb, Letterboxd, Trakt, a search at Rotten Tomatoes.
/// A TV has no browser for them, so it shows none.
fn external_links(item: &Media) -> Option<View> {
    if is_tv() {
        return None;
    }
    let mut links: Vec<(&'static str, String)> = Vec::new();
    let imdb = item.external_ids.imdb.as_deref().filter(|id| !id.is_empty());
    if let Some(imdb) = imdb {
        links.push(("IMDb", format!("https://www.imdb.com/title/{imdb}/")));
    }
    // An episode's id at TMDb is not one that has a page of its own.
    if let Some(tmdb) = item.external_ids.tmdb {
        match item.media_type {
            MediaType::Movie => {
                links.push(("TMDb", format!("https://www.themoviedb.org/movie/{tmdb}")));
                links.push(("Letterboxd", format!("https://letterboxd.com/tmdb/{tmdb}")));
            }
            MediaType::Series => links.push(("TMDb", format!("https://www.themoviedb.org/tv/{tmdb}"))),
            _ => {}
        }
    }
    // Trakt takes the id of IMDb in the place of its own slug.
    if let (Some(imdb), Some(section)) = (imdb, match item.media_type {
        MediaType::Movie => Some("movies"),
        MediaType::Series => Some("shows"),
        _ => None,
    }) {
        links.push(("Trakt", format!("https://trakt.tv/{section}/{imdb}")));
    }
    if matches!(item.media_type, MediaType::Movie | MediaType::Series) {
        let title: String = url::form_urlencoded::byte_serialize(item.title.as_bytes()).collect();
        links.push(("Rotten Tomatoes", format!("https://www.rottentomatoes.com/search?search={title}")));
    }
    (!links.is_empty()).then(|| {
        view().flex_row().flex_wrap().gap_2().children(links.into_iter().map(|(label, href)| {
            link()
                .href(href)
                .px_3()
                .py_1()
                .rounded_full()
                .bg(theme().accent)
                .transition_colors()
                .duration(motion::INSTANT)
                .hover(|s| s.bg(theme().foreground.opacity(0.2)))
                .active(|s| s.bg(theme().foreground.opacity(0.2)))
                .focus_visible(|s| s.bg(theme().primary))
                .child(text(label).text_xs().font_weight(FontWeight::MEDIUM).text_color(theme().foreground))
        }))
    })
}

/// The room above each of the rows under a title's episodes (the trailers, the cast, About): on
/// a TV room for a focused card to grow into.
fn row_space() -> f32 {
    if is_tv() { 32.0 } else { 24.0 }
}

/// The facts of `item`: its age rating and length, when it came out, who made it.
fn facts(item: &Media) -> Vec<View> {
    let directors = names_of(item, PersonKind::Director);
    let writers = names_of(item, PersonKind::Writer);
    let mut facts = Vec::new();
    facts.extend(item.official_rating.clone().map(|rating| fact("Rated".into(), rating)));
    if item.runtime_seconds.is_some_and(|seconds| seconds > 0) {
        // A show's is an episode's.
        let label = if item.is_series() { "Episode length" } else { "Runtime" };
        facts.push(fact(label.into(), item.formatted_runtime()));
    }
    facts.extend(item.release_date.map(|date| fact("Released".into(), date.format("%-d %B %Y").to_string())));
    if !directors.is_empty() {
        facts.push(fact(plural(directors.len(), "Director"), directors.join(", ")));
    }
    if !writers.is_empty() {
        facts.push(fact(plural(writers.len(), "Writer"), writers.join(", ")));
    }
    if !item.studios.is_empty() {
        facts.push(fact(plural(item.studios.len(), "Studio"), item.studios.join(", ")));
    }
    facts
}

/// The tagline and the story of `item`.
fn story(item: &Media) -> View {
    view()
        .gap_4()
        .child(item.tagline.clone().map(|tagline| text(tagline).text_base().italic().text_color(secondary_text())))
        .child(item.description.clone().map(|story| text(story).text_base().line_height(px(26.0)).text_color(theme().foreground)))
}

fn genres(item: &Media) -> Option<View> {
    (!item.genres.is_empty()).then(|| view().flex_row().flex_wrap().gap_2().children(item.genres.iter().cloned().map(pill)))
}

/// About `item`, at the bottom of its page: what the hero's More info shows (the story, its
/// genres, its facts), with its pages elsewhere; the story and the facts beside each other on a
/// wide screen. `place` is its place among the page's rows: on a TV the remote comes down to it
/// (it is the last), which brings all of it on screen.
pub fn media_info(item: &Media, place: usize) -> impl IntoElement {
    let facts = facts(item);
    let wide = is_wide();
    let focus = tv_focus::Scope::current();
    let me = element_ref();
    focus.set_row(place, me);
    // A stop of the keys' own (the story is read there), on every device; up to the row above.
    view()
        .element_ref(&me)
        .test_id("about")
        .mt(px(row_space()))
        .py_2()
        .gap_3()
        .rounded_lg()
        .when(is_tv(), |v| v.mx_3())
        .focusable(true)
        .focus_visible(|s| s.bg(group()))
        .capture_keys(tv_focus::capture(&["up"]))
        .on_key_down(move |event: &nsh_core::keyboard::KeyEvent| {
            if event.key.as_ref() == "ArrowUp" {
                focus.to_row_before(place);
            }
        })
        .child(text("About").px(px(if is_tv() { 12.0 } else { 24.0 })).text_xl().font_weight(FontWeight::SEMIBOLD).text_color(theme().foreground))
        .child(
            view()
                .px(px(if is_tv() { 12.0 } else { 24.0 }))
                .pt_1()
                .gap_8()
                .when(wide, |v| v.flex_row())
                .child(
                    view()
                        .gap_4()
                        .when(wide, |v| v.flex_grow(2.0).basis(px(0.0)))
                        .child(story(item))
                        .child(genres(item))
                        .child(external_links(item)),
                )
                .child((!facts.is_empty()).then(|| {
                    view().gap_4().when(wide, |v| v.flex_1()).when(!wide, |v| v.flex_row().flex_wrap().gap_x(px(24.0))).children(facts)
                })),
        )
}

/// What the hero's More info shows of `item`, in a sheet: the story, its genres and its facts.
pub fn info_sheet_content(item: &Media) -> View {
    view()
        .px_2()
        .pb_4()
        .gap_6()
        .child(story(item))
        .child(genres(item))
        .child(view().flex_row().flex_wrap().gap_y(px(16.0)).gap_x(px(24.0)).children(facts(item)))
}

/// A trailer's card's width.
const TRAILER_WIDTH: f32 = 320.0;
/// The room between trailer cards.
const TRAILER_GAP: f32 = 16.0;

/// One of a title's trailers: one the server has, played in the app's player, or one on the web
/// (YouTube), opened in its app or the browser.
enum TrailerCard {
    Local(Media),
    Web(crate::media::Trailer),
}

/// A trailer's card: its picture with a play mark, its name and, for one on the web, where.
/// `me` is the card's view: the player gives a remote's focus back to it as it closes.
fn trailer_card(me: ElementRef, picture: Option<String>, name: String, at_web: bool, on_press: impl Fn() + 'static) -> View {
    let height = TRAILER_WIDTH * 9.0 / 16.0;
    view()
        .element_ref(&me)
        .focusable(true)
        .role(AccessibilityRole::Button)
        .label(if at_web { format!("{name} (opens YouTube)") } else { name.clone() })
        .w(px(TRAILER_WIDTH))
        .gap_1()
        .rounded_lg()
        .transition_transform()
        .duration(motion::FAST)
        .active(|s| s.scale(motion::PRESS_SCALE))
        .focus_visible(|s| s.scale(if is_tv() { 1.05 } else { 1.0 }).outline(px(3.0)).outline_offset(px(3.0)).outline_color(theme().ring))
        .on_press(move || {
            tv_focus::pressed(me);
            on_press();
        })
        .child(
            view()
                .w_full()
                .h(px(height))
                .mb_1()
                .rounded_lg()
                .overflow_hidden()
                .bg(group())
                .items_center()
                .justify_center()
                // YouTube's pictures are 4:3 with the frame letterboxed: covering a 16:9 box cuts
                // the bars off.
                .child(picture.map(|picture| image(picture).absolute().inset_0().object_fit(ResizeMode::Cover)))
                .child(
                    view()
                        .size(px(48.0))
                        .rounded_full()
                        .bg(crate::ui::tokens::scrim())
                        .items_center()
                        .justify_center()
                        .child(nsh_icon::icon(nsh_icon_phosphor::Phosphor::PlayFill).size(px(22.0)).text_color(theme().foreground)),
                ),
        )
        .child(text(name).text_sm().font_weight(FontWeight::MEDIUM).number_of_lines(2).text_color(theme().foreground))
        .child(at_web.then(|| text("YouTube").text_xs().text_color(theme().muted_foreground)))
}

/// The start of `item`'s story under the hero on a small screen (a phone: its hero has no room
/// for it), three lines of it, and More, which opens the story and the facts in a sheet, as the
/// hero's More info does on a wide screen. None without a story.
pub fn story_teaser(item: &Media) -> Option<View> {
    let story = item.description.clone().filter(|story| !story.trim().is_empty())?;
    let open = signal(false);
    let item = item.clone();
    let title = item.title.clone();
    // All of it opens the sheet, not only More: a story is what a finger goes for.
    Some(
        view()
            .px_6()
            .pt_4()
            .child(
                button()
                    .gap_1()
                    .items_start()
                    .rounded_md()
                    .accessibility_label(format!("More about {title}"))
                    .active(|s| s.opacity(0.6))
                    .focus_visible(|s| s.outline(px(2.0)).outline_offset(px(4.0)).outline_color(theme().ring))
                    .on_press(move || open.set(true))
                    .child(text(story).text_sm().line_height(px(22.0)).number_of_lines(3u32).text_color(theme().foreground))
                    .child(text("More").text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme().muted_foreground)),
            )
            .child(crate::ui::sheet_full(open, title, move || info_sheet_content(&item))),
    )
}

/// The trailers of `item` in a row: the server's own first (played in the player, with the
/// title's picture: they have none of their own), then those on YouTube (opened in YouTube's
/// app on a TV, in the browser elsewhere). `place` is the row's place on the page, for the remote.
pub fn trailers_row(item: &Media, place: usize) -> Option<impl IntoElement> {
    if item.trailers.is_empty() && item.local_trailers == 0 {
        return None;
    }
    let (id, has_local, web) = (item.id, item.local_trailers > 0, item.trailers.clone());
    let title_picture = server()
        .image_url_at(item, ImageType::Backdrop, (TRAILER_WIDTH * pixel_ratio()).ceil() as u32)
        .or_else(|| server().image_url(item, ImageType::Poster));
    let local = resource(move || has_local.then_some(()), move |(), _| async move { server().local_trailers(id).await.map_err(|error| error.to_string()) });
    let focus = tv_focus::Scope::current();
    Some(dynamic(move || {
        // Made once the server's are in (or could not be had): the row does not change under the
        // remote's focus.
        let local = match local.get() {
            Some(found) => found,
            None if has_local && local.error().is_none() => return view().into_element(),
            None => Vec::new(),
        };
        let cards: Vec<TrailerCard> = local.into_iter().map(TrailerCard::Local).chain(web.iter().cloned().map(TrailerCard::Web)).collect();
        if cards.is_empty() {
            return view().into_element();
        }
        let title_picture = title_picture.clone();
        untracked(move || trailers(cards, title_picture, place, focus).into_element())
    }))
}

/// The row of `cards`.
fn trailers(cards: Vec<TrailerCard>, title_picture: Option<String>, place: usize, focus: tv_focus::Scope) -> View {
    let count = cards.len();
    let height = TRAILER_WIDTH * 9.0 / 16.0;
    let row = element_ref();
    let arrows = crate::ui::RowArrows::new(row);
    // On a TV: the trailer with the remote's focus, and the row's glides to the ones around.
    let focused = signal(0usize);
    let glide = crate::glide::Glide::new(row, true);
    let cards = cards.into_iter().enumerate().map(move |(at, card)| {
        let me = element_ref();
        if at == 0 {
            focus.set_row(place, me);
        }
        let card = match card {
            TrailerCard::Local(trailer) => {
                let name = trailer.title.clone();
                trailer_card(me, title_picture.clone(), name, false, move || crate::pages::player::play(trailer.clone()))
            }
            TrailerCard::Web(trailer) => {
                let url = trailer.url.clone();
                trailer_card(me, trailer.picture(), trailer.name.clone(), true, move || {
                    let _ = open_url(url.clone());
                })
            }
        };
        card.on_focus(move || {
            if focused.with_untracked(|focused| *focused != at) {
                focused.set(at);
            }
            if is_tv() {
                glide.show_neighbours(at, count, TRAILER_WIDTH, TRAILER_GAP, 24.0);
            } else if crate::ui::tokens::keys_now() {
                me.reveal(RevealOptions::default().horizontal(ScrollAlignment::Nearest).vertical(ScrollAlignment::Nearest));
            }
        })
    });
    let scroll = scroll()
        .element_ref(&row)
        .horizontal()
        .scrollbar(false)
        .on_scroll(move |event: &ScrollEvent| {
            arrows.scrolled(event);
            glide.scrolled(event);
        })
        .child(view().flex_row().gap(px(TRAILER_GAP)).px_6().py_3().children(cards));
    view()
        .pt(px(row_space()))
        .gap_3()
        .test_id("trailers")
        .child(text("Trailers").px_6().text_xl().font_weight(FontWeight::SEMIBOLD).text_color(theme().foreground))
        .child(arrows.around(
            scroll,
            move || count as f32 * (TRAILER_WIDTH + TRAILER_GAP) - TRAILER_GAP + 48.0,
            (12.0, height),
            TRAILER_WIDTH + TRAILER_GAP,
            |_| {},
        ))
        // Up and down to the rows around; right on the last trailer stays there.
        .capture_keys(tv_focus::row_capture(move || focused.get() + 1 >= count))
        .on_key_down(tv_focus::row_keys(focus, place))
}

/// How many of the cast to show; the rest is mostly bit parts.
const CAST_LIMIT: usize = 30;

/// The cast of `item`: round portraits, the name and the part, opening the person's page.
/// `place` is the row's place on the page, for the remote.
pub fn cast_row(item: &Media, place: usize) -> Option<impl IntoElement> {
    let cast: Vec<_> = item.people_of(PersonKind::Actor).take(CAST_LIMIT).cloned().collect();
    if cast.is_empty() {
        return None;
    }
    let focus = tv_focus::Scope::current();
    let server = server();
    // On a TV: the person with the remote's focus, and the row's glides to the ones around.
    let count = cast.len();
    let focused = signal(0usize);
    let row = element_ref();
    let glide = crate::glide::Glide::new(row, true);
    Some(
        view()
            .pt(px(row_space()))
            .gap_3()
            .test_id("cast")
            .child(text("Cast").px_6().text_xl().font_weight(FontWeight::SEMIBOLD).text_color(theme().foreground))
            .child(
                scroll().element_ref(&row).horizontal().scrollbar(false).on_scroll(move |event: &ScrollEvent| glide.scrolled(event)).child(view().flex_row().gap_4().px_6().py_3().children(cast.into_iter().enumerate().map(move |(at, person)| {
                    let portrait = server.person_image_url(&person);
                    let initial = person.name.chars().next().map(String::from).unwrap_or_default();
                    let (id, name) = (person.id, person.name.clone());
                    let me = element_ref();
                    let card = view()
                        .element_ref(&me)
                        .focusable(true)
                        .role(AccessibilityRole::Button)
                        .label(person.name.clone())
                        .w(px(96.0))
                        .items_center()
                        .gap_1()
                        .rounded_lg()
                        .transition_transform()
                        .duration(motion::FAST)
                        .active(|s| s.scale(motion::PRESS_SCALE))
                        .focus_visible(|s| s.scale(1.08))
                        .on_press(move || nav::push(Route::Person { id, name: name.clone() }))
                        .child(
                            view()
                                .size(px(96.0))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(group())
                                .items_center()
                                .justify_center()
                                .child(match portrait {
                                    Some(url) => image(url).size_full().object_fit(ResizeMode::Cover).into_element(),
                                    None => text(initial).text_2xl().font_weight(FontWeight::SEMIBOLD).text_color(theme().muted_foreground).into_element(),
                                }),
                        )
                        .child(text(person.name.clone()).mt_1().text_sm().font_weight(FontWeight::MEDIUM).number_of_lines(1).text_center().text_color(theme().foreground))
                        .child(person.role.clone().map(|role| text(role).text_xs().number_of_lines(1).text_center().text_color(theme().muted_foreground)));
                    let card = card.on_focus(move || {
                        if focused.with_untracked(|focused| *focused != at) {
                            focused.set(at);
                        }
                        if is_tv() {
                            glide.show_neighbours(at, count, 96.0, 16.0, 24.0);
                        } else if crate::ui::tokens::keys_now() {
                            me.reveal(RevealOptions::default().horizontal(ScrollAlignment::Nearest).vertical(ScrollAlignment::Nearest));
                        }
                    });
                    if at == 0 {
                        focus.set_row(place, me);
                    }
                    card
                }))),
            )
            // Up and down to the rows around; right on the last person stays there.
            .capture_keys(tv_focus::row_capture(move || focused.get() + 1 >= count))
            .on_key_down(tv_focus::row_keys(focus, place)),
    )
}
