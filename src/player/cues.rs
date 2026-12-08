//! A WebVTT subtitle read by the app itself, for a sync the player has no way to shift (ExoPlayer,
//! the web's `<video>`): the text at a moment of the film, which the delay moves.

/// One subtitle: from, until (milliseconds), and its text, without its markup.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start_ms: f64,
    pub end_ms: f64,
    pub text: String,
}

/// The cues of a WebVTT file (also SubRip's commas in the times).
pub fn parse(vtt: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = vtt.lines().map(|line| line.trim_end_matches('\r'));
    while let Some(line) = lines.next() {
        let Some((from, rest)) = line.split_once("-->") else { continue };
        // The settings after the end time (`line:90% align:center`) are not the time.
        let until = rest.split_whitespace().next().unwrap_or_default();
        let (Some(start_ms), Some(end_ms)) = (time_ms(from.trim()), time_ms(until)) else { continue };
        let text = lines.by_ref().take_while(|line| !line.trim().is_empty()).map(without_markup).collect::<Vec<_>>().join("\n");
        cues.push(Cue { start_ms, end_ms, text });
    }
    cues.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    cues
}

/// `01:02:03.456` or `02:03.456` in milliseconds.
fn time_ms(time: &str) -> Option<f64> {
    let time = time.replace(',', ".");
    let parts = time.split(':').collect::<Vec<_>>();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [h, m, s] => (h.parse::<f64>().ok()?, m.parse::<f64>().ok()?, s.parse::<f64>().ok()?),
        [m, s] => (0.0, m.parse::<f64>().ok()?, s.parse::<f64>().ok()?),
        _ => return None,
    };
    Some(((hours * 60.0 + minutes) * 60.0 + seconds) * 1000.0)
}

/// The text shown at `at_ms`: every cue then, each on lines of its own.
pub fn text_at(cues: &[Cue], at_ms: f64) -> String {
    cues.iter()
        .take_while(|cue| cue.start_ms <= at_ms)
        .filter(|cue| at_ms < cue.end_ms)
        .map(|cue| cue.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` without WebVTT's tags (`<i>`, `<b>`, `<c.class>`, `<v Name>`, `<00:01.000>`), and with
/// its entities read.
pub fn without_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", "\u{a0}").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const VTT: &str = "WEBVTT\n\n1\n00:00:01.000 --> 00:00:03.500 line:90%\n<i>Hello</i> there\nsecond line\n\n00:04.000 --> 00:05.000\nTom &amp; Jerry\n";

    #[test]
    fn a_vtt_is_read_into_cues() {
        let cues = parse(VTT);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0], Cue { start_ms: 1000.0, end_ms: 3500.0, text: "Hello there\nsecond line".into() });
        assert_eq!(cues[1].text, "Tom & Jerry");
    }

    #[test]
    fn the_text_at_a_moment_is_the_cues_then() {
        let cues = parse(VTT);
        assert_eq!(text_at(&cues, 500.0), "");
        assert_eq!(text_at(&cues, 2000.0), "Hello there\nsecond line");
        assert_eq!(text_at(&cues, 3500.0), "");
        assert_eq!(text_at(&cues, 4200.0), "Tom & Jerry");
    }

    #[test]
    fn subrip_times_are_read_too() {
        assert_eq!(time_ms("00:01:02,500"), Some(62_500.0));
    }
}
