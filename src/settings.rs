//! The user's settings, kept in NSH's storage and the same everywhere in the app.

use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use serde::{Deserialize, Serialize};

const SETTINGS_KEY: &str = "settings";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Settings {
    /// Hide items that have been watched.
    pub filter_watched: bool,
    /// Not to show HDR as HDR, where the screen can: the server then makes it SDR.
    pub hdr_off: bool,
    /// Tell the server how fast the line to it is, so it picks the versions of a title that fit.
    pub auto_quality: bool,
    /// Android: not to send Dolby audio to the output as it is (passthrough), but to decode it,
    /// so the volume works.
    pub passthrough_off: bool,
    /// How the subtitles look.
    pub subtitles: SubtitleStyle,
    /// The TV's layout or the others' (as the app starts).
    pub layout: Layout,
    /// Downloads also over mobile data, not only over Wi-Fi.
    pub downloads_on_mobile_data: bool,
}

/// The app's layout: the TV's (seen from a couch: larger, the remote's menu) or the standard one,
/// which follows the window (a phone's, a tablet's, a desktop's). Automatic: the TV's on an Android TV, in Steam's Game
/// Mode, and on a screen that is a TV (`screen`). Read once, as the app starts.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Automatic,
    Tv,
    /// Kept as "Desktop" by the first builds that had the setting.
    #[serde(alias = "Desktop")]
    Standard,
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::Automatic, Self::Standard, Self::Tv];

    pub fn name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Tv => "TV",
            Self::Standard => "Standard",
        }
    }
}

/// How text subtitles look, in every player: the app draws them on Android and the web, mpv
/// on a Mac and Linux (`player/subtitle_style.rs`). The default is the look they always had.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(default)]
pub struct SubtitleStyle {
    pub size: SubtitleSize,
    pub color: SubtitleColor,
    pub edge: SubtitleEdge,
    pub height: SubtitleHeight,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubtitleSize {
    Small,
    #[default]
    Normal,
    Large,
    ExtraLarge,
}

impl SubtitleSize {
    pub const ALL: [Self; 4] = [Self::Small, Self::Normal, Self::Large, Self::ExtraLarge];

    /// How much larger than normal.
    pub fn scale(self) -> f32 {
        match self {
            Self::Small => 0.75,
            Self::Normal => 1.0,
            Self::Large => 1.3,
            Self::ExtraLarge => 1.6,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Normal => "Normal",
            Self::Large => "Large",
            Self::ExtraLarge => "Extra large",
        }
    }

    /// One step smaller or larger, if there is one.
    pub fn step(self, by: i32) -> Option<Self> {
        let at = Self::ALL.iter().position(|size| *size == self)? as i32 + by;
        usize::try_from(at).ok().and_then(|at| Self::ALL.get(at).copied())
    }
}

/// The colour of the letters: the user's choice, so data rather than the theme's.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubtitleColor {
    #[default]
    White,
    Yellow,
    Cyan,
    Green,
}

impl SubtitleColor {
    pub const ALL: [Self; 4] = [Self::White, Self::Yellow, Self::Cyan, Self::Green];

    /// As `0xRRGGBB`.
    pub fn rgb(self) -> u32 {
        match self {
            Self::White => 0xFFFFFF,
            Self::Yellow => 0xFFEB3B,
            Self::Cyan => 0x4DD0E1,
            Self::Green => 0x7CE38B,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Yellow => "Yellow",
            Self::Cyan => "Cyan",
            Self::Green => "Green",
        }
    }
}

/// What sets the letters off from the picture.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubtitleEdge {
    /// A black edge around every letter.
    #[default]
    Outline,
    /// A soft shadow below.
    Shadow,
    /// A dark box behind the text, at this opacity (percent).
    Box(u8),
}

impl SubtitleEdge {
    pub const ALL: [Self; 5] = [Self::Outline, Self::Shadow, Self::Box(50), Self::Box(75), Self::Box(100)];

    pub fn name(self) -> String {
        match self {
            Self::Outline => "Outline".to_owned(),
            Self::Shadow => "Shadow".to_owned(),
            Self::Box(100) => "Solid box".to_owned(),
            Self::Box(opacity) => format!("Box, {opacity}%"),
        }
    }
}

/// How high above the bottom of the picture.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubtitleHeight {
    Low,
    #[default]
    Normal,
    High,
}

impl SubtitleHeight {
    pub const ALL: [Self; 3] = [Self::Low, Self::Normal, Self::High];

    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::High => "High",
        }
    }
}

/// What is kept in the signal: whether it was read from storage yet.
#[derive(Clone, PartialEq, Default)]
struct Loaded(Option<Settings>);

/// The settings (tracked where they are read).
pub fn settings() -> Settings {
    let loaded = global::<Loaded>();
    if let Some(settings) = loaded.with_untracked(|loaded| loaded.0.clone()) {
        return loaded.with(|loaded| loaded.0.clone()).unwrap_or(settings);
    }
    let settings = Storage::get_item(SETTINGS_KEY)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    loaded.set(Loaded(Some(settings)));
    loaded.with(|loaded| loaded.0.clone()).unwrap_or_default()
}

/// Changes the settings, and keeps them.
pub fn update(change: impl FnOnce(&mut Settings)) {
    let mut next = untracked(settings);
    change(&mut next);
    if let Ok(text) = serde_json::to_string(&next) {
        let _ = Storage::set_item(SETTINGS_KEY, text);
    }
    global::<Loaded>().set(Loaded(Some(next)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_kept_as_desktop_is_standard() {
        let settings: Settings = serde_json::from_str(r#"{"layout":"Desktop"}"#).unwrap();
        assert_eq!(settings.layout, Layout::Standard);
        assert_eq!(serde_json::to_string(&Layout::Standard).unwrap(), r#""Standard""#);
    }
}
