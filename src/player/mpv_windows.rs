//! The video player on Windows: mpv (`libmpv-2.dll` beside the app, which
//! `scripts/fetch-windows-mpv.sh` gets; loaded as the player starts) as the native component
//! `remux.mpv`. It takes what Linux's and the Mac's take: the props `source`, `paused`, `subtitle`,
//! `audio`, `rate`, `volume` and `muted`, the command `seek`, and it sends the event `state`.
//!
//! mpv draws with Direct3D 11 into a swap chain of its own with no window
//! (`d3d11-output-mode=composition`), which goes into a DirectComposition visual that NSH stacks
//! with what it draws: the controls go over the picture. (A window of mpv's own, `wid`, would
//! cover them.) What it decodes on the GPU goes to the screen without a copy.
//!
//! mpv is only asked from a thread of its own (`run`): the window's thread sends what it wants
//! (`*_async`) and never waits for it.
//!
//! Self-contained (nothing else of the app): `examples/windows_player.rs` builds it by itself.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nsh_core::JsonValue;
use nsh_platform_windows::windows::Win32::Graphics::DirectComposition::{
    IDCompositionDesktopDevice, IDCompositionRectangleClip, IDCompositionVisual2, IDCompositionVisual3,
};
use nsh_platform_windows::windows::Win32::Graphics::Dxgi::IDXGISwapChain;
use nsh_platform_windows::windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use nsh_platform_windows::windows::core::Interface;
use nsh_platform_windows::{ComponentContext, Components, NativeComponent, Placement};
use serde_json::json;

/// The name the player page draws the video with (the Mac's and Linux's too).
pub const NAME: &str = "remux.mpv";

// libmpv's C interface (client.h): the parts the player uses.
const FORMAT_STRING: c_int = 1;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_NONE: c_int = 0;
const EVENT_LOG_MESSAGE: c_int = 2;
const EVENT_START_FILE: c_int = 6;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const END_FILE_REASON_ERROR: c_int = 4;

/// How often the page hears where the film is.
const TICK: Duration = Duration::from_millis(250);

#[repr(C)]
struct Event {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct EventEndFile {
    reason: c_int,
    error: c_int,
}

#[repr(C)]
struct EventLogMessage {
    prefix: *const c_char,
    level: *const c_char,
    text: *const c_char,
}

struct Api {
    _mpv: libloading::Library,
    create: unsafe extern "C" fn() -> *mut c_void,
    initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    terminate_destroy: unsafe extern "C" fn(*mut c_void),
    set_option_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    command_async: unsafe extern "C" fn(*mut c_void, u64, *mut *const c_char) -> c_int,
    set_property_async: unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int, *mut c_void) -> c_int,
    get_property: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    get_property_string: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_void),
    wait_event: unsafe extern "C" fn(*mut c_void, f64) -> *mut Event,
    wakeup: unsafe extern "C" fn(*mut c_void),
    request_log_messages: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
}

fn api() -> Option<&'static Api> {
    static API: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
    API.get_or_init(|| {
        const DLL: &str = "libmpv-2.dll";
        // The app's own, beside it; else where Windows looks (`cargo run`, with it in the PATH).
        let own = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(DLL))).filter(|path| path.exists());
        let name = own.map_or_else(|| DLL.into(), std::ffi::OsString::from);
        // SAFETY: loading libmpv runs its initialisers only.
        let mpv = match unsafe { libloading::Library::new(&name) } {
            Ok(library) => library,
            Err(error) => {
                log::error!("no libmpv ({}): {error}", name.to_string_lossy());
                return None;
            }
        };
        macro_rules! function {
            ($name:literal) => {
                // SAFETY: the symbol has the signature of the field it goes in (client.h).
                match unsafe { mpv.get($name) } {
                    Ok(symbol) => *symbol,
                    Err(error) => {
                        log::error!("libmpv lacks a function: {error}");
                        return None;
                    }
                }
            };
        }
        Some(Api {
            create: function!(b"mpv_create\0"),
            initialize: function!(b"mpv_initialize\0"),
            terminate_destroy: function!(b"mpv_terminate_destroy\0"),
            set_option_string: function!(b"mpv_set_option_string\0"),
            command_async: function!(b"mpv_command_async\0"),
            set_property_async: function!(b"mpv_set_property_async\0"),
            get_property: function!(b"mpv_get_property\0"),
            get_property_string: function!(b"mpv_get_property_string\0"),
            free: function!(b"mpv_free\0"),
            wait_event: function!(b"mpv_wait_event\0"),
            wakeup: function!(b"mpv_wakeup\0"),
            request_log_messages: function!(b"mpv_request_log_messages\0"),
            error_string: function!(b"mpv_error_string\0"),
            _mpv: mpv,
        })
    })
    .as_ref()
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// mpv's swap chain on its way from the player's thread to the window's.
struct SwapChain(IDXGISwapChain);

