//! What can be done with a title, in a sheet (Remux's `CardMenu` and `PlaylistSheet`): mark it
//! watched, favorite it, put it on the watchlist (a Remux server), add it to a playlist, go to its
//! show; and first, as in Remux, play it. Opened by a long press on a card, and by the hero's More.

use std::sync::Arc;

use nsh_core::prelude::*;
use nsh_icon_phosphor::Phosphor;

use crate::hooks::server;
use crate::media::{Media, MediaType};
use crate::nav::{self, Route};
use crate::server::JellyfinServer;
use crate::ui;

/// The title whose menu is open, if any.
#[derive(Clone, Default, PartialEq)]
struct Target(Option<Media>);

/// Opens the menu of `media`, over whatever shows.
pub fn open_item_menu(media: Media) {
    // Not a card's, unless the card says so after this (`tv_focus::menu_from`).
    crate::tv_focus::menu_from(None);
    global::<Target>().set(Target(Some(media)));
}

/// The one menu of the app, for the title [`open_item_menu`] opened it for: in the shell.
pub fn item_menu_host() -> impl IntoElement {
    let target = global::<Target>();
    let open = signal(false);
    // Open while there is a title; closed (a swipe, back), the title goes.
    effect(move || open.set(target.with(|target| target.0.is_some())));
    effect(move || {
        if !open.get() {
            untracked(|| target.set(Target(None)));
        }
    });
    dynamic(move || match target.with(|target| target.0.clone()) {
        Some(media) => item_menu(media, open).into_element(),
        None => view().into_element(),
    })
}

/// The sheet of `media`, open while `open` is.
fn item_menu(media: Media, open: Signal<bool>) -> impl IntoElement {
    let picking = signal(false);
    let title = media.title.clone();
    // A remote starts on the first choice (Play), as in Remux.
    let first = element_ref();
    let playable = matches!(media.media_type, MediaType::Movie | MediaType::Episode);
    ui::sheet_focusing(open, title, playable.then_some(first), move || {
        let media = media.clone();
        dynamic(move || {
            let media = media.clone();
            if picking.get() { playlist_picker(media, open, picking).into_element() } else { choices(media, open, picking, first).into_element() }
        })
    })
}

/// Runs `change` on the server, with `value` shown at once and taken back when it fails.
fn toggle(
    value: Signal<bool>,
    media: &Media,
    change: impl Fn(Arc<JellyfinServer>, bool, Media) -> std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>>>> + 'static,
) -> impl Fn() + Clone + 'static {
    let media = media.clone();
    let change = std::rc::Rc::new(change);
    move || {
        let next = !value.get_untracked();
        value.set(next);
        let future = change(server(), next, media.clone());
        spawn(async move {
            if let Err(error) = future.await {
                log::error!("could not change it: {error}");
                value.set(!next);
            }
        });
    }
}

