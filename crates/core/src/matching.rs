//! How well a name fits what somebody typed. Apps and files use these rules, so that their results can stand in one list: `Hit::score` and
//! `Hit::matched` go straight into an `Item`. Windows and commands have rules of their own, with scores that fit in between.
//!
//! ```
//! use launcher_core::matching::{Search, Texts};
//! let firefox = Texts::new("Firefox", ["Web Browser"]); // Once, when the name becomes known.
//! let mut search = Search::new("ff"); // Once per key press.
//! assert_eq!(search.hit(&firefox).unwrap().matched, [0, 4]);
//! ```
use nucleo_matcher::chars::{normalize, to_lower_case};
use nucleo_matcher::{Config, Matcher, Utf32Str};

// Groups of matches, in steps of 100: a better group always comes first.
const EXACT: i32 = 900;
const START: i32 = 800;
const WORD: i32 = 700;
const ABOUT: i32 = 600;
const INSIDE: i32 = 500;
const SCATTERED: i32 = 400;
const LOOSE: i32 = 300;

/// The texts of one thing that can be found, prepared so that a search is quick. Capitals and accents make no difference.
pub struct Texts {
    /// Folded: small letters without accents, each still at its place.
    name: Vec<char>,
    /// Where words of the name start.
    starts: Vec<usize>,
    /// The other texts, from each of their words on.
    about: Vec<Vec<char>>,
}

fn fold(text: &str) -> Vec<char> {
    text.chars().map(|c| to_lower_case(normalize(c))).collect()
}

/// "LibreOffice Writer 7" has words at L, O, W and 7.
fn word_starts(text: &str) -> Vec<usize> {
    let mut before = ' ';
    let mut out = vec![];
    for (i, c) in text.chars().enumerate() {
        if c.is_alphanumeric() && (!before.is_alphanumeric() || (c.is_uppercase() && before.is_lowercase())) {
            out.push(i);
        }
        before = c;
    }
    out
}

impl Texts {
    /// `name` is what the user sees. `about` is what else it may be found by, such as keywords or a program's name: that counts less, only from
    /// the start of a word, and is never marked.
    pub fn new<'a>(name: &str, about: impl IntoIterator<Item = &'a str>) -> Texts {
        let about = about.into_iter().flat_map(|text| {
            let folded = fold(text);
            word_starts(text).into_iter().map(move |i| folded[i..].to_vec()).collect::<Vec<_>>()
        });
        Texts { name: fold(name), starts: word_starts(name), about: about.collect() }
    }
}

/// What somebody typed. Every word of it has to fit, in any order.
pub struct Search {
    words: Vec<Vec<char>>,
    whole: Vec<char>,
    matcher: Matcher,
}

#[derive(Debug, PartialEq)]
pub struct Hit {
    /// 300 to 915. In steps of 100: two letters inside a word, scattered letters, inside a word, a word of `about`, a word of the name, its start, the
    /// whole name. The last two digits are at most 15, so up to 84 may be added, for example for frequent use, without passing something that fits
    /// better.
    pub score: i32,
    /// Which characters of the name matched, in order, as character positions.
    pub matched: Vec<u32>,
}

impl Search {
    pub fn new(text: &str) -> Search {
        let mut config = Config::DEFAULT;
        config.prefer_prefix = true;
        let words: Vec<Vec<char>> = text.split_whitespace().map(fold).collect();
        Search { whole: words.join(&' '), words, matcher: Matcher::new(config) }
    }

    /// Whether these are several words, and exactly this name.
    pub fn names(&self, name: &str) -> bool {
        self.words.len() > 1 && self.whole == fold(name)
    }

    /// None when a word of the search fits nowhere. An empty search fits everything: what to show then is up to the caller.
    pub fn hit(&mut self, texts: &Texts) -> Option<Hit> {
        if texts.name.starts_with(&self.whole) {
            let group = if texts.name.len() == self.whole.len() { EXACT } else { START };
            return Some(Hit { score: group + self.closeness(texts), matched: (0..self.whole.len() as u32).collect() });
        }
        let mut score = WORD;
        let mut matched = vec![];
        for i in 0..self.words.len() {
            score = score.min(self.word(i, texts, &mut matched)?);
        }
        matched.sort();
        matched.dedup();
        Some(Hit { score: score + self.closeness(texts), matched })
    }

    /// 0 to 15: how much of the name was typed.
    fn closeness(&self, texts: &Texts) -> i32 {
        (15 * self.whole.len() / texts.name.len().max(1)).min(15) as i32
    }

