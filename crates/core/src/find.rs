//! Searching the log: "/parcel @yesterday" in the prompt, and `log only plugins`.
//!
//! What is typed after "/" never reaches the disk or the history, and no other provider gets to see it, because plugins can write.
//!
//! "/words" is a search and "/etc/hosts" is a path: a second slash in the first word makes the difference. So is "/tmp" alone, and the other folders that
//! every system has at the top. "/ tmp", with a space, searches for any text. Nobody looks whether there is such a folder, because then each letter
//! would wait for a disk.
use crate::provider::{Call, CommandInfo, Output, Provider, Query};
use crate::{Action, Block, Choice, Engine, Entry, EntryId, Event, Icon, Item, Kind, NAME, Source, parse};
use jiff::civil::{Date, Weekday};
use jiff::{ToSpan, ZonedDateTime, tz::TimeZone};
use nucleo_matcher::chars::{normalize, to_lower_case};
use serde_json::Value;
use std::ops::Range;
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

/// The provider, which `Engine::search` asks alone when the prompt has a search in it.
pub(crate) const ID: &str = "log";
/// `Engine::find` answers after about this time, with what it has by then.
const PATIENCE: Duration = Duration::from_millis(50);
/// More words than this don't make a search any better, only slower.
const MOST: usize = 20;
/// Before the row of the command itself, see `Item::score`.
const SCORE: i32 = 1501;

/// Whether the text in the prompt searches the log. Quick, because it looks at nothing but the text.
pub fn is_search(text: &str) -> bool {
    asked(text).is_some()
}

/// The folders at the top of a Linux system, for `asked`.
const TOP: [&str; 20] = [
    "bin", "boot", "dev", "etc", "home", "lib", "lib64", "media", "mnt", "nix", "opt", "proc", "root", "run", "sbin", "srv", "sys", "tmp",
    "usr", "var",
];

/// What comes after the slash. None: it is something else, such as a path.
fn asked(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix('/')?;
    let first = rest.split(char::is_whitespace).next().unwrap_or_default();
    (!first.contains('/') && !TOP.contains(&rest)).then_some(rest)
}

/// Which entries of the log are wanted: with all of the words, from one of the days, by one of the sources, and with a link. What is empty leaves
/// nothing out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    words: Vec<Word>,
    days: Vec<Day>,
    by: Vec<By>,
    links: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Word {
    typed: String,
    folded: String,
}

/// From its first moment to the first of the next one, in milliseconds since 1970. Not always 24 hours.
#[derive(Clone, Debug, PartialEq)]
struct Day {
    from: i64,
    to: i64,
    name: String,
}

#[derive(Clone, Debug, PartialEq)]
enum By {
    User,
    Plugins,
    Timers,
    Apps,
    /// A plugin, an app, or a command: its `key`, and the name as it is shown.
    Name(String, String),
}

/// Entries that a search has found, newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hits {
    pub entries: Vec<Entry>,
    /// There may be more: go on before this one. None: that was all.
    pub next: Option<EntryId>,
}

/// What an "@" word can be, with what it finds. Days and names come in addition.
const KINDS: [(&str, &str); 5] = [
    ("commands", "What you typed, and what came of it"),
    ("plugins", "What plugins wrote by themselves"),
    ("timers", "Timers and reminders"),
    ("apps", "Notifications of apps"),
    ("links", "With a link to the web"),
];
const DAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Monday),
    ("tuesday", Weekday::Tuesday),
    ("wednesday", Weekday::Wednesday),
    ("thursday", Weekday::Thursday),
    ("friday", Weekday::Friday),
    ("saturday", Weekday::Saturday),
    ("sunday", Weekday::Sunday),
];
const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// Capitals and accents make no difference, as in all searches of the launcher. A line break stays one.
fn fold(text: &str, to: &mut String) {
    // Nearly all of it is plain letters, and those go much faster in one piece.
    let mut rest = text;
    while !rest.is_empty() {
        let (plain, start) = (rest.bytes().position(|b| !b.is_ascii()).unwrap_or(rest.len()), to.len());
        to.push_str(&rest[..plain]);
        to[start..].make_ascii_lowercase();
        let others = rest[plain..].bytes().position(|b| b.is_ascii()).unwrap_or(rest.len() - plain);
        to.extend(rest[plain..plain + others].chars().flat_map(fold_one));
        rest = &rest[plain + others..];
    }
}
/// Nothing for an accent that is a sign of its own after its letter. And "strasse" is a usual way to write "Straße".
fn fold_one(c: char) -> impl Iterator<Item = char> {
    let (first, second) = match c {
        '\u{300}'..='\u{36f}' => (None, None),
        'ß' | 'ẞ' => (Some('s'), Some('s')),
        c => (Some(to_lower_case(normalize(c))), None),
    };
    first.into_iter().chain(second)
}
fn folded(text: &str) -> String {
    let mut out = String::new();
    fold(text, &mut out);
    out
}
/// A name as one can type it after "@": "Mail Client" is "mailclient".
fn key(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace()).flat_map(fold_one).collect()
}

