//! The home screen: the hero and the rows under it, in one scroll view that owns the page.

mod filters;
mod hero;
mod rows;

use nsh_core::prelude::*;

use crate::nav;

/// The home page: no header, the hero goes up to the top of the screen.
pub fn home() -> AnyElement {
    let on_open = nav::open_media;
    let focus = crate::tv_focus::Scope::provide();
    let page = element_ref();
    focus.set_page(page);
    // The remote starts on the hero's Play (`tv_focus::to_first`).
    crate::tv_focus::set_first(nav::Place::Home, move || focus.to_play());
    // The rows far from the screen draw no cards.
    let viewport = crate::components::RowsViewport::provide();
    let (scrolled, seen) = (crate::tv_focus::root_scroll(nav::Place::Home, page), viewport.on_scroll());
    crate::stack::page(crate::refresh::refreshable(scroll())
        .element_ref(&page)
        .on_scroll(move |event: &ScrollEvent| {
            scrolled(event);
            seen(event);
            focus.page_scrolled(event);
        })
        .flex_1()
        .scrollbar(false)
        // Made again when the page is pulled down to refresh.
        .child(dynamic(move || {
            crate::refresh::pulls();
            untracked(move || {
                view()
                    .gap_6()
                    // The hero is for the films and shows; music has rows of its own.
                    .child(dynamic(move || {
                        let music = filters::music();
                        let types = filters::home_types();
                        untracked(move || if music { view().into_element() } else { hero::hero(types, on_open).into_element() })
                    }))
                    .child(rows::rows(on_open))
                    .into_element()
            })
        }))
        // On a phone, the filters over the top of the page (a TV has them in its menu).
        .child((!crate::ui::tokens::is_tv()).then(filters::home_menu)))
}
