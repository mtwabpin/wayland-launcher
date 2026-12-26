//! Settings in a shader's comments: `// @fps 20`, `// @param birds 0..7 = 5 Birds`, `// @param fit fill|edges|whole = edges Photo`.
use crate::START;
use crate::follow::Follow;
use crate::tokens::is_name;
use launcher_core::entry::clean;
use std::ops::RangeInclusive;

/// More settings than anybody would look through.
const MOST: usize = 100;
/// Mistakes that are said. Nobody reads more at once, and a file can have one in each line.
const PROBLEMS: usize = 20;

/// How long something can take that plays only once, in seconds.
const ONCE: RangeInclusive<f64> = 0.5..=60.0;
const MIDDLE: f64 = 0.45;

/// Why a shader with `needs_page` shows nothing.
pub const NO_PAGE: &str = "It changes the text on the page behind it, and behind a wallpaper there is nothing.";

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub id: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// The range and the default are whole numbers, so a slider should step by one.
    pub integer: bool,
    pub label: String,
    /// Names for the values 0, 1, 2 and so on. Empty for a slider.
    pub choices: Vec<String>,
    /// `@follow battery` or `@follow weather.rain * 0.1`: the live value it tracks until the user picks a number.
    pub follow: Option<Follow>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub name: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    pub license: Option<String>,
    pub tags: Vec<String>,
    pub fps: Option<f64>,
    pub animated: bool,
    /// The moment that makes the best single picture, in seconds.
    pub still: Option<f64>,
    /// It plays one time, for so many seconds, and then stands still. `progress` goes from 0 to 1 in that time.
    pub once: Option<f64>,
    /// It takes a photo: the label for the choice.
    pub photo: Option<String>,
    /// Without the photo there is nothing to see.
    pub needs_photo: bool,
    /// Changes the text of a page behind it, and nothing is behind a wallpaper. Only files of Kolahal have this.
    pub needs_page: bool,
    pub params: Vec<Param>,
    /// Lines that look like a setting but can't be read, with their line number.
    pub problems: Vec<(usize, String)>,
}

impl Header {
    /// Whether there is a picture without anything else.
    pub fn draws_alone(&self) -> bool {
        !self.needs_photo && !self.needs_page
    }

    /// Where its clock starts, in seconds.
    pub fn start(&self) -> f64 {
        if self.once.is_some() { 0.0 } else { START }
    }

    /// The moment for a single picture. One that plays only once mostly begins and ends with nothing, so then it is the middle.
    pub fn moment(&self) -> f64 {
        self.still.unwrap_or(self.once.map_or(START, |all| MIDDLE * all))
    }

    /// How much of it is over at this time, from 0 to 1.
    pub fn progress(&self, time: f64) -> f64 {
        self.once.map_or(MIDDLE, |all| (time / all).clamp(0.0, 1.0))
    }

