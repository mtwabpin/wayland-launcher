//! What was copied before: search it and copy it again. Only in memory, and only when the settings say so. The list appears among the
//! results and never in the log, because the log is saved.
use crate::selection::{Content, Link, follow};
use launcher_core::config::Config;
use launcher_core::entry::clean;
use launcher_core::{Action, Activation, After, Call, CommandInfo, Engine, Event, Icon, Item, Kind, Output, Provider, Query};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Instant;

const NAME: &str = "clipboard";
/// The oldest go first when there are more, or when they are larger together.
const MOST: usize = 200;
const LARGEST: usize = 64 << 20;
/// Only the start of a long text is searched, in letters.
const SEARCHED: usize = 10_000;
const TITLE: usize = 200;
const OFF: &str = "The clipboard history is off. It needs the line “clipboard = true” in the settings; “config” says where they are. It stays \
in memory, and passwords stay out only when the program they come from marks them as secret.";
/// Above everything else: whoever types "clipboard" wants nothing else.
const SCORE: i32 = 5000;

#[derive(Default)]
pub struct Clipboard {
    state: Arc<Mutex<State>>,
    engine: OnceLock<Weak<Engine>>,
}

#[derive(Default)]
struct State {
    /// Counts how often it was switched, see `Round`.
    round: u64,
    on: bool,
    link: Option<Link>,
    /// Why there is no link.
    down: Option<String>,
    /// The newest first.
    copies: Vec<Copy>,
}

struct Copy {
    number: u64,
    content: Content,
    title: String,
    about: String,
    /// The start of the text in small letters.
    small: String,
    at: Instant,
}

impl Copy {
    /// None for text without any letters.
    fn new(number: u64, content: Content) -> Option<Copy> {
        let (title, about, small) = match &content {
            Content::Text(text) => {
                let line = text.lines().map(|l| clean(&l.trim().chars().take(TITLE).collect::<String>())).find(|l| !l.trim().is_empty())?;
                let lines = text.trim().lines().count();
                let about = if lines > 1 { format!("{lines} lines, ") } else { String::new() };
                (line, about, text.chars().take(SEARCHED).collect::<String>().to_lowercase())
            }
            Content::Image(mime, data) => {
                let kind = clean(mime.trim_start_matches("image/")).to_uppercase();
                let title = png_size(data).map_or("Image".into(), |(w, h)| format!("Image, {w} × {h}"));
                (title, format!("{kind}, {} kB, ", data.len().div_ceil(1000)), format!("image {}", kind.to_lowercase()))
            }
        };
        Some(Copy { number, content, title, about, small, at: Instant::now() })
    }

    fn item(&self, place: i32) -> Item {
        Item {
            id: format!("copy:{}", self.number),
            title: self.title.clone(),
            subtitle: format!("{}{}", self.about, ago(self.at.elapsed().as_secs())),
            icon: Icon::Builtin("history".into()),
            kind: Kind::History,
            matched: vec![],
            score: SCORE - place,
            action: Action::Activate(json!({ "copy": self.number })),
            more: vec![("Forget".into(), Action::Activate(json!({ "forget": self.number })))],
            choice: Default::default(),
            provider: String::new(),
        }
    }
}

/// A PNG says it in its first bytes.
fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    data.starts_with(b"\x89PNG\r\n\x1a\n").then(|| Some((number(16)?, number(20)?)))?
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86400 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}

/// What to look for, when the text is about the clipboard.
fn wanted(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix(NAME)?;
    (rest.is_empty() || rest.starts_with(' ')).then(|| rest.trim())
}

impl State {
    fn add(&mut self, number: u64, content: Content) {
        let Some(copy) = Copy::new(number, content) else { return };
        self.copies.retain(|c| c.content != copy.content);
        // A slow program may send its copy after a later one.
        let place = self.copies.partition_point(|c| c.number > number);
        self.copies.insert(place, copy);
        let mut size = 0;
        let fits = self.copies.iter().take(MOST).take_while(|c| {
            size += c.content.size();
            size <= LARGEST
        });
        let fits = fits.count();
        self.copies.truncate(fits);
    }