fn choices(media: Media, open: Signal<bool>, picking: Signal<bool>, first: ElementRef) -> impl IntoElement {
    let watched = signal(media.is_watched());
    let favorite = signal(media.is_favorite());
    let watchlist = signal(media.is_watchlist());
    let remux = resource(|| Some(()), |(), _| async { Ok::<_, String>(server().is_remux().await) });

    let toggle_watched = toggle(watched, &media, |server, on, media| Box::pin(async move { server.set_watched(on, &media).await }));
    let toggle_favorite = toggle(favorite, &media, |server, on, media| Box::pin(async move { server.set_favorite(on, &media).await }));
    let toggle_watchlist = toggle(watchlist, &media, |server, on, media| Box::pin(async move { server.set_watchlist(on, &media).await }));

    let mut rows = Vec::new();
    // Play (or Resume) a film or an episode, through the choice of its version.
    if matches!(media.media_type, MediaType::Movie | MediaType::Episode) {
        let to_play = media.clone();
        let label = if media.progress().is_some() { "Resume" } else { "Play" };
        rows.push(ui::menu_row_at(Some(first), Some(Phosphor::Play), label, false, move || {
            open.set(false);
            crate::components::play_with_choice(to_play.clone());
        }));
    }
    rows.extend([
        ui::menu_row(
            Some(Phosphor::CheckCircle),
            move || SharedString::from(if watched.get() { "Mark as unwatched" } else { "Mark as watched" }),
            false,
            toggle_watched,
        ),
        ui::menu_row(
            Some(Phosphor::Heart),
            move || SharedString::from(if favorite.get() { "Remove from favorites" } else { "Add to favorites" }),
            false,
            toggle_favorite,
        ),
    ]);
    if media.media_type == MediaType::Audio && crate::music::available() {
        let (next, last) = (media.clone(), media.clone());
        rows.insert(0, ui::menu_row(Some(Phosphor::Queue), "Add to queue", false, move || {
            open.set(false);
            crate::music::add_to_queue(last.clone());
        }));
        rows.insert(0, ui::menu_row(Some(Phosphor::ArrowBendDownRight), "Play next", false, move || {
            open.set(false);
            crate::music::play_next(next.clone());
        }));
    }
    if matches!(media.media_type, MediaType::Movie | MediaType::Episode) {
        rows.push(ui::menu_row(Some(Phosphor::ListPlus), "Add to playlist", true, move || picking.set(true)));
    }
    let downloadable = matches!(media.media_type, MediaType::Movie | MediaType::Episode);
    let download_rows = (downloadable && (crate::downloads::available() || cfg!(target_arch = "wasm32"))).then(|| download_rows(media.clone(), open));
    if let (MediaType::Episode, Some(series)) = (&media.media_type, media.series_id) {
        let name = media.series_name.clone().unwrap_or_default();
        rows.push(ui::menu_row(Some(Phosphor::Television), "Go to show", true, move || {
            open.set(false);
            let _ = &name;
            nav::push(Route::MediaDetail { media_type: MediaType::Series, id: series });
        }));
    }
    view()
        .gap_4()
        .child(ui::menu_group(rows))
        .child(download_rows)
        // Only a Remux server has a watchlist.
        .child(when(
            move || remux.get().unwrap_or(false),
            move || {
                let toggle_watchlist = toggle_watchlist.clone();
                ui::menu_group(vec![ui::menu_row(
                    Some(Phosphor::BookmarkSimple),
                    move || SharedString::from(if watchlist.get() { "Remove from watchlist" } else { "Add to watchlist" }),
                    false,
                    toggle_watchlist,
                )])
            },
        ))
}

/// Downloading `media`, where the server lets the user: on a device to watch it without a
/// connection (and its season, for an episode), or taking the download away again; on the web the
/// file itself, saved by the browser.
fn download_rows(media: Media, open: Signal<bool>) -> impl IntoElement {
    let allowed = resource(|| Some(()), |(), _| async { Ok::<_, String>(server().can_download().await) });
    let error = signal(None::<String>);
    when(
        move || allowed.get().unwrap_or(false),
        move || {
            let media = media.clone();
            let id = media.id;
            // Made again when the download starts, finishes or goes; how far it is changes the
            // row's text only.
            let stage = computed(move || crate::downloads::of(id).map(|download| std::mem::discriminant(&download.state)));
            view()
                .gap_3()
                .child(dynamic(move || {
                    stage.get();
                    let media = media.clone();
                    untracked(|| ui::menu_group(download_choices(media, error, open)).into_element())
                }))
                .child(dynamic(move || match error.get() {
                    Some(message) => ui::menu_note(message).into_element(),
                    None => view().into_element(),
                }))
        },
    )
}

