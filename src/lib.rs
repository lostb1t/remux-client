//! Remux, as a Native Shell app: a proof of concept of its home screen (see `DESIGN.md`).

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod account;
mod back;
mod address;
mod app_host;
mod capabilities;
mod cast;
mod components;
// A server and a token of one's own for development (`src/config.rs`, not in git), else none:
// see build.rs.
#[cfg_attr(remux_local_config, path = "config.rs")]
#[cfg_attr(not(remux_local_config), path = "config_none.rs")]
mod config;
mod downloads;
mod hooks;
mod log_text;
mod media;
mod music;
mod nav;
#[cfg(target_os = "linux")]
mod linux;
mod glide;
mod screen;
mod sdks;
mod server;
mod session;
mod settings;
mod tmdb;
mod tv_focus;
mod user_data;
mod pages;
mod profile;
mod refresh;
mod player;
mod shell;
mod stack;
mod ui;

use nsh_base::theme;
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

/// The app's UI set (`nsh.json` `"rust"`).
#[native_module("remux/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    registry.assets(assets!());
}

/// The app's own native components on Android: the video player (ExoPlayer).
#[cfg(target_os = "android")]
#[native_components(android)]
fn components(components: &nsh::Components) {
    player::exo::register(components);
    music::android::register(components);
    downloads::android::register(components);
    ui::spinner_android::register(components);
}

/// The app's own native components on a Mac: the video player (mpv).
#[cfg(target_os = "macos")]
#[native_components(macos)]
fn components(components: &nsh_platform_macos::Components) {
    player::mpv_mac::register(components);
}

/// The app's own native components on Linux: the video player (mpv).
#[cfg(target_os = "linux")]
#[native_components(linux)]
fn components(components: &nsh_platform_linux::Components) {
    player::mpv_linux::register(components);
    linux::start();
}

/// The app's own native components on Windows: the video player (mpv).
#[cfg(target_os = "windows")]
#[native_components(windows)]
fn components(components: &nsh_platform_windows::Components) {
    player::mpv_windows::register(components);
}

/// The app's root: signs in, then shows the shell.
#[component]
pub fn App() -> impl IntoElement {
    // The TV's layout on Linux (an HTPC, Steam's Game Mode): full screen at the TV's size, as an
    // Android TV has it. As the app starts, before any page: it may start the app again at the
    // TV's scale (`linux::tv_size`).
    #[cfg(target_os = "linux")]
    if ui::tokens::is_tv() {
        linux::tv_size();
    }
    // The account used last, if its token is still good; else the login screen.
    let restoring = resource(|| Some(()), |(), _| async { hooks::sign_in().await.map_err(|error| error.to_string()) });
    // The server can't be reached: what is downloaded plays without it. Not on a TV, which is
    // nearly always on the network: there the server is wanted back, not the downloads.
    effect(move || {
        if let Some(error) = restoring.error() {
            if downloads::available() && !ui::tokens::is_tv() && untracked(downloads::any) && untracked(hooks::go_offline) {
                log::info!("offline ({error}): the downloads show");
            }
        }
    });
    let content = move || {
        view()
            .flex_1()
            .bg(theme().background)
            .text_color(theme().foreground)
            .child(dynamic(move || {
                if hooks::offline() {
                    untracked(|| pages::offline::offline().into_element())
                } else if hooks::session().is_some() {
                    untracked(|| shell::shell().into_element())
                } else if restoring.get().is_some() || restoring.error().is_some() {
                    untracked(|| pages::login::login().into_element())
                } else {
                    view().flex_1().items_center().justify_center().child(ui::spinner()).into_element()
                }
            }))
    };
    // On a TV laid out 1280 points across and drawn to fit (`ui::tokens::zoom`).
    app_window().id("main").content(move || view().flex_1().bg(theme().background).child(ui::tokens::zoomed(content())))
}