    fn find(&self, text: &str) -> Vec<Item> {
        let small = text.to_lowercase();
        let words: Vec<&str> = small.split_whitespace().collect();
        let fitting = self.copies.iter().filter(|c| words.iter().all(|w| c.small.contains(w)));
        fitting.zip(0..).map(|(copy, place)| copy.item(place)).collect()
    }

    /// An error says why nothing can be here.
    fn ready(&self) -> Result<(), String> {
        match (self.on, &self.down) {
            (false, _) => Err(OFF.into()),
            (_, Some(why)) => Err(why.clone()),
            _ => Ok(()),
        }
    }
}

/// The time from switching the history on to switching it off. Its threads don't stop at once: one may still connect, another still read
/// what was copied. When they are done, the round may be over, and then they must not change anything any more.
#[derive(Clone)]
struct Round {
    state: Arc<Mutex<State>>,
    number: u64,
}

impl Round {
    /// The state, or None when this round is over. As long as the caller has it, it is locked, so nobody can switch in between.
    fn current(&self) -> Option<MutexGuard<'_, State>> {
        let state = self.state.lock().unwrap();
        (state.round == self.number).then_some(state)
    }
}

impl Clipboard {
    fn switch(&self, on: bool) {
        let mut state = self.state.lock().unwrap();
        if state.on == on {
            return;
        }
        if let Some(link) = state.link.take() {
            link.stop();
        }
        *state = State { on, round: state.round + 1, ..State::default() };
        if !on {
            return;
        }
        let round = Round { state: self.state.clone(), number: state.round };
        let work = move || {
            let copies = round.clone();
            let seen = move |number, content| {
                if let Some(mut state) = copies.current() {
                    state.add(number, content);
                }
            };
            let up = |link: Link| match round.current() {
                Some(mut state) => state.link = Some(link),
                // Switched off while it connected.
                None => link.stop(),
            };
            // This waits for the compositor again and again, so nothing may be locked here.
            let why = follow(Arc::new(seen), up);
            if let Some(mut state) = round.current() {
                (state.link, state.down) = (None, Some(why));
            }
        };
        if std::thread::Builder::new().name(NAME.into()).spawn(work).is_err() {
            state.down = Some("The computer has no room for another thread".into());
        }
    }
}

impl Provider for Clipboard {
    fn id(&self) -> &str {
        NAME
    }
    fn start(&self, engine: Weak<Engine>) {
        let _ = self.engine.set(engine);
    }
    fn configure(&self, config: &Arc<Config>) {
        self.switch(config.clipboard);
    }
    fn commands(&self) -> Vec<CommandInfo> {
        vec![CommandInfo {
            name: NAME.into(),
            usage: "[<words> | clear]".into(),
            about: "What was copied before: search it and copy it again".into(),
        }]
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        // "clipboard clear" is for the command.
        wanted(&query.text).filter(|text| *text != "clear").map(|text| self.state.lock().unwrap().find(text)).unwrap_or_default()
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        state.ready()?;
        let text = call.args.join(" ");
        if text == "clear" {
            state.copies.clear();
            out.text("The clipboard history is empty. What is in the clipboard now stays there");
        } else if state.find(&text).is_empty() {
            out.text(if text.is_empty() {
                "The clipboard history is empty. It holds what was copied since the launcher started"
            } else {
                "Nothing that was copied has these words"
            });
        } else if let Some(engine) = self.engine.get().and_then(Weak::upgrade) {
            // The results show them.
            engine.send(Event::Fill(format!("{NAME} {text}")));
        }
        Ok(())
    }

