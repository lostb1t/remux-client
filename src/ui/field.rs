//! A text field (Remux's `MenuInput`): a pill on the group color, the text at the size of a row.

use nsh_base::{input, theme};
use nsh_core::prelude::*;
use nsh_core::{AutoCapitalize, AutoFill, KeyboardType, ReturnKeyType, SubmitBehavior};

use super::tokens::group;

/// What a field holds: it sets the keyboard, the masking and what the system may fill in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    /// A server's address.
    Url,
    Username,
    Password,
}

/// A field with `placeholder`, controlled by `value`; `on_submit` on Return.
pub fn field(value: Signal<String>, placeholder: impl Into<String>, on_submit: impl Fn(&str) + 'static) -> impl IntoElement {
    field_of(FieldKind::Text, value, placeholder, on_submit)
}

/// A field for `kind` of text.
pub fn field_of(kind: FieldKind, value: Signal<String>, placeholder: impl Into<String>, on_submit: impl Fn(&str) + 'static) -> impl IntoElement {
    field_named(kind, value, placeholder, on_submit, element_ref())
}

/// A field that `me` names (to give the focus to).
pub fn field_named(kind: FieldKind, value: Signal<String>, placeholder: impl Into<String>, on_submit: impl Fn(&str) + 'static, me: ElementRef) -> impl IntoElement {
    made(kind, value, placeholder, on_submit, me, None)
}

/// A field of a form, whose Return goes on to `next` (a field, or the form's button): the keyboard
/// says Next, and the focus stays in the form. (A field that lets go of the focus leaves a TV's
/// remote nowhere: its next arrow starts again at the first field, which opens the keyboard.)
pub fn field_then(kind: FieldKind, value: Signal<String>, placeholder: impl Into<String>, me: ElementRef, next: ElementRef) -> impl IntoElement {
    made(kind, value, placeholder, |_: &str| {}, me, Some(next))
}

fn made(kind: FieldKind, value: Signal<String>, placeholder: impl Into<String>, on_submit: impl Fn(&str) + 'static, me: ElementRef, next: Option<ElementRef>) -> impl IntoElement {
    let mut field = input()
        .element_ref(&me)
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .on_submit(move |text: &str| {
            match next {
                Some(next) => next.focus(),
                // Keys go on from the field once it is sent (a TV's keyboard goes with its focus):
                // what was asked for is below it.
                None if super::tokens::keys_now() => me.blur(),
                None => {}
            }
            on_submit(text)
        })
        // Escape in it leaves it, it is no back (`back::escape`).
        .on_focus(|| crate::back::typing(true))
        .on_blur(|| crate::back::typing(false))
        // Where the remote is, when the keyboard is closed.
        .focus_visible(|s| s.outline(px(3.0)).outline_offset(px(1.0)).outline_color(theme().ring))
        .placeholder(placeholder.into())
        .px_4()
        .py(px(14.0))
        .rounded_full()
        .bg(group())
        .text_size(px(17.0))
        .text_color(theme().foreground)
        // The app is dark only: the dark value.
        .placeholder_color(theme().foreground.opacity(0.3).dark);
    field = match kind {
        FieldKind::Text => field,
        FieldKind::Url => field.keyboard_type(KeyboardType::Url).auto_capitalize(AutoCapitalize::None).auto_fill(AutoFill::Url),
        FieldKind::Username => field.auto_capitalize(AutoCapitalize::None).auto_fill(AutoFill::Username),
        FieldKind::Password => field.masked(true).auto_fill(AutoFill::Password),
    };
    if next.is_some() {
        field = field.return_key_type(ReturnKeyType::Next).submit_behavior(SubmitBehavior::Submit);
    }
    field
}
