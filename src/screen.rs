//! Whether the screen is a TV, for the layout's "Automatic" (`settings::Layout`): one of 40
//! inches or more, or one whose name says TV. From the screen's EDID, which says its size and
//! name: on Linux read from `/sys/class/drm` (any thread, no GTK), on a Mac the size CoreGraphics
//! has of it. A screen that gives no size (some TVs, projectors) counts as no TV; the setting
//! decides then. Elsewhere (Windows, the web, which has no size to read) no screen is a TV here;
//! Android, Steam's Game Mode and Plasma Bigscreen say so themselves (`ui::tokens::is_tv`).

/// From this diagonal on a screen is a TV (desk monitors go up to about 38 inches).
const TV_INCHES: f32 = 40.0;

/// A screen, as its EDID describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// The diagonal, if it says its size.
    pub inches: Option<f32>,
    /// Its name (the EDID's monitor name), if it has one.
    pub name: Option<String>,
}

impl Screen {
    /// 40 inches or more, or named a TV ("LG TV SSCR2", "SAMSUNG TV").
    pub fn is_tv(&self) -> bool {
        self.inches.is_some_and(|inches| inches >= TV_INCHES)
            || self.name.as_deref().is_some_and(|name| name.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word.eq_ignore_ascii_case("tv")))
    }

    /// What it is, for the settings: "55-inch LG TV SSCR2", "27-inch screen".
    pub fn describe(&self) -> String {
        match (self.inches, &self.name) {
            (Some(inches), Some(name)) => format!("{}-inch {name}", inches.round()),
            (Some(inches), None) => format!("{}-inch screen", inches.round()),
            (None, Some(name)) => format!("{name}, size not known"),
            (None, None) => "a screen of a size not known".to_owned(),
        }
    }
}

/// The screen in an EDID (its 128-byte base block, VESA E-EDID 1.3/1.4), if it is one.
pub fn parse_edid(edid: &[u8]) -> Option<Screen> {
    const HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    if edid.len() < 128 || edid[..8] != HEADER {
        return None;
    }
    // The size of the picture in mm from the first detailed timing (bytes 66 to 68), else in cm
    // from the basic parameters (21, 22). A 0 in either of those is an aspect ratio or no size.
    let timing = (edid[54] != 0 || edid[55] != 0).then(|| {
        let width = ((edid[68] as u32 & 0xf0) << 4) | edid[66] as u32;
        let height = ((edid[68] as u32 & 0x0f) << 8) | edid[67] as u32;
        (width as f32, height as f32)
    });
    let millimetres = timing
        .filter(|(width, height)| *width > 0.0 && *height > 0.0)
        .or_else(|| (edid[21] != 0 && edid[22] != 0).then(|| (edid[21] as f32 * 10.0, edid[22] as f32 * 10.0)));
    let inches = millimetres.map(|(width, height)| (width * width + height * height).sqrt() / 25.4);
    // The monitor name: a display descriptor (00 00 00 FC 00) of the four at 54, 72, 90, 108.
    let name = [54, 72, 90, 108].into_iter().find_map(|at| {
        let block = &edid[at..at + 18];
        (block[..3] == [0, 0, 0] && block[3] == 0xfc).then(|| {
            let text: String = block[5..].iter().take_while(|byte| **byte != 0x0a).map(|byte| *byte as char).collect();
            text.trim().to_owned()
        })
    });
    Some(Screen { inches, name: name.filter(|name| !name.is_empty()) })
}

