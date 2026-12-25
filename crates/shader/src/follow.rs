//! Settings that follow a value: "battery * 0.02 + 1". A file can say so with `@follow`, and the user for each setting.
use crate::header::Param;
use crate::{Choice, Header};
use launcher_core::entry::clean;
use std::collections::BTreeMap;
use std::fmt;

/// The values that the launcher has itself, what they are called, and the most they can be. Those of plugins have a dot: “weather.rain”.
pub const OWN: [(&str, &str, f32); 5] = [
    ("battery", "Battery", 100.0),
    ("charging", "Charging", 1.0),
    ("day", "Time of day", 24.0),
    ("night", "Night", 1.0),
    ("network", "Network", 1.0),
];
/// How many things there still are to do, from our plugin for them. Kolahal calls this “todos”.
pub const TODOS: &str = "todo.open";
/// More than any name has.
const LONGEST: usize = 60;
/// A setting that moves by less than this part of its range looks the same.
const SAME: f32 = 0.002;

#[derive(Clone, Debug, PartialEq)]
pub struct Follow {
    pub value: String,
    pub factor: f32,
    pub plus: f32,
}

impl Follow {
    /// `battery`, `battery / 20`, `weather.rain * 0.1 + 1`.
    pub fn read(text: &str) -> Option<Follow> {
        let text = text.trim();
        // A minus can be part of the name of a plugin.
        let end = text.find([' ', '*', '/', '+']).unwrap_or(text.len());
        let (value, mut rest) = (&text[..end], text[end..].trim_start());
        let mut f = Follow { value: value.into(), factor: 1.0, plus: 0.0 };
        if let Some(after) = rest.strip_prefix(['*', '/']) {
            let (n, left) = number(after)?;
            f.factor = if rest.starts_with('/') { 1.0 / n } else { n };
            rest = left;
        }
        if rest.starts_with(['+', '-']) {
            let (n, left) = number(&rest[1..])?;
            f.plus = if rest.starts_with('-') { -n } else { n };
            rest = left;
        }
        let named = !value.is_empty() && value.len() <= LONGEST && clean(value) == value && !value.contains(char::is_whitespace);
        (named && rest.is_empty() && f.factor.is_finite() && f.plus.is_finite()).then_some(f)
    }

    /// Over the whole range of a setting: an empty battery is its lowest number, and a full one its highest.
    pub fn spread(value: &str, most: f32, p: &Param) -> Follow {
        Follow { value: value.into(), factor: (p.max - p.min) / most, plus: p.min }
    }

    /// What somebody means who only names a value. What a plugin gives may be a number of things, so it counts as it is.
    pub fn plain(value: &str, p: &Param) -> Option<Follow> {
        match OWN.iter().find(|o| o.0 == value) {
            Some((_, _, most)) => Some(Follow::spread(value, *most, p)),
            None => Follow::read(value),
        }
    }

    /// The number for this setting. None: there is no such value now.
    pub fn number(&self, p: &Param, values: &BTreeMap<String, f32>) -> Option<f32> {
        let n = values.get(&self.value)? * self.factor + self.plus;
        n.is_finite().then(|| if p.integer { n.round() } else { n }.clamp(p.min, p.max))
    }
}

impl fmt::Display for Follow {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.value)?;
        if self.factor != 1.0 {
            write!(f, " * {}", self.factor)?;
        }
        match self.plus {
            0.0 => Ok(()),
            n if n < 0.0 => write!(f, " - {}", -n),
            n => write!(f, " + {n}"),
        }
    }
}

/// A number at the start of a text, and what comes after it.
fn number(text: &str) -> Option<(f32, &str)> {
    let text = text.trim_start();
    let end = text.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *c == '-' && *i == 0)).map_or(text.len(), |c| c.0);
    Some((text[..end].parse().ok()?, text[end..].trim_start()))
}

/// What a setting follows now. `own` is what the user has said about it, by setting: a formula, or nothing at all to stop what the file says.
/// A number that the user has set ends it as well.
pub fn followed(p: &Param, chosen: &BTreeMap<String, f32>, own: &BTreeMap<String, String>) -> Option<Follow> {
    match own.get(&p.id) {
        Some(text) => Follow::read(text),
        None => p.follow.clone().filter(|_| !chosen.contains_key(&p.id)),
    }
}

/// Lets a setting follow something else, or nothing.
pub fn let_follow(choice: &mut Choice, p: &Param, to: Option<Follow>) {
    choice.follow.remove(&p.id);
    if to != p.follow {
        choice.follow.insert(p.id.clone(), to.map(|f| f.to_string()).unwrap_or_default());
    } else if to.is_some() {
        // As the file has it, and a number of the user's would end that.
        choice.params.remove(&p.id);
    }
}

