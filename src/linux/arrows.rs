//! The arrow keys moving the focus to the nearest control that way, as Android's focus search does:
//! NSH's Linux runtime moves it only with Tab. On any Linux (a keyboard, an HTPC's remote, a
//! controller, `gamepad`). Only the arrows nothing else took: a part that sends the focus itself
//! (`tv_focus`, the player's keys) has them first.

use nsh_platform_linux::gtk4 as gtk;
use gtk::{glib, graphene, prelude::*};

#[derive(Clone, Copy, Debug)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The arrows the app left alone move the focus, by two controllers:
///
/// - with something focused, one on the window's content in the bubble phase: after NSH's own
///   controller, in the capture phase, which gives a focused view the keys its `capture_keys`
///   takes (`tv_focus`'s, a menu's) and stops them; and before NSH's keyboard scrolling, on the
///   window, which would move the page a line instead (a page that can scroll; a TV's glides,
///   so there it did not).
/// - with nothing focused (the key goes to the window itself, past the content), one on the
///   window in the capture phase: no view takes keys then, and the page would scroll.
///
/// Where there is nothing that way, the key goes on: the page scrolls.
pub(super) fn install(window: &gtk::Window) {
    let first = gtk::EventControllerKey::new();
    first.set_propagation_phase(gtk::PropagationPhase::Capture);
    first.connect_key_pressed(|keys, key, _, modifiers| match keys.widget().and_downcast::<gtk::Window>() {
        Some(window) if focused(&window).is_none() => arrow(&window, key, modifiers),
        _ => glib::Propagation::Proceed,
    });
    window.add_controller(first);
    let Some(content) = window.child() else {
        log::warn!("arrows: the window has no content");
        return;
    };
    let then = gtk::EventControllerKey::new();
    then.set_propagation_phase(gtk::PropagationPhase::Bubble);
    then.connect_key_pressed(|keys, key, _, modifiers| match keys.widget().and_then(|content| content.root()).and_downcast::<gtk::Window>() {
        Some(window) => arrow(&window, key, modifiers),
        None => glib::Propagation::Proceed,
    });
    content.add_controller(then);
}

/// An arrow (without Shift, Ctrl or Alt, and not one a field takes) moves the focus that way.
fn arrow(window: &gtk::Window, key: gtk::gdk::Key, modifiers: gtk::gdk::ModifierType) -> glib::Propagation {
    let direction = match key {
        gtk::gdk::Key::Left | gtk::gdk::Key::KP_Left => Direction::Left,
        gtk::gdk::Key::Right | gtk::gdk::Key::KP_Right => Direction::Right,
        gtk::gdk::Key::Up | gtk::gdk::Key::KP_Up => Direction::Up,
        gtk::gdk::Key::Down | gtk::gdk::Key::KP_Down => Direction::Down,
        _ => return glib::Propagation::Proceed,
    };
    let held = gtk::gdk::ModifierType::SHIFT_MASK | gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::ALT_MASK;
    if modifiers.intersects(held) || typing(window, direction) {
        return glib::Propagation::Proceed;
    }
    if step(window, direction) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
}

/// The view or field with the focus, with where it is.
fn focused(window: &gtk::Window) -> Option<(Rect, gtk::Widget)> {
    let root = window.upcast_ref::<gtk::Widget>();
    gtk::prelude::GtkWindowExt::focus(window)
        .filter(|widget| widget.type_().name() == "NshView" || widget.is::<gtk::Text>())
        .and_then(|widget| Some((rect(&widget, root)?, widget)))
}

/// A text field has the focus and takes the arrow: left and right move its caret, and up and down
/// a text of several lines'; up and down leave a field of one line, as a remote's do on Android.
fn typing(window: &gtk::Window, direction: Direction) -> bool {
    let mut widget = gtk::prelude::GtkWindowExt::focus(window);
    while let Some(w) = widget {
        if w.is::<gtk::TextView>() {
            return true;
        }
        if w.is::<gtk::Text>() {
            return matches!(direction, Direction::Left | Direction::Right);
        }
        widget = w.parent();
    }
    false
}

#[derive(Clone, Copy)]
struct Rect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Rect {
    fn of(bounds: &graphene::Rect) -> Self {
        Self { left: bounds.x(), top: bounds.y(), right: bounds.x() + bounds.width(), bottom: bounds.y() + bounds.height() }
    }

    fn center(&self) -> (f32, f32) {
        ((self.left + self.right) / 2.0, (self.top + self.bottom) / 2.0)
    }

    fn is_empty(&self) -> bool {
        self.right - self.left < 1.0 || self.bottom - self.top < 1.0
    }

