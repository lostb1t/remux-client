//! Steam's Game Mode on Linux (a Steam Deck, Steam on a TV), where the app is the TV app driven
//! with a controller, whose buttons Steam turns into the keys a remote gives (`ui::tokens::
//! game_mode`). Two things Android TV does by itself are done here:
//!
//! - the window full screen, at the TV's size: 960 points across, as an Android TV gives (a
//!   1080p TV at twice its pixels), whatever screen the Deck shows on (its own of 1280 pixels, a
//!   TV or glasses of 1920 it is docked to), and again when it is docked or undocked. GTK's scale
//!   on X11 is a whole number: it takes what it can (2 on 1920), and a window smaller than the
//!   screen the rest (960 by 600 on the Deck's own, which gamescope fits to the screen);
//! - the arrow keys moving the focus to the nearest control that way, as Android's focus search
//!   does: NSH's Linux runtime moves it only with Tab. Only the arrows nothing else took: a part
//!   that sends the focus itself (`tv_focus`, the player's keys) has them first.
//!
//! - the controller: with Steam's default layout for a game it is a gamepad (Steam's virtual one,
//!   an X-Box 360 pad), not keys. Its buttons are turned into the keys a remote gives, through
//!   the window's own input (XTest: Game Mode's windows are X11's, on gamescope's Xwayland), so
//!   they go where a key goes: the D-pad and the left stick the arrows (again and again while
//!   held), A Enter, B Escape (NSH's Back on Linux).

use nsh_platform_linux::gtk4 as gtk;
use gtk::{glib, graphene, prelude::*};

/// Once, as the app starts: in Game Mode, the window full screen and the arrows moving the focus
/// as soon as the window is there.
pub fn start() {
    if !crate::ui::tokens::game_mode() {
        return;
    }
    std::thread::Builder::new().name("gamepad".into()).spawn(gamepad::run).ok();
    glib::MainContext::default().invoke(|| {
        let mut tries = 0;
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            tries += 1;
            match gtk::Window::list_toplevels().into_iter().find_map(|window| window.downcast::<gtk::Window>().ok()) {
                Some(window) => {
                    log::info!("Game Mode: full screen, the arrows move the focus");
                    size::follow(&window);
                    arrows(&window);
                    glib::ControlFlow::Break
                }
                None if tries < 100 => glib::ControlFlow::Continue,
                None => glib::ControlFlow::Break,
            }
        });
    });
}