/// What people call a value.
pub fn label(value: &str) -> &str {
    OWN.iter().find(|o| o.0 == value).map_or(value, |o| o.1)
}

/// All settings of a shader as they are now. Without a value to follow the number that the user has set counts, and then the one of the file.
pub fn numbers(
    header: &Header,
    chosen: &BTreeMap<String, f32>,
    own: &BTreeMap<String, String>,
    values: &BTreeMap<String, f32>,
) -> BTreeMap<String, f32> {
    let one = |p: &Param| {
        let live = followed(p, chosen, own).and_then(|f| f.number(p, values));
        let set = || chosen.get(&p.id).copied().filter(|v| v.is_finite()).unwrap_or(p.default);
        (p.id.clone(), live.unwrap_or_else(|| set().clamp(p.min, p.max)))
    };
    header.params.iter().map(one).collect()
}

/// How different two sets of numbers look: the largest step of a setting, as a part of its range. Two choices are as different as can be.
pub fn step(header: &Header, a: &BTreeMap<String, f32>, b: &BTreeMap<String, f32>) -> f32 {
    let one = |p: &Param| {
        let far = (a.get(&p.id)? - b.get(&p.id)?).abs();
        let part = if p.integer { far.min(1.0) } else { far / (p.max - p.min).max(f32::MIN_POSITIVE) };
        (part >= SAME).then_some(part)
    };
    header.params.iter().filter_map(one).fold(0.0, f32::max)
}

/// Whether something changes that can't be in between: a choice, or how many there are.
pub fn jumps(header: &Header, a: &BTreeMap<String, f32>, b: &BTreeMap<String, f32>) -> bool {
    header.params.iter().any(|p| p.integer && a.get(&p.id) != b.get(&p.id))
}

/// On the way from one set of numbers to another, `t` from 0 to 1. What can only be one thing or the other is the new one at once.
pub fn between(header: &Header, from: &BTreeMap<String, f32>, to: &BTreeMap<String, f32>, t: f32) -> BTreeMap<String, f32> {
    let t = t.clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    let one = |p: &Param| {
        let end = *to.get(&p.id)?;
        let start = from.get(&p.id).filter(|_| !p.integer).copied().unwrap_or(end);
        Some((p.id.clone(), start + (end - start) * t))
    };
    header.params.iter().filter_map(one).collect()
}

