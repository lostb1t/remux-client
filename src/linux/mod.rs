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
            if crate::ui::tokens::bigscreen() {
                pad_while_in_front();
            }
            std::thread::Builder::new().name("gamepad".into()).spawn(gamepad::run).ok();
        }
    });
}

/// The TV's layout (Game Mode's, the setting's, a screen that is a TV): the window full screen at
/// the TV's size. The app starts again first, once, on Xwayland at the TV's scale, where it is on
/// Wayland or GTK's scale is not the TV's. Once, as the app starts, which knows the layout.
pub fn tv_size() {
    on_window(|window| {
        if std::env::var_os(ON_X11).is_none() && std::env::var_os("DISPLAY").is_some() {
            let scale = tv_size::scale(&gtk::prelude::WidgetExt::display(&window));
            if !is_x11(&window) || scale.is_some_and(|scale| scale != window.scale_factor()) {
                again_on_xwayland(scale);
            }
        }
        log::info!("TV layout: full screen at the TV's size");
        tv_size::follow(&window);
    });
}

/// The controller is the app's only while one of its windows is in front (`gamepad::IN_FRONT`):
/// Plasma Bigscreen makes keys of a controller itself, and stops for as long as an app has it open.
fn pad_while_in_front() {
    let look = || {
        let front = gtk::Window::list_toplevels().into_iter().filter_map(|window| window.downcast::<gtk::Window>().ok()).any(|window| window.is_active());
        gamepad::IN_FRONT.store(front, std::sync::atomic::Ordering::Relaxed);
    };
    look();
    glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        look();
        glib::ControlFlow::Continue
    });
}

fn is_x11(window: &gtk::Window) -> bool {
    gtk::prelude::WidgetExt::display(window).type_().name() == "GdkX11Display"
}

/// The app in this process again, on Xwayland at `scale` (`exec`: the same process, so the one
/// instance GTK lets an app have is still this one). GTK's scale is set as it starts
/// (`GDK_SCALE`): one changed once the window is there left NSH laying the app out at the size
/// before (the screen's pixels in points: on a 1080p TV the menu gone and the hero's dots half a
/// screen to the right, on a 4K TV the login nowhere). Where that fails, the app goes on as it is.
fn again_on_xwayland(scale: Option<i32>) {
    use std::os::unix::process::CommandExt as _;
    let Ok(exe) = std::env::current_exe() else { return };
    match scale {
        Some(scale) => log::info!("TV layout: the app starts again at the TV's scale ({scale}), on X11"),
        None => log::info!("TV layout: the app starts again on X11"),
    }
    let mut command = std::process::Command::new(exe);
    command.args(std::env::args_os().skip(1)).env("GDK_BACKEND", "x11").env(ON_X11, "1");
    if let Some(scale) = scale {
        command.env("GDK_SCALE", scale.to_string());
    }
    let error = command.exec();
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