#[derive(Clone, Copy, Debug)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The arrows the app left alone (they come back up to the window) move the focus.
fn arrows(window: &gtk::Window) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Bubble);
    keys.connect_key_pressed(|keys, key, _, modifiers| {
        let direction = match key {
            gtk::gdk::Key::Left | gtk::gdk::Key::KP_Left => Direction::Left,
            gtk::gdk::Key::Right | gtk::gdk::Key::KP_Right => Direction::Right,
            gtk::gdk::Key::Up | gtk::gdk::Key::KP_Up => Direction::Up,
            gtk::gdk::Key::Down | gtk::gdk::Key::KP_Down => Direction::Down,
            _ => return glib::Propagation::Proceed,
        };
        let held = gtk::gdk::ModifierType::SHIFT_MASK | gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::ALT_MASK;
        let Some(window) = keys.widget().and_downcast::<gtk::Window>() else {
            return glib::Propagation::Proceed;
        };
        if modifiers.intersects(held) || typing(&window) {
            return glib::Propagation::Proceed;
        }
        if step(&window, direction) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
}

/// A text field has the focus: the arrows move its caret.
fn typing(window: &gtk::Window) -> bool {
    let mut widget = gtk::prelude::GtkWindowExt::focus(window);
    while let Some(w) = widget {
        if w.is::<gtk::Text>() || w.is::<gtk::TextView>() {
            return true;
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
    widget.type_().name() == "NshView"
        && matches!(
            widget.accessible_role(),
            Role::Button | Role::Link | Role::Tab | Role::Checkbox | Role::Radio | Role::Switch | Role::MenuItem | Role::MenuItemCheckbox | Role::MenuItemRadio
        )
}

/// The controls in the window, with where they are: shown, reachable by the pointer, and not
/// under something else (a sheet, a dialog). One out of sight (a poster further along a row)
/// counts where the part of it that shows, a row's scroll view, is not under something else.
fn controls(window: &gtk::Widget) -> Vec<(gtk::Widget, Rect)> {
    let Some(screen) = rect(window, window) else { return Vec::new() };
    let mut found = Vec::new();
    let mut stack = vec![window.clone()];
    while let Some(widget) = stack.pop() {
        let mut child = widget.first_child();
        while let Some(c) = child {
            if c.is_visible() && c.is_mapped() && c.can_target() && c.is_sensitive() {
                if is_control(&c)
                    && let Some(at) = rect(&c, window)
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
    let focused = gtk::prelude::GtkWindowExt::focus(window)
        .filter(|widget| widget.type_().name() == "NshView")
        .and_then(|widget| Some((rect(&widget, root)?, widget)));
    let target = match &focused {
        Some((from, widget)) => nearest(from, direction, candidates.iter().filter(|(c, _)| c != widget && !widget.is_ancestor(c) && !c.is_ancestor(widget))),
        None => candidates
            .iter()
            .filter(|(_, at)| at.top >= 0.0 && at.left >= 0.0)
            .min_by(|(_, a), (_, b)| (a.top, a.left).partial_cmp(&(b.top, b.left)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(c, _)| c.clone()),
    };
    let Some(target) = target else {
        log::debug!("Game Mode: nothing {direction:?}");
        return false;
    };
    // As NSH's `focus()` does: a view takes the focus once offered it, and is unfocusable again
    // once it lost it.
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

/// Steam's virtual gamepad as a remote's keys.
mod gamepad {
    use std::ffi::{CString, c_char, c_int, c_ulong, c_void};
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};

    const EV_KEY: u16 = 1;
    const EV_ABS: u16 = 3;
    const BTN_SOUTH: u16 = 0x130;
    const BTN_EAST: u16 = 0x131;
    const BTN_DPAD_UP: u16 = 0x220;
    const BTN_DPAD_DOWN: u16 = 0x221;
    const BTN_DPAD_LEFT: u16 = 0x222;
    const BTN_DPAD_RIGHT: u16 = 0x223;
    const ABS_X: u16 = 0;
    const ABS_Y: u16 = 1;
    const ABS_HAT0X: u16 = 0x10;
    const ABS_HAT0Y: u16 = 0x11;
    /// How far the stick goes before it counts (an X-Box pad's runs to 32767).
    const STICK: i32 = 20000;
    /// A held direction: again after this, then every `REPEAT`.
    const DELAY: Duration = Duration::from_millis(400);
    const REPEAT: Duration = Duration::from_millis(110);

    const XK_LEFT: c_ulong = 0xff51;
    const XK_UP: c_ulong = 0xff52;
    const XK_RIGHT: c_ulong = 0xff53;
    const XK_DOWN: c_ulong = 0xff54;
    const XK_RETURN: c_ulong = 0xff0d;
    const XK_ESCAPE: c_ulong = 0xff1b;

    /// The X server's keys, through XTest: a connection of this thread's own.
    struct Keys {
        _x11: libloading::Library,
        _xtst: libloading::Library,
        display: *mut c_void,
        keycode: unsafe extern "C" fn(*mut c_void, c_ulong) -> u8,
        fake: unsafe extern "C" fn(*mut c_void, u32, c_int, c_ulong) -> c_int,
        flush: unsafe extern "C" fn(*mut c_void) -> c_int,
    }

    impl Keys {
        fn open() -> Option<Self> {
            // SAFETY: Xlib's and XTest's functions with their signatures (Xlib.h, XTest.h), on a
            // display this thread opens and alone uses.
            unsafe {
                let x11 = libloading::Library::new("libX11.so.6").ok()?;
                let xtst = libloading::Library::new("libXtst.so.6").ok()?;
                let open: libloading::Symbol<unsafe extern "C" fn(*const c_char) -> *mut c_void> = x11.get(b"XOpenDisplay\0").ok()?;
                let keycode = *x11.get(b"XKeysymToKeycode\0").ok()?;
                let flush = *x11.get(b"XFlush\0").ok()?;
                let fake = *xtst.get(b"XTestFakeKeyEvent\0").ok()?;
                let name = CString::new(std::env::var("DISPLAY").ok()?).ok()?;
                let display = open(name.as_ptr());
                if display.is_null() {
                    return None;
                }
                Some(Self { _x11: x11, _xtst: xtst, display, keycode, fake, flush })
            }
        }

        fn tap(&self, keysym: c_ulong) {
            // SAFETY: the display is open (`open`), and only this thread uses it.
            unsafe {
                let code = (self.keycode)(self.display, keysym);
                if code == 0 {
                    return;
                }
                (self.fake)(self.display, code as u32, 1, 0);
                (self.fake)(self.display, code as u32, 0, 0);
                (self.flush)(self.display);
            }
        }
    }

    /// Steam's virtual gamepad (vendor 28de, product 11ff): Steam makes one for the game it
    /// started, after the game may have started.
    fn find() -> Option<std::fs::File> {
        let entries = std::fs::read_dir("/sys/class/input").ok()?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("event") {
                continue;
            }
            let id = |what: &str| std::fs::read_to_string(entry.path().join("device/id").join(what)).unwrap_or_default();
            if id("vendor").trim() == "28de" && id("product").trim() == "11ff" {
                match std::fs::File::open(format!("/dev/input/{name}")) {
                    Ok(file) => {
                        log::info!("Game Mode: the controller is /dev/input/{name}");
                        return Some(file);
                    }
                    Err(error) => log::warn!("Game Mode: /dev/input/{name}: {error}"),
                }
            }
        }
        None
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Held {
        None,
        Key(c_ulong),
    }

    pub fn run() {
        let Some(keys) = Keys::open() else {
            log::warn!("Game Mode: no XTest, the controller does nothing");
            return;
        };
        loop {
            match find() {
                Some(pad) => read(&pad, &keys),
                None => std::thread::sleep(Duration::from_secs(2)),
            }
        }
    }

    /// The pad's events until it goes away (Steam takes it away, the game's controller changes).
    fn read(pad: &std::fs::File, keys: &Keys) {
        // The direction held by the D-pad and by the stick, each on its own.
        let (mut hat_x, mut hat_y, mut stick_x, mut stick_y) = (0i32, 0i32, 0i32, 0i32);
        let mut held = Held::None;
        let mut next = Instant::now();
        let mut event = [0u8; 24];
        loop {
            let wait = match held {
                Held::None => -1,
                Held::Key(_) => next.saturating_duration_since(Instant::now()).as_millis() as c_int,
            };
            let mut poll = libc::pollfd { fd: pad.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: one pollfd, for a file that stays open through the call.
            let ready = unsafe { libc::poll(&mut poll, 1, wait) };
            if ready < 0 {
                return;
            }
            if ready == 0 {
                if let Held::Key(key) = held {
                    keys.tap(key);
                    next = Instant::now() + REPEAT;
                }
                continue;
            }
            if poll.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                return;
            }
            // SAFETY: reading into a buffer of the size of one `input_event` (64 bits).
            let read = unsafe { libc::read(pad.as_raw_fd(), event.as_mut_ptr().cast(), event.len()) };
            if read != event.len() as isize {
                return;
            }
            let kind = u16::from_ne_bytes([event[16], event[17]]);
            let code = u16::from_ne_bytes([event[18], event[19]]);
            let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
            let stick = |value: i32| if value > STICK { 1 } else if value < -STICK { -1 } else { 0 };
            match (kind, code) {
                (EV_KEY, BTN_SOUTH) if value == 1 => keys.tap(XK_RETURN),
                (EV_KEY, BTN_EAST) if value == 1 => keys.tap(XK_ESCAPE),
                (EV_KEY, BTN_DPAD_UP) => hat_y = if value == 1 { -1 } else { 0 },
                (EV_KEY, BTN_DPAD_DOWN) => hat_y = if value == 1 { 1 } else { 0 },
                (EV_KEY, BTN_DPAD_LEFT) => hat_x = if value == 1 { -1 } else { 0 },
                (EV_KEY, BTN_DPAD_RIGHT) => hat_x = if value == 1 { 1 } else { 0 },
                (EV_ABS, ABS_HAT0X) => hat_x = value.signum(),
                (EV_ABS, ABS_HAT0Y) => hat_y = value.signum(),
                (EV_ABS, ABS_X) => stick_x = stick(value),
                (EV_ABS, ABS_Y) => stick_y = stick(value),
                _ => continue,
            }
            // The D-pad before the stick; one direction at a time, the vertical one first.
            let (x, y) = if hat_x != 0 || hat_y != 0 { (hat_x, hat_y) } else { (stick_x, stick_y) };
            let now = match (x, y) {
                (_, -1) => Held::Key(XK_UP),
                (_, 1) => Held::Key(XK_DOWN),
                (-1, _) => Held::Key(XK_LEFT),
                (1, _) => Held::Key(XK_RIGHT),
                _ => Held::None,
            };
            if now != held {
                held = now;
                if let Held::Key(key) = held {
                    keys.tap(key);
                    next = Instant::now() + DELAY;
                }
            }
        }
    }
}

/// The window at the TV's size on the screen it is on (see the module's doc).
mod size {
    use std::cell::Cell;
    use std::ffi::{c_int, c_void};
    use std::rc::Rc;

    use gtk::gdk;
    use gtk::glib::translate::ToGlibPtr;
    use gtk::prelude::*;
    use nsh_platform_linux::gtk4 as gtk;

    /// Points across, as on an Android TV.
    const WIDTH: f64 = 960.0;
    /// What is left after the whole-number scale is let be up to this much larger.
    const SLACK: f64 = 1.1;

    #[derive(Clone, Copy, PartialEq, Debug)]
    struct Fit {
        scale: i32,
        /// The window's size where it is smaller than the screen, else full screen.
        window: Option<(i32, i32)>,
    }

    fn fit(pixels: (i32, i32)) -> Fit {
        let (width, height) = (pixels.0 as f64, pixels.1 as f64);
        let scale = ((width / WIDTH).floor() as i32).max(1);
        let rest = width / scale as f64 / WIDTH;
        let window = (rest > SLACK).then(|| (WIDTH as i32, (height / scale as f64 / rest).round() as i32));
        Fit { scale, window }
    }

    /// The screen's size in pixels (the monitor's points times its scale).
    fn screen(display: &gdk::Display) -> Option<(i32, i32)> {
        let monitor = display.monitors().item(0)?.downcast::<gdk::Monitor>().ok()?;
        let geometry = monitor.geometry();
        let scale = monitor.scale_factor();
        Some((geometry.width() * scale, geometry.height() * scale))
    }

    /// GTK's scale for every window of an X11 display (`gdk_x11_display_set_surface_scale`).
    fn set_scale(display: &gdk::Display, scale: i32) {
        if display.type_().name() != "GdkX11Display" {
            return;
        }
        // SAFETY: GTK's own library, already loaded, and its function with its signature
        // (gdkx11display.h), on GTK's thread with its display.
        unsafe {
            let Ok(gtk) = libloading::Library::new("libgtk-4.so.1") else { return };
            let Ok(set) = gtk.get::<unsafe extern "C" fn(*mut c_void, c_int)>(b"gdk_x11_display_set_surface_scale\0") else { return };
            let pointer: *mut gdk::ffi::GdkDisplay = display.to_glib_none().0;
            set(pointer.cast(), scale);
        }
    }

    fn apply(window: &gtk::Window, last: &Cell<Option<Fit>>) {
        let display = gtk::prelude::WidgetExt::display(window);
        let Some(pixels) = screen(&display) else { return };
        let fit = fit(pixels);
        if last.get() == Some(fit) {
            return;
        }
        log::info!("Game Mode: screen {}x{}: scale {}, window {:?}", pixels.0, pixels.1, fit.scale, fit.window);
        last.set(Some(fit));
        set_scale(&display, fit.scale);
        match fit.window {
            None => window.fullscreen(),
            Some((width, height)) => {
                // A mapped window keeps its size on X11 without a window manager: shown again at
                // the new one.
                window.set_visible(false);
                window.unfullscreen();
                window.set_default_size(width, height);
                window.present();
            }
        }
    }

    /// Now, and again whenever the screen changes (docked, undocked).
    pub fn follow(window: &gtk::Window) {
        let last = Rc::new(Cell::new(None));
        apply(window, &last);
        let display = gtk::prelude::WidgetExt::display(window);
        let watch = {
            let window = window.downgrade();
            let last = last.clone();
            move || {
                if let Some(window) = window.upgrade() {
                    apply(&window, &last);
                }
            }
        };
        let monitors = display.monitors();
        let watched = Rc::new(watch);
        let each = {
            let watched = watched.clone();
            move |monitors: &gtk::gio::ListModel| {
                for monitor in (0..monitors.n_items()).filter_map(|n| monitors.item(n).and_downcast::<gdk::Monitor>()) {
                    let watched = watched.clone();
                    monitor.connect_geometry_notify(move |_| watched());
                }
            }
        };
        each(&monitors);
        monitors.connect_items_changed(move |monitors, _, _, _| {
            each(monitors);
            watched();
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_tv_size_on_each_screen() {
            assert_eq!(fit((1920, 1080)), Fit { scale: 2, window: None });
            assert_eq!(fit((3840, 2160)), Fit { scale: 4, window: None });
            assert_eq!(fit((1280, 800)), Fit { scale: 1, window: Some((960, 600)) });
            assert_eq!(fit((2560, 1440)), Fit { scale: 2, window: Some((960, 540)) });
        }
    }
}
