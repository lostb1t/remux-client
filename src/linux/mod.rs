//! What Linux needs beside NSH's runtime to be driven as a TV is (a remote, a controller, from a
//! couch), on any Linux: an HTPC, a Steam Deck, Steam on a TV.
//!
//! - `arrows`: the arrow keys move the focus to the nearest control that way, as on Android;
//! - `gamepad`: a controller gives the keys a remote does (on X11);
//! - `tv_size`: the TV's layout full screen at the TV's size (960 points across).
//!
//! The TV's layout on Wayland starts the app again on Xwayland (as Steam's Game Mode has it): GTK
//! takes Wayland's scale from the compositor, not from the app, and a controller's keys go in
//! through X11 (XTest).

mod arrows;
mod gamepad;
mod tv_size;

use nsh_platform_linux::gtk4 as gtk;
use gtk::{glib, prelude::*};

/// Set in the app started again on Xwayland, so it is not started again once more.
const ON_X11: &str = "REMUX_ON_X11";

/// Once, as the app starts (its native components): the arrows moving the focus, and a
/// controller's keys where the window is X11's.
pub fn start() {
    on_window(|window| {
        log::info!("arrows: the focus moves with the arrows in {:?}", window.title());
        arrows::install(&window);
        if is_x11(&window) {
            std::thread::Builder::new().name("gamepad".into()).spawn(gamepad::run).ok();
        }
    });
}

/// The TV's layout (Game Mode's, the setting's, a screen that is a TV): the window full screen at
/// the TV's size. On Wayland the app starts again on Xwayland first. Once, by the shell, which
/// knows the layout.
pub fn tv_size() {
    on_window(|window| {
        if !is_x11(&window) && std::env::var_os(ON_X11).is_none() && std::env::var_os("DISPLAY").is_some() {
            again_on_xwayland();
        }
        log::info!("TV layout: full screen at the TV's size");
        tv_size::follow(&window);
    });
}

fn is_x11(window: &gtk::Window) -> bool {
    gtk::prelude::WidgetExt::display(window).type_().name() == "GdkX11Display"
}

/// The app in this process again, on Xwayland (`exec`: the same process, so the one instance
/// GTK lets an app have is still this one). Where that fails, the app goes on as it is.
fn again_on_xwayland() {
    use std::os::unix::process::CommandExt as _;
    let Ok(exe) = std::env::current_exe() else { return };
    log::info!("TV layout on Wayland: the app starts again on Xwayland");
    let error = std::process::Command::new(exe).args(std::env::args_os().skip(1)).env("GDK_BACKEND", "x11").env(ON_X11, "1").exec();
    log::warn!("TV layout: could not start again on Xwayland: {error}");
}

/// `f` with the app's window, on GTK's thread, once it is there.
fn on_window(f: impl FnOnce(gtk::Window) + Send + 'static) {
    glib::MainContext::default().invoke(move || {
        let mut f = Some(f);
        let mut tries = 0;
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            tries += 1;
            match gtk::Window::list_toplevels().into_iter().find_map(|window| window.downcast::<gtk::Window>().ok()) {
                Some(window) => {
                    if let Some(f) = f.take() {
                        f(window);
                    }
                    glib::ControlFlow::Break
                }
                None if tries < 100 => glib::ControlFlow::Continue,
                None => glib::ControlFlow::Break,
            }
        });
    });
}
