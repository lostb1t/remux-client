//! A show's seasons and the episodes of one (Remux's `MediaDetailSeason`, `SeasonEpisodes`): it
//! opens at the season the viewer is in, the one of the episode that is next.

use nsh_base::theme;
use nsh_core::keyboard::KeyEvent;
use nsh_core::prelude::*;
use uuid::Uuid;

use crate::hooks::server;
use crate::media::{Media, MediaType};
use crate::nav::{self, Route};
use crate::server::MediaQuery;
use crate::tv_focus;
use crate::ui::{self, tokens::{group, is_tv, motion, track}};

/// The season a show's page is to open at, when it was opened for one (a season, an episode's
/// link to its show): the show and the season.
#[derive(Clone, Copy, Default, PartialEq)]
struct OpenAt(Option<(Uuid, Uuid)>);

/// The page of `series` that opens next opens at `season`.
pub fn open_at(series: Uuid, season: Uuid) {
    global::<OpenAt>().set(OpenAt(Some((series, season))));
}

/// An episode card's width.
const EPISODE_WIDTH: f32 = 220.0;

/// The seasons of `series` and the episodes of the chosen one; `place` is the seasons' place among
/// the rows of the page, for the remote, and `place + 1` the episodes'.
pub fn seasons(series: Media, place: usize) -> impl IntoElement {
    let series_id = series.id;
    // Opened for a season: that one, once (the next page of this show opens as usual).
    let wanted = untracked(|| global::<OpenAt>().get().0).filter(|(show, _)| *show == series_id).map(|(_, season)| season);
    if wanted.is_some() {
        global::<OpenAt>().set(OpenAt(None));
    }
    let seasons = resource(|| Some(()), move |(), _| async move {
        // All of them: a long show has more than a page of the default 25 (Remux misses those).
        let query = MediaQuery::builder().parent(series_id).types(vec![MediaType::Season]).limit(200).build();
        server().media(&query).await.map_err(|error| error.to_string())
    });
    // Asked again when something of the show was watched: the next episode may be in the
    // next season by then.
    let changes = signal(0u32);
    let seen = crate::user_data::seq_now();
    effect(move || {
        let last = crate::user_data::last();
        if last.seq != seen && last.mark.is_none() && last.ids.contains(&series_id) {
            changes.update(|changes| *changes += 1);
        }
    });
    let next = resource(move || Some(changes.get()), move |_, _| {
        let series = series.clone();
        async move { Ok::<_, String>(server().nextup(&series).await.ok().and_then(|items| items.into_iter().next())) }
    });
    // The season of the next episode, once known: the same one again leaves the chosen season be.
    let next_season = computed(move || next.get().map(|next| next.and_then(|episode| episode.season_id)));
    view().pt(px(24.0 - ui::FOCUS_RING_ROOM)).gap_4().child(dynamic(move || {
        let (Some(list), Some(next_season)) = (seasons.get(), next_season.get()) else {
            return match seasons.error() {
                Some(error) => ui::menu_note(format!("Could not load the seasons: {error}")).into_element(),
                None => view().h(px(200.0)).items_center().justify_center().child(ui::spinner()).into_element(),
            };
        };
        if list.is_empty() {
            return view().into_element();
        }
        let current = wanted.or(next_season).filter(|id| list.iter().any(|season| season.id == *id));
        untracked(move || season_episodes(list, current, place).into_element())
    }))
}

