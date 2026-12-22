//! What the viewer did to an item (watched part of it, all of it, marked it, favorited it),
//! told to what is on screen, so it shows without the page being opened again.
//!
//! One change at a time, in a global signal: what shows an item reads [`last`] in a binding or
//! effect, and decides whether the change touches it.

use nsh_core::prelude::*;
use uuid::Uuid;

/// What the viewer put on an item or took off it: a flag, which changes nothing else of it. What
/// shows it takes it from here, with nothing to load again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Favorite(bool),
    Watchlist(bool),
}

/// The last change: which items it touched (the item, and the season and the show it is in),
/// and a number that goes up with each one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub seq: u32,
    pub ids: Vec<Uuid>,
    /// Only a flag of the first of `ids`; `None` where more may be different (its progress, the
    /// next episode), which only the server knows.
    pub mark: Option<Mark>,
}

fn change() -> Signal<Change> {
    global::<Change>()
}

/// Says that the user data of these items changed on the server. Cached lists are out of date
/// from now on, and what shows one of them loads it again.
pub fn changed(ids: impl IntoIterator<Item = Option<Uuid>>) {
    tell(ids, None);
}

/// Says that `mark` of the first of these items changed on the server (the others: its show and
/// season).
pub fn marked(ids: impl IntoIterator<Item = Option<Uuid>>, mark: Mark) {
    tell(ids, Some(mark));
}

fn tell(ids: impl IntoIterator<Item = Option<Uuid>>, mark: Option<Mark>) {
    crate::server::invalidate_cache();
    let ids: Vec<Uuid> = ids.into_iter().flatten().collect();
    change().update(|change| {
        change.seq = change.seq.wrapping_add(1);
        change.ids = ids;
        change.mark = mark;
    });
}

/// The number of the last change, without listening to it: where an effect starts from.
pub fn seq_now() -> u32 {
    change().with_untracked(|change| change.seq)
}

/// The last change (tracked where it is read): an effect that reads it runs again after each one.
pub fn last() -> Change {
    change().get()
}
