//! The Windows video player by itself, for a machine to look at (`.github/workflows/windows-player.yml`):
//! a magenta film with a green box of the app's own over its middle, as the controls go over a
//! film. A box that does not show means the video covers the app; no magenta, no video.
//!
//!   cargo run --example windows_player -- film.mp4     # with libmpv-2.dll in the PATH
//!
//! What the player says (its `state` events) goes to the file REMUX_PLAYER_STATES names.

#[cfg(target_os = "windows")]
#[path = "../src/player/mpv_windows.rs"]
mod mpv_windows;

#[cfg(target_os = "windows")]
mod probe {
    use std::io::Write as _;

    use nsh_core::element::desktop::window as app_window;
    use nsh_core::prelude::*;
    use serde_json::json;

    #[component]
    pub fn Probe() -> impl IntoElement {
        let film = std::env::args().nth(1).unwrap_or_default();
        app_window().id("main").content(move || {
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .bg(rgb(0x000000))
                .child(
                    native(crate::mpv_windows::NAME)
                        .absolute()
                        .inset_0()
                        .prop("source", json!({ "url": film, "startMs": 2000 }))
                        .prop("volume", json!(0.5))
                        .on_native_event(|event: &NativeEvent| {
                            let Ok(path) = std::env::var("REMUX_PLAYER_STATES") else { return };
                            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                                let _ = writeln!(file, "{}", event.data);
                            }
                        }),
                )
                .child(view().w(px(120.0)).h(px(120.0)).bg(rgb(0x00ff00)))
        })
    }
}

#[cfg(target_os = "windows")]
fn main() -> impl std::process::Termination {
    env_logger::init();
    nsh_platform_windows::set_components(mpv_windows::register);
    nsh_platform_windows::run_app(
        nsh_platform_windows::AppSource::Rust(nsh_platform_windows::Root::of::<probe::Probe>()),
        nsh_platform_windows::AppOptions { title: "Remux player".to_owned(), app_id: "com.github.remux.player".to_owned(), size: (800, 600), ..Default::default() },
    )
}

#[cfg(not(target_os = "windows"))]
fn main() {}