/// By which names one can ask for a source, the one to show first.
fn names(source: &Source) -> [Option<&str>; 2] {
    match source {
        Source::Plugin { id, .. } => [Some(id), None],
        Source::App { id, name } if name.is_empty() => [Some(id), None],
        Source::App { id, name } => [Some(name), Some(id)],
        Source::User | Source::Timer => [None, None],
    }
}

impl Day {
    fn of(date: Date, zone: &TimeZone) -> Option<Day> {
        let start = |date: Date| Some(date.to_zoned_datetime(zone.clone()).ok()?.timestamp().as_millisecond());
        Some(Day { from: start(date)?, to: start(date.tomorrow().ok()?)?, name: date.strftime("%a %-d %b %Y").to_string() })
    }
}

/// "today" and "yesterday". These two come before the name of a plugin.
fn near(name: &str, today: Date) -> Option<Date> {
    match name {
        "today" => Some(today),
        "yesterday" => today.yesterday().ok(),
        _ => None,
    }
}

/// "fri", "friday", "12dec" and "2026-12-12": the last one that has been, today if it is one.
fn day(name: &str, today: Date) -> Option<Date> {
    if name.len() == 10 && name.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }) {
        return name.parse().ok();
    }
    if name.len() >= 3
        && let Some((_, day)) = DAYS.iter().find(|(long, _)| long.starts_with(name))
    {
        let back = (today.weekday().to_monday_zero_offset() - day.to_monday_zero_offset()).rem_euclid(7);
        return today.checked_sub(i64::from(back).days()).ok();
    }
    let (number, letters) = name.split_at(name.bytes().take_while(u8::is_ascii_digit).count());
    let month = MONTHS.iter().position(|m| letters.len() >= 3 && m.starts_with(letters))? as i8 + 1;
    let day = number.parse().ok()?;
    // 29 February comes again after eight years at most.
    (0..=8).filter_map(|n| Date::new(today.year() - n, month, day).ok()).find(|d| *d <= today)
}

fn add<T: PartialEq>(all: &mut Vec<T>, new: T) {
    if !all.contains(&new) {
        all.push(new);
    }
}

impl Filter {
    /// What these words mean at this time. `known` finds something in the log, or a command, by its `key`, and gives its name. A name comes
    /// before a day: with a plugin called "sun", "@sun" is what it wrote, and "@sunday" is the day.
    fn read(text: &str, now: &ZonedDateTime, known: impl Fn(&str) -> Option<String>) -> Filter {
        let mut filter = Filter::default();
        for word in text.split_whitespace().take(MOST) {
            let Some(name) = word.strip_prefix('@') else {
                filter.word(word);
                continue;
            };
            let name = key(name);
            let by = match name.as_str() {
                "" => continue, // More of it is to come.
                "links" => {
                    filter.links = true;
                    continue;
                }
                "commands" => Some(By::User),
                "plugins" => Some(By::Plugins),
                "timers" | "reminders" => Some(By::Timers),
                "apps" | "notifications" => Some(By::Apps),
                "today" | "yesterday" => None,
                name => known(name).map(|shown| By::Name(name.into(), shown)),
            };
            let date = || near(&name, now.date()).or_else(|| day(&name, now.date()));
            if let Some(by) = by {
                add(&mut filter.by, by);
            } else if let Some(day) = date().and_then(|d| Day::of(d, now.time_zone())) {
                add(&mut filter.days, day);
            } else {
                filter.word(word);
            }
        }
        filter
    }

    fn word(&mut self, typed: &str) {
        let word = Word { typed: typed.into(), folded: folded(typed) };
        if !word.folded.is_empty() {
            add(&mut self.words, word);
        }
    }

    /// Nothing is asked for yet, only "/" is typed.
    pub fn is_empty(&self) -> bool {
        *self == Filter::default()
    }

