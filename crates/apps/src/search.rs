//! Which apps fit a text, and in which order.
use crate::desktop::App;
use nucleo_matcher::chars::{normalize, to_lower_case};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// Groups of matches, in steps of 100: a better group always comes first. Within one, use and then closeness decide.
const EXACT: i32 = 900;
const START: i32 = 800;
const WORD: i32 = 700;
const ABOUT: i32 = 600;
const INSIDE: i32 = 500;
const SCATTERED: i32 = 400;
const LOOSE: i32 = 300;

/// The texts of an app, prepared for matching. Folded: small letters without accents, each still at its place.
pub struct Texts {
    name: Vec<char>,
    /// Where words of the name start.
    starts: Vec<usize>,
    /// Generic name, program and keywords, from each of their words on.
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
    /// `name` is what the user sees. The app's own name still counts when they gave it another one.
    pub fn new(app: &App, name: &str) -> Texts {
        let program = crate::exec::program_name(&app.exec);
        let own = if name == app.name { "" } else { &app.name };
        let about = [own, &app.generic, &program].into_iter().chain(app.keywords.iter().map(String::as_str)).flat_map(|t| {
            let folded = fold(t);
            word_starts(t).into_iter().map(move |i| folded[i..].to_vec()).collect::<Vec<_>>()
        });
        Texts { name: fold(name), starts: word_starts(name), about: about.collect() }
    }
}

pub struct Search {
    words: Vec<Vec<char>>,
    whole: Vec<char>,
    matcher: Matcher,
}

/// How well an app fits: 300 to 915, and which characters of the name matched.
#[derive(Debug, PartialEq)]
pub struct Hit {
    pub score: i32,
    pub matched: Vec<u32>,
}

impl Search {
    pub fn new(text: &str) -> Search {
        let mut config = Config::DEFAULT;
        config.prefer_prefix = true;
        let words: Vec<Vec<char>> = text.split_whitespace().map(fold).collect();
        Search { whole: words.join(&' '), words, matcher: Matcher::new(config) }
    }

    /// None when a word of the search fits nowhere.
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

    fn app(name: &str, generic: &str, keywords: &[&str], exec: &str) -> App {
        let keywords = keywords.iter().map(|k| k.to_string()).collect();
        App { name: name.into(), generic: generic.into(), keywords, exec: exec.into(), ..App::default() }
    }

    fn sample() -> Vec<App> {
        vec![
            app("LibreOffice", "Office", &[], "libreoffice %U"),
            app("LibreOffice Writer", "Word Processor", &["Text", "Letter", "Fax"], "libreoffice --writer %U"),
            app("Firewall Configuration", "", &["firewall", "network"], "firewall-config"),
            app("Firefox Developer Edition", "Web Browser", &["Internet", "WWW"], "firefox-devedition"),
            app("Firefox", "Web Browser", &["Internet", "WWW"], "/opt/firefox/firefox %u"),
            app("Visual Studio Code", "Text Editor", &["vscode"], "code %F"),
            app("Vim", "Text Editor", &[], "vim %F"),
            app("kitty", "Terminal emulator", &["shell", "prompt"], "kitty"),
            app("Text Marker", "", &[], "marker"),
            app("Thunderbird", "Mail Client", &["Email"], "env X=1 thunderbird"),
            app("Größenrechner", "", &[], "groessen"),
            app("Éditeur", "", &[], "ed"),
        ]
    }

    fn found(text: &str) -> Vec<String> {
        let mut search = Search::new(text);
        let mut all: Vec<_> = sample().iter().filter_map(|a| Some((-search.hit(&Texts::new(a, &a.name))?.score, a.name.clone()))).collect();
        all.sort_by_key(|a| a.0);
        all.into_iter().map(|a| a.1).collect()
    }

    #[test]
    fn puts_the_expected_app_first() {
        for (text, first) in [
            ("fire", "Firefox"), ("FIRE", "Firefox"), ("firefox", "Firefox"), ("ff", "Firefox"), ("fox", "Firefox"), ("frefox", "Firefox"),
            ("dev", "Firefox Developer Edition"), ("fire dev", "Firefox Developer Edition"), ("dev fire", "Firefox Developer Edition"),
            ("vsc", "Visual Studio Code"), ("vscode", "Visual Studio Code"), ("code", "Visual Studio Code"), ("vs", "Visual Studio Code"),
            ("term", "kitty"), ("office", "LibreOffice"), ("writer", "LibreOffice Writer"), ("lo", "LibreOffice"), ("low", "LibreOffice Writer"),
            ("mail", "Thunderbird"), ("thunderbird", "Thunderbird"), ("gro", "Größenrechner"), ("grö", "Größenrechner"), ("edit", "Éditeur"),
            ("browser fire", "Firefox"), ("v", "Vim"),
        ] {
            let all = found(text);
            assert_eq!(all.first().map(String::as_str), Some(first), "{text}: {all:?}");
        }
    }

    #[test]
    fn a_new_name_does_not_lose_the_old_one() {
        let texts = Texts::new(&app("Firefox", "", &[], "x"), "Web");
        let score = |text: &str| Search::new(text).hit(&texts).map_or(0, |h| h.score);
        assert!(score("web") > score("fire") && score("fire") >= ABOUT);
    }

    #[test]
    fn leaves_out_what_does_not_fit() {
        assert_eq!(found("fire"), ["Firefox", "Firewall Configuration", "Firefox Developer Edition"]);
        for text in ["env", "zzz", "fire zzz", "opt", "\u{0}", "%"] {
            assert_eq!(found(text), Vec::<String>::new(), "{text:?}");
        }
    }

    /// Strange names and texts, and 500 apps: no panic, marks inside the name, and quick enough for every key press.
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
        let texts: Vec<Texts> = names.iter().map(|n| Texts::new(&app(n, "Web Browser", &["Internet", "Explorer"], "some-program %u"), n)).collect();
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
        println!("500 apps: {best:?}");
        assert!(best.iter().all(|t| t.as_millis() < 5), "{best:?}");
    }

    #[test]
    fn marks_the_letters() {
        let marks = |text: &str, name: &str| {
            let hit = Search::new(text).hit(&Texts::new(&app(name, "Browser", &[], "x"), name)).unwrap();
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
