//! The subtitle look of the settings (`settings::SubtitleStyle`) as mpv's options, for the players
//! that let mpv draw the subtitles (a Mac, Linux). The players that the app draws them for (Android,
//! the web) read the style in `components::subtitle_text`.
//!
//! mpv's sizes are of a window 720 high (`sub-scale-with-window`), so they follow the window as the
//! app's do. Every option of the look is set each time, so a change back undoes the one before.

use crate::settings::{SubtitleEdge, SubtitleHeight, SubtitleStyle};

/// mpv's options for `style`, as name and value, to set as properties while it plays.
pub fn mpv_options(style: SubtitleStyle) -> Vec<(&'static str, String)> {
    // mpv's colours are `#AARRGGBB`.
    let black = |opacity: u8| format!("#{:02X}000000", (f32::from(opacity.min(100)) * 2.55).round() as u8);
    let (border, outline, shadow, back) = match style.edge {
        // mpv's own outline (1.65).
        SubtitleEdge::Outline => ("outline-and-shadow", "1.65", "0", black(0)),
        // Below and to the right, as the app's (the shadow is the back colour in this style).
        SubtitleEdge::Shadow => ("outline-and-shadow", "0", "2", black(75)),
        // One box behind all of the text, without the outline; the shadow's offset is its margin.
        SubtitleEdge::Box(opacity) => ("background-box", "0", "6", black(opacity)),
    };
    let margin = match style.height {
        SubtitleHeight::Low => "8",
        SubtitleHeight::Normal => "22",
        SubtitleHeight::High => "70",
    };
    vec![
        ("sub-scale", format!("{}", style.size.scale())),
        ("sub-color", format!("#FF{:06X}", style.color.rgb())),
        ("sub-border-style", border.to_owned()),
        ("sub-outline-size", outline.to_owned()),
        ("sub-outline-color", black(100)),
        ("sub-shadow-offset", shadow.to_owned()),
        ("sub-back-color", back),
        ("sub-margin-y", margin.to_owned()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{SubtitleColor, SubtitleSize};

    fn option(options: &[(&'static str, String)], name: &str) -> String {
        options.iter().find(|(key, _)| *key == name).map(|(_, value)| value.clone()).unwrap_or_default()
    }

    #[test]
    fn the_default_is_mpvs_plain_look() {
        let options = mpv_options(SubtitleStyle::default());
        assert_eq!(option(&options, "sub-scale"), "1");
        assert_eq!(option(&options, "sub-color"), "#FFFFFFFF");
        assert_eq!(option(&options, "sub-border-style"), "outline-and-shadow");
        assert_eq!(option(&options, "sub-margin-y"), "22");
    }

    #[test]
    fn a_chosen_look_is_mpvs_options() {
        let options = mpv_options(SubtitleStyle {
            size: SubtitleSize::Large,
            color: SubtitleColor::Yellow,
            edge: SubtitleEdge::Box(50),
            height: SubtitleHeight::High,
        });
        assert_eq!(option(&options, "sub-scale"), "1.3");
        assert_eq!(option(&options, "sub-color"), "#FFFFEB3B");
        assert_eq!(option(&options, "sub-border-style"), "background-box");
        assert_eq!(option(&options, "sub-back-color"), "#80000000");
        assert_eq!(option(&options, "sub-margin-y"), "70");
    }

    #[test]
    fn every_look_sets_the_same_options() {
        let names = |style| mpv_options(style).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        let plain = names(SubtitleStyle::default());
        for edge in SubtitleEdge::ALL {
            assert_eq!(names(SubtitleStyle { edge, ..SubtitleStyle::default() }), plain);
        }
    }

    #[test]
    fn a_size_steps_within_its_range() {
        assert_eq!(SubtitleSize::Normal.step(1), Some(SubtitleSize::Large));
        assert_eq!(SubtitleSize::Small.step(-1), None);
        assert_eq!(SubtitleSize::ExtraLarge.step(1), None);
    }
}
