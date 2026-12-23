//! A controller as a remote's keys: any gamepad (an X-Box, PlayStation or 8BitDo pad; Steam's
//! virtual one, which Steam makes of the controller for the game it started). Its buttons are
//! turned into the keys a remote gives, through the window's own input (XTest), so they go where
//! a key goes: the D-pad and the left stick the arrows (again and again while held, `arrows`
//! moves the focus by them), A Enter, B Escape (back, `back`). On X11 only: Steam's Game Mode
//! (gamescope's Xwayland), an X11 desktop, the TV's layout on Wayland, which the app starts on
//! Xwayland (`super::tv_size`).
//!
//! Where Steam's virtual pad is there, only it: Steam makes it of a controller that is there too,
//! which would give each press twice.
//!
//! On Plasma Bigscreen only while the app is in front (`IN_FRONT`): Bigscreen makes keys of a
//! controller itself, and leaves it to an app that has it open. Kept open behind another window,
//! its home screen would have no controller.

use std::ffi::{CString, c_char, c_int, c_ulong, c_void};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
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
/// How far from its middle the stick goes before it counts: of the way to its end.
const STICK: f32 = 0.6;
/// A held direction: again after this, then every `REPEAT`.
const DELAY: Duration = Duration::from_millis(400);
const REPEAT: Duration = Duration::from_millis(110);
/// How often, with none or another one, to look for a pad (or Steam's).
const LOOK: Duration = Duration::from_secs(2);

/// How often, with nothing held, to look whether the app is still in front.
const FRONT: Duration = Duration::from_millis(200);

/// The pad is the app's to read. Always, but on Plasma Bigscreen (`super::pad_while_in_front`).
pub(super) static IN_FRONT: AtomicBool = AtomicBool::new(true);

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

/// An axis of the stick: where its middle is, and how far from it counts.
#[derive(Clone, Copy)]
struct Axis {
    middle: i32,
    reach: i32,
}

impl Axis {
    /// The axis `code` of `pad` as the kernel has it (`EVIOCGABS`): an X-Box pad's runs from
    /// -32768 to 32767, a PlayStation pad's from 0 to 255.
    fn of(pad: &std::fs::File, code: u16) -> Self {
        // `struct input_absinfo`: value, minimum, maximum, fuzz, flat, resolution.
        let mut info = [0i32; 6];
        // _IOR('E', 0x40 + code, struct input_absinfo): read, 24 bytes.
        let request = (2 << 30) | (24 << 16) | (0x45 << 8) | (0x40 + code as c_ulong);
        // SAFETY: the ioctl writes one `input_absinfo` into `info`, which is as large.
        let done = unsafe { libc::ioctl(pad.as_raw_fd(), request as _, info.as_mut_ptr()) };
        let (min, max) = if done == 0 && info[2] > info[1] { (info[1], info[2]) } else { (-32768, 32767) };
        Axis { middle: min + (max - min) / 2, reach: (((max - min) / 2) as f32 * STICK) as i32 }
    }

    /// -1, 0 or 1: which way the stick is held.
    fn way(self, value: i32) -> i32 {
        let from = value - self.middle;
        if from > self.reach { 1 } else if from < -self.reach { -1 } else { 0 }
    }
}

/// Whether the bitmap of keys a device has (`capabilities/key`: words of the kernel's `long`, in
/// hex, the highest first) has `code`.
fn has_key(bitmap: &str, code: u16) -> bool {
    let bits = usize::BITS as usize;
    let words: Vec<u64> = bitmap.split_whitespace().rev().filter_map(|word| u64::from_str_radix(word, 16).ok()).collect();
    words.get(code as usize / bits).is_some_and(|word| word >> (code as usize % bits) & 1 == 1)
}

/// A gamepad to read.
struct Pad {
    file: std::fs::File,
    name: String,
    steam: bool,
}

/// The gamepads there are: Steam's virtual one alone where it is there (it is made of another).
fn find() -> Option<Pad> {
    let entries = std::fs::read_dir("/sys/class/input").ok()?;
    let mut pads = Vec::new();
    for entry in entries.flatten() {
        let node = entry.file_name().to_string_lossy().into_owned();
        if !node.starts_with("event") {
            continue;
        }
        let device = entry.path().join("device");
        let read = |what: &str| std::fs::read_to_string(device.join(what)).unwrap_or_default().trim().to_owned();
        if !has_key(&read("capabilities/key"), BTN_SOUTH) {
            continue;
        }
        let steam = read("id/vendor") == "28de" && read("id/product") == "11ff";
        pads.push((node, read("name"), steam));
    }
    pads.sort_by_key(|(node, _, steam)| (!*steam, node.clone()));
    pads.into_iter().find_map(|(node, name, steam)| match std::fs::File::open(format!("/dev/input/{node}")) {
        Ok(file) => Some(Pad { file, name, steam }),
        Err(error) => {
            log::warn!("gamepad: /dev/input/{node} ({name}): {error}");
            None
        }
    })
}