fn season_episodes(seasons: Vec<Media>, current: Option<Uuid>, place: usize) -> impl IntoElement {
    let first = seasons.first().map(|season| season.id);
    let selected = signal(current.or(first).unwrap_or_default());
    let focus = tv_focus::Scope::current();
    let options: Vec<(Uuid, &'static str)> =
        seasons.iter().map(|season| (season.id, &*Box::leak(season.title.clone().into_boxed_str()))).collect();
    // The room the chips leave for their focus ring makes up the gap around them.
    view()
        .gap(px(16.0 - ui::FOCUS_RING_ROOM))
        .child({
            let row = element_ref();
            // The remote comes into the seasons at the chosen one; up and down go to the rows
            // around them (Android went past them, from Play to the episodes and back).
            let chosen = move |chip: ElementRef| focus.set_row(place, chip);
            scroll()
                .element_ref(&row)
                .test_id("seasons")
                .horizontal()
                .scrollbar(false)
                .capture_keys(tv_focus::capture(&["up", "down"]))
                .on_key_down(move |event: &KeyEvent| match event.key.as_ref() {
                    "ArrowDown" => {
                        focus.to_row_after(Some(place));
                    }
                    "ArrowUp" => {
                        focus.to_row_before(place);
                    }
                    _ => {}
                })
                .child(view().px_6().py(px(ui::FOCUS_RING_ROOM)).child(ui::chips(options, move || selected.get(), move |season| selected.set(season), Some(row), chosen)))
        })
        .child(episodes(selected, place + 1, focus))
}

/// The episodes of the season `selected` says, in a row. Another season fades the row out, and in
/// again with its episodes once they are there: the row is not emptied while they load (the page
/// under it jumped up and down).
fn episodes(selected: Signal<Uuid>, place: usize, focus: tv_focus::Scope) -> impl IntoElement {
    let list = resource(
        move || Some((selected.get(), crate::user_data::last().seq)),
        move |(season, _), _| async move {
            let query = MediaQuery::builder().parent(season).types(vec![MediaType::Episode]).limit(500).build();
            server().media(&query).await.map_err(|error| error.to_string())
        },
    );
    // What the row shows: the episodes of the season before, until the new ones are in.
    let shown = signal(Vec::<Media>::new());
    let opacity = animated_value(1.0);
    let row = element_ref();
    let arrows = ui::RowArrows::new(row);
    // On a TV: the episode with the remote's focus, and the row's glides to the ones around it.
    let focused = signal(0usize);
    let glide = crate::glide::Glide::new(row, true);
    let count = move || shown.with(Vec::len);
    let still = reduce_motion();
    // Out as soon as another season is chosen.
    let first_season = untracked(|| selected.get());
    effect(move || {
        if selected.get() != first_season && !still {
            opacity.timing(0.0, motion::INSTANT, Easing::EaseOut);
        }
    });
    // In with the new ones.
    effect(move || {
        let Some(found) = list.get() else { return };
        untracked(|| {
            let other_season = shown.with(|shown| shown.first().map(|episode| episode.season_id) != found.first().map(|episode| episode.season_id));
            shown.set(found);
            if other_season {
                row.scroll_to_offset(px(0.0), false);
                focused.set(0);
            }
            if !still {
                opacity.timing(1.0, motion::FAST, Easing::EaseOut);
            }
        });
    });
    view()
        .bind_opacity(&opacity)
        // Up and down to the rows around; right on the last episode stays there.
        .capture_keys(tv_focus::row_capture(move || focused.get() + 1 >= count()))
        .on_key_down(tv_focus::row_keys(focus, place))
        .child(arrows.around(
            scroll()
                .element_ref(&row)
                .horizontal()
                .scrollbar(false)
                .on_scroll(move |event: &ScrollEvent| {
                    arrows.scrolled(event);
                    glide.scrolled(event);
                })
                .child(
                view().flex_row().gap_4().px_6().py(px(12.0)).child(each(
                    move || shown.get(),
                    |episode: &Media| episode.id,
                    move |episode, at| {
                        let me = element_ref();
                        let card = episode_card(episode.get_untracked(), me).on_focus(move || {
                            let now = at.get_untracked();
                            if focused.with_untracked(|focused| *focused != now) {
                                focused.set(now);
                            }
                            if is_tv() {
                                glide.show_neighbours(now, untracked(count), EPISODE_WIDTH, 16.0, 24.0);
                            } else if crate::ui::tokens::keys_now() {
                                me.reveal(RevealOptions::default().horizontal(ScrollAlignment::Nearest).vertical(ScrollAlignment::Nearest));
                            }
                        });
                        if at.get_untracked() == 0 {
                            focus.set_row(place, me);
                        }
                        card
                    },
                )),
            ),
            move || shown.with(|shown| shown.len() as f32 * (EPISODE_WIDTH + 16.0) - 16.0 + 2.0 * 24.0),
            (12.0, EPISODE_WIDTH * 9.0 / 16.0),
            EPISODE_WIDTH + 16.0,
            |_| {},
        ).test_id("episodes"))
}

/// An episode: its still, its number, its title and the start of its story; how far it was
/// watched under the still.
fn episode_card(episode: Media, me: ElementRef) -> View {
    let still = server().still_url(&episode, (EPISODE_WIDTH * pixel_ratio()).ceil() as u32);
    let progress = episode.progress();
    let (media_type, id) = (episode.media_type.clone(), episode.id);
    view()
        .element_ref(&me)
        .focusable(true)
        .role(AccessibilityRole::Button)
        .label(episode.title.clone())
        .w(px(EPISODE_WIDTH))
        .rounded_lg()
        .overflow_hidden()
        .bg(group())
        .transition_transform()
        .duration(motion::FAST)
        .active(|s| s.scale(motion::PRESS_SCALE))
        .focus_visible(move |s| s.scale(if is_tv() { 1.05 } else { 1.0 }).outline(px(3.0)).outline_offset(px(3.0)).outline_color(theme().ring))
        .on_press(move || {
            crate::tv_focus::pressed(me);
            nav::push(Route::MediaDetail { media_type: media_type.clone(), id });
        })
        .on_long_press({
            let episode = episode.clone();
            move |_: &PressEvent| crate::components::open_item_menu(episode.clone())
        })
        .child(
            view()
                .w_full()
                .h(px(EPISODE_WIDTH * 9.0 / 16.0))
                .bg(ui::tokens::skeleton())
                .child(still.map(|url| image(url).size_full().object_fit(ResizeMode::Cover)))
                .child(progress.map(|progress| {
                    view()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(4.0))
                        .bg(track())
                        .child(view().h_full().w(nsh_core::geometry::relative(progress as f32 / 100.0)).bg(theme().primary))
                })),
        )
        .child(
            view()
                .p_4()
                .gap_1()
                .child(episode.index_number.map(|number| {
                    text(format!("EPISODE {number}")).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme().muted_foreground)
                }))
                .child(text(episode.title.clone()).text_sm().font_weight(FontWeight::SEMIBOLD).number_of_lines(2).text_color(theme().foreground))
                .child(episode.description.clone().map(|story| text(story).text_xs().number_of_lines(4).text_color(theme().muted_foreground))),
        )
}
