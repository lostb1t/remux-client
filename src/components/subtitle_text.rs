//! A subtitle as the app draws it (Android, whose ExoPlayer hands over the text, and the web,
//! whose `<video>` does), in the look of the settings. mpv draws its own (`player/subtitle_style.rs`).

use nsh_core::geometry::Points;
use nsh_core::prelude::*;
use nsh_core::{Color, TextShadow};

use crate::settings::{SubtitleEdge, SubtitleStyle};
use crate::ui::tokens::{is_tv, subtitle_edge};

/// Its size at normal: as large on a TV (32 of its 540 points high, as large on the picture where
/// the app is drawn smaller: `tokens::zoom`) as on a phone (20).
fn base_size() -> f32 {
    if is_tv() { 32.0 / crate::ui::tokens::zoom() } else { 20.0 }
}

/// How far above the bottom of the picture, with no controls over it.
pub fn subtitle_bottom(style: SubtitleStyle) -> f32 {
    use crate::settings::SubtitleHeight::*;
    match style.height {
        Low => 16.0,
        Normal => 48.0,
        High => 120.0,
    }
}

/// `line` in the look `style` says, centred. Made again for another look (a text's shadow is set
/// once): `dynamic(move || subtitle_text(line, settings().subtitles))`.
pub fn subtitle_text(line: impl IntoReactive<SharedString> + 'static, style: SubtitleStyle) -> impl IntoElement {
    let shadow = match style.edge {
        // White with a black edge around the letters, as Remux's subtitles were: NSH has no stroke
        // for text, so a shadow on every side (no offset, a little blur) draws the edge.
        SubtitleEdge::Outline => Some(TextShadow { color: Color::BLACK, offset_x: Points(0.0), offset_y: Points(0.0), radius: Points(if is_tv() { 4.0 } else { 3.0 }) }),
        SubtitleEdge::Shadow => Some(TextShadow { color: Color::BLACK, offset_x: Points(1.5), offset_y: Points(2.0), radius: Points(if is_tv() { 5.0 } else { 4.0 }) }),
        SubtitleEdge::Box(_) => None,
    };
    let line = text(line)
        .text_center()
        .text_size(px(base_size() * style.size.scale()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(AdaptiveColor::rgb(style.color.rgb(), style.color.rgb()));
    let line = match shadow {
        Some(shadow) => line.text_shadow([shadow]).text_shadow_color(subtitle_edge()),
        None => line,
    };
    match style.edge {
        SubtitleEdge::Box(opacity) => view()
            .px(px(10.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(subtitle_edge().opacity(f32::from(opacity.min(100)) / 100.0))
            .child(line)
            .into_element(),
        _ => line.into_element(),
    }
}
