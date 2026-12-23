//! The app's tokens beyond the theme's standard roles (`theme.json`), its motion, and the kind of
//! screen it is on. Components read these; features do not write colors, durations or sizes.

use nsh_base::theme;
use nsh_core::platform::Idiom;
use nsh_core::prelude::*;

/// A custom color of `theme.json`. A misspelled name shows as the destructive color, so that it is
/// seen in review rather than missed.
fn color(name: &str) -> AdaptiveColor {
    theme().color(name).unwrap_or(theme().destructive)
}

/// Frosted glass of the bars that float over the page.
pub fn glass() -> AdaptiveColor {
    // PERFORMANCE: a TV's chip has no blur to spare (as in Remux): a solid surface there.
    if is_tv() { color("glass-solid") } else { color("glass") }
}
/// The light line at the top edge of glass.
pub fn glass_highlight() -> AdaptiveColor {
    color("glass-highlight")
}
/// The dark round behind a badge on a picture.
pub fn scrim() -> AdaptiveColor {
    color("scrim")
}
/// The shade at the bottom of a picture, under its label.
pub fn shade() -> AdaptiveColor {
    color("shade")
}
/// Text that is less than the main text, on a picture or the page.
pub fn secondary_text() -> AdaptiveColor {
    color("secondary-text")
}
/// The audience's star.
pub fn rating_star() -> AdaptiveColor {
    color("rating-star")
}
/// What stands in for something that is still loading.
pub fn skeleton() -> AdaptiveColor {
    color("skeleton")
}
/// The panel of a sheet.
pub fn sheet() -> AdaptiveColor {
    color("sheet")
}
/// A group of rows in a sheet or a settings page.
pub fn group() -> AdaptiveColor {
    color("group")
}
/// What confirms: a check in a field.
pub fn positive() -> AdaptiveColor {
    color("positive")
}
/// The tint of the Favorites banner.
pub fn favorites_tint() -> AdaptiveColor {
    color("favorites-tint")
}
/// The tint of the Playlists banner.
pub fn playlists_tint() -> AdaptiveColor {
    color("playlists-tint")
}
/// The tint of the Downloads banner.
pub fn downloads_tint() -> AdaptiveColor {
    color("downloads-tint")
}
/// What is on now: a programme's progress.
pub fn live() -> AdaptiveColor {
    color("live")
}
/// The round of a person without a picture.
pub fn avatar() -> AdaptiveColor {
    color("avatar")
}
/// The edge around a subtitle's letters, its shadow and its box (the letters' colour is the
/// user's: `settings::SubtitleColor`).
pub fn subtitle_edge() -> AdaptiveColor {
    color("subtitle-edge")
}
/// Behind the sample subtitle of the settings: a mid tone, as a film's picture often is, on which
/// the difference between the edges shows.
pub fn preview_backdrop() -> AdaptiveColor {
    color("subtitle-preview")
}
/// The track of a progress bar.
pub fn track() -> AdaptiveColor {
    color("track")
}

/// Motion, in milliseconds (the Design Guides' starting set).
pub mod motion {
    /// A hover wash, a color change.
    pub const INSTANT: f32 = 120.0;
    /// A press, a control's state, a poster growing with the focus.
    pub const FAST: f32 = 180.0;
    /// Moving into place: a picture fading in.
    pub const BASE: f32 = 240.0;
    /// Reveals: a sheet coming in.
    pub const SLOW: f32 = 360.0;
    /// A press.
    pub const PRESS_SCALE: f32 = 0.97;
    /// An icon button's press.
    pub const ICON_PRESS_SCALE: f32 = 0.95;
    /// A poster with the remote's focus: seen from a couch (Remux: `scale-[1.12]`).
    pub const FOCUS_SCALE: f32 = 1.12;
}

/// The TV's layout: seen from a distance (larger, the remote's menu and pages). The setting's
/// (`settings::Layout`), read once as the app starts: the layout is made once.
pub fn is_tv() -> bool {
    static LAYOUT: std::sync::OnceLock<crate::settings::Layout> = std::sync::OnceLock::new();
    match *LAYOUT.get_or_init(|| untracked(crate::settings::settings).layout) {
        crate::settings::Layout::Tv => true,
        crate::settings::Layout::Standard => false,
        crate::settings::Layout::Automatic => automatic_tv(),
    }
}

/// What "Automatic" takes for a TV: an Android TV (or one NSH says is a TV); Steam's Game Mode (a
/// Steam Deck, Steam on a TV: driven with a controller, whose buttons Steam turns into the
/// arrows, Enter and Escape a remote gives); Plasma Bigscreen, KDE's desktop for a TV; a screen
/// that is a TV (`screen`: 40 inches or more, or named a TV), looked at once.
pub fn automatic_tv() -> bool {
    static SCREEN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    idiom() == Idiom::Tv || game_mode() || bigscreen() || *SCREEN.get_or_init(crate::screen::on_tv)
}