/// The hour as a number, and how much night it is: 0 by day, 1 at night, and in between for an hour and a half in the morning and evening.
/// `seconds` since midnight.
pub fn clock(seconds: f32) -> [(&'static str, f32); 2] {
    let hour = (seconds / 3600.0).clamp(0.0, 24.0);
    let night = if hour < 12.0 { (6.75 - hour) / 1.5 } else { (hour - 18.25) / 1.5 };
    [("day", hour), ("night", night.clamp(0.0, 1.0))]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(text: &str) -> Header {
        let h = Header::parse(text);
        assert_eq!(h.problems, []);
        h
    }
    fn numbered<'a>(all: &[(&'a str, f32)]) -> BTreeMap<String, f32> {
        all.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn formulas() {
        for (text, value, factor, plus) in [
            ("battery", "battery", 1.0, 0.0),
            (" battery*2 ", "battery", 2.0, 0.0),
            ("battery / 20", "battery", 0.05, 0.0),
            ("my-plugin.wet * -0.5 + 1.25", "my-plugin.wet", -0.5, 1.25),
            ("a.b-c - 3", "a.b-c", 1.0, -3.0),
            ("a+1", "a", 1.0, 1.0),
        ] {
            let f = Follow::read(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(f, Follow { value: value.into(), factor, plus }, "{text}");
            assert_eq!(Follow::read(&f.to_string()), Some(f), "{text}");
        }
        for text in
            ["", " ", "* 2", "a b", "a * b", "a *", "a / 0", "a * 1 * 2", "a + 1 + 2", "a * 9e99", "x\u{202e}y", "a * nan", "(day - 1) * 2"]
        {
            assert_eq!(Follow::read(text), None, "{text}");
        }
        assert_eq!(Follow::read(&"a".repeat(61)), None);
    }

    #[test]
    fn who_wins() {
        let h = header("// @param a 0..10 = 3 A @follow rain\n// @param b 1..5 = 2\n// @param c 0.0..2.0 = 1.0");
        let all = |chosen: &[(&str, f32)], own: &[(&str, &str)], values: &[(&str, f32)]| -> Vec<f32> {
            let own = own.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            numbers(&h, &numbered(chosen), &own, &numbered(values)).into_values().collect()
        };
        assert_eq!(all(&[], &[], &[]), [3.0, 2.0, 1.0]);
        assert_eq!(all(&[], &[], &[("rain", 7.4)]), [7.0, 2.0, 1.0], "whole numbers stay whole");
        // A number that was set ends what the file says, and what the user lets follow comes before the number.
        assert_eq!(all(&[("a", 1.0)], &[], &[("rain", 7.0)]), [1.0, 2.0, 1.0]);
        let own = [("a", "battery * 0.1"), ("b", "wind + 1")];
        assert_eq!(all(&[("a", 1.0)], &own, &[("rain", 7.0), ("battery", 50.0), ("wind", 99.0)]), [5.0, 5.0, 1.0]);
        // Without the value: what was set, or what the file has. Not what the file would follow.
        assert_eq!(all(&[("a", 1.0)], &own, &[("rain", 7.0)]), [1.0, 2.0, 1.0]);
        assert_eq!(all(&[], &[("a", "")], &[("rain", 7.0)]), [3.0, 2.0, 1.0], "nothing at all");
        assert_eq!(all(&[("c", f32::NAN), ("b", 99.0)], &[], &[("rain", f32::INFINITY)]), [3.0, 5.0, 1.0]);
    }

    #[test]
    fn what_the_user_lets_follow() {
        let h = header("// @param a 0..10 = 3 A @follow rain\n// @param b 1..5 = 2");
        let mut c = Choice { params: numbered(&[("a", 9.0), ("b", 4.0)]), ..Choice::default() };
        let of = |c: &Choice, i: usize| followed(&h.params[i], &c.params, &c.follow).map(|f| f.to_string());
        assert_eq!((of(&c, 0), of(&c, 1)), (None, None));
        let_follow(&mut c, &h.params[0], Follow::read("rain"));
        assert_eq!((of(&c, 0).as_deref(), c.follow.len(), c.params.len()), (Some("rain"), 0, 1), "as in the file");
        let_follow(&mut c, &h.params[0], None);
        let_follow(&mut c, &h.params[1], Follow::read("battery * 0.3 - 1"));
        assert_eq!((of(&c, 0), of(&c, 1).as_deref(), c.params["b"]), (None, Some("battery * 0.3 - 1"), 4.0));
        let_follow(&mut c, &h.params[1], None);
        assert_eq!((of(&c, 1), c.follow.len()), (None, 1), "nothing to stop in the file");
    }

    #[test]
    fn spread_over_the_range() {
        let h = header("// @param boats 1..5 = 1\n// @param fog 0.5..1.5 = 1.0");
        let at = |value: &str, p: usize, n: f32| Follow::plain(value, &h.params[p]).unwrap().number(&h.params[p], &numbered(&[(value, n)]));
        assert_eq!([at("battery", 1, 0.0), at("battery", 1, 50.0), at("battery", 1, 100.0)], [Some(0.5), Some(1.0), Some(1.5)]);
        assert_eq!([at("day", 0, 12.0), at("night", 0, 1.0)], [Some(3.0), Some(5.0)]);
        // Three todos are three boats.
        assert_eq!([at("todo.open", 0, 3.0), at("todo.open", 0, 9.0)], [Some(3.0), Some(5.0)]);
        assert_eq!(at("todo.open", 0, f32::NAN), None);
    }

    #[test]
    fn small_steps_and_the_way_between() {
        let h = header("// @param n 0..10 = 3\n// @param x 0.0..2.0 = 1.0\n// @param way a|b|c = a");
        let all = |n: f32, x: f32, way: f32| numbered(&[("n", n), ("x", x), ("way", way)]);
        let from = all(1.0, 0.0, 0.0);
        assert_eq!([step(&h, &from, &from), step(&h, &from, &all(1.0, 0.003, 0.0))], [0.0, 0.0]);
        assert_eq!(
            [step(&h, &from, &all(1.0, 1.0, 0.0)), step(&h, &from, &all(2.0, 0.0, 0.0)), step(&h, &from, &all(1.0, 0.0, 2.0))],
            [0.5, 1.0, 1.0]
        );
        let to = all(5.0, 2.0, 2.0);
        assert_eq!(between(&h, &from, &to, 0.0), all(5.0, 0.0, 2.0));
        assert_eq!(between(&h, &from, &to, 0.5), all(5.0, 1.0, 2.0));
        assert_eq!(between(&h, &from, &to, 7.0), to);
    }

    #[test]
    fn day_and_night() {
        let at = |hour: f32| clock(hour * 3600.0).map(|v| v.1);
        assert_eq!([at(0.0), at(5.25), at(6.0), at(6.75)], [[0.0, 1.0], [5.25, 1.0], [6.0, 0.5], [6.75, 0.0]]);
        assert_eq!([at(12.0), at(18.25), at(19.0), at(19.75)], [[12.0, 0.0], [18.25, 0.0], [19.0, 0.5], [19.75, 1.0]]);
    }
}
