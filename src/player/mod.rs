//! Playback: what the server says to play (Remux's `player/`), for the player page.

pub mod api;
pub mod cues;
pub mod engine;
#[cfg(target_os = "android")]
pub mod exo;
#[cfg(target_os = "macos")]
pub mod mpv_mac;
#[cfg(target_os = "linux")]
pub mod mpv_linux;
#[cfg(target_os = "windows")]
pub mod mpv_windows;
pub mod reporter;
#[cfg(target_arch = "wasm32")]
pub mod shaka;
#[cfg(target_arch = "wasm32")]
pub mod web;
pub mod stream;
pub mod subtitle_style;
