//! A title's page (Remux's `MediaDetailView`): its hero, what it is about, its seasons and
//! episodes for a show, and its cast. It opens with what a list loaded of the title, and the page's
//! own request (with the cast) replaces that when it is there.

pub mod seasons;

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use nsh_icon::labeled_icon;
use nsh_icon_phosphor::Phosphor;
use uuid::Uuid;

use crate::components::{cast_row, hero_item, media_info, story_teaser, trailers_row, HeroKind};
use crate::hooks::server;
use crate::media::{self, Media, MediaType};
use crate::nav;
use crate::tv_focus;
use crate::ui::{self, tokens::{is_tv, is_wide, motion, scrim}};

/// The height of the page's hero: a phone shows the story just below it (Remux: 60% of the screen,
/// `lg:min-h-140` on a wide one).
fn hero_height() -> f32 {
    if is_wide() { 560.0 } else { crate::ui::tokens::screen().height.0 * 0.6 }
}

/// The page of the title `id`.
pub fn detail(id: Uuid) -> AnyElement {
    let focus = tv_focus::Scope::provide();
    let page = element_ref();
    focus.set_page(page);
    // Loaded again when the title was watched, or pulled to refresh: not on another title's change
    // (a trailer that played), which would make the hero again and leave the remote's focus on
    // Play, and not when it was favorited or put on the watchlist, which the hero shows by itself.
    let changes = signal(0u32);
    let details = resource(
        move || Some((changes.get(), crate::refresh::pulls())),
        move |_, _| async move { server().media_details(id).await.map_err(|error| error.to_string()) },
    );
    let seen = crate::user_data::seq_now();
    effect(move || {
        let last = crate::user_data::last();
        // A mark while the title loads: what comes in may be from before it.
        if last.seq != seen && last.ids.contains(&id) && (last.mark.is_none() || untracked(|| details.loading())) {
            changes.update(|changes| *changes += 1);
        }
    });
    let item = move || details.get().flatten().or_else(|| media::recent(id));
    let there = computed(move || item().is_some());
    // What is under the hero does not show what the viewer marked: it is made again when the title
    // itself changed or the page was pulled, not when it was watched (the trailers went
    // and came back while they loaded again, and a show went back from the chosen season).
    let under = computed(move || {
        let title = item().map(|item| Media { user_data: None, watchlist: false, ..item });
        (title, details.get().flatten().is_some(), crate::refresh::pulls())
    });
    crate::stack::page(
        view()
            .flex_1()
            .bg(theme().background)
            .child(
                crate::refresh::refreshable(scroll()).flex_1().scrollbar(false).element_ref(&page).on_scroll(move |event: &ScrollEvent| focus.page_scrolled(event)).child(dynamic(move || match there.get() {
                    true => view()
                        .pb(crate::ui::tokens::bottom_room(140.0))
                        .child(view().w_full().h(px(hero_height())).child(dynamic(move || {
                            item().map(|item| untracked(move || hero_item(item, HeroKind::Page, true, nav::open_media).into_element()))
                        })))
                        .child(dynamic(move || {
                            let (title, full, _) = under.get();
                            title.map(|title| untracked(move || under_hero(title, full).into_element()))
                        }))
                        .into_element(),
                    false => match details.error() {
                        Some(error) => ui::empty(format!("Could not load it: {error}")).pt(px(120.0)).into_element(),
                        None if details.loading() => view().h(px(400.0)).items_center().justify_center().child(ui::spinner()).into_element(),
                        None => ui::empty("Not found").pt(px(120.0)).into_element(),
                    },
                })),
            )
            // The way back on a phone; a TV has its remote's Back.
            .child((!is_tv()).then(back_button)),
    )
}

/// A round glass Back at the top left, over the hero.
fn back_button() -> impl IntoElement {
    view().absolute().top_0().left_0().pt_safe_area_plus(px(12.0)).pl(px(16.0)).child(
        button()
            .size(px(40.0))
            .rounded_full()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(theme().border)
            .bg(scrim())
            .text_color(theme().foreground)
            .test_id("page-back")
            .accessibility_label("Back")
            .transition_transform()
            .duration(motion::FAST)
            .active(|s| s.scale(motion::ICON_PRESS_SCALE))
            .on_press(|| { crate::stack::back(); })
            .child(labeled_icon(Phosphor::CaretLeft, "Back").size(px(22.0))),
    )
}

/// The page of `item` under its hero: `full` once its own request is in (which brings the cast).
fn under_hero(item: Media, full: bool) -> impl IntoElement {
    let series = item.is_series();
    view()
        // A phone's hero has no room for the story: its start under it, with More.
        .child((!is_wide()).then(|| story_teaser(&item)).flatten())
        // What to watch first (a show's episodes, the trailers, the cast); what it is about at
        // the bottom, as the hero's More info has it. The remote's rows: the seasons (0), their
        // episodes (1), the trailers (2), the cast (3), about it (4).
        .child(series.then(|| seasons::seasons(item.clone(), 0)))
        .child(full.then(|| trailers_row(&item, 2)).flatten())
        .child(full.then(|| cast_row(&item, 3)).flatten())
        .child(media_info(&item, 4))
        .child((item.media_type == MediaType::Episode).then(|| view()))
}