    /// What the log shows now, for the line above it: "plugins, Thu 24 Dec 2026, with a link, “parcel”".
    pub fn title(&self) -> String {
        let by = self.by.iter().map(|by| match by {
            By::User => "commands",
            By::Plugins => "plugins",
            By::Timers => "timers",
            By::Apps => "apps",
            By::Name(_, shown) => shown,
        });
        let mut all: Vec<String> = by.map(String::from).collect();
        all.extend(self.days.iter().map(|d| d.name.clone()));
        all.extend(self.links.then(|| "with a link".into()));
        all.extend(self.words.iter().map(|w| format!("“{}”", w.typed)));
        all.join(", ")
    }

    /// Whether this entry is wanted. For many of them, `Search` is quicker.
    pub fn fits(&self, entry: &Entry) -> bool {
        Search::new(self).fits(entry)
    }

    /// Where the words are in this text, as places of bytes, in their order. For the window to mark.
    pub fn marks(&self, text: &str) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = vec![];
        if self.words.is_empty() {
            return out;
        }
        // Folding changes how many bytes a letter has, so for each byte this is the letter that it comes from.
        let (mut small, mut letters) = (String::with_capacity(text.len()), Vec::<Range<usize>>::with_capacity(text.len()));
        for (at, c) in text.char_indices() {
            let (start, end) = (small.len(), at + c.len_utf8());
            small.extend(fold_one(c));
            letters.resize(small.len(), at..end);
            if start == small.len() {
                // An accent belongs to the letter before it.
                let last = letters.last().cloned();
                letters.iter_mut().rev().take_while(|l| Some(&**l) == last.as_ref()).for_each(|l| l.end = end);
            }
        }
        for word in &self.words {
            let whole = |(at, found): (usize, &str)| letters[at].start..letters[at + found.len() - 1].end;
            out.extend(small.match_indices(&word.folded).map(whole));
        }
        out.sort_by_key(|r| (r.start, r.end));
        out.dedup_by(|next, last| {
            let touches = next.start <= last.end;
            if touches {
                last.end = last.end.max(next.end);
            }
            touches
        });
        out
    }

    /// Whether it leaves out entries because of who has written them, so that nobody needs to look at their text.
    pub(crate) fn picks_sources(&self) -> bool {
        !self.by.is_empty()
    }

    /// The time that all its days are in, for an index.
    pub(crate) fn span(&self) -> Option<(i64, i64)> {
        Some((self.days.iter().map(|d| d.from).min()?, self.days.iter().map(|d| d.to).max()?))
    }
}

/// A filter at work. It uses the same memory for each entry.
pub(crate) struct Search<'a> {
    filter: &'a Filter,
    text: String,
}