/// Keys drive the app now: a remote, a keyboard, a controller. Always on a TV; elsewhere while the
/// last input was a key (NSH's input modality), until a pointer or a finger is used again.
/// Reactive where it is read in a binding.
///
/// The keys work on every device whatever this says (a row's up and down, the arrows on Linux):
/// this is for what moves the focus by itself (into a sheet as it opens, back to what opened a
/// page, onto a place's first element), which would only show a mouse's user a focus ring jump
/// about.
pub fn keys() -> bool {
    is_tv() || input_modality() == Some(nsh_core::platform::InputModality::Keyboard)
}

/// [`keys`] where it is read in a listener, not to follow.
pub fn keys_now() -> bool {
    untracked(keys)
}

/// Steam's Game Mode: gamescope's session, which sets `XDG_CURRENT_DESKTOP` (its Desktop Mode is
/// Plasma's).
pub fn game_mode() -> bool {
    static GAME_MODE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GAME_MODE.get_or_init(|| {
        cfg!(target_os = "linux") && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.eq_ignore_ascii_case("gamescope"))
    })
}

/// Plasma Bigscreen, KDE's desktop for a TV. Its session is named `KDE` as the desktop's is; what it
/// has of its own is `PLASMA_PLATFORM=mediacenter`, by which KDE's own programs know it too.
pub fn bigscreen() -> bool {
    static BIGSCREEN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *BIGSCREEN.get_or_init(|| cfg!(target_os = "linux") && std::env::var("PLASMA_PLATFORM").is_ok_and(|platform| is_mediacenter(&platform)))
}

/// `PLASMA_PLATFORM` (one or more, with a `:` between them) has Bigscreen's.
fn is_mediacenter(platform: &str) -> bool {
    platform.split(':').any(|one| one.eq_ignore_ascii_case("mediacenter"))
}

/// How wide the TV's layout is, in points: what a 1080p TV at 1.5 times its pixels gives. A TV
/// gives fewer (960 at its usual density, a 1080p screen at scale 2 on Linux): the layout is laid
/// out this wide there and drawn smaller ([`zoom`]), so it looks the same on each.
const TV_WIDTH: f32 = 1280.0;

/// How much smaller the app is drawn than it is laid out: on a TV narrower than [`TV_WIDTH`] its
/// share of it (0.75 on 960 points), else 1. Reactive: it follows the window.
pub fn zoom() -> f32 {
    if is_tv() { (window().width.0 / TV_WIDTH).clamp(0.5, 1.0) } else { 1.0 }
}

/// The size the app is laid out at: the window's, or on a TV drawn smaller ([`zoom`]) as much
/// larger. What a layout reads in place of NSH's `window()`. Reactive: it follows the window.
pub fn screen() -> Size<Points> {
    let window = window();
    let zoom = zoom();
    Size::new(Points(window.width.0 / zoom), Points(window.height.0 / zoom))
}

/// `content` laid out at [`screen`]'s size and drawn at [`zoom`], from the top left: the app's
/// root, and what opens over it in a layer of its own (a sheet, a dialog). Elsewhere than on a TV
/// as it is.
pub fn zoomed(content: impl IntoElement) -> AnyElement {
    if !is_tv() {
        return content.into_element();
    }
    view()
        .flex_1()
        .child(
            view()
                .absolute()
                .top_0()
                .left_0()
                .w(move || px(screen().width.0))
                .h(move || px(screen().height.0))
                .origin_top_left()
                .scale(zoom)
                .child(content),
        )
        .into_element()
}

/// A wide screen (Tailwind's `lg`, 1024 points), or a TV (as Remux's `data-tv` pages): the hero
/// is a banner, the text left aligned. Reactive: it follows the window.
pub fn is_wide() -> bool {
    is_tv() || window().width.0 >= 1024.0
}

/// Whether the places are in the menu at the top left (the TV's: a pill that opens a panel), not
/// in a tab bar at the bottom: a TV, and a wide window of a desktop or a browser. A phone keeps its
/// tab bar, also turned on its side.
pub fn has_menu() -> bool {
    is_tv() || (!cfg!(any(target_os = "android", target_os = "ios")) && is_wide())
}

/// The room under a page's last row, so the tab bar does not cover it (`base`), and the music bar
/// above it when something plays. Read in a binding: it grows when the music starts.
pub fn bottom_room(base: f32) -> impl Fn() -> Points + Copy + 'static {
    move || {
        let music = !is_tv() && crate::music::queue().with(|queue| queue.index.is_some());
        px(base + if music { 76.0 } else { 0.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bigscreen_is_known_by_its_platform() {
        assert!(is_mediacenter("mediacenter"));
        assert!(is_mediacenter("desktop:mediacenter"));
        assert!(!is_mediacenter("desktop"));
        assert!(!is_mediacenter(""));
    }
}
