//! What Play asks before it plays (Remux's `PlayButton`): which version of a film or episode,
//! also when there is one (the viewer sees what plays); and, where there are Chromecasts, a part
//! of its own to cast with (Remux's `CastSheet`).

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use nsh_icon::labeled_icon;
use nsh_icon_phosphor::Phosphor;

use crate::media::{Media, MediaSource, MediaType};
use crate::ui::{self, tokens::{is_tv, motion}};

/// The title whose versions are asked about, and its versions once they are in.
#[derive(Clone, Default, PartialEq)]
struct Choosing(Option<(Media, Option<Vec<MediaSource>>)>);

/// What the version is chosen for: to play it (`false`), or to download it. While a download
/// starts the sheet waits; when it can't, why shows in it.
#[derive(Clone, Default, PartialEq)]
struct ForDownload {
    on: bool,
    starting: bool,
    error: Option<String>,
}

/// Whether the sheet of Chromecasts is open.
#[derive(Clone, Copy, Default, PartialEq)]
struct CastOpen(bool);

/// Plays `media`: a film or an episode after its version is chosen, anything else at once.
pub fn play_with_choice(media: Media) {
    // A download plays from the device: its one version, without asking the server.
    if !matches!(media.media_type, MediaType::Movie | MediaType::Episode) || crate::downloads::playable(media.id).is_some() {
        crate::pages::player::play(media);
        return;
    }
    global::<ForDownload>().set(ForDownload::default());
    let choosing = global::<Choosing>();
    choosing.set(Choosing(Some((media.clone(), None))));
    // Not under what asked (the item menu closes at once, which would end it).
    crate::account::spawn_for_app(async move {
        // The device cast to is asked as itself: the server sorts the versions by what it plays.
        let server = untracked(crate::cast::playback_server).unwrap_or_else(crate::hooks::server);
        let versions = server.media_sources(media.id).await.unwrap_or_default();
        // Closed meanwhile, or another title asked about.
        if choosing.with_untracked(|choosing| choosing.0.as_ref().map(|(m, _)| m.id)) != Some(media.id) {
            return;
        }
        if versions.is_empty() {
            choosing.set(Choosing(None));
            crate::pages::player::play(media);
        } else {
            choosing.set(Choosing(Some((media, Some(versions)))));
        }
    });
}

/// Downloads `media` after its version is chosen, as Play asks it (`downloads`).
pub fn download_with_choice(media: Media) {
    global::<ForDownload>().set(ForDownload { on: true, ..Default::default() });
    let choosing = global::<Choosing>();
    choosing.set(Choosing(Some((media.clone(), None))));
    // Not under what asked (the item menu closes at once, which would end it).
    crate::account::spawn_for_app(async move {
        let versions = crate::hooks::server().media_sources(media.id).await.unwrap_or_default();
        if choosing.with_untracked(|choosing| choosing.0.as_ref().map(|(m, _)| m.id)) != Some(media.id) {
            return;
        }
        choosing.set(Choosing(Some((media, Some(versions)))));
    });
}

/// Starts the download of `source` of `media`; the sheet closes when it started.
fn start_download(media: Media, source: MediaSource) {
    let (choosing, purpose) = (global::<Choosing>(), global::<ForDownload>());
    purpose.update(|purpose| {
        purpose.starting = true;
        purpose.error = None;
    });
    crate::account::spawn_for_app(async move {
        let result = crate::downloads::start(crate::hooks::server(), media, Some(source.id)).await;
        purpose.update(|purpose| purpose.starting = false);
        match result {
            Ok(()) => choosing.set(Choosing(None)),
            Err(why) => purpose.update(|purpose| purpose.error = Some(format!("Could not download it: {why}"))),
        }
    });
}

/// Opens the sheet of Chromecasts.
pub fn open_cast_sheet() {
    global::<CastOpen>().set(CastOpen(true));
}

/// Whether there is a Chromecast to cast to (or one cast to): Play has its cast part then.
pub fn can_cast() -> bool {
    !is_tv() && crate::cast::hub().with(|hub| !hub.devices.is_empty() || hub.active.is_some())
}