impl Search<'_> {
    pub fn new(filter: &Filter) -> Search<'_> {
        Search { filter, text: String::new() }
    }

    pub fn fits(&mut self, entry: &Entry) -> bool {
        self.day(entry.at) && self.by(&entry.source, &entry.input) && self.text(&entry.source, &entry.input, &entry.blocks)
    }

    pub fn day(&self, at: i64) -> bool {
        self.filter.days.is_empty() || self.filter.days.iter().any(|d| (d.from..d.to).contains(&at))
    }

    pub fn by(&self, source: &Source, input: &str) -> bool {
        let is = |text: &str, name: &str| text.chars().filter(|c| !c.is_whitespace()).flat_map(fold_one).eq(name.chars());
        let one = |by: &By| match (by, source) {
            (By::User, Source::User) | (By::Timers, Source::Timer) | (By::Apps, Source::App { .. }) => true,
            // The launcher's own messages come as those of a plugin.
            (By::Plugins, Source::Plugin { id, .. }) => id != NAME,
            // What the user started belongs to its command: “weather tokyo” to "weather".
            (By::Name(name, _), Source::User) => is(parse::first_word(input).0, name),
            (By::Name(name, _), source) => names(source).into_iter().flatten().any(|n| is(n, name)),
            _ => false,
        };
        self.filter.by.is_empty() || self.filter.by.iter().any(one)
    }

    /// Whether `text` would say yes without looking.
    pub fn any_text(&self) -> bool {
        self.filter.words.is_empty() && !self.filter.links
    }

    /// Whether `text` could say yes, from the blocks as they are saved. Reading them takes ten times as long, and most entries don't have the
    /// words. It says no only when it is sure.
    pub fn maybe(&mut self, source: &Source, input: &str, json: &str) -> bool {
        if self.any_text() {
            return true;
        }
        self.text.clear();
        self.line(input);
        names(source).into_iter().flatten().for_each(|name| self.line(name));
        // Most entries have only lines in one part, and `contains` is much quicker than `split_once`.
        let mut rest = json;
        if json.contains(SEAM.1) {
            // Where one part of a line ends and the next begins, only the text of both counts.
            while let Some((part, after)) = rest.split_once(SEAM.1) {
                let Some(end) = part.rfind(SEAM.0) else { return true }; // Written in another way.
                fold(&part[..end], &mut self.text);
                rest = after;
            }
        }
        fold(rest, &mut self.text);
        // JSON writes these signs in another way.
        let same = |word: &str| !word.contains(|c: char| c == '"' || c == '\\' || c.is_control());
        (!self.filter.links || has_link(&self.text)) && self.filter.words.iter().all(|w| !same(&w.folded) || self.text.contains(&w.folded))
    }

    /// The words and the link. All of the text in an entry counts, with the name of its source and the addresses behind its rows.
    pub fn text(&mut self, source: &Source, input: &str, blocks: &[Block]) -> bool {
        if self.any_text() {
            return true;
        }
        self.text.clear();
        self.line(input);
        names(source).into_iter().flatten().for_each(|name| self.line(name));
        for block in blocks {
            match block {
                // A word can have several colours, so the parts of a line belong together.
                Block::Text(lines) | Block::Output(lines) => lines.iter().for_each(|line| {
                    line.0.iter().for_each(|part| fold(&part.text, &mut self.text));
                    self.text.push('\n');
                }),
                Block::Big(text) | Block::Progress { label: text, .. } => self.line(text),
                Block::Table { head, rows } => std::iter::once(head).chain(rows).flatten().for_each(|cell| self.line(cell)),
                Block::List(items) => items.iter().for_each(|item| {
                    self.line(&item.title);
                    self.line(&item.subtitle);
                    std::iter::once(&item.action).chain(item.more.iter().map(|m| &m.1)).for_each(|a| self.action(a));
                }),
                Block::Image(path) => self.line(&path.to_string_lossy()),
            }
        }
        (!self.filter.links || has_link(&self.text)) && self.filter.words.iter().all(|w| self.text.contains(&w.folded))
    }

    /// A line of its own: no word goes over its end, because none has a line break in it.
    fn line(&mut self, text: &str) {
        fold(text, &mut self.text);
        self.text.push('\n');
    }

    fn action(&mut self, action: &Action) {
        match action {
            Action::Activate(data) => self.value(data),
            Action::Run(text) | Action::Fill(text) | Action::Copy(text) => self.link(text),
        }
    }
    fn value(&mut self, value: &Value) {
        match value {
            Value::String(text) => self.link(text),
            Value::Array(all) => all.iter().for_each(|v| self.value(v)),
            Value::Object(all) => all.values().for_each(|v| self.value(v)),
            _ => {}
        }
    }
    /// What is behind a row can't be seen, so only an address counts.
    fn link(&mut self, text: &str) {
        if has_link(text) {
            self.line(text);
        }
    }
}

/// What is between the texts of two parts of a line in a saved entry: this, the colour of the first, and this. No text can have it in it, because
/// there each `"` has a `\` before it.
const SEAM: (&str, &str) = ("\",\"tone\":\"", "},{\"text\":\"");

fn has_link(text: &str) -> bool {
    text.contains("https://") || text.contains("http://")
}

impl Hits {
    /// This is how an entry is now, whatever the search has found of it: `before` is where the search began.
    pub(crate) fn put(&mut self, search: &mut Search, before: Option<EntryId>, entry: &Entry) {
        if before.is_some_and(|b| entry.id >= b) || self.next.is_some_and(|n| entry.id < n) {
            return; // Not in this part of the log.
        }
        match (self.entries.binary_search_by(|e| entry.id.cmp(&e.id)), search.fits(entry)) {
            (Ok(at), true) => self.entries[at] = entry.clone(),
            (Err(at), true) => self.entries.insert(at, entry.clone()),
            (Ok(at), false) => drop(self.entries.remove(at)),
            (Err(_), false) => {}
        }
    }
    /// No more than so many. The others are found again next time.
    pub(crate) fn cut(&mut self, limit: usize) {
        if self.entries.len() > limit.max(1) {
            self.entries.truncate(limit.max(1));
            self.next = self.entries.last().map(|e| e.id);
        }
    }
}

