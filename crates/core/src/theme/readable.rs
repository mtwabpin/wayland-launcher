//! Whether the colours of a theme can be read, and what is done when they can't. A question of the launcher, a warning or an error must be readable
//! whatever wallpaper the colours are made from, and whatever somebody has written into a theme file.
use super::Theme;
use super::colour::{brightness, contrast, from_lch, lch, mix};

/// How well a colour has to be told from what lies behind it: its name, on `bg`, and on `surface`, which only the row has that is chosen.
pub type Least = [(&'static str, f32, f32); 7];

/// For our own themes. Text needs 4.5, as the rules for websites have it (WCAG AA). What is less important, and colours on the row that is chosen,
/// need 3.
pub const OURS: Least = [
    ("fg", 4.5, 4.5),
    ("dim", 3.0, 3.0),
    ("accent", 4.5, 3.0),
    ("good", 4.5, 3.0),
    ("warn", 4.5, 3.0),
    ("error", 4.5, 3.0),
    ("info", 4.5, 3.0),
];
/// For those of the user. Less, so that the well-known ones may have the colours that their makers gave them.
/// 2 on the row that is chosen, because nord's own error only has 2.1 there.
pub const THEIRS: Least = [
    ("fg", 4.5, 4.5),
    ("dim", 3.0, 2.0),
    ("accent", 3.0, 2.0),
    ("good", 3.0, 2.0),
    ("warn", 3.0, 2.0),
    ("error", 3.0, 2.0),
    ("info", 3.0, 2.0),
];
/// `surface` on `bg`: less, and nobody sees which row is chosen.
const SEEN: f32 = 1.05;

/// A colour that was moved: its name, on what it couldn't be read, and whether it is lighter now.
type Moved = (&'static str, &'static str, bool);

impl Theme {
    /// Which colour can't be read, on which one, and how well it can.
    pub fn unreadable(&self, least: &Least) -> Vec<(&'static str, &'static str, f32)> {
        let mut out = vec![];
        for (name, on_bg, on_surface) in least {
            let c = self.get(name);
            let both = [("bg", contrast(c, self.bg), on_bg), ("surface", contrast(c, self.surface), on_surface)];
            out.extend(both.into_iter().filter(|(_, is, least)| is < least).map(|(on, is, _)| (*name, on, is)));
        }
        out
    }

    /// Moves each colour that can't be read in its brightness, just as far as needed. The answer says in one line what is different now.
    /// `bg` always stays: white or black can be read on any colour.
    pub fn make_readable(&mut self, least: &Least) -> Option<String> {
        let mut moved: Vec<Moved> = vec![];
        let (_, on_bg, on_surface) = least[0];
        // Text is lighter than `bg` or darker. It stays like that if it can be read there at all.
        let own = brightness(self.fg) > brightness(self.bg);
        let text = if self.fg != self.bg && contrast(end(own), self.bg) >= on_bg {
            own
        } else {
            contrast(end(true), self.bg) > contrast(end(false), self.bg)
        };
        self.move_until("fg", "bg", text, &mut moved, |t, c| contrast(c, t.bg) >= on_bg);
        let seen = contrast(self.surface, self.bg) >= SEEN;
        let bg = self.bg;
        let fits = |s: u32| contrast(s, bg) >= SEEN && contrast(end(text), s) >= on_surface;
        if !fits(self.surface) {
            // No text could be read there, so it is `surface` that moves: towards `bg`, and if they are too much alike, away from it again.
            let near = (1..=50).map(|i| mix(self.surface, bg, i as f32 / 50.0));
            let all: Vec<u32> = near.chain(way(bg, text)).chain(way(bg, !text)).filter(|s| fits(*s)).collect();
            let fit = |fg: u32| all.iter().find(|s| contrast(fg, **s) >= on_surface).copied();
            let new = fit(self.fg).or(all.first().copied()).unwrap_or(bg);
            moved.push(("surface", if seen { "fg" } else { "" }, brightness(new) > brightness(self.surface)));
            self.surface = new;
        }
        for (name, on_bg, on_surface) in least {
            let on = if contrast(self.get(name), self.bg) < *on_bg { "bg" } else { "surface" };
            self.move_until(name, on, text, &mut moved, |t, c| contrast(c, t.bg) >= *on_bg && contrast(c, t.surface) >= *on_surface);
        }
        (!moved.is_empty()).then(|| said(&moved))
    }

    /// Makes one colour lighter or darker until it `fits`. Where the text goes, there is always one that does.
    fn move_until(&mut self, name: &'static str, on: &'static str, text: bool, moved: &mut Vec<Moved>, fits: impl Fn(&Theme, u32) -> bool) {
        let old = self.get(name);
        if fits(self, old) {
            return;
        }
        // It stays on its side of `bg` if it can be read there.
        let own = if old == self.bg { text } else { brightness(old) > brightness(self.bg) };
        let up = if fits(self, end(own)) { own } else { text };
        let new = way(old, up).find(|c| fits(self, *c)).unwrap_or(end(up));
        if let Some(colour) = self.colour(name) {
            *colour = new;
        }
        if !moved.iter().any(|m| m.0 == name) {
            moved.push((name, on, up));
        }
    }

    /// Whether it is a light one: dark text on a light background.
    pub fn is_light(&self) -> bool {
        brightness(self.bg) > brightness(self.fg)
    }

    /// How much of `bg` a window needs, from 0 to 1, so that everything on it can be read whatever is behind it. For what must be readable in any
    /// case, however much glass the user wants.
    pub fn solid(&self) -> f32 {
        let enough = |much: f32| {
            let behind = [0, 0xffffff].map(|c| mix(self.bg, c, 1.0 - much));
            THEIRS.iter().all(|(name, least, _)| {
                let c = self.get(name);
                // One that is no better on `bg` alone can't be asked for more here.
                let least = least.min(contrast(c, self.bg) * 0.98);
                // On the same side of both, or something between them could look just like it.
                let sides = behind.map(|b| brightness(c) > brightness(b));
                sides[0] == sides[1] && behind.iter().all(|b| contrast(c, *b) >= least)
            })
        };
        (0..100).map(|i| i as f32 / 100.0).find(|much| enough(*much)).unwrap_or(1.0)
    }

    fn get(&self, name: &str) -> u32 {
        self.clone().colour(name).copied().unwrap_or_default()
    }
}

/// White or black.
fn end(lighter: bool) -> u32 {
    if lighter { 0xffffff } else { 0 }
}

/// From a colour to white or black in small steps.
fn way(from: u32, lighter: bool) -> impl Iterator<Item = u32> {
    let [l, c, h] = lch(from);
    let step = if lighter { 0.005 } else { -0.005 };
    (1..=200).map(move |i| from_lch((l + step * i as f32).clamp(0.0, 1.0), c, h))
}

/// "warn can't be read on bg, a darker one is used".
fn said(moved: &[Moved]) -> String {
    let mut groups: Vec<(&str, bool, Vec<&str>)> = vec![];
    for (name, on, lighter) in moved {
        match groups.iter_mut().find(|g| (g.0, g.1) == (on, *lighter)) {
            Some(g) => g.2.push(name),
            None => groups.push((on, *lighter, vec![name])),
        }
    }
    let one = |(on, lighter, names): &(&str, bool, Vec<&str>)| {
        let how = if *lighter { "lighter" } else { "darker" };
        match (names.as_slice(), *on) {
            (["surface"], "") => format!("surface can't be told from bg, a {how} one is used"),
            (["surface"], text) => format!("{text} can't be read on surface, a {how} surface is used"),
            ([name], on) => format!("{name} can't be read on {on}, a {how} one is used"),
            ([first @ .., last], on) => format!("{} and {last} can't be read on {on}, {how} ones are used", first.join(", ")),
            ([], _) => String::new(),
        }
    };
    groups.iter().map(one).collect::<Vec<_>>().join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(bg: u32, surface: u32, fg: u32, others: u32) -> Theme {
        let [dim, accent, good, warn, error, info] = [others; 6];
        Theme { bg, surface, fg, dim, accent, good, warn, error, info, ..Theme::default() }
    }

    #[test]
    fn themes_of_ours_stay_as_they_are() {
        for t in Theme::built_in() {
            let mut same = t.clone();
            assert_eq!((same.make_readable(&THEIRS), &same), (None, &t));
            assert_eq!(t.is_light(), t.light, "{}", t.name);
        }
    }

    #[test]
    fn whatever_somebody_writes() {
        let some = [
            0, 0xffffff, 0x777777, 0x757575, 0x808080, 0x5a5a5a, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00, 0x1d2021, 0xfbf1c7, 0x2e3440,
            0xb0b0b0,
        ];
        for (bg, surface, fg, others) in some
            .iter()
            .flat_map(|a| some.map(|b| (a, b)))
            .flat_map(|(a, b)| some.map(|c| (*a, b, c)))
            .flat_map(|(a, b, c)| some.map(|d| (a, b, c, d)))
        {
            for least in [&OURS, &THEIRS] {
                let before = theme(bg, surface, fg, others);
                let mut t = before.clone();
                let said = t.make_readable(least);
                assert_eq!((t.unreadable(least), t.bg), (vec![], bg), "{before:06x?} became {t:06x?}");
                assert!(contrast(t.bg, t.surface) >= SEEN, "{before:06x?} became {t:06x?}");
                assert_eq!(said.is_none(), t == before);
                // Once is enough.
                assert_eq!(t.clone().make_readable(least), None, "{t:06x?}");
            }
        }
    }

    #[test]
    fn no_further_than_needed_and_in_plain_words() {
        let sea = theme(0xf4f8fb, 0xdbe6ee, 0x203040, 0x305070);
        let of = |t: &Theme| {
            let mut t = t.clone();
            (t.make_readable(&THEIRS).unwrap_or_default(), t)
        };
        assert_eq!(of(&sea).0, "");
        let (said, t) = of(&Theme { warn: 0xe0b040, ..sea.clone() });
        assert_eq!(said, "warn can't be read on bg, a darker one is used");
        assert!((3.0..3.1).contains(&contrast(t.warn, t.bg)), "{t:06x?}");
        // It is still a yellow.
        assert!((lch(t.warn)[2] - lch(0xe0b040)[2]).abs() < 4.0, "{t:06x?}");
        assert_eq!(Theme { warn: sea.warn, ..t }, sea);
        let (said, _) = of(&Theme { warn: 0xe0b040, good: 0xa0e0a0, fg: 0xf4f8fb, ..sea.clone() });
        assert_eq!(said, "fg, good and warn can't be read on bg, darker ones are used");
        let (said, t) = of(&Theme { surface: 0x305070, ..sea.clone() });
        assert_eq!(said, "fg can't be read on surface, a lighter surface is used");
        assert_eq!(Theme { surface: sea.surface, ..t.clone() }, sea);
        assert!(contrast(t.surface, t.bg) > 2.0 && contrast(t.fg, t.surface) < 4.7, "{t:06x?}");
        // One colour for everything.
        let (said, t) = of(&theme(0x303030, 0x303030, 0x303030, 0x303030));
        assert_eq!(
            said,
            "fg, dim, accent, good, warn, error and info can't be read on bg, lighter ones are used; surface can't be told from bg, a darker one is used"
        );
        assert!(!t.is_light());
        // Nord with its own colours.
        let nord = Theme::built_in().swap_remove(2);
        assert_eq!(of(&Theme { error: 0xbf616a, accent: 0x88c0d0, ..nord }).0, "");
    }

    #[test]
    fn a_question_can_be_read_through_any_glass() {
        let mut all = Theme::built_in();
        let mut odd =
            [theme(0x777777, 0x808080, 0, 0xffffff), theme(0x757575, 0x757575, 0xffffff, 0), theme(0x808080, 0x909090, 0x808080, 0xff0000)];
        odd.iter_mut().for_each(|t| drop(t.make_readable(&THEIRS)));
        all.extend(odd);
        for t in all {
            let much = t.solid();
            println!("{} {much}", t.name);
            for behind in [0, 0xffffff, 0x808080, 0xff0000, 0x00ff00, 0x0000ff, t.fg, t.error, t.warn, t.dim] {
                let bg = mix(t.bg, behind, 1.0 - much);
                for (name, least, _) in THEIRS {
                    let least = least.min(contrast(t.get(name), t.bg)) * 0.97;
                    assert!(contrast(t.get(name), bg) >= least, "{}: {name} on {bg:06x}, {much} solid", t.name);
                }
            }
            assert!((0.5..=1.0).contains(&much), "{}: {much}", t.name);
        }
        // There is still some glass in ours.
        assert!(Theme::default().solid() < 0.95, "{}", Theme::default().solid());
    }
}