/// The screens connected now (those whose EDID can be read).
pub fn screens() -> Vec<Screen> {
    #[cfg(target_os = "linux")]
    {
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { return Vec::new() };
        entries
            .flatten()
            .filter(|entry| std::fs::read_to_string(entry.path().join("status")).is_ok_and(|status| status.trim() == "connected"))
            .filter_map(|entry| parse_edid(&std::fs::read(entry.path().join("edid")).ok()?))
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        mac::main_screen().into_iter().collect()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

/// Whether the app shows on a TV: there are screens, and every one is a TV (a laptop's own screen
/// with a TV beside it is no TV's layout).
pub fn on_tv() -> bool {
    let screens = screens();
    !screens.is_empty() && screens.iter().all(Screen::is_tv)
}

#[cfg(target_os = "macos")]
mod mac {
    #[repr(C)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayScreenSize(display: u32) -> CGSize;
    }

    /// The main screen's size, as its EDID says (CoreGraphics has no name of it off the main
    /// thread).
    pub fn main_screen() -> Option<super::Screen> {
        // SAFETY: CoreGraphics' display functions, which any thread may call, with their
        // signatures (CGDirectDisplay.h, CGDisplayConfiguration.h).
        let size = unsafe { CGDisplayScreenSize(CGMainDisplayID()) };
        let inches = (size.width > 0.0 && size.height > 0.0).then(|| (size.width * size.width + size.height * size.height).sqrt() as f32 / 25.4);
        Some(super::Screen { inches, name: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An EDID's base block with a size in cm, a first timing's size in mm, and a name.
    fn edid(cm: (u8, u8), mm: (u32, u32), name: Option<&str>) -> Vec<u8> {
        let mut edid = vec![0u8; 128];
        edid[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        (edid[21], edid[22]) = cm;
        // A detailed timing: a pixel clock, then the size.
        (edid[54], edid[55]) = (0x02, 0x3a);
        edid[66] = (mm.0 & 0xff) as u8;
        edid[67] = (mm.1 & 0xff) as u8;
        edid[68] = (((mm.0 >> 8) as u8) << 4) | (mm.1 >> 8) as u8;
        if let Some(name) = name {
            edid[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
            let mut text = name.as_bytes().to_vec();
            text.push(0x0a);
            text.resize(13, 0x20);
            edid[77..90].copy_from_slice(&text);
        }
        edid
    }

    #[test]
    fn a_55_inch_tv_is_a_tv_by_its_size() {
        let screen = parse_edid(&edid((121, 68), (1210, 680), Some("LG TV SSCR2"))).unwrap();
        assert_eq!(screen.inches.map(f32::round), Some(55.0));
        assert_eq!(screen.name.as_deref(), Some("LG TV SSCR2"));
        assert!(screen.is_tv());
    }

    #[test]
    fn a_27_inch_monitor_and_a_34_inch_one_are_no_tv() {
        assert!(!parse_edid(&edid((60, 34), (597, 336), Some("DELL U2720Q"))).unwrap().is_tv());
        assert!(!parse_edid(&edid((80, 34), (800, 335), Some("LG ULTRAWIDE"))).unwrap().is_tv());
    }

    #[test]
    fn a_tv_without_a_size_is_one_by_its_name() {
        let screen = parse_edid(&edid((0, 0), (0, 0), Some("SAMSUNG TV"))).unwrap();
        assert_eq!(screen.inches, None);
        assert!(screen.is_tv());
    }

    #[test]
    fn a_screen_without_size_or_tv_name_is_no_tv() {
        // A projector that gives a small size, or none.
        assert!(!parse_edid(&edid((16, 9), (0, 0), Some("PROJECTOR"))).unwrap().is_tv());
        // An aspect ratio (16:9 as 0 and a ratio) is no size.
        assert_eq!(parse_edid(&edid((0, 79), (0, 0), None)).unwrap().inches, None);
    }

    #[test]
    fn the_size_in_cm_counts_where_the_timing_has_none() {
        let screen = parse_edid(&edid((110, 62), (0, 0), None)).unwrap();
        assert_eq!(screen.inches.map(f32::round), Some(50.0));
    }

    #[test]
    fn tv_is_a_word_of_the_name() {
        assert!(!Screen { inches: None, name: Some("ATVIEW 24".into()) }.is_tv());
        assert!(Screen { inches: None, name: Some("Sony-TV".into()) }.is_tv());
    }

    #[test]
    fn what_is_no_edid() {
        assert_eq!(parse_edid(&[0u8; 64]), None);
        assert_eq!(parse_edid(&[1u8; 128]), None);
    }
}