/// Steam's virtual pad came while another is read.
fn steam_came() -> bool {
    find().is_some_and(|pad| pad.steam)
}

#[derive(Clone, Copy, PartialEq)]
enum Held {
    None,
    Key(c_ulong),
}

pub(super) fn run() {
    let Some(keys) = Keys::open() else {
        log::warn!("gamepad: no XTest, a controller does nothing");
        return;
    };
    loop {
        if !IN_FRONT.load(Ordering::Relaxed) {
            std::thread::sleep(FRONT);
            continue;
        }
        match find() {
            Some(pad) => {
                log::info!("gamepad: {} ({})", pad.name, if pad.steam { "Steam's" } else { "its own" });
                read(&pad, &keys);
            }
            None => std::thread::sleep(LOOK),
        }
    }
}

/// The pad's events until it goes away (unplugged, Steam takes it away), Steam's comes, or the app
/// is no longer in front (`IN_FRONT`).
fn read(pad: &Pad, keys: &Keys) {
    let (axis_x, axis_y) = (Axis::of(&pad.file, ABS_X), Axis::of(&pad.file, ABS_Y));
    // The direction held by the D-pad and by the stick, each on its own.
    let (mut hat_x, mut hat_y, mut stick_x, mut stick_y) = (0i32, 0i32, 0i32, 0i32);
    let mut held = Held::None;
    let mut next = Instant::now();
    let mut event = [0u8; 24];
    let mut looked = Instant::now();
    loop {
        if !IN_FRONT.load(Ordering::Relaxed) {
            return;
        }
        let wait = match held {
            Held::None => FRONT.as_millis() as c_int,
            Held::Key(_) => next.saturating_duration_since(Instant::now()).as_millis() as c_int,
        };
        let mut poll = libc::pollfd { fd: pad.file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one pollfd, for a file that stays open through the call.
        let ready = unsafe { libc::poll(&mut poll, 1, wait) };
        if ready < 0 {
            return;
        }
        if ready == 0 {
            match held {
                Held::Key(key) => {
                    keys.tap(key);
                    next = Instant::now() + REPEAT;
                }
                Held::None if !pad.steam && looked.elapsed() >= LOOK => {
                    looked = Instant::now();
                    if steam_came() {
                        return;
                    }
                }
                Held::None => {}
            }
            continue;
        }
        if poll.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return;
        }
        // SAFETY: reading into a buffer of the size of one `input_event` (64 bits).
        let read = unsafe { libc::read(pad.file.as_raw_fd(), event.as_mut_ptr().cast(), event.len()) };
        if read != event.len() as isize {
            return;
        }
        let kind = u16::from_ne_bytes([event[16], event[17]]);
        let code = u16::from_ne_bytes([event[18], event[19]]);
        let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
        match (kind, code) {
            (EV_KEY, BTN_SOUTH) if value == 1 => keys.tap(XK_RETURN),
            (EV_KEY, BTN_EAST) if value == 1 => keys.tap(XK_ESCAPE),
            (EV_KEY, BTN_DPAD_UP) => hat_y = if value == 1 { -1 } else { 0 },
            (EV_KEY, BTN_DPAD_DOWN) => hat_y = if value == 1 { 1 } else { 0 },
            (EV_KEY, BTN_DPAD_LEFT) => hat_x = if value == 1 { -1 } else { 0 },
            (EV_KEY, BTN_DPAD_RIGHT) => hat_x = if value == 1 { 1 } else { 0 },
            (EV_ABS, ABS_HAT0X) => hat_x = value.signum(),
            (EV_ABS, ABS_HAT0Y) => hat_y = value.signum(),
            (EV_ABS, ABS_X) => stick_x = axis_x.way(value),
            (EV_ABS, ABS_Y) => stick_y = axis_y.way(value),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gamepad_has_the_south_button() {
        // An X-Box pad's keys on a 64-bit kernel: BTN_SOUTH (0x130) is bit 48 of the fifth word.
        assert!(has_key("7cdb000000000000 0 0 0 0", BTN_SOUTH));
        // A keyboard's: no buttons up there.
        assert!(!has_key("ffffffffffffffff fffffffffffffffe", BTN_SOUTH));
        assert!(!has_key("", BTN_SOUTH));
    }

    #[test]
    fn the_stick_counts_past_most_of_the_way_whatever_its_range() {
        let xbox = Axis { middle: 0, reach: (32767.0 * STICK) as i32 };
        assert_eq!((xbox.way(-30000), xbox.way(0), xbox.way(25000)), (-1, 0, 1));
        let playstation = Axis { middle: 127, reach: (127.0 * STICK) as i32 };
        assert_eq!((playstation.way(0), playstation.way(128), playstation.way(255)), (-1, 0, 1));
    }
}