    fn intersect(&self, other: &Rect) -> Rect {
        Rect {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }
}

/// Where `widget` is in the window.
fn rect(widget: &gtk::Widget, window: &gtk::Widget) -> Option<Rect> {
    widget.compute_bounds(window).map(|bounds| Rect::of(&bounds)).filter(|rect| !rect.is_empty())
}

/// A control the focus can go to: NSH's views that take presses (GTK's buttons; links, tabs,
/// switches and the like by the role the app gave them).
fn is_control(widget: &gtk::Widget) -> bool {
    use gtk::AccessibleRole as Role;
    // A field (NSH's input is GTK's own text).
    if widget.is::<gtk::Text>() {
        return true;
    }
    widget.type_().name() == "NshView"
        && matches!(
            widget.accessible_role(),
            Role::Button | Role::Link | Role::Tab | Role::Checkbox | Role::Radio | Role::Switch | Role::MenuItem | Role::MenuItemCheckbox | Role::MenuItemRadio
        )
}

/// The controls in the window, with where they are: shown, reachable by the pointer, and not
/// under something else (a sheet, a dialog). One out of sight (a poster further along a row)
/// counts where the part of it that shows, a row's scroll view, is not under something else.
/// Not one larger than a quarter of the window: a background that takes a click (a wide
/// window's hero banner), from which the arrows would go to whatever is under its middle.
fn controls(window: &gtk::Widget) -> Vec<(gtk::Widget, Rect)> {
    let Some(screen) = rect(window, window) else { return Vec::new() };
    let quarter = (screen.right - screen.left) * (screen.bottom - screen.top) / 4.0;
    let mut found = Vec::new();
    let mut stack = vec![window.clone()];
    while let Some(widget) = stack.pop() {
        let mut child = widget.first_child();
        while let Some(c) = child {
            if c.is_visible() && c.is_mapped() && c.can_target() && c.is_sensitive() {
                if is_control(&c)
                    && let Some(at) = rect(&c, window)
                    && (at.right - at.left) * (at.bottom - at.top) <= quarter
                    && uncovered(&c, window, &screen)
                {
                    found.push((c.clone(), at));
                }
                stack.push(c.clone());
            }
            child = c.next_sibling();
        }
    }
    found
}

/// Whether the part of `control` that shows (or of the nearest view around it that shows) is
/// what the pointer would reach there: nothing lies over it.
fn uncovered(control: &gtk::Widget, window: &gtk::Widget, screen: &Rect) -> bool {
    let mut shown = Some(control.clone());
    while let Some(widget) = shown {
        if let Some(at) = rect(&widget, window) {
            let part = at.intersect(screen);
            if !part.is_empty() {
                let (x, y) = part.center();
                return window
                    .pick(x as f64, y as f64, gtk::PickFlags::DEFAULT)
                    .is_some_and(|hit| hit == widget || hit.is_ancestor(&widget));
            }
        }
        shown = widget.parent();
    }
    false
}

/// The focus to the nearest control in `direction`, as Android's focus search goes: of those
/// that way, the ones level with the focused one first, then the nearest (along the way counts
/// thirteen times across it). Nothing focused: the first control on screen. Whether it moved.
fn step(window: &gtk::Window, direction: Direction) -> bool {
    let root = window.upcast_ref::<gtk::Widget>();
    let candidates = controls(root);
    let target = match &focused(window) {
        Some((from, widget)) => nearest(from, direction, candidates.iter().filter(|(c, _)| c != widget && !widget.is_ancestor(c) && !c.is_ancestor(widget))),
        None => candidates
            .iter()
            .filter(|(_, at)| at.top >= 0.0 && at.left >= 0.0)
            .min_by(|(_, a), (_, b)| (a.top, a.left).partial_cmp(&(b.top, b.left)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(c, _)| c.clone()),
    };
    let Some(target) = target else {
        log::debug!("arrows: nothing {direction:?}");
        return false;
    };
    log::debug!("arrows: {direction:?} to {:?} at {:?}", target.accessible_role(), rect(&target, root).map(|at| (at.left, at.top)));
    // As NSH's `focus()` does: a view takes the focus once offered it, and is unfocusable again
    // once it lost it. A field is focusable as it is.
    if target.is::<gtk::Text>() {
        return target.grab_focus();
    }
    target.set_focusable(true);
    if !target.grab_focus() {
        target.set_focusable(false);
        return false;
    }
    true
}

fn nearest<'a>(from: &Rect, direction: Direction, candidates: impl Iterator<Item = &'a (gtk::Widget, Rect)>) -> Option<gtk::Widget> {
    let mut level: Option<(f32, &gtk::Widget)> = None;
    let mut any: Option<(f32, &gtk::Widget)> = None;
    for (widget, to) in candidates {
        if !is_that_way(from, to, direction) {
            continue;
        }
        let score = score(from, to, direction);
        if level_with(from, to, direction) && level.is_none_or(|(best, _)| score < best) {
            level = Some((score, widget));
        }
        if any.is_none_or(|(best, _)| score < best) {
            any = Some((score, widget));
        }
    }
    level.or(any).map(|(_, widget)| widget.clone())
}

/// Android's `FocusFinder.isCandidate`: `to` lies further that way than `from`.
fn is_that_way(from: &Rect, to: &Rect, direction: Direction) -> bool {
    match direction {
        Direction::Left => (from.right > to.right || from.left >= to.right) && from.left > to.left,
        Direction::Right => (from.left < to.left || from.right <= to.left) && from.right < to.right,
        Direction::Up => (from.bottom > to.bottom || from.top >= to.bottom) && from.top > to.top,
        Direction::Down => (from.top < to.top || from.bottom <= to.top) && from.bottom < to.bottom,
    }
}

/// `to` overlaps `from` across the way: the next in its row going sideways, in its column going
/// up and down.
fn level_with(from: &Rect, to: &Rect, direction: Direction) -> bool {
    match direction {
        Direction::Left | Direction::Right => to.top < from.bottom && to.bottom > from.top,
        Direction::Up | Direction::Down => to.left < from.right && to.right > from.left,
    }
}

/// Android's weighting: the distance along the way thirteen times the distance across it.
fn score(from: &Rect, to: &Rect, direction: Direction) -> f32 {
    let (from_x, from_y) = from.center();
    let (to_x, to_y) = to.center();
    let (along, across) = match direction {
        Direction::Left => ((from.left - to.right).max(0.0), (from_y - to_y).abs()),
        Direction::Right => ((to.left - from.right).max(0.0), (from_y - to_y).abs()),
        Direction::Up => ((from.top - to.bottom).max(0.0), (from_x - to_x).abs()),
        Direction::Down => ((to.top - from.bottom).max(0.0), (from_x - to_x).abs()),
    };
    13.0 * along * along + across * across
}