fn download_choices(media: Media, error: Signal<Option<String>>, close: Signal<bool>) -> Vec<AnyElement> {
    let id = media.id;
    // The web: the server's Download, which the browser saves.
    if cfg!(target_arch = "wasm32") {
        return vec![ui::menu_row(Some(Phosphor::DownloadSimple), "Download file", false, move || {
            let _ = open_url(server().download_url(id).to_string());
        })];
    }
    use crate::downloads::State;
    let mut rows = Vec::new();
    match crate::downloads::of(id) {
        None | Some(crate::downloads::Download { state: State::Failed(_), .. }) => {
            // The version first, as Play asks it.
            let media = media.clone();
            rows.push(ui::menu_row(Some(Phosphor::DownloadSimple), "Download", false, move || {
                close.set(false);
                crate::components::download_with_choice(media.clone());
            }));
        }
        Some(download) if download.state == State::Done => {
            rows.push(ui::menu_row(Some(Phosphor::Trash), format!("Remove download ({})", download.status()), false, move || crate::downloads::remove(id)));
        }
        Some(_) => {
            // How far it is, as it comes.
            rows.push(ui::menu_row(
                Some(Phosphor::XCircle),
                move || SharedString::from(match crate::downloads::of(id) {
                    Some(download) => format!("Cancel download · {}", download.status()),
                    None => "Cancel download".to_owned(),
                }),
                false,
                move || crate::downloads::remove(id),
            ));
        }
    }
    if let (MediaType::Episode, Some(season)) = (&media.media_type, media.season_id) {
        let label = media.season_number.map_or("Download season".to_owned(), |number| format!("Download season {number}"));
        rows.push(ui::menu_row(Some(Phosphor::Stack), label, false, move || {
            error.set(None);
            crate::account::spawn_for_app(async move {
                match crate::downloads::start_season(server(), season).await {
                    Ok(0) => error.set(Some("Every episode of the season is downloaded already.".into())),
                    Ok(started) => error.set(Some(format!("Downloading {started} {}.", if started == 1 { "episode" } else { "episodes" }))),
                    Err(why) => error.set(Some(format!("Could not download the season: {why}"))),
                }
            });
        }));
    }
    rows
}

/// The user's playlists to add `media` to, and a new one (Remux's `PlaylistPicker`).
fn playlist_picker(media: Media, open: Signal<bool>, picking: Signal<bool>) -> impl IntoElement {
    let playlists = resource(|| Some(()), |(), _| async { server().playlists().await.map_err(|error| error.to_string()) });
    let name = signal(String::new());
    let error = signal(None::<String>);
    let add = {
        let media = media.clone();
        move |playlist: uuid::Uuid| {
            let media = media.clone();
            spawn(async move {
                match server().add_to_playlist(playlist, &media).await {
                    Ok(()) => open.set(false),
                    Err(failure) => error.set(Some(failure.to_string())),
                }
            });
        }
    };
    let create = {
        let media = media.clone();
        move |wanted: &str| {
            let wanted = wanted.trim().to_owned();
            if wanted.is_empty() {
                return;
            }
            let media = media.clone();
            spawn(async move {
                match server().create_playlist(&wanted, &media).await {
                    Ok(()) => open.set(false),
                    Err(failure) => error.set(Some(failure.to_string())),
                }
            });
        }
    };
    view()
        .gap_4()
        .child(ui::menu_group(vec![ui::menu_row(Some(Phosphor::CaretLeft), "Back", false, move || picking.set(false))]))
        .child(when(move || playlists.get().is_none(), || view().items_center().py_6().child(ui::spinner())))
        .child(dynamic(move || {
            let add = add.clone();
            let lists = playlists.get().unwrap_or_default();
            if lists.is_empty() {
                return view().into_element();
            }
            ui::menu_group(
                lists
                    .into_iter()
                    .map(|(id, title)| {
                        let add = add.clone();
                        ui::menu_row(Some(Phosphor::Playlist), title, false, move || add(id))
                    })
                    .collect(),
            )
            .into_element()
        }))
        .child(ui::field(name, "New playlist", create))
        .child(when(
            move || error.get().is_some(),
            move || ui::menu_note(error.get().unwrap_or_default()),
        ))
}