    fn activate(&self, what: &Value, _: &Activation) -> Result<After, String> {
        let mut state = self.state.lock().unwrap();
        state.ready()?;
        let place = |s: &State, key: &str| what[key].as_u64().and_then(|n| s.copies.iter().position(|c| c.number == n));
        if let Some(at) = place(&state, "forget") {
            state.copies.remove(at);
            drop(state);
            if let Some(engine) = self.engine.get().and_then(Weak::upgrade) {
                engine.search_again();
            }
            return Ok(After::Stay);
        }
        let at = place(&state, "copy").ok_or("This copy is no longer in the history")?;
        state.link.as_ref().ok_or("The clipboard isn't there yet. Try again")?.put(&state.copies[at].content)?;
        // The newest again.
        let copy = state.copies.remove(at);
        state.copies.insert(0, Copy { at: Instant::now(), ..copy });
        Ok(After::Hide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Content {
        Content::Text(text.into())
    }
    fn titles(state: &State, words: &str) -> Vec<String> {
        state.find(words).into_iter().map(|i| format!("{} | {}", i.title, i.subtitle)).collect()
    }

    #[test]
    fn remembers() {
        let mut state = State::default();
        for (number, copied) in [(1, "one"), (2, " \n\t\n"), (4, "four"), (3, "\n\n  Third\u{202e} LINE \n and more\n"), (5, "one")] {
            state.add(number, text(copied));
        }
        assert_eq!(titles(&state, ""), ["one | just now", "four | just now", "Third LINE | 2 lines, just now"]);
        assert_eq!(titles(&state, "more third"), ["Third LINE | 2 lines, just now"]);
        assert!(titles(&state, "third four").is_empty());
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x07\x80\0\0\x04\x38rest";
        state.add(6, Content::Image("image/png".into(), png[..].into()));
        state.add(7, Content::Image("image/png".into(), png[..18].into()));
        assert_eq!(titles(&state, "image"), ["Image | PNG, 1 kB, just now", "Image, 1920 × 1080 | PNG, 1 kB, just now"]);
    }

    #[test]
    fn stays_small() {
        let mut state = State::default();
        (0..500).for_each(|n| state.add(n, text(&n.to_string())));
        assert_eq!((state.copies.len(), titles(&state, "")[0].as_str()), (MOST, "499 | just now"));
        (500..510).for_each(|n| state.add(n, Content::Image("image/x".into(), vec![n as u8; 10 << 20].into())));
        assert_eq!(state.copies.len(), 6);
        state.add(600, text(&"word ".repeat(200_000)));
        assert!(state.find("word")[0].title.chars().count() <= TITLE);
    }

    #[test]
    fn a_round_that_is_over_changes_nothing() {
        let state = Arc::new(Mutex::new(State::default()));
        let round = Round { state: state.clone(), number: 0 };
        round.current().unwrap().add(1, text("one"));
        assert_eq!(titles(&state.lock().unwrap(), ""), ["one | just now"]);
        state.lock().unwrap().round += 1;
        let over = round.current();
        assert!(over.is_none() && state.try_lock().is_ok(), "nothing stays locked");
    }

    #[test]
    fn only_when_asked() {
        for (typed, want) in [
            ("clipboard", Some("")),
            ("clipboard  Foo b ", Some("Foo b")),
            (" clipboard x", Some("x")),
            ("clipboards", None),
            ("clip", None),
            ("x clipboard", None),
            ("", None),
        ] {
            assert_eq!(wanted(typed), want, "{typed}");
        }
        let clipboard = Clipboard::default();
        clipboard.state.lock().unwrap().add(1, text("secret"));
        assert!(clipboard.search(&Query::new("secret")).is_empty());
        assert_eq!(clipboard.search(&Query::new("clipboard sec")).len(), 1);
        assert!(clipboard.activate(&json!({"copy": 1}), &Activation::default()).unwrap_err().contains("is off"));
        // Off means that nothing is left. `follow` connects to no compositor in a test.
        clipboard.switch(true);
        clipboard.state.lock().unwrap().add(1, text("secret"));
        clipboard.switch(false);
        assert!(clipboard.search(&Query::new("clipboard")).is_empty());
    }
}
