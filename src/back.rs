//! Going back: the app's listeners, newest first until one takes it, as NSH's `on_back_press` runs
//! them (Android's back button, a remote's Back).
//!
//! On a Linux desktop NSH's runtime does not bring Escape (nor Alt+Left, the mouse's back button)
//! to the app's listeners: only its own stacks go back by it, which a TV's layout uses (Steam's
//! Game Mode), the other layouts not. Seen on NSH 0.8.0 and 0.9.0. So the shell takes an Escape
//! that reached it itself ([`escape`]) and runs the listeners here. Should NSH bring it as well,
//! the second of the two within a moment is not run again ([`press`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nsh_core::prelude::*;

type Listener = Rc<dyn Fn() -> bool>;

thread_local! {
    static LISTENERS: RefCell<Vec<(u64, Listener)>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
    /// When a back was last taken (ms), so that one press is not taken twice.
    static TAKEN: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// How many fields have the focus (one, or none): Escape there only leaves the field.
    static TYPING: Cell<u32> = const { Cell::new(0) };
}

/// Two backs closer together than this are one press, come two ways.
const ONE_PRESS_MS: f64 = 150.0;

/// `f` hears back while the current owner lives (returns whether it took it): NSH's
/// `on_back_press`, and the app's own Escape on Linux.
pub fn on_back(f: impl Fn() -> bool + 'static) {
    let f: Listener = Rc::new(f);
    let id = NEXT.with(|next| {
        next.set(next.get() + 1);
        next.get()
    });
    LISTENERS.with(|listeners| listeners.borrow_mut().push((id, f.clone())));
    cleanup(move || LISTENERS.with(|listeners| listeners.borrow_mut().retain(|(other, _)| *other != id)));
    on_back_press(move || {
        if just_taken() {
            return true;
        }
        let taken = f();
        if taken {
            TAKEN.with(|at| at.set(nsh_core::time::unix_ms()));
        }
        taken
    });
}

fn just_taken() -> bool {
    nsh_core::time::unix_ms() - TAKEN.with(Cell::get) < ONE_PRESS_MS
}

/// Back, by the app's listeners, newest first: whether one took it.
pub fn press() -> bool {
    if just_taken() {
        return true;
    }
    let listeners: Vec<Listener> = LISTENERS.with(|listeners| listeners.borrow().iter().rev().map(|(_, f)| f.clone()).collect());
    let taken = listeners.into_iter().any(|f| f());
    if taken {
        TAKEN.with(|at| at.set(nsh_core::time::unix_ms()));
    }
    taken
}

/// What the shell does with a key that reached it: on Linux an Escape that nothing took (a part
/// that takes it itself, `capture_keys`; a field, which it leaves) is back.
pub fn escape(event: &nsh_core::keyboard::KeyEvent) {
    if cfg!(target_os = "linux") && event.key.as_ref() == "Escape" && !event.default_prevented && TYPING.with(Cell::get) == 0 {
        press();
    }
}

/// A field got the focus (`true`) or lost it: Escape there leaves it, it is no back.
pub fn typing(focused: bool) {
    TYPING.with(|typing| typing.set(if focused { typing.get() + 1 } else { typing.get().saturating_sub(1) }));
}