    pub fn parse(source: &str) -> Header {
        let mut h = Header::default();
        for (i, line) in source.lines().enumerate() {
            let Some(rest) = line.trim_start().strip_prefix("//").map(str::trim_start) else { continue };
            let Some(rest) = rest.strip_prefix('@') else { continue };
            let (key, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let value = value.trim();
            let text = || Some(clean(value)).filter(|v| !v.is_empty());
            let mut problem = |text: String| {
                if h.problems.len() < PROBLEMS {
                    h.problems.push((i + 1, clean(&text)));
                }
            };
            match key {
                "name" => h.name = text(),
                "description" => h.description = text(),
                "author" => h.author = text(),
                "license" | "licence" => h.license = text(),
                "tags" => h.tags = value.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect(),
                "animated" => h.animated = true,
                "needs" if value.trim() == "photo" => h.needs_photo = true,
                "image" => h.photo = Some(label(value.split_once(' ').map_or("", |v| v.1), "Photo")),
                "fps" => match value.parse::<f64>() {
                    Ok(f) if f > 0.0 && f <= 1000.0 => h.fps = Some(f),
                    _ => problem(format!("@fps needs a number above 0, not “{value}”")),
                },
                "once" => match value.parse::<f64>() {
                    Ok(f) if ONCE.contains(&f) => h.once = Some(f),
                    _ => problem(format!("@once needs a time from {} to {} seconds, not “{value}”", ONCE.start(), ONCE.end())),
                },
                "still" => match value.parse::<f64>() {
                    Ok(f) if (0.0..1e6).contains(&f) => h.still = Some(f),
                    _ => problem(format!("@still needs a time in seconds, not “{value}”")),
                },
                "param" => match param(value) {
                    Some(_) if h.params.len() == MOST => problem(format!("there are more than {MOST} settings")),
                    Some(p) if h.params.iter().any(|q| q.id == p.id) => problem(format!("there are two parameters called “{}”", p.id)),
                    Some(p) => h.params.push(p),
                    None => problem(format!("@param looks like “speed 0.5..2.0 = 1.0 Speed”, not “{value}”")),
                },
                _ => {}
            }
        }
        h
    }
}

impl Param {
    /// What the user typed for it: a number, or the name of a choice.
    pub fn read(&self, text: &str) -> Result<f32, String> {
        if let Some(i) = self.choices.iter().position(|c| c.eq_ignore_ascii_case(text)) {
            return Ok(i as f32);
        }
        match text.parse::<f32>() {
            Ok(v) if (self.min..=self.max).contains(&v) => Ok(v),
            _ if !self.choices.is_empty() => Err(format!("“{}” is one of {}, not “{text}”", self.id, self.choices.join(", "))),
            _ => Err(format!("“{}” is a number from {} to {}, not “{text}”", self.id, self.min, self.max)),
        }
    }
}

/// Something may be left of it only before it is clean.
fn label(text: &str, otherwise: &str) -> String {
    let text = clean(text);
    if text.trim().is_empty() { otherwise.into() } else { text.trim().into() }
}

fn param(s: &str) -> Option<Param> {
    let (id, rest) = s.split_once(' ')?;
    let (range, rest) = rest.split_once('=')?;
    let (range, rest) = (range.trim(), rest.trim());
    let (default, about) = rest.split_once(' ').unwrap_or((rest, ""));
    let (about, follow) = match about.split_once("@follow") {
        Some((about, f)) => (about, Some(Follow::read(f)?)),
        None => (about, None),
    };
    let choices: Vec<String> = if range.contains('|') { range.split('|').map(|c| clean(c.trim())).collect() } else { vec![] };
    let (min, max, default, integer) = if choices.is_empty() {
        let (min, max) = range.split_once("..")?;
        (min.parse().ok()?, max.parse().ok()?, default.parse().ok()?, ![min, max, default].iter().any(|n| n.contains('.')))
    } else {
        let i = choices.iter().position(|c| *c == clean(default))?;
        (0.0, choices.len() as f32 - 1.0, i as f32, true)
    };
    let p = Param { id: id.into(), min, max, default, integer, label: label(about, id), choices, follow };
    let named = is_name(id) && !id.starts_with("gl_") && !id.starts_with('_') && !p.choices.iter().any(String::is_empty);
    (named && p.min.is_finite() && p.max.is_finite() && p.min <= p.max && (p.min..=p.max).contains(&p.default)).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_bad_lines_and_goes_on() {
        let h = Header::parse(
            "// @fps fast\n// @param x 1..0 = 5 Broken\n//@param y -1..1 = 0 Fine\n// just a comment\n// @animated\n// @param y 0..1 = 0 Again\n\
             // @param gl_x 0..1 = 0\n// @param z 0..1 = 0.5\n// @still never\n// @param a|b = a",
        );
        assert_eq!(h.problems.iter().map(|p| p.0).collect::<Vec<_>>(), [1, 2, 6, 7, 9, 10]);
        assert_eq!((h.fps, h.animated, h.params.len(), h.params[0].min), (None, true, 2, -1.0));
        assert_eq!((h.params[1].label.as_str(), h.params[0].integer, h.params[1].integer), ("z", true, false));
    }

    #[test]
    fn choices_and_live_values() {
        let h =
            Header::parse("// @param fit fill|edges|whole = edges Photo\n// @param wet 0.0..1.0 = 0.2 How wet @follow weather.rain * 0.1");
        assert_eq!(h.problems, vec![]);
        let [fit, wet] = &h.params[..] else { panic!() };
        assert_eq!((fit.default, fit.max, fit.label.as_str()), (1.0, 2.0, "Photo"));
        assert_eq!((fit.read("Whole"), fit.read("0")), (Ok(2.0), Ok(0.0)));
        assert_eq!(fit.read("3").unwrap_err(), "“fit” is one of fill, edges, whole, not “3”");
        assert_eq!(wet.follow, Follow::read("weather.rain * 0.1"));
        assert!(wet.read("nan").is_err() && wet.read("7").is_err());
    }

    #[test]
    fn one_that_plays_once() {
        let h = Header::parse("// @once 4");
        assert_eq!((h.start(), h.moment(), [-1.0, 1.0, 4.0, 9.0].map(|t| h.progress(t))), (0.0, 1.8, [0.0, 0.25, 1.0, 1.0]));
        assert_eq!(Header::parse("// @once 4\n// @still 3").moment(), 3.0);
        for wrong in ["", "soon", "0", "-1", "1e9", "nan"] {
            let h = Header::parse(&format!("// @once {wrong}"));
            assert_eq!((h.once, h.problems.len(), h.start()), (None, 1, START), "{wrong}");
        }
        let other = Header::default();
        assert_eq!((other.moment(), other.progress(0.0)), (START, MIDDLE));
    }

    #[test]
    fn what_cannot_be_seen_does_not_reach_the_page() {
        let h = Header::parse(
            "// @image a My \u{202e}photo\n// @param b on\u{200b}|off = on\u{200b} Way\n// @param c 0..1 = 1 C @follow x\u{202e}y\n// @fps \u{202e}a",
        );
        assert_eq!(
            (h.photo.as_deref(), &h.params[0].choices[..], h.params.len()),
            (Some("My photo"), &["on".to_string(), "off".into()][..], 1)
        );
        assert!(h.problems.len() == 2 && !h.problems.iter().any(|p| p.1.contains('\u{202e}')), "{:?}", h.problems);
        // A label of which nothing is left.
        let h = Header::parse("// @image a \u{202e} \u{200b}\n// @param speed 0..1 = 1 \u{202e}");
        assert_eq!((h.photo.as_deref(), h.params[0].label.as_str()), (Some("Photo"), "speed"));
    }

    #[test]
    fn a_long_list_of_mistakes_ends() {
        let h = Header::parse(&"// @fps fast\n".repeat(50_000));
        assert_eq!((h.problems.len(), h.problems.last().map(|p| p.0)), (20, Some(20)));
    }

    #[test]
    fn the_number_of_settings_ends() {
        let text: String = (0..50_000).map(|i| format!("// @param a{i} 0..1 = 1 A\n")).collect();
        let start = std::time::Instant::now();
        assert_eq!(Header::parse(&text).params.len(), MOST);
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    }
}
