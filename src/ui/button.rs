//! Buttons: the app's look over `nsh_base::button`, which brings the role, focus and keys.

use nsh_base::{button, theme};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use nsh_icon::{icon, labeled_icon};

use super::tokens::motion;

/// How far a focused button's ring reaches out of it (3 points from it, 3 wide): the room to keep
/// between buttons in a row on a TV, which a ring may not cross into the next.
pub const FOCUS_RING_ROOM: f32 = 6.0;

/// What a button is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// The one action of a surface: white, dark text (Remux's Play).
    Primary,
    /// The others: a dark round.
    Secondary,
}

/// How big it is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// A phone's.
    Regular,
    /// Big enough to aim at from a couch, or on a wide screen.
    Large,
}

impl Size {
    fn height(self) -> f32 {
        match self {
            Size::Regular => 40.0,
            Size::Large => 44.0,
        }
    }
}

/// The colors, press, focus ring and motion every button shares.
fn base(variant: Variant, size: Size) -> nsh_base::ButtonElement {
    let (bg, fg) = match variant {
        Variant::Primary => (theme().primary, theme().primary_foreground),
        Variant::Secondary => (theme().secondary, theme().secondary_foreground),
    };
    button()
        .h(px(size.height()))
        .flex_row()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .transition_transform()
        .duration(motion::FAST)
        .ease_out()
        .active(|s| s.scale(motion::PRESS_SCALE).opacity(0.9))
        .hover(|s| s.opacity(0.9))
        // A remote's focus: the button turns white, with a ring around it. It does not grow: grown
        // with its ring it reached over the button beside it (the ring keeps to the room of
        // `FOCUS_RING_ROOM` around the button).
        .focus_visible(move |s| {
            s.bg(theme().primary)
                .text_color(theme().primary_foreground)
                .outline(px(3.0))
                .outline_offset(px(3.0))
                .outline_color(theme().ring)
        })
        .disabled_style(|s| s.opacity(0.5))
}

/// A button with an icon and a label.
pub fn text_button(
    variant: Variant,
    size: Size,
    glyph: impl IntoReactive<ImageSrc>,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let large = size == Size::Large;
    // A label may change (Play that becomes Resume once known).
    let label = label.into_reactive();
    let said = label.clone();
    base(variant, size)
        .accessibility_label(move || said.get())
        .px_6()
        .min_w(px(if large { 256.0 } else { 160.0 }))
        .on_press(on_press)
        .child(icon(glyph).size(px(18.0)))
        .child(text(move || label.get()).font_weight(FontWeight::SEMIBOLD).when(large, |t| t.text_base()).when(!large, |t| t.text_sm()))
}

/// A round button with only an icon, which says what it does to screen readers.
pub fn icon_button(
    size: Size,
    glyph: impl IntoReactive<ImageSrc>,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let label: SharedString = label.into();
    base(Variant::Secondary, size)
        .w(px(size.height()))
        .active(|s| s.scale(motion::ICON_PRESS_SCALE).opacity(0.9))
        .accessibility_label(label.clone())
        .on_press(on_press)
        .child(labeled_icon(glyph, label).size(px(19.0)))
}