/// The sheets, once for the app: in the shell.
pub fn play_choice_host() -> impl IntoElement {
    let choosing = global::<Choosing>();
    let versions_open = signal(false);
    effect(move || versions_open.set(choosing.with(|choosing| choosing.0.is_some())));
    effect(move || {
        if !versions_open.get() {
            untracked(|| {
                if choosing.with_untracked(|choosing| choosing.0.is_some()) {
                    choosing.set(Choosing(None));
                }
            });
        }
    });
    // Closed after a download's version was chosen (or not): the focus back on the card whose
    // menu asked it. (To play, the player has the focus, and gives it back itself.)
    let was_open = std::cell::Cell::new(false);
    effect(move || {
        let open = versions_open.get();
        if was_open.replace(open) && !open && untracked(|| global::<ForDownload>().get().on) {
            crate::tv_focus::back_to_menu_from();
        }
    });
    let cast_open = signal(false);
    effect(move || cast_open.set(global::<CastOpen>().get().0));
    effect(move || {
        if !cast_open.get() {
            untracked(|| global::<CastOpen>().set(CastOpen(false)));
        }
    });
    // The first version: where the sheet puts a remote's focus as it opens (not on its close,
    // which a quick server's versions lost the race to), and once they are in.
    let first = element_ref();
    view()
        .child(ui::sheet_focusing(versions_open, "Version", Some(first), move || {
            let Some((media, versions)) = choosing.with(|choosing| choosing.0.clone()) else {
                return view().into_element();
            };
            let purpose = global::<ForDownload>().get();
            let download = purpose.on;
            if purpose.starting {
                return view().items_center().gap_3().py_6().child(ui::spinner()).child(ui::menu_note("Starting the download…")).into_element();
            }
            match versions {
                None => view().items_center().py_6().child(ui::spinner()).into_element(),
                Some(versions) if versions.is_empty() && download => ui::menu_note("The server lists no version of it to download.").into_element(),
                Some(versions) => {
                    // The keys on the first version, once they are there (the sheet put them on
                    // its close button while they loaded, and the page under it took them back).
                    if crate::ui::tokens::keys_now() {
                        set_timeout(std::time::Duration::from_millis(150), move || first.focus());
                    }
                    let group = ui::menu_group(
                        versions
                            .into_iter()
                            .enumerate()
                            .map(|(at, source)| {
                                let (title, detail) = (source.title(), source.subtitle().filter(|detail| *detail != source.title()));
                                let media = media.clone();
                                ui::menu_choice_at((at == 0).then_some(first), title, detail, false, move || {
                                    if download {
                                        start_download(media.clone(), source.clone());
                                    } else {
                                        choosing.set(Choosing(None));
                                        crate::pages::player::play_source(media.clone(), source.clone());
                                    }
                                })
                            })
                            .collect(),
                    );
                    if !download {
                        return group.into_element();
                    }
                    view()
                        .gap_3()
                        .child(ui::menu_note("Which version to download: the file as it is, to watch without a connection."))
                        .child(group)
                        .child(purpose.error.map(ui::menu_note))
                        .into_element()
                }
            }
        }))
        .child(ui::sheet(cast_open, "Cast to", move || {
            let (devices, active) = crate::cast::hub().with(|hub| (hub.devices.clone(), hub.active.clone()));
            let mut content = view().gap_3();
            content = if devices.is_empty() {
                content.child(ui::menu_note("Looking for Chromecasts… Make sure one is on, and on the same network as this device."))
            } else {
                content.child(ui::menu_group(
                    devices
                        .into_iter()
                        .map(|device| {
                            let on = active.as_ref().map(|active| &active.id) == Some(&device.id);
                            let (name, model) = (device.name.clone(), Some(device.model.clone()).filter(|model| !model.is_empty()));
                            ui::menu_choice_checked(name, model, on, move || {
                                cast_open.set(false);
                                crate::cast::pick(device.clone());
                            })
                        })
                        .collect(),
                ))
            };
            if active.is_some() {
                content = content.child(ui::menu_group(vec![ui::menu_row(Some(Phosphor::X), "Stop casting", false, move || {
                    cast_open.set(false);
                    crate::cast::stop();
                })]));
            }
            content.into_element()
        }))
}

/// The cast part of Play: a round end to its right, lit while casting.
pub fn cast_part(height: f32) -> impl IntoElement {
    when(can_cast, move || {
        button()
            .h(px(height))
            .w(px(48.0))
            .items_center()
            .justify_center()
            .rounded_r(px(height / 2.0))
            .bg(theme().secondary)
            .text_color(move || if crate::cast::active().is_some() { theme().primary } else { theme().secondary_foreground })
            .accessibility_label("Cast to a Chromecast")
            .transition_transform()
            .duration(motion::FAST)
            .active(|s| s.opacity(0.8))
            .on_press(open_cast_sheet)
            .child(labeled_icon(move || if crate::cast::active().is_some() { Phosphor::ScreencastFill.src() } else { Phosphor::Screencast.src() }, "Cast").size(px(20.0)))
    })
}