impl Engine {
    /// What "/parcel @yesterday" means now. None: it is no search. It may read the names of plugins and apps from the disk, so not on the window's
    /// thread.
    pub fn filter(&self, text: &str) -> Option<Filter> {
        asked(text).map(|words| self.read(words))
    }

    fn read(&self, words: &str) -> Filter {
        let (sources, commands) = (OnceLock::new(), OnceLock::new());
        let known = |name: &str| {
            let sources = sources.get_or_init(|| self.shared.store.sources());
            let source = sources.iter().find(|s| names(s).into_iter().flatten().any(|n| key(n) == name));
            let command = || commands.get_or_init(|| self.commands()).iter().map(|c| &c.name).find(|c| key(c) == name).cloned();
            source.and_then(|s| Some(names(s)[0]?.to_string())).or_else(command)
        };
        Filter::read(words, &ZonedDateTime::now(), known)
    }

    /// Entries of the log that fit, newest first, also those that never get to the disk. It answers soon with what it has, perhaps nothing yet:
    /// `Hits::next` is the `before` of the next call. To cancel a search is to stop asking. Not on the window's thread.
    pub fn find(&self, filter: &Filter, before: Option<EntryId>, limit: usize) -> Hits {
        let (start, limit) = (Instant::now(), limit.max(1));
        // What is running has more to show than what was saved of it. Asked first, so that one that ends meanwhile isn't missed.
        let running: Vec<_> = self.shared.running.lock().unwrap().values().cloned().collect();
        let mut found = Hits { entries: vec![], next: before };
        loop {
            let some = self.shared.store.find(filter, found.next, limit - found.entries.len());
            found.entries.extend(some.entries);
            found.next = some.next;
            if found.next.is_none() || found.entries.len() >= limit || start.elapsed() > PATIENCE {
                break;
            }
        }
        let mut search = Search::new(filter);
        for one in running {
            match one.shown() {
                Some(entry) => found.put(&mut search, before, &entry),
                None => found.entries.retain(|e| e.id != one.id),
            }
        }
        found.cut(limit);
        found
    }
}

/// The provider for all this.
#[derive(Default)]
pub struct Find(OnceLock<Weak<Engine>>);

impl Find {
    fn engine(&self) -> Result<Arc<Engine>, String> {
        self.0.get().and_then(Weak::upgrade).ok_or_else(|| "The launcher is about to end".into())
    }

    /// What can come after "@", with what it finds: kinds, the last seven days, and who has written something.
    fn choices(&self, engine: &Engine) -> Vec<(String, String)> {
        let today = ZonedDateTime::now().date();
        let about = |date: Date| date.strftime("%A, %-d %B %Y").to_string();
        let mut out: Vec<_> = ["today", "yesterday"].iter().filter_map(|n| Some((n.to_string(), about(near(n, today)?)))).collect();
        out.extend(KINDS.map(|(name, finds)| (name.into(), finds.into())));
        for source in engine.shared.store.sources() {
            let name = names(&source)[0].unwrap_or_default();
            let about = if matches!(source, Source::App { .. }) { "Notifications of" } else { "What was written by" };
            if !out.iter().any(|(n, _)| *n == key(name)) {
                out.push((key(name), format!("{about} {name}")));
            }
        }
        out.extend(DAYS.iter().filter_map(|(n, _)| Some((n.to_string(), about(day(n, today)?)))));
        out
    }

    /// `log only …`: the same words, with or without "@".
    fn only(&self, engine: &Engine, words: &str) -> Result<Filter, String> {
        let filter = engine.read(&words.split_whitespace().map(|w| format!("@{} ", w.trim_start_matches('@'))).collect::<String>());
        match filter.words.first() {
            None if filter.is_empty() => Err("“log only” needs a word more, such as “log only plugins”".into()),
            None => Ok(filter),
            Some(word) => {
                let name = word.typed.trim_start_matches('@');
                let all = self.choices(engine);
                Err(match parse::closest(name, all.iter().map(|c| c.0.as_str())) {
                    Some(c) => format!("Nothing in the log is from “{name}”. Did you mean “{c}”?"),
                    None => format!("Nothing in the log is from “{name}”. “log” shows what there is"),
                })
            }
        }
    }
}

impl Provider for Find {
    fn id(&self) -> &str {
        ID
    }
    fn start(&self, engine: Weak<Engine>) {
        let _ = self.0.set(engine);
    }

