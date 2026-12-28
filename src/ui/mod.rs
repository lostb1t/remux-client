//! The app's own components over `nsh_base`: features compose these, they do not style.

mod button;
mod chips;
mod feedback;
mod field;
mod media_card;
mod menu;
mod read_more;
mod row_arrows;
mod sheet;
mod skeleton;
#[cfg(target_os = "android")]
pub mod spinner_android;
mod surface;
pub mod tokens;

pub use button::{icon_button, text_button, Size, Variant, FOCUS_RING_ROOM};
pub use chips::chips;
pub use feedback::{empty, spinner};
pub use field::{field, field_named, field_then, FieldKind};
pub use media_card::{captioned_card, card_gap, card_size, grid_card, media_card};
pub use menu::{focused as row_focused, item_row, menu_choice_at, menu_choice_checked, menu_group, menu_heading, menu_note, menu_row, menu_row_at, stepper_row, switch_row};
pub use sheet::{sheet, sheet_focusing, sheet_full, sheet_pages};
pub use read_more::read_more;
pub use row_arrows::RowArrows;
pub use skeleton::skeleton_box;
pub use surface::glass_surface;

/// A part of a builder's chain made by a function of its own (NSH's `when` with no condition):
/// `view().apply(keys).child(…)`.
pub trait Apply: Sized {
    fn apply(self, f: impl FnOnce(Self) -> Self) -> Self {
        f(self)
    }
}

impl<T> Apply for T {}