    fn word(&mut self, i: usize, texts: &Texts, matched: &mut Vec<u32>) -> Option<i32> {
        let Texts { name, starts, about } = texts;
        let word = &self.words[i];
        let from = |at: usize| at as u32..(at + word.len()) as u32;
        if let Some(at) = starts.iter().find(|&&at| name[at..].starts_with(word)) {
            matched.extend(from(*at));
            return Some(WORD);
        }
        if about.iter().any(|a| a.starts_with(word)) {
            return Some(ABOUT);
        }
        if word.len() < 2 {
            return None;
        }
        // First letters: "vsc" for Visual Studio Code.
        if let Some(at) = starts.windows(word.len()).find(|at| at.iter().zip(word).all(|(&at, c)| name[at] == *c)) {
            matched.extend(at.iter().map(|&at| at as u32));
            return Some(WORD);
        }
        let inside = name.windows(word.len()).position(|w| w == word);
        if let Some(at) = inside.filter(|_| word.len() > 2) {
            matched.extend(from(at));
            return Some(INSIDE);
        }
        // Scattered letters count when the first is the first of a word: otherwise nearly everything fits something.
        // They also beat two letters inside a word: "ff" is more likely F-ire-f-ox than LibreO-ff-ice.
        let mut at = vec![];
        if self.matcher.fuzzy_indices(Utf32Str::Unicode(name), Utf32Str::Unicode(word), &mut at).is_some() {
            let near = at[at.len() - 1] - at[0] < 5 * at.len() as u32;
            if near && starts.contains(&(at[0] as usize)) {
                matched.extend(at);
                return Some(SCATTERED);
            }
        }
        matched.extend(from(inside?));
        Some(LOOSE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn better_matches_come_first() {
        let texts = Texts::new("LibreOffice Writer", ["Word Processor", "swriter"]);
        let groups = [
            ("libreoffice writer", EXACT),
            ("libre", START),
            ("writer", WORD),
            ("low", WORD),
            ("proc", ABOUT),
            ("fice", INSIDE),
            ("lrw", SCATTERED),
            ("ff", LOOSE),
        ];
        for (text, group) in groups {
            let score = Search::new(text).hit(&texts).unwrap().score;
            assert!((group..=group + 15).contains(&score), "{text}: {score}");
        }
        for text in ["zzz", "libre zzz", "ocessor", "f", "\u{0}", "%"] {
            assert_eq!(Search::new(text).hit(&texts), None, "{text:?}");
        }
    }

    /// Strange names and texts, and 500 names: no panic, marks inside the name, and quick enough for every key press.
    #[test]
    fn takes_anything_and_stays_quick() {
        let long = "x".repeat(300);
        let pieces = ["a", "fire", "Fox", " ", "-", "ß", "İ", "é", "e\u{301}", "\u{1f600}", "漢字", "\u{200d}", "9", "OFF", &long];
        let mut seed = 7_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize
        };
        let mut make = |most: usize| (0..next() % most).map(|_| pieces[next() % pieces.len()]).collect::<String>();
        let names: Vec<String> = (0..500).map(|_| make(8)).collect();
        let texts: Vec<Texts> = names.iter().map(|n| Texts::new(n, ["Web Browser", "some-program", "Internet", "Explorer"])).collect();
        for _ in 0..300 {
            let mut search = Search::new(&make(5));
            if search.words.is_empty() {
                continue;
            }
            for (name, texts) in names.iter().zip(&texts) {
                let Some(hit) = search.hit(texts) else { continue };
                assert!((LOOSE..=EXACT + 15).contains(&hit.score) && hit.matched.iter().all(|&m| (m as usize) < name.chars().count()));
            }
        }
        let time = |text: &str| {
            let start = std::time::Instant::now();
            let mut search = Search::new(text);
            texts.iter().for_each(|t| drop(search.hit(t)));
            start.elapsed()
        };
        let best = ["f", "fire", "frfx", "browser fire fox"].map(|text| (0..5).map(|_| time(text)).min().unwrap());
        println!("500 names: {best:?}");
        assert!(best.iter().all(|t| t.as_millis() < 5), "{best:?}");
    }

    #[test]
    fn marks_the_letters() {
        let marks = |text: &str, name: &str| {
            let hit = Search::new(text).hit(&Texts::new(name, ["Browser"])).unwrap();
            name.chars().enumerate().map(|(i, c)| if hit.matched.contains(&(i as u32)) { c } else { '.' }).collect::<String>()
        };
        assert_eq!(marks("fire", "Firefox"), "Fire...");
        assert_eq!(marks("ff", "Firefox"), "F...f..");
        assert_eq!(marks("vsc", "Visual Studio Code"), "V......S......C...");
        assert_eq!(marks("rech größ", "Größen Rechner"), "Größ...Rech...");
        assert_eq!(marks("browser", "Firefox"), ".......");
        assert_eq!(marks("ed fire", "Éd Firefox"), "Éd Fire...");
    }
}