    fn commands(&self) -> Vec<CommandInfo> {
        let about = "Show only some of the log: plugins, yesterday, links … Or search it with “/words”";
        vec![CommandInfo { name: "log".into(), usage: "[only <what> | all]".into(), about: about.into() }]
    }

    /// Names to complete, after "/parcel @" and after "log only ".
    fn search(&self, query: &Query) -> Vec<Item> {
        let Ok(engine) = self.engine() else { return vec![] };
        let text = query.text.trim_start();
        if let Some(asked) = asked(text) {
            // The last word, as long as it can still become something else.
            let Some(typed) = asked.rsplit(char::is_whitespace).next().and_then(|w| w.strip_prefix('@')) else { return vec![] };
            if !typed.is_empty() && engine.read(&format!("@{typed}")).words.is_empty() {
                return vec![];
            }
            let (typed, before) = (key(typed), &text[..text.len() - typed.len() - 1]);
            let fits = self.choices(&engine).into_iter().filter(|(name, _)| name.starts_with(&typed));
            let one = |(name, about): (String, String)| {
                let fill = Action::Fill(format!("{before}@{name} "));
                item(format!("@{name}"), about, typed.chars().count() + 1, SCORE, fill)
            };
            return fits.filter(|(name, _)| !typed.is_empty() || !DAYS.iter().any(|d| d.0 == name)).map(one).collect();
        }
        // A path. Whoever knows paths has a better row for it, so this one comes after theirs.
        if let Some(path) = text.strip_prefix('/').map(str::trim_end).filter(|p| p.len() > 1 && !p.starts_with('/')) {
            let row = item(format!("Search the log for “{path}”"), String::new(), 0, 0, Action::Fill(format!("/ {path}")));
            return vec![Item { choice: Choice::ByHand, ..row }];
        }
        let (word, rest) = parse::first_word(text);
        if word != "log" || text.len() == word.len() || engine.config().aliases.contains_key(word) {
            return vec![];
        }
        let mut lines = vec![("all".to_string(), "The whole log again".to_string())];
        lines.extend(self.choices(&engine).into_iter().map(|(name, about)| (format!("only {name}"), about)));
        // What is typed already works, so the line itself comes first, and then what it could still become.
        let score = if lines.iter().any(|l| l.0 == rest) { SCORE - 100 } else { SCORE };
        let one = |(name, about): (String, String)| {
            let line = format!("log {name}");
            item(line.clone(), about, 4 + rest.chars().count(), score, Action::Run(line))
        };
        lines.into_iter().filter(|l| l.0.starts_with(rest) && l.0 != rest).map(one).collect()
    }

    /// The window shows what is found while one types, so Enter isn't needed. It does the same as `log only`.
    fn accepts(&self, line: &str) -> bool {
        is_search(line)
    }
    fn private(&self, command: &str) -> bool {
        is_search(command)
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let engine = self.engine()?;
        let filter = if call.name.is_empty() {
            engine.filter(&call.line).ok_or("this is a path and no search")?
        } else {
            match parse::first_word(&call.rest) {
                ("only", rest) => self.only(&engine, rest)?,
                ("all", "") => Filter::default(),
                ("", _) => {
                    out.dim("“/words” finds entries with these words, “/words @yesterday” only those of a day.");
                    let row = |(name, about): (String, String)| item(name.clone(), about, 0, 0, Action::Run(format!("log only {name}")));
                    out.block(Block::List(self.choices(&engine).into_iter().map(row).collect()));
                    return Ok(());
                }
                (word, _) => return Err(format!("“log” knows only “only …” and “all”, not “{word}”")),
            }
        };
        // No trace of it in the log that it is about.
        out.forget();
        engine.send(Event::Filter((!filter.is_empty()).then(|| Arc::new(filter))));
        Ok(())
    }
}

/// `matched`: so many letters of the title were typed.
fn item(title: String, subtitle: String, matched: usize, score: i32, action: Action) -> Item {
    let (icon, kind) = if matches!(action, Action::Fill(_)) { ("search", Kind::History) } else { ("history", Kind::Command) };
    Item {
        id: format!("log:{title}"),
        title,
        subtitle,
        icon: Icon::Builtin(icon.into()),
        kind,
        matched: (0..matched as u32).collect(),
        score,
        action,
        more: vec![],
        choice: Choice::Free,
        provider: String::new(),
    }
}

#[cfg(test)]
mod tests;
