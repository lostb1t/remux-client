//! What the app knows of the user and their server for Settings: the settings the server keeps
//! (subtitles, audio, the language of the titles), the languages to pick them from, whether the
//! user is an administrator and whether the server is a Remux one. Loaded once for each session,
//! in the background as it starts, and the same for every page that shows them: Settings opens
//! with all of it there (rows coming in as the server answered made it flicker), and never shows
//! what was there before a change was saved. None of it changes much in a session; another
//! session loads it again.

use std::cell::Cell;

use nsh_core::prelude::*;

use crate::hooks;
use crate::sdks::UserConfiguration;

/// A language of the server's list: its name, and the codes a setting keeps (the two letters of
/// the titles' language, the three letters the files of a title name their tracks with).
#[derive(Clone, PartialEq)]
pub struct Language {
    pub name: String,
    pub two: String,
    pub three: String,
}

#[derive(Clone, PartialEq, Default)]
struct Config(Option<UserConfiguration>);

#[derive(Clone, PartialEq, Default)]
struct Languages(Vec<Language>);

/// The user is an administrator of the server.
#[derive(Clone, Copy, PartialEq, Default)]
struct Admin(bool);

/// The server is a Remux one (not a plain Jellyfin).
#[derive(Clone, Copy, PartialEq, Default)]
struct Remux(bool);

/// What went wrong the last time the settings were loaded or saved.
#[derive(Clone, PartialEq, Default)]
struct Problem(Option<String>);

thread_local! {
    /// The app's owner (the shell's): what the settings ask of the server runs under it, not
    /// under the page that asked, which may close before the answer comes (Back right after a
    /// choice cancelled its save).
    static APP: Cell<Option<Owner>> = const { Cell::new(None) };
}

/// Runs `future` for as long as the app runs.
pub fn spawn_for_app(future: impl std::future::Future<Output = ()> + 'static) {
    match APP.with(Cell::get) {
        Some(app) => {
            app.run(|| spawn(future));
        }
        None => {
            spawn(future);
        }
    }
}

/// Starts it: once, from the app. Loads again for each session (another account, another server).
pub fn start() {
    APP.with(|app| app.set(Some(Owner::current())));
    effect(|| {
        if hooks::session().is_some() {
            untracked(|| {
                global::<Config>().set(Config(None));
                global::<Languages>().set(Languages(Vec::new()));
                global::<Admin>().set(Admin(false));
                global::<Remux>().set(Remux(false));
                load();
                load_languages();
                load_remux();
            });
        }
    });
}

/// Loads the settings, when they are not here (after a failure, as Settings opens).
pub fn load_if_missing() {
    if untracked(config).is_none() {
        load();
    }
}

fn load() {
    let Some(server) = untracked(hooks::session) else { return };
    spawn_for_app(async move {
        match server.me().await {
            Ok((loaded, admin)) => {
                global::<Problem>().set(Problem(None));
                global::<Admin>().set(Admin(admin));
                global::<Config>().set(Config(Some(loaded)));
            }
            Err(error) => {
                log::warn!("user configuration: {error:#}");
                global::<Problem>().set(Problem(Some(format!("Could not load your settings: {error:#}"))));
            }
        }
    });
}

fn load_remux() {
    let Some(server) = untracked(hooks::session) else { return };
    spawn_for_app(async move {
        let remux = server.is_remux().await;
        global::<Remux>().set(Remux(remux));
    });
}

fn load_languages() {
    let Some(server) = untracked(hooks::session) else { return };
    spawn_for_app(async move {
        match server.cultures().await {
            Ok(cultures) => global::<Languages>().set(Languages(
                cultures
                    .into_iter()
                    .filter(|culture| !culture.display_name.is_empty())
                    .map(|culture| Language {
                        name: culture.display_name,
                        two: culture.two_letter_iso_language_name,
                        three: culture.three_letter_iso_language_name,
                    })
                    .collect(),
            )),
            Err(error) => log::warn!("languages: {error:#}"),
        }
    });
}

/// The settings (tracked where they are read); `None` until they are loaded.
pub fn config() -> Option<UserConfiguration> {
    global::<Config>().with(|config| config.0.clone())
}

/// The languages to pick from (tracked); empty until they are loaded.
pub fn languages() -> Vec<Language> {
    global::<Languages>().with(|languages| languages.0.clone())
}

/// Whether the user is an administrator of the server (tracked; false until it is known).
pub fn is_admin() -> bool {
    global::<Admin>().get().0
}

/// Whether the server is a Remux one (tracked; false until it is known).
pub fn is_remux() -> bool {
    global::<Remux>().get().0
}

/// What went wrong loading or saving, to say so (tracked).
pub fn problem() -> Option<String> {
    global::<Problem>().with(|problem| problem.0.clone())
}

/// Changes the settings: shown at once, and saved. All of them are sent, as they are here; when
/// the server won't have them, what it has is loaded again and shown.
pub fn change(change: impl FnOnce(&mut UserConfiguration)) {
    let Some(mut next) = untracked(config) else { return };
    change(&mut next);
    global::<Config>().set(Config(Some(next.clone())));
    global::<Problem>().set(Problem(None));
    let Some(server) = untracked(hooks::session) else { return };
    spawn_for_app(async move {
        if let Err(error) = server.save_user_configuration(next).await {
            log::warn!("save user configuration: {error:#}");
            global::<Problem>().set(Problem(Some(format!("Could not save it: {error:#}"))));
            if let Ok((loaded, _)) = server.me().await {
                global::<Config>().set(Config(Some(loaded)));
            }
        }
    });
}