// SAFETY: DXGI's objects may be used from any thread; the window's only puts it in a visual.
unsafe impl Send for SwapChain {}

/// A subtitle the server makes: its index, label, language and address.
type Subtitle = (i64, String, String, String);

/// One mpv, and what the page asked of it. The window's thread and the player's own hold it; the
/// last one to let go ends mpv.
struct Player {
    api: &'static Api,
    mpv: *mut c_void,
    /// The component is gone: the thread ends.
    closed: AtomicBool,
    loaded: AtomicBool,
    paused: AtomicBool,
    wanted_subtitle: AtomicI64,
    wanted_audio: AtomicI64,
    /// Another track was asked for.
    pick: AtomicBool,
    subtitles: Mutex<Vec<Subtitle>>,
    /// A swap chain the visual does not show yet.
    swap: Mutex<Option<SwapChain>>,
}

// SAFETY: libmpv's client functions may be called from any thread (client.h); `wait_event` is
// called from one only (`run`).
unsafe impl Send for Player {}
unsafe impl Sync for Player {}

impl Player {
    fn new(api: &'static Api) -> Option<Self> {
        // SAFETY: libmpv's calls on the handle it gives.
        unsafe {
            let mpv = (api.create)();
            if mpv.is_null() {
                log::error!("mpv_create failed");
                return None;
            }
            for (name, value) in [
                ("vo", "gpu-next"),
                ("gpu-context", "d3d11"),
                ("d3d11-output-mode", "composition"),
                // Until the view's own is known (`placed`): without one there is no picture at all.
                ("d3d11-composition-size", "1280x720"),
                // One swap chain for as long as the player is there, also between two films.
                ("force-window", "yes"),
                // HDR mapped to SDR: without a window mpv does not know what the screen shows.
                ("target-colorspace-hint", "no"),
                ("hwdec", "auto-safe"),
                ("keep-open", "yes"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("sub-auto", "no"),
                // Text subtitles sized by the window, not by the picture (as on Linux).
                ("sub-scale-with-window", "yes"),
                ("sub-use-margins", "no"),
                ("tone-mapping", "auto"),
            ] {
                let set = (api.set_option_string)(mpv, c(name).as_ptr(), c(value).as_ptr());
                if set < 0 {
                    log::warn!("mpv does not take {name}={value}: {}", error_text(api, set));
                }
            }
            (api.request_log_messages)(mpv, c"warn".as_ptr());
            let started = (api.initialize)(mpv);
            if started < 0 {
                log::error!("mpv did not start: {}", error_text(api, started));
                (api.terminate_destroy)(mpv);
                return None;
            }
            Some(Self {
                api,
                mpv,
                closed: AtomicBool::new(false),
                loaded: AtomicBool::new(false),
                paused: AtomicBool::new(false),
                wanted_subtitle: AtomicI64::new(-1),
                wanted_audio: AtomicI64::new(-1),
                pick: AtomicBool::new(false),
                subtitles: Mutex::new(Vec::new()),
                swap: Mutex::new(None),
            })
        }
    }

    /// Runs a command, without waiting for it. In the order they are given, with `set`'s.
    fn command(&self, args: &[&str]) {
        let owned: Vec<CString> = args.iter().map(|a| c(a)).collect();
        let mut pointers: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
        pointers.push(std::ptr::null());
        // SAFETY: a NULL-terminated array of C strings, which libmpv copies.
        unsafe { (self.api.command_async)(self.mpv, 0, pointers.as_mut_ptr()) };
    }

    /// Sets a property, without waiting for it.
    fn set(&self, name: &str, value: &str) {
        let value = c(value);
        let mut pointer = value.as_ptr();
        // SAFETY: a string property is given as a pointer to its `char *`; libmpv copies it.
        unsafe { (self.api.set_property_async)(self.mpv, 0, c(name).as_ptr(), FORMAT_STRING, (&mut pointer as *mut *const c_char).cast()) };
    }

    /// The player's thread looks again at what was asked.
    fn wake(&self) {
        // SAFETY: a call on the live handle.
        unsafe { (self.api.wakeup)(self.mpv) };
    }

    // What follows waits for mpv: from the player's thread only.

    fn double(&self, name: &str) -> f64 {
        let mut value = 0f64;
        // SAFETY: a double property into a double.
        let ok = unsafe { (self.api.get_property)(self.mpv, c(name).as_ptr(), FORMAT_DOUBLE, (&mut value as *mut f64).cast()) } >= 0;
        if ok { value } else { 0.0 }
    }

    fn flag(&self, name: &str) -> bool {
        let mut value: c_int = 0;
        // SAFETY: a flag property into an int.
        let ok = unsafe { (self.api.get_property)(self.mpv, c(name).as_ptr(), FORMAT_FLAG, (&mut value as *mut c_int).cast()) } >= 0;
        ok && value != 0
    }

    fn string(&self, name: &str) -> Option<String> {
        // SAFETY: libmpv's string, freed with its own free.
        unsafe {
            let raw = (self.api.get_property_string)(self.mpv, c(name).as_ptr());
            if raw.is_null() {
                return None;
            }
            let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
            (self.api.free)(raw.cast());
            Some(text)
        }
    }

    /// mpv's swap chain, where it is another than the one at `last`.
    fn new_swap_chain(&self, last: &mut i64) -> Option<SwapChain> {
        let mut address = 0i64;
        // SAFETY: an int64 property into an i64.
        let ok = unsafe { (self.api.get_property)(self.mpv, c"display-swapchain".as_ptr(), FORMAT_INT64, (&mut address as *mut i64).cast()) } >= 0;
        if !ok || address == 0 || address == *last {
            return None;
        }
        *last = address;
        let raw = address as usize as *mut c_void;
        // SAFETY: the address of mpv's live `IDXGISwapChain` (input.rst, `display-swapchain`), which
        // it keeps while its video output is there (`force-window`); cloned, it is ours too.
        unsafe { IDXGISwapChain::from_raw_borrowed(&raw) }.cloned().map(SwapChain)
    }

    /// The audio and the subtitle the page asked for, among the tracks mpv lists: the file's by
    /// their index in it (the server's stream index), the added ones by their title.
    fn apply_tracks(&self) {
        let count = self.double("track-list/count") as i64;
        let audio = self.wanted_audio.load(Ordering::Relaxed);
        if audio >= 0 {
            for i in 0..count {
                if self.string(&format!("track-list/{i}/type")).as_deref() == Some("audio")
                    && self.double(&format!("track-list/{i}/ff-index")) as i64 == audio
                    && let Some(id) = self.string(&format!("track-list/{i}/id"))
                {
                    self.set("aid", &id);
                    break;
                }
            }
        }
        let subtitle = self.wanted_subtitle.load(Ordering::Relaxed);
        if subtitle < 0 {
            self.set("sid", "no");
            return;
        }
        for i in 0..count {
            if self.string(&format!("track-list/{i}/type")).as_deref() != Some("sub") {
                continue;
            }
            let matches = if self.flag(&format!("track-list/{i}/external")) {
                self.string(&format!("track-list/{i}/title")).unwrap_or_default().starts_with(&format!("idx:{subtitle} "))
            } else {
                self.double(&format!("track-list/{i}/ff-index")) as i64 == subtitle
            };
            if matches && let Some(id) = self.string(&format!("track-list/{i}/id")) {
                self.set("sid", &id);
                return;
            }
        }
    }

    /// As ExoView's snapshot: `position`, `duration`, `ready`, `buffering`, `ended`, `error` and
    /// `cues` (none: mpv draws the subtitles).
    fn state(&self, error: &str) -> JsonValue {
        if !self.loaded.load(Ordering::Relaxed) {
            return json!({ "error": error });
        }
        let (position, duration) = (self.double("time-pos") * 1000.0, self.double("duration") * 1000.0);
        let ended = self.flag("eof-reached");
        let ready = error.is_empty() && (duration > 0.0 || position > 0.0);
        json!({
            "position": position,
            "duration": duration,
            "ready": ready,
            "buffering": error.is_empty() && !ended && (!ready || self.flag("paused-for-cache")),
            "ended": ended,
            "error": error,
            "cues": "",
        })
    }

    /// The player's thread: mpv's events, the tracks asked for, the swap chain once there is one,
    /// and where the film is, four times a second.
    fn run(&self, context: &ComponentContext) {
        let mut swap_chain = 0i64;
        let mut file_loaded = false;
        let mut failed = String::new();
        let mut last = JsonValue::Null;
        let mut awake = false;
        let mut next = Instant::now();
        while !self.closed.load(Ordering::Acquire) {
            let wait = next.saturating_duration_since(Instant::now()).as_secs_f64();
            // SAFETY: the event libmpv gives, valid until the next call, from this thread only.
            let event = unsafe { &*(self.api.wait_event)(self.mpv, wait) };
            match event.event_id {
                EVENT_NONE => {}
                EVENT_START_FILE => failed.clear(),
                EVENT_FILE_LOADED => {
                    file_loaded = true;
                    let subtitles = std::mem::take(&mut *self.subtitles.lock().unwrap_or_else(|e| e.into_inner()));
                    for (index, label, language, url) in subtitles {
                        // "cached": added, not picked; the page picks.
                        self.command(&["sub-add", &url, "cached", &format!("idx:{index} {label}"), &language]);
                    }
                    self.pick.store(true, Ordering::Relaxed);
                }
                EVENT_END_FILE if !event.data.is_null() => {
                    file_loaded = false;
                    // SAFETY: an end-file event's data.
                    let end = unsafe { &*(event.data as *const EventEndFile) };
                    if end.reason == END_FILE_REASON_ERROR {
                        failed = error_text(self.api, end.error);
                    }
                }
                EVENT_LOG_MESSAGE if !event.data.is_null() => {
                    // SAFETY: a log message event's data, C strings valid until the next event.
                    let (prefix, text) = unsafe {
                        let message = &*(event.data as *const EventLogMessage);
                        (CStr::from_ptr(message.prefix).to_string_lossy(), CStr::from_ptr(message.text).to_string_lossy())
                    };
                    log::warn!("mpv: {prefix}: {}", text.trim_end());
                }
                _ => {}
            }
            if file_loaded && self.pick.swap(false, Ordering::Relaxed) {
                self.apply_tracks();
            }
            if Instant::now() < next {
                continue;
            }
            next = Instant::now() + TICK;
            if let Some(new) = self.new_swap_chain(&mut swap_chain) {
                *self.swap.lock().unwrap_or_else(|e| e.into_inner()) = Some(new);
                // The window's next frame puts it in the visual (`placed`).
                context.redraw();
            }
            let state = self.state(&failed);
            // The screen stays on while a film plays (mpv does so through its window, which it does
            // not have here). It counts for this thread, and ends with it.
            let playing = file_loaded && !self.paused.load(Ordering::Relaxed) && state["ended"] != true;
            if playing != awake {
                awake = playing;
                let wanted = if awake { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
                // SAFETY: a plain call.
                unsafe { SetThreadExecutionState(wanted) };
            }
            if state != last && !self.closed.load(Ordering::Acquire) {
                context.emit("state", state.clone());
                last = state;
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: the last use of the handle.
        unsafe { (self.api.terminate_destroy)(self.mpv) };
    }
}

fn error_text(api: &Api, error: c_int) -> String {
    // SAFETY: libmpv's static error text.
    unsafe { CStr::from_ptr((api.error_string)(error)) }.to_string_lossy().into_owned()
}

pub fn register(components: &Components) {
    components.register(NAME, std::rc::Rc::new(|context: ComponentContext| -> Box<dyn NativeComponent> { Box::new(Mpv::new(context)) }));
}

/// The picture in the window's composition: an outer visual with what the views around it clip and
/// its opacity, holding an inner one with its place, its corners and mpv's swap chain.
struct Visuals {
    device: IDCompositionDesktopDevice,
    outer: IDCompositionVisual2,
    inner: IDCompositionVisual2,
    corners: IDCompositionRectangleClip,
    at: Option<Placement>,
}

impl Visuals {
    fn new(device: &IDCompositionDesktopDevice, swap_chain: Option<&IDXGISwapChain>) -> nsh_platform_windows::windows::core::Result<Self> {
        // SAFETY: plain calls on the window's live device and the visuals made here.
        unsafe {
            let outer = device.CreateVisual()?;
            let inner = device.CreateVisual()?;
            let corners = device.CreateRectangleClip()?;
            inner.SetClip(&corners)?;
            if let Some(swap_chain) = swap_chain {
                inner.SetContent(swap_chain)?;
            }
            outer.AddVisual(&inner, true, None)?;
            Ok(Self { device: device.clone(), outer, inner, corners, at: None })
        }
    }

    fn place(&mut self, at: &Placement) {
        if self.at.replace(*at) == Some(*at) {
            return;
        }
        let [top_left, top_right, bottom_right, bottom_left] = at.radii;
        // SAFETY: plain calls on the live visuals, on the window's thread; the window commits.
        unsafe {
            let _ = self.inner.SetTransform2(&at.matrix);
            let corners = &self.corners;
            let _ = corners.SetLeft2(0.0);
            let _ = corners.SetTop2(0.0);
            let _ = corners.SetRight2(at.size.0 as f32);
            let _ = corners.SetBottom2(at.size.1 as f32);
            let _ = corners.SetTopLeftRadiusX2(top_left);
            let _ = corners.SetTopLeftRadiusY2(top_left);
            let _ = corners.SetTopRightRadiusX2(top_right);
            let _ = corners.SetTopRightRadiusY2(top_right);
            let _ = corners.SetBottomRightRadiusX2(bottom_right);
            let _ = corners.SetBottomRightRadiusY2(bottom_right);
            let _ = corners.SetBottomLeftRadiusX2(bottom_left);
            let _ = corners.SetBottomLeftRadiusY2(bottom_left);
            let _ = self.outer.SetClip2(&at.clip);
            if let Ok(outer) = self.outer.cast::<IDCompositionVisual3>() {
                let _ = outer.SetOpacity2(at.alpha.clamp(0.0, 1.0));
            }
        }
    }
}

struct Mpv {
    player: Option<Arc<Player>>,
    visuals: Option<Visuals>,
    swap_chain: Option<IDXGISwapChain>,
    /// The size mpv draws at, in pixels.
    size: (i32, i32),
    rate: f64,
    volume: f64,
    muted: bool,
}

impl Mpv {
    fn new(context: ComponentContext) -> Self {
        let player = api().and_then(Player::new).map(Arc::new);
        match &player {
            Some(player) => {
                let player = player.clone();
                let started = std::thread::Builder::new().name("mpv-player".into()).spawn(move || player.run(&context));
                if let Err(error) = started {
                    log::error!("the video player's thread did not start: {error}");
                }
            }
            None => context.emit("state", json!({ "error": "The video player did not start: libmpv-2.dll is missing beside Remux, or did not load" })),
        }
        Self { player, visuals: None, swap_chain: None, size: (0, 0), rate: 1.0, volume: 1.0, muted: false }
    }
}

impl NativeComponent for Mpv {
    fn composed(&self) -> bool {
        self.player.is_some()
    }

    fn visual(&mut self, device: &IDCompositionDesktopDevice) -> Option<IDCompositionVisual2> {
        match Visuals::new(device, self.swap_chain.as_ref()) {
            Ok(visuals) => {
                let outer = visuals.outer.clone();
                self.visuals = Some(visuals);
                Some(outer)
            }
            Err(error) => {
                log::error!("no composition for the video: {error}");
                None
            }
        }
    }

    fn placed(&mut self, at: Option<Placement>) {
        let (Some(player), Some(visuals), Some(at)) = (&self.player, &mut self.visuals, at) else { return };
        let new = player.swap.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(SwapChain(swap_chain)) = new {
            // SAFETY: mpv's live swap chain, made for composition, into a visual of this thread.
            if let Err(error) = unsafe { visuals.inner.SetContent(&swap_chain) } {
                log::error!("the video does not show: {error}");
            }
            self.swap_chain = Some(swap_chain);
        }
        if at.size != self.size && at.size.0 > 0 && at.size.1 > 0 {
            self.size = at.size;
            player.set("d3d11-composition-size", &format!("{}x{}", at.size.0, at.size.1));
        }
        visuals.place(&at);
    }

    fn set_prop(&mut self, name: &str, value: Option<&JsonValue>) {
        let Some(player) = &self.player else { return };
        match name {
            // What to play, as `ExoView.load` reads it: the stream, where to start, and the WebVTT
            // subtitles the server makes (the file's own mpv reads itself).
            "source" => {
                let Some(source) = value else { return };
                let url = source.get("url").and_then(JsonValue::as_str).unwrap_or_default();
                let start = source.get("startMs").and_then(JsonValue::as_f64).unwrap_or(0.0);
                *player.subtitles.lock().unwrap_or_else(|e| e.into_inner()) = source
                    .get("subtitles")
                    .and_then(JsonValue::as_array)
                    .map(|list| {
                        list.iter()
                            .map(|s| {
                                let field = |key: &str| s.get(key).and_then(JsonValue::as_str).unwrap_or_default().to_owned();
                                (s.get("index").and_then(JsonValue::as_i64).unwrap_or(-1), field("label"), field("language"), field("url"))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                player.set("volume", &format!("{}", (self.volume * 100.0).round()));
                player.set("mute", if self.muted { "yes" } else { "no" });
                player.set("speed", &self.rate.to_string());
                // Where to start, for the next file; none for a live stream, whose start may not
                // be in its playlist yet.
                player.set("start", &if start > 0.0 { format!("{}", start / 1000.0) } else { "none".to_owned() });
                player.command(&["loadfile", url, "replace"]);
                player.loaded.store(true, Ordering::Relaxed);
            }
            // The subtitles' sync, seconds (later when positive).
            "subtitleDelay" => player.set("sub-delay", &value.and_then(JsonValue::as_f64).unwrap_or(0.0).to_string()),
            // The subtitles' look: mpv's options, as name and value (`player/subtitle_style.rs`).
            "subtitleStyle" => {
                for pair in value.and_then(JsonValue::as_array).into_iter().flatten() {
                    if let (Some(name), Some(value)) = (pair.get(0).and_then(JsonValue::as_str), pair.get(1).and_then(JsonValue::as_str)) {
                        player.set(name, value);
                    }
                }
            }
            "paused" => {
                let paused = value.and_then(JsonValue::as_bool).unwrap_or(false);
                player.paused.store(paused, Ordering::Relaxed);
                player.set("pause", if paused { "yes" } else { "no" });
            }
            "subtitle" | "audio" => {
                let wanted = if name == "audio" { &player.wanted_audio } else { &player.wanted_subtitle };
                wanted.store(value.and_then(JsonValue::as_i64).unwrap_or(-1), Ordering::Relaxed);
                player.pick.store(true, Ordering::Relaxed);
                player.wake();
            }
            "rate" => {
                self.rate = value.and_then(JsonValue::as_f64).unwrap_or(1.0).clamp(0.25, 4.0);
                player.set("speed", &self.rate.to_string());
            }
            "volume" => {
                self.volume = value.and_then(JsonValue::as_f64).unwrap_or(1.0).clamp(0.0, 1.0);
                player.set("volume", &format!("{}", (self.volume * 100.0).round()));
            }
            "muted" => {
                self.muted = value.and_then(JsonValue::as_bool).unwrap_or(false);
                player.set("mute", if self.muted { "yes" } else { "no" });
            }
            _ => {}
        }
    }

    fn command(&mut self, name: &str, args: &JsonValue) {
        let Some(player) = &self.player else { return };
        if name == "seek" {
            let ms = args.get("ms").and_then(JsonValue::as_f64).unwrap_or(0.0);
            player.command(&["seek", &format!("{}", ms / 1000.0), "absolute"]);
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        if let Some(visuals) = &self.visuals {
            // SAFETY: plain calls on the live visual and device, on the window's thread.
            unsafe {
                let _ = visuals.inner.SetContent(None);
                let _ = visuals.device.Commit();
            }
        }
        if let Some(player) = &self.player {
            // Silent at once; mpv itself ends on the player's thread, which may take a moment.
            player.command(&["stop"]);
            player.closed.store(true, Ordering::Release);
            player.wake();
        }
    }
}
