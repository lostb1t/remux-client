//! The window at the TV's size, for the TV's layout (Steam's Game Mode, an HTPC): full screen,
//! 960 points across, as an Android TV gives (a 1080p TV at twice its pixels), whatever screen it
//! shows on (a Deck's own of 1280 pixels, a TV or glasses of 1920 it is docked to), and again when
//! the screen changes. GTK's scale on X11 is a whole number: it takes what it can (2 on 1920), and
//! a window smaller than the screen the rest (960 by 600 on the Deck's own, which gamescope fits
//! to the screen). The scale is GTK's from the start (`GDK_SCALE`, the app started again on
//! Xwayland with it: `super::tv_size`); NSH does not follow one changed later, only a later
//! screen's (docked) is still set here.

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

/// GTK's scale for the TV's size on `display`'s screen, if it says its size.
pub(super) fn scale(display: &gdk::Display) -> Option<i32> {
    screen(display).map(|pixels| fit(pixels).scale)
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
    log::info!("TV size: screen {}x{}: scale {}, window {:?}", pixels.0, pixels.1, fit.scale, fit.window);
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
pub(super) fn follow(window: &gtk::Window) {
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
