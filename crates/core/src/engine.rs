//! Connects the window, the providers and the log. The window calls these functions and listens to `Event`s.
//!
//! Most of them return at once. These don't, so an open window calls them on another thread: `log` and `history` wait for the disk,
//! `submit` and `activate` ask the providers first, and `end` waits for the commands that still run.
use crate::entry::{Block, Entry, EntryId, Line, Source, State};
use crate::page::{Card, Page, PageEvent};
use crate::provider::{Activation, After, Call, CommandInfo, Output, Provider, Query};
use crate::store::Store;
use crate::turn::Turn;
use crate::{Action, Item, parse};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub use crate::running::{MAX_LINES, Running};

/// Search results appear together, but after this time without the ones that aren't ready.
const PATIENCE: Duration = Duration::from_millis(50);

#[derive(Clone, Debug)]
#[rustfmt::skip]
pub enum Event {
    /// Results for search number `search`, best first. May come more than once for one search, when slow providers answer.
    /// Ignore numbers older than the newest one `Engine::search` returned. While `whole` is false, one of the providers that are usually
    /// quick hasn't answered yet, so the first result can still change: Enter should wait a little.
    Results { search: u64, items: Vec<Item>, whole: bool },
    /// A new entry, or a new version of one the window has.
    Entry(Arc<Entry>),
    /// A block of an entry changed: first take `replaced` lines from its end, then add `lines`, then take `dropped` from its start.
    Lines { id: EntryId, block: usize, lines: Vec<Line>, dropped: usize, replaced: usize },
    Removed(EntryId),
    Cleared,
    /// Put this text into the prompt.
    Fill(String),
    Copy(String),
    Show { token: Option<String>, text: Option<String> },
    Hide,
    Toggle { token: Option<String> },
    /// `Show` for a line from outside, which waits for its `Activation::press`: `Engine::press` if the window was hidden until now, or else 0.
    /// Only the window knows that in time.
    Reveal(std::sync::mpsc::SyncSender<u64>),
    /// Comes after every `Show`, `Toggle` and `Reveal` from the socket: send something, or drop it, as soon as what is typed arrives in the prompt, or
    /// at once when the window hides. The command that asked waits for it, but not for long.
    Ready(std::sync::mpsc::SyncSender<()>),
    Config(Arc<crate::config::Config>),
    /// Open this page, or replace the one with the same provider and id.
    Page(Arc<Page>),
    /// Replace one card of an open page, so that focus and scrolling stay.
    Card { provider: String, page: u64, card: Card },
    ClosePage { provider: String, page: u64 },
    /// A desktop notification, and an http(s) address for the browser. The window hands both to `launcher_assembly::outside`.
    Notify { title: String, text: String },
    Open { url: String, activation: Activation },
    Quit,
}

pub struct Engine {
    providers: Vec<Arc<dyn Provider>>,
    commands: Mutex<Commands>,
    visible: AtomicBool,
    boxes: Vec<Arc<Mailbox>>,
    latest: Arc<AtomicU64>,
    shared: Arc<Shared>,
    ending: AtomicBool,
    /// Held while the providers are told about new settings or asked for their commands, so that the newest answer wins.
    configuring: Mutex<()>,
    refreshing: Mutex<()>,
    page_events: Vec<Arc<Mutex<PageEvents>>>,
    turn: Mutex<Turn>,
    on_reload: Mutex<Option<Arc<Reload>>>,
    at_end: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

type Reload = dyn Fn() -> Result<(), String> + Send + Sync;

#[derive(Default)]
struct Commands {
    all: Vec<CommandInfo>,
    /// Which provider runs it.
    by_name: HashMap<String, usize>,
}

pub(crate) struct Shared {
    pub events: async_channel::Sender<Event>,
    /// See `Engine::unseen`.
    pub unseen: Arc<AtomicUsize>,
    pub store: Arc<dyn Store>,
    config: Mutex<Arc<crate::config::Config>>,
    results: Mutex<Results>,
    /// A search has started, or the engine is gone.
    searching: Condvar,
    /// Never lock an entry while holding this.
    pub running: Mutex<BTreeMap<EntryId, Arc<Running>>>,
    last_id: AtomicI64,
}

/// The newest query for one provider. An older one that wasn't started yet is simply replaced.
#[derive(Default)]
struct Mailbox(Mutex<Mail>, Condvar);

#[derive(Default)]
struct Mail {
    query: Option<Query>,
    closed: bool,
}

#[derive(Default)]
struct Results {
    search: u64,
    text: String,
    /// How often this search was repeated.
    round: u64,
    /// Fast providers that haven't answered yet.
    waiting: usize,
    /// They had their time: show what there is.
    late: bool,
    by_provider: Vec<Vec<Item>>,
    closed: bool,
}

/// Keys must arrive in the order they were pressed. A thread takes them out as long as there are any.
#[derive(Default)]
struct PageEvents {
    queue: VecDeque<(u64, PageEvent, Activation)>,
    busy: bool,
}

impl Shared {
    pub fn send(&self, event: Event) {
        let _ = self.events.try_send(event); // Unbounded. It fails only when the window is gone.
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        for b in &self.boxes {
            b.0.lock().unwrap().closed = true;
            b.1.notify_one();
        }
        self.shared.results.lock().unwrap().closed = true;
        self.shared.searching.notify_one();
    }
}

impl Engine {
    /// Providers are asked in this order when more than one accepts a line or has the same command.
    pub fn new(
        config: crate::config::Config,
        store: Arc<dyn Store>,
        providers: Vec<Arc<dyn Provider>>,
    ) -> (Arc<Engine>, async_channel::Receiver<Event>) {
        let (events, receiver) = async_channel::unbounded();
        let last = store.last_id();
        let shared = Arc::new(Shared {
            events,
            unseen: Arc::default(),
            store,
            config: Mutex::new(Arc::new(config)),
            results: Mutex::default(),
            searching: Condvar::new(),
            running: Mutex::default(),
            last_id: AtomicI64::new(last),
        });
        let boxes: Vec<Arc<Mailbox>> = providers.iter().map(|_| Arc::default()).collect();
        for (i, (p, b)) in providers.iter().zip(&boxes).enumerate() {
            let (p, b, shared) = (p.clone(), b.clone(), shared.clone());
            let run = move || {
                loop {
                    let mut mail = b.1.wait_while(b.0.lock().unwrap(), |m| m.query.is_none() && !m.closed).unwrap();
                    if mail.closed {
                        return;
                    }
                    let Some(query) = mail.query.take() else { continue };
                    drop(mail);
                    let mut items = guard(|| Ok(p.search(&query))).unwrap_or_default();
                    items.iter_mut().for_each(|item| item.provider = p.id().into());
                    shared.answer(i, p.slow(), &query, items);
                }
            };
            std::thread::Builder::new().name(format!("search-{}", i)).spawn(run).expect("a thread");
        }
        let s = shared.clone();
        std::thread::Builder::new().name("patience".into()).spawn(move || s.patience()).expect("a thread");
        let engine = Arc::new(Engine {
            commands: Mutex::default(),
            visible: AtomicBool::new(false),
            boxes,
            latest: Arc::default(),
            shared,
            ending: AtomicBool::new(false),
            configuring: Mutex::default(),
            refreshing: Mutex::default(),
            page_events: providers.iter().map(|_| Arc::default()).collect(),
            turn: Mutex::default(),
            on_reload: Mutex::default(),
            at_end: Mutex::default(),
            providers,
        });
        let me = Arc::downgrade(&engine);
        engine.shared.store.on_problem(Box::new(move |text| {
            // Not here: this may be the store's own thread, and without the engine the store would wait for itself to end.
            let me = me.clone();
            let _ = thread(move || {
                if let Some(engine) = me.upgrade() {
                    engine.notice("log", vec![Line::toned(&text, crate::Tone::Warn)]);
                }
            });
        }));
        let config = engine.config();
        for p in &engine.providers {
            p.start(Arc::downgrade(&engine));
            configure(&**p, &config);
        }
        engine.refresh_commands();
        (engine, receiver)
    }

    /// Ask all providers for their commands again.
    pub fn refresh_commands(&self) {
        let _one = self.refreshing.lock().unwrap();
        let mut commands = Commands::default();
        for (i, p) in self.providers.iter().enumerate() {
            for c in guard(|| Ok(p.commands())).unwrap_or_default() {
                if !commands.by_name.contains_key(&c.name) {
                    commands.by_name.insert(c.name.clone(), i);
                    commands.all.push(c);
                }
            }
        }
        *self.commands.lock().unwrap() = commands;
    }

    // ---------- the prompt ----------

    /// Start a search and get its number. Results arrive as events.
    pub fn search(&self, text: &str) -> u64 {
        let mut r = self.shared.results.lock().unwrap();
        let number = self.latest.fetch_add(1, Ordering::Relaxed) + 1;
        self.ask(&mut r, number, text.into(), 0);
        number
    }

    /// Ask for the results of the newest search once more, for a provider that has something else to show now. They arrive under the same
    /// number.
    pub fn search_again(&self) {
        let mut r = self.shared.results.lock().unwrap();
        if r.search > 0 {
            let (number, text, round) = (r.search, r.text.clone(), r.round + 1);
            self.ask(&mut r, number, text, round);
        }
    }

    fn ask(&self, r: &mut Results, search: u64, text: String, round: u64) {
        for b in &self.boxes {
            b.0.lock().unwrap().query = Some(Query { text: text.clone(), number: search, round, latest: self.latest.clone() });
            b.1.notify_one();
        }
        let fast = self.providers.iter().filter(|p| !p.slow()).count();
        // Asked again, what each of them said before counts until it has something new.
        let by_provider = if round > 0 { std::mem::take(&mut r.by_provider) } else { vec![vec![]; self.providers.len()] };
        *r = Results { search, text, round, waiting: fast, late: false, by_provider, closed: false };
        self.shared.searching.notify_one();
    }

    /// Enter on an item: `0` is its main action, `n` is number n - 1 of `item.more`.
    pub fn activate(self: &Arc<Self>, item: &Item, action: usize, activation: Activation) {
        let action = if action == 0 { Some(&item.action) } else { item.more.get(action - 1).map(|m| &m.1) };
        match action.cloned() {
            None => {}
            Some(Action::Run(line)) => drop(self.submit_with(&line, activation)),
            Some(Action::Fill(text)) => self.shared.send(Event::Fill(text)),
            Some(Action::Copy(text)) => {
                self.shared.send(Event::Copy(text));
                self.shared.send(Event::Hide);
            }
            Some(Action::Activate(data)) => {
                // The name of a file stays off the disk, and so do words that were only typed.
                let private = matches!(item.kind, crate::Kind::File | crate::Kind::Web);
                let (me, title) = (self.clone(), item.title.clone());
                let Some(p) = self.providers.iter().find(|p| p.id() == item.provider).cloned() else {
                    return self.failure(&title, "the part of the launcher that this row belongs to isn't there", private);
                };
                let run = move || match guard(|| p.activate(&data, &activation)) {
                    Ok(After::Hide) => me.shared.send(Event::Hide),
                    Ok(After::Stay) => {}
                    Err(e) => me.failure(&title, &e, private),
                };
                if let Err(e) = thread(run) {
                    self.failure(&item.title, &e, private);
                }
            }
        }
    }

    /// Whether a line belongs in the history. Pass it on as it was typed: with a space in front, it is meant to leave no trace.
    pub fn keeps(&self, line: &str) -> bool {
        !self.private(line) && self.providers.iter().all(|p| guard(|| Ok(p.keeps(line.trim()))).unwrap_or(true))
    }

    /// Whether a line must never reach the disk: it begins with a space, or one of its commands is private.
    fn private(&self, line: &str) -> bool {
        line.starts_with(' ') || self.any_private(line, &self.config().aliases, &mut MAX_COMMANDS.clone())
    }

    /// Whether nobody runs one of the commands of a line, by the rules of `run_text`. Such a line may be a password that was meant for another
    /// window, so it never reaches the disk. The same goes for one that can't be read to its end. `keeps` doesn't count it: until the program
    /// ends the window has it, so that a typo can be corrected.
    fn unknown(&self, text: &str, aliases: &Aliases, left: &mut usize) -> bool {
        let named = |word: &str| self.commands.lock().unwrap().by_name.contains_key(word);
        let accepted = |text: &str| self.providers.iter().any(|p| p.accepts(text));
        let word = parse::first_word(text).0;
        let whole = is_raw(text) || (!aliases.contains_key(word) && !named(word) && accepted(text));
        let commands: Vec<&str> = match parse::pipes(text) {
            _ if whole => vec![text],
            Ok(all) => all.into_iter().flatten().collect(),
            Err(_) => return true,
        };
        commands.into_iter().any(|command| {
            let (word, rest) = parse::first_word(command);
            if let Some(line) = aliases.get(word).filter(|_| !whole) {
                let mut others = aliases.clone();
                others.remove(word);
                return self.unknown(format!("{line} {rest}").trim(), &others, left);
            }
            if *left == 0 {
                return true;
            }
            *left -= 1;
            let known = (named(word) && !command.starts_with('$')) || accepted(command);
            // With a hint somebody knows what it was meant for: “weather tokyo” without the plugin for it.
            !known && !self.providers.iter().any(|p| p.hint(command).is_some())
        })
    }

    /// Goes through the commands as `run_text` does. A line that is broken, or that runs too many of them, only fails, but it would be saved too.
    fn any_private(&self, text: &str, aliases: &Aliases, left: &mut usize) -> bool {
        let commands: Vec<&str> = match parse::pipes(text) {
            _ if is_raw(text) => vec![text],
            Ok(all) => all.into_iter().flatten().collect(),
            Err(_) => text.split(['|', '&']).collect(),
        };
        commands.into_iter().any(|command| {
            if *left == 0 {
                return true;
            }
            *left -= 1;
            let (word, rest) = parse::first_word(command);
            let behind = |line: &String| {
                let mut others = aliases.clone();
                others.remove(word);
                self.any_private(&format!("{line} {rest}"), &others, left)
            };
            self.providers.iter().any(|p| guard(|| Ok(p.private(command.trim()))).unwrap_or(true)) || aliases.get(word).is_some_and(behind)
        })
    }

    /// Run a line and get the id of its log entry. None for an empty line. A space in front keeps it out of the history and off the disk, and a
    /// line with a command that nobody knows stays off the disk by itself.
    pub fn submit(self: &Arc<Self>, line: &str) -> Option<EntryId> {
        self.submit_from(line, Source::User)
    }
    /// The same with a token, so that what the line opens gets the focus.
    pub fn submit_with(self: &Arc<Self>, line: &str, activation: Activation) -> Option<EntryId> {
        self.launch(line, Source::User, activation).map(|out| out.0.id)
    }
    pub fn submit_from(self: &Arc<Self>, line: &str, source: Source) -> Option<EntryId> {
        self.launch(line, source, Activation::default()).map(|out| out.0.id)
    }

    /// The same, for those who want to wait for the end: `Running::wait`.
    pub(crate) fn launch(self: &Arc<Self>, line: &str, source: Source, activation: Activation) -> Option<Output> {
        // Cleaned first, or a sign that nobody sees would hide a private command.
        let line: String = line.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        let (private, keep, line) = (self.private(&line), self.keeps(&line), line.trim().to_string());
        if line.is_empty() {
            return None;
        }
        // Before anything is saved: what is deleted again can still be found in the files for a while.
        let unknown = guard(|| Ok(self.unknown(&line, &self.config().aliases, &mut MAX_COMMANDS.clone()))).unwrap_or(true);
        if source == Source::User && keep && !unknown {
            self.shared.store.typed(&line);
        }
        let out = self.begin(&line, source, private || unknown);
        let (me, mine) = (self.clone(), out.clone());
        let run = move || {
            let result = guard(|| me.run_line(&line, activation, &mine));
            me.finish(&mine, result);
        };
        if let Err(e) = thread(run) {
            self.finish(&out, Err(e));
        }
        Some(out)
    }

    /// Aliases, pipes and `&&` are explained in parse.rs.
    fn run_line(&self, line: &str, activation: Activation, out: &Output) -> Result<(), String> {
        let mut whole = Whole { activation, left: MAX_COMMANDS };
        self.run_text(line, None, out, &self.config().aliases, &mut whole)
    }

    /// Run all commands of a text. `aliases` are those that may still be used, so that none contains itself.
    fn run_text(&self, text: &str, mut input: Option<String>, out: &Output, aliases: &Aliases, whole: &mut Whole) -> Result<(), String> {
        let word = parse::first_word(text).0;
        let known = aliases.contains_key(word) || self.commands.lock().unwrap().by_name.contains_key(word);
        // Shell lines and sums belong to their provider as they are: a "|" in them isn't ours. The same goes for what an alias stands for.
        if is_raw(text) || (!known && self.providers.iter().any(|p| p.accepts(text))) {
            return self.run_command(text, input, out, whole);
        }
        for pipe in parse::pipes(text)? {
            for (i, command) in pipe.iter().enumerate() {
                let last = i + 1 == pipe.len();
                let scratch = if last { out.clone() } else { out.scratch() };
                let (word, rest) = parse::first_word(command);
                match aliases.get(word) {
                    Some(line) => {
                        let mut others = aliases.clone();
                        others.remove(word);
                        self.run_text(format!("{line} {rest}").trim(), input.take(), &scratch, &others, whole)?;
                    }
                    None => self.run_command(command, input.take(), &scratch, whole)?,
                }
                if out.stopped() {
                    return Ok(());
                }
                if !last {
                    input = Some(scratch.0.entry().text());
                }
            }
        }
        Ok(())
    }

    fn run_command(&self, text: &str, input: Option<String>, out: &Output, whole: &mut Whole) -> Result<(), String> {
        whole.left = whole.left.checked_sub(1).ok_or_else(|| format!("this line runs more than {MAX_COMMANDS} commands"))?;
        let (word, rest) = parse::first_word(text);
        let activation = whole.activation.clone();
        let mut call = Call { line: text.into(), rest: rest.into(), input, activation, ..Call::default() };
        let provider = self.commands.lock().unwrap().by_name.get(word).copied();
        if let Some(i) = provider.filter(|_| !text.starts_with('$')) {
            call.name = word.into();
            call.args = if is_raw(text) { vec![] } else { parse::words(rest)? };
            let p = &self.providers[i];
            return p.run(&call, &out.of(p.id()));
        }
        match self.providers.iter().find(|p| p.accepts(text)) {
            Some(p) => p.run(&call, &out.of(p.id())),
            None if word.contains(['|', '&']) => {
                Err(format!("“{word}” isn't a command or an app. “|” and “&&” need a space on both sides"))
            }
            None => {
                let (commands, config) = (self.commands(), self.config());
                let names = commands.iter().map(|c| &c.name).chain(config.aliases.keys()).map(String::as_str);
                let hint = parse::closest(word, names).map(|c| format!(". Did you mean “{c}”?")).unwrap_or_default();
                let short: String = if text.chars().count() > 80 { text.chars().take(79).chain(['…']).collect() } else { text.into() };
                let help = self.providers.iter().find_map(|p| guard(|| Ok(p.hint(text))).ok().flatten());
                Err(help.unwrap_or_else(|| format!("“{short}” isn't a command or an app{hint}")))
            }
        }
    }

    /// A new log entry to write to, for work that didn't start from a line: a timer, a plugin. Call `finish` when it is done.
    pub fn entry(&self, input: &str, source: Source) -> Output {
        self.begin(input, source, false)
    }

    /// The same, but it never reaches the disk: for what goes on with a private entry, see `Output::private`.
    pub fn private_entry(&self, input: &str, source: Source) -> Output {
        self.begin(input, source, true)
    }

    fn begin(&self, input: &str, source: Source, private: bool) -> Output {
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64;
        let id = self.shared.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        let entry = Entry { id, at: now, input: input.into(), source, state: State::Running, blocks: vec![] };
        if !private {
            self.shared.store.save(&entry);
        }
        self.shared.send(Event::Entry(Arc::new(entry.clone())));
        let running = Running::new(self.shared.clone(), entry, false, private);
        self.shared.running.lock().unwrap().insert(id, running.clone());
        Output(running, "".into())
    }

    pub fn finish(&self, out: &Output, result: Result<(), String>) {
        out.0.finish(result);
    }

    /// Something the launcher itself has to say, such as a mistake in the settings.
    pub fn notice(&self, about: &str, lines: Vec<Line>) -> EntryId {
        let out = self.entry(about, Source::Plugin { id: crate::NAME.into(), why: String::new() });
        out.block(Block::Text(lines));
        self.finish(&out, Ok(()));
        out.0.id
    }

    fn failure(&self, input: &str, error: &str, private: bool) {
        let out = self.begin(input, Source::User, private);
        self.finish(&out, Err(error.into()));
    }

    // ---------- the log ----------

    pub fn stop(&self, id: EntryId) {
        if let Some(r) = self.find(id) {
            r.stop();
        }
    }
    fn find(&self, id: EntryId) -> Option<Arc<Running>> {
        self.shared.running.lock().unwrap().get(&id).cloned()
    }
    /// Running entries in the order they started. Ctrl+C in the prompt stops the last one.
    pub fn running(&self) -> Vec<EntryId> {
        self.shared.running.lock().unwrap().keys().copied().collect()
    }
    /// Older entries for scrolling back, newest first.
    pub fn log(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry> {
        let mut all = self.shared.store.load(before, limit);
        // What is running has more to show than what was saved of it.
        for e in all.iter_mut().filter(|e| e.state == State::Running) {
            if let Some(r) = self.find(e.id) {
                *e = r.entry();
            }
        }
        all
    }
    pub fn remove(&self, id: EntryId) {
        match self.find(id) {
            Some(r) => {
                r.hide();
                r.stop();
            }
            None => {
                self.shared.store.remove(id);
                self.shared.send(Event::Removed(id));
            }
        }
    }
    /// Empty the log. What is still running stays in it.
    pub fn clear(&self) {
        self.shared.store.clear();
        self.shared.send(Event::Cleared);
        let running: Vec<_> = self.shared.running.lock().unwrap().values().cloned().collect();
        running.iter().for_each(|r| r.again());
    }
    /// Typed lines, newest first.
    pub fn history(&self, limit: usize) -> Vec<String> {
        self.shared.store.history(limit)
    }
    /// Take a line out of the history, or all of them.
    pub fn forget(&self, line: Option<&str>) {
        self.shared.store.forget(line);
    }

    // ---------- everything else ----------

    /// For a window that puts events into a queue of its own: it keeps the number of those that wait there in this counter. While there are
    /// many, here or in the channel, the output of commands is held back and put together, or it would fill the memory when the window hangs.
    pub fn unseen(&self) -> Arc<AtomicUsize> {
        self.shared.unseen.clone()
    }
    pub fn commands(&self) -> Vec<CommandInfo> {
        self.commands.lock().unwrap().all.clone()
    }
    /// The id of the provider that runs a command.
    pub(crate) fn runs(&self, command: &str) -> Option<&str> {
        let at = self.commands.lock().unwrap().by_name.get(command).copied()?;
        Some(self.providers[at].id())
    }
    pub fn config(&self) -> Arc<crate::config::Config> {
        self.shared.config.lock().unwrap().clone()
    }
    pub fn set_config(&self, config: crate::config::Config) {
        let _one = self.configuring.lock().unwrap();
        let config = Arc::new(config);
        *self.shared.config.lock().unwrap() = config.clone();
        self.providers.iter().for_each(|p| configure(&**p, &config));
        self.shared.send(Event::Config(config));
    }
    /// Read the settings again. The text says what is wrong with them; everything else applies.
    pub fn reload(&self) -> Result<(), String> {
        let reload = self.on_reload.lock().unwrap().clone().ok_or("there are no settings to read")?;
        reload()
    }
    pub fn on_reload(&self, action: impl Fn() -> Result<(), String> + Send + Sync + 'static) {
        *self.on_reload.lock().unwrap() = Some(Arc::new(action));
    }

    /// The window is about to show.
    pub fn opened(&self) {
        self.visible.store(true, Ordering::Relaxed);
        for p in &self.providers {
            let p = p.clone();
            if let Err(e) = thread(move || p.opened()) {
                crate::complain(e);
            }
        }
    }

    /// The user starts something, with Enter, a click or a key of the compositor (`Event::Reveal`). The number is for `Activation::press`.
    pub fn press(&self) -> u64 {
        self.turn.lock().unwrap().press(Instant::now())
    }
    /// The user types something else, turns to a page or hides the window. No other page may take that away now.
    pub fn typed(&self) {
        self.turn.lock().unwrap().typed();
    }
    /// Does a new page with this `Page::press` get the keyboard by itself? Only as the answer to the last press, within a second, with nothing
    /// typed since, and once for each press.
    pub fn takes(&self, press: u64) -> bool {
        self.turn.lock().unwrap().takes(press, Instant::now())
    }

    pub fn page(&self, provider: &str, page: Page) {
        self.send(Event::Page(Arc::new(Page { provider: provider.into(), ..page })));
    }
    pub fn card(&self, provider: &str, page: u64, card: Card) {
        self.send(Event::Card { provider: provider.into(), page, card });
    }
    pub fn close_page(&self, provider: &str, page: u64) {
        self.send(Event::ClosePage { provider: provider.into(), page });
    }
    pub fn page_event(&self, page: &Page, event: PageEvent) {
        self.page_event_with(page, event, Activation::default());
    }
    /// The same with the number of the press, for an event that may open another page.
    pub fn page_event_with(&self, page: &Page, event: PageEvent, activation: Activation) {
        let Some(i) = self.providers.iter().position(|p| p.id() == page.provider) else { return };
        let mut events = self.page_events[i].lock().unwrap();
        events.queue.push_back((page.id, event, activation));
        if !std::mem::replace(&mut events.busy, true) {
            let (p, queue) = (self.providers[i].clone(), self.page_events[i].clone());
            drop(events);
            let run = move || {
                loop {
                    let mut e = queue.lock().unwrap();
                    let Some((page, event, activation)) = e.queue.pop_front() else {
                        e.busy = false;
                        return;
                    };
                    drop(e);
                    let _ = guard(|| {
                        p.page_event(page, event, &activation);
                        Ok(())
                    });
                }
            };
            if let Err(e) = thread(run) {
                // The next event tries again, and takes this one along.
                self.page_events[i].lock().unwrap().busy = false;
                crate::complain(e);
            }
        }
    }
    /// The window has hidden itself.
    pub fn closed(&self) {
        self.visible.store(false, Ordering::Relaxed);
        self.typed(); // Whoever opens it again may want something else.
        for p in &self.providers {
            let p = p.clone();
            if let Err(e) = thread(move || p.closed()) {
                crate::complain(e);
            }
        }
    }
    pub fn visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }
    /// For the socket and for providers that need the window: show, hide, fill the prompt, quit.
    pub fn send(&self, event: Event) {
        self.shared.send(event);
    }

    /// The launcher is about to end, so what is stopped now wasn't stopped by the user.
    pub fn ending(&self) -> bool {
        self.ending.load(Ordering::Relaxed)
    }

    /// Something to do at the very end: remove the socket, save the log.
    pub fn at_end(&self, action: impl FnOnce() + Send + 'static) {
        self.at_end.lock().unwrap().push(Box::new(action));
    }
    /// Call this last, when the window is gone and the program is about to end. Tells providers through `ending`, stops what is still
    /// running and gives it half a second, then does what was given to `at_end` and saves the log. Providers count on this order: what
    /// still runs in `at_end` won't end by itself.
    pub fn end(&self) {
        self.ending.store(true, Ordering::Relaxed);
        let running: Vec<_> = self.shared.running.lock().unwrap().values().cloned().collect();
        running.iter().for_each(|r| r.stop());
        let until = Instant::now() + Duration::from_millis(500);
        for r in running {
            r.wait(until.saturating_duration_since(Instant::now()));
        }
        let actions = std::mem::take(&mut *self.at_end.lock().unwrap());
        actions.into_iter().for_each(|a| a());
        self.shared.store.flush();
    }
}

/// The rest of the line has its own rules for quotes and signs.
fn is_raw(text: &str) -> bool {
    text.starts_with('$') || parse::first_word(text).0 == "alias"
}

/// What the commands of one line share.
struct Whole {
    activation: Activation,
    /// How many commands may still run.
    left: usize,
}

type Aliases = BTreeMap<String, String>;

/// How many commands one line may run, so that a few aliases can't add up to millions.
const MAX_COMMANDS: usize = 100;

/// `std::thread::spawn` panics when the system has no room for another thread, and that would take the window with it.
fn thread(work: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let started = std::thread::Builder::new().spawn(work);
    started.map(drop).map_err(|e| format!("there is no room for another thread: {e}"))
}

/// A panic in one provider ends that call, not the launcher.
fn guard<T>(call: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .unwrap_or_else(|_| Err("this part of the launcher crashed. See its log for details".into()))
}

/// Without `guard` a panic here would end the thread that watches the settings, and no later change would arrive anywhere.
fn configure(provider: &dyn Provider, config: &Arc<crate::config::Config>) {
    let _ = guard(|| {
        provider.configure(config);
        Ok(())
    });
}

impl Shared {
    fn answer(&self, i: usize, slow: bool, query: &Query, mut items: Vec<Item>) {
        // Enter on a result runs a line too, so the space in front of the text counts for it as well.
        if query.text.starts_with(' ') {
            for item in &mut items {
                for action in std::iter::once(&mut item.action).chain(item.more.iter_mut().map(|m| &mut m.1)) {
                    if let Action::Run(line) = action {
                        line.insert(0, ' ');
                    }
                }
            }
        }
        let mut r = self.results.lock().unwrap();
        if (r.search, r.round) != (query.number, query.round) {
            return;
        }
        r.by_provider[i] = items;
        if !slow {
            r.waiting = r.waiting.saturating_sub(1);
        }
        // The fast ones appear together, so that the list doesn't jump. Each slow one updates it.
        if r.waiting == 0 || r.late {
            self.show(&r);
        }
    }

    /// Don't let a provider that is stuck hold back the results of the others.
    fn patience(&self) {
        let mut done = (0, 0);
        loop {
            let r = self.searching.wait_while(self.results.lock().unwrap(), |r| (r.search, r.round) == done && !r.closed).unwrap();
            if r.closed {
                return;
            }
            done = (r.search, r.round);
            drop(r);
            std::thread::sleep(PATIENCE);
            let mut r = self.results.lock().unwrap();
            if (r.search, r.round) == done && r.waiting > 0 {
                r.late = true;
                self.show(&r);
            }
        }
    }

    fn show(&self, r: &Results) {
        let mut items: Vec<Item> = r.by_provider.iter().flatten().cloned().collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.score)); // Stable: equal scores keep the order of the providers.
        // Below zero is what always belongs at the end, however much there is above it.
        let end = items.partition_point(|item| item.score >= 0);
        items.drain(end.min(200)..end);
        self.send(Event::Results { search: r.search, items, whole: r.waiting == 0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Icon, Kind, store::Memory};
    use serde_json::{Value, json};

    struct Echo;
    impl Provider for Echo {
        fn id(&self) -> &str {
            "echo"
        }
        fn search(&self, q: &Query) -> Vec<Item> {
            vec![Item {
                id: q.text.clone(),
                title: q.text.clone(),
                subtitle: String::new(),
                icon: Icon::None,
                kind: Kind::Command,
                matched: vec![],
                score: 1,
                action: Action::Run(format!("echo {}", q.text)),
                more: vec![],
                choice: Default::default(),
                provider: String::new(),
            }]
        }
        fn commands(&self) -> Vec<CommandInfo> {
            ["echo", "count", "wait", "crash", "bar"]
                .map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() })
                .into()
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            match call.name.as_str() {
                "echo" => out.text(&call.rest),
                "count" => {
                    let b = out.block(Block::Output(vec![]));
                    (0..12_000).for_each(|i| out.append(b, vec![Line::plain(&i.to_string())]));
                }
                "bar" => {
                    let b = out.block(Block::Output(vec![Line::plain("start")]));
                    (0..3000).for_each(|i| out.rewrite(b, (i > 0) as usize, vec![Line::plain(&format!("{i}%"))]));
                    out.append(b, vec![Line::plain("end")]);
                }
                "wait" => {
                    let (tx, rx) = std::sync::mpsc::channel();
                    out.on_stop(move || tx.send(()).unwrap());
                    rx.recv_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
                }
                _ => panic!("on purpose"),
            }
            Ok(())
        }
    }

    fn done(rx: &async_channel::Receiver<Event>, id: EntryId) -> (Entry, Vec<Line>) {
        let mut window: Vec<Line> = vec![];
        loop {
            match rx.recv_blocking().unwrap() {
                Event::Entry(e) if e.id == id => {
                    if let Some(Block::Output(l)) = e.blocks.first() {
                        window = l.clone();
                    }
                    if e.state != State::Running {
                        return (Entry::clone(&e), window);
                    }
                }
                Event::Lines { id: i, lines, dropped, replaced, .. } if i == id => {
                    window.truncate(window.len() - replaced);
                    window.extend(lines);
                    window.drain(..dropped);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn runs_searches_stops_and_survives() {
        let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Echo)]);
        for i in 0..50 {
            engine.search(&format!("q{i}"));
        }
        let last = engine.search("fire");
        let items = loop {
            if let Event::Results { search, items, whole: true } = rx.recv_blocking().unwrap()
                && search == last
            {
                break items;
            }
        };
        assert_eq!((items[0].title.as_str(), items[0].provider.as_str()), ("fire", "echo"));
        engine.search_again();
        assert!(matches!(rx.recv_blocking().unwrap(), Event::Results { search, items: again, .. } if search == last && again == items));

        engine.activate(&items[0], 0, Activation::default());
        assert_eq!(done(&rx, 1).0.text(), "fire");
        assert_eq!(engine.submit("  "), None);
        let (e, window) = done(&rx, engine.submit("count").unwrap());
        assert_eq!((window.len(), window[0].text().as_str(), e.text().lines().count()), (MAX_LINES, "2000", MAX_LINES));
        let (e, window) = done(&rx, engine.submit("bar").unwrap());
        assert_eq!((e.text().as_str(), window.len(), window[1].text().as_str()), ("start\n2999%\nend", 3, "2999%"));
        let id = engine.submit("wait").unwrap();
        engine.stop(id);
        assert_eq!(done(&rx, id).0.state, State::Stopped);
        for (line, part) in [("crash", "crashed"), ("nonsense x", "nonsense")] {
            let State::Failed(e) = done(&rx, engine.submit(line).unwrap()).0.state else { panic!() };
            assert!(e.contains(part), "{e}");
        }
        assert_eq!(engine.history(3), ["crash", "wait", "bar"], "what nobody knows isn't kept");
    }

    /// Commands for lines with pipes and aliases.
    #[derive(Default)]
    struct Words(Mutex<Vec<(u64, PageEvent)>>);
    impl Provider for Words {
        fn id(&self) -> &str {
            "words"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            ["say", "up", "args", "fail", "wait", "forget", "$"]
                .map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() })
                .into()
        }
        fn accepts(&self, line: &str) -> bool {
            line.starts_with('$') || line.starts_with(|c: char| c.is_ascii_digit())
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            match call.name.as_str() {
                "say" => out.text(&call.rest),
                "up" => out.text(&call.input.as_ref().ok_or("no input")?.to_uppercase()),
                "args" if call.activation.token.is_some() => out.text(&format!("token {:?}", call.activation.token)),
                "args" => out.text(&format!("{:?}", call.args)),
                "wait" => {
                    while !out.stopped() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                "forget" => out.forget(),
                "fail" => return Err("failed".into()),
                _ => out.text(&format!("<{}{}>", call.line, call.input.as_ref().map(|i| format!(" with {i}")).unwrap_or_default())),
            }
            Ok(())
        }
        fn hint(&self, line: &str) -> Option<String> {
            (line == "weather tokyo").then(|| "Type “plugin add weather” first".into())
        }
        fn page_event(&self, page: u64, event: PageEvent, _: &Activation) {
            self.0.lock().unwrap().push((page, event));
        }
    }

    #[test]
    fn lines() {
        let aliases = [
            ("gs", "$ git status"),
            ("loud", "up"),
            ("both", "say x && up"),
            ("say", "say hello"),
            ("me", "me too"),
            ("a", "b b"),
            ("b", "a a"),
            ("bomb", "bomb1 && bomb1 && bomb1"),
            ("bomb1", "bomb2 && bomb2 && bomb2"),
            ("bomb2", "bomb3 && bomb3 && bomb3"),
            ("bomb3", "bomb4 && bomb4 && bomb4"),
            ("bomb4", "args 1 && args 2 && args 3"),
        ];
        let aliases = aliases.map(|(a, b)| (a.to_string(), b.to_string())).into();
        let config = crate::config::Config { aliases, ..Default::default() };
        let (engine, rx) = Engine::new(config, Arc::new(Memory::default()), vec![Arc::new(Words::default())]);
        let run = |line: &str| {
            let e = done(&rx, engine.submit(line).unwrap()).0;
            (e.text(), e.state)
        };
        for (line, text) in [
            (r#"args "a b"  c"#, r#"["a b", "c"]"#),
            ("args 1 | up | up", r#"["1"]"#),
            ("args 1 && args 2 | up && args 3", "[\"1\"]\n[\"2\"]\n[\"3\"]"),
            ("$ ls | wc && x \"", "<$ ls | wc && x \">"),
            ("1 + 1 | 2", "<1 + 1 | 2>"),
            ("args | $ cat | wc", "<$ cat | wc with []>"),
            // An alias takes what follows it, but not what comes after a sign.
            ("gs -s | up", "<$ GIT STATUS -S>"),
            ("say you | loud", "HELLO YOU"),
            ("say z | both", "x"),
        ] {
            let (got, state) = run(line);
            if line.ends_with("both") {
                // The input goes to the first command of the alias, so the second one has none.
                assert_eq!((got.as_str(), state), ("hello x\nNo input", State::Failed("No input".into())));
            } else {
                assert_eq!((got.as_str(), state), (text, State::Done), "{line}");
            }
        }
        for (line, part) in [
            ("say a | fail | up", "Failed"),
            ("fail && say a", "Failed"),
            ("args \"a", "never closed"),
            ("args a |", "after the last"),
            ("me", "“me too”"),
            ("a 1", "“a "),
            ("args|up", "space on both sides"),
            ("bomb", "more than 100"),
            ("wether tokyo", "isn't a command"),
            ("weather tokyo", "Type “plugin add weather” first"),
        ] {
            let State::Failed(e) = run(line).1 else { panic!("{line}") };
            assert!(e.contains(part), "{line}: {e}");
        }
        let token = Activation { token: Some("t".into()), ..Activation::default() };
        assert_eq!(done(&rx, engine.submit_with("args 1 | up", token).unwrap()).0.text(), "TOKEN SOME(\"T\")");
        // The first half of a pipe can be stopped too.
        let id = engine.submit("wait | up").unwrap();
        std::thread::sleep(Duration::from_millis(5));
        engine.stop(id);
        assert_eq!(done(&rx, id).0.state, State::Stopped);
        let id = engine.submit("forget").unwrap();
        while !matches!(rx.recv_blocking().unwrap(), Event::Removed(i) if i == id) {}
        while !engine.running().is_empty() {
            std::thread::yield_now();
        }
        assert!(engine.log(None, 1)[0].id < id);
    }

    /// Enter on a row of a list in the log, and the other actions in its menu.
    #[test]
    fn rows_in_the_log_find_their_provider() {
        struct Rows(&'static str);
        impl Provider for Rows {
            fn id(&self) -> &str {
                self.0
            }
            fn commands(&self) -> Vec<CommandInfo> {
                vec![CommandInfo { name: self.0.into(), usage: String::new(), about: String::new() }]
            }
            fn accepts(&self, line: &str) -> bool {
                line == "$ two"
            }
            fn run(&self, _: &Call, out: &Output) -> Result<(), String> {
                let row = |provider: &str| Item {
                    id: String::new(),
                    title: "row".into(),
                    subtitle: String::new(),
                    icon: Icon::None,
                    kind: Kind::App,
                    matched: vec![],
                    score: 0,
                    action: Action::Activate(json!(1)),
                    more: vec![("More".into(), Action::Activate(json!(2)))],
                    choice: Default::default(),
                    provider: provider.into(),
                };
                let block = out.block(Block::List(vec![row("")]));
                out.block(Block::List(vec![row("two"), row("gone")]));
                out.set(block, Block::List(vec![row(""), row("")]));
                Ok(())
            }
            fn activate(&self, data: &Value, _: &Activation) -> Result<After, String> {
                Err(format!("{data} for {}", self.0))
            }
        }
        let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Rows("one")), Arc::new(Rows("two"))]);
        let rows = |line: &str| -> Vec<Item> {
            let blocks = done(&rx, engine.submit(line).unwrap()).0.blocks;
            blocks.into_iter().flat_map(|b| if let Block::List(items) = b { items } else { vec![] }).collect()
        };
        let of = |items: &[Item]| items.iter().map(|i| i.provider.clone()).collect::<Vec<_>>();
        let all = rows("one && two");
        assert_eq!(of(&all), ["one", "one", "two", "gone", "two", "two", "two", "gone"]);
        assert_eq!(of(&rows("$ two")), ["one", "one", "two", "gone"], "the first one that accepts it");
        for (row, action, answer) in
            [(0, 0, "1 for one"), (0, 1, "2 for one"), (2, 0, "1 for two"), (3, 0, "isn't there"), (3, 1, "isn't there")]
        {
            engine.activate(&all[row], action, Activation::default());
            let start = Instant::now();
            let said = loop {
                match rx.try_recv() {
                    Ok(Event::Entry(e)) => {
                        if let State::Failed(why) = &e.state {
                            break why.clone();
                        }
                    }
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
                assert!(start.elapsed() < Duration::from_secs(5), "Enter on row {row} did nothing");
            };
            assert!(said.contains(answer), "{row} {action}: {said}");
        }
    }

    /// Whatever way a page comes up, it brings the number of the press that it answers.
    #[test]
    fn a_page_knows_its_press() {
        #[derive(Default)]
        struct Opener(std::sync::OnceLock<std::sync::Weak<Engine>>);
        impl Opener {
            fn open(&self, press: u64) {
                self.0.get().unwrap().upgrade().unwrap().page("opener", Page { press, ..Page::default() });
            }
        }
        impl Provider for Opener {
            fn id(&self) -> &str {
                "opener"
            }
            fn start(&self, engine: std::sync::Weak<Engine>) {
                self.0.set(engine).unwrap();
            }
            fn commands(&self) -> Vec<CommandInfo> {
                vec![CommandInfo { name: "open".into(), usage: String::new(), about: String::new() }]
            }
            fn run(&self, call: &Call, _: &Output) -> Result<(), String> {
                self.open(call.activation.press);
                Ok(())
            }
            fn activate(&self, _: &Value, activation: &Activation) -> Result<After, String> {
                self.0.get().unwrap().upgrade().unwrap().submit_with("open", activation.clone());
                Ok(After::Stay)
            }
            fn page_event(&self, _: u64, _: PageEvent, activation: &Activation) {
                self.open(activation.press);
            }
        }
        let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Opener::default())]);
        let takes = || loop {
            if let Event::Page(page) = rx.recv_blocking().unwrap() {
                return engine.takes(page.press);
            }
        };
        let press = || Activation { press: engine.press(), ..Activation::default() };
        let row = Item { action: Action::Activate(Value::Null), provider: "opener".into(), ..Echo.search(&Query::new("x")).remove(0) };
        let page = Page { provider: "opener".into(), ..Page::default() };
        engine.submit_with("open", press());
        assert!(takes(), "a line");
        engine.activate(&row, 0, press());
        assert!(takes(), "a result that starts a line");
        engine.page_event_with(&page, PageEvent::Button("b".into()), press());
        assert!(takes(), "a button on a page");
        // What nobody pressed never does, not even right after a press.
        press();
        engine.submit_from("open", Source::Timer);
        assert!(!takes(), "a timer");
        engine.submit_from("open", Source::Plugin { id: "x".into(), why: String::new() });
        assert!(!takes(), "a plugin in the background");
        engine.page_event(&page, PageEvent::Tab(0));
        assert!(!takes(), "an event without a press");
        let before = press();
        engine.closed();
        engine.submit_with("open", before);
        assert!(!takes(), "the window was hidden meanwhile");
    }

    /// `Engine::end` as the tools count on it to get rid of commands that ignore being stopped.
    #[test]
    fn the_end_has_an_order() {
        let (engine, _rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Echo)]);
        let out = engine.entry("deaf", Source::User);
        let (said, order) = std::sync::mpsc::channel();
        let (me, tell) = (Arc::downgrade(&engine), said.clone());
        out.on_stop(move || tell.send(("stop", me.upgrade().unwrap().ending())).unwrap());
        let me = Arc::downgrade(&engine);
        engine.at_end(move || said.send(("at_end", !me.upgrade().unwrap().running().is_empty())).unwrap());
        let start = Instant::now();
        engine.end();
        assert_eq!(order.try_iter().collect::<Vec<_>>(), [("stop", true), ("at_end", true)]);
        assert!(start.elapsed() >= Duration::from_millis(500) && start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn page_events_stay_in_order() {
        let words = Arc::new(Words::default());
        let (engine, _rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![words.clone()]);
        let page = Page { provider: "words".into(), id: 7, ..Page::default() };
        (0..500).for_each(|i| engine.page_event(&page, PageEvent::Tab(i)));
        while words.0.lock().unwrap().len() < 500 {
            std::thread::yield_now();
        }
        assert!(words.0.lock().unwrap().iter().enumerate().all(|(i, e)| *e == (7, PageEvent::Tab(i))));
    }

    #[test]
    fn the_last_row_stays() {
        struct Many;
        impl Provider for Many {
            fn id(&self) -> &str {
                "many"
            }
            fn search(&self, q: &Query) -> Vec<Item> {
                let one = |score| Item { score, title: score.to_string(), ..Echo.search(q).remove(0) };
                [i32::MIN].into_iter().chain(0..300).map(one).collect()
            }
        }
        let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Many)]);
        engine.search("x");
        let titles = loop {
            if let Event::Results { items, .. } = rx.recv_blocking().unwrap() {
                break items.into_iter().map(|i| i.title).collect::<Vec<_>>();
            }
        };
        assert_eq!((titles.len(), titles[0].as_str(), titles[199].as_str(), titles[200].as_str()), (201, "299", "100", "-2147483648"));
    }

    #[test]
    fn lines_that_leave_no_trace() {
        struct Off;
        impl Provider for Off {
            fn id(&self) -> &str {
                "off"
            }
            fn keeps(&self, line: &str) -> bool {
                line != "echo off"
            }
        }
        let store = Arc::new(Memory::default());
        let (engine, rx) = Engine::new(Default::default(), store.clone(), vec![Arc::new(Echo), Arc::new(Off)]);
        for line in ["echo one", " echo two", "echo off", " wait"] {
            let id = engine.submit(line).unwrap();
            if line == " wait" {
                engine.stop(id);
            }
            assert_eq!(done(&rx, id).0.input, line.trim(), "the window shows all of them");
        }
        assert_eq!(engine.history(9), ["echo one"]);
        let saved: Vec<String> = store.load(None, 9).into_iter().map(|e| e.input).collect();
        assert_eq!(saved, ["echo off", "echo one"]);
        // Enter on a result is the same as typing its line.
        engine.search(" x");
        let items = loop {
            if let Event::Results { items, .. } = rx.recv_blocking().unwrap() {
                break items;
            }
        };
        assert_eq!(items[0].action, Action::Run(" echo  x".into()));
    }

    /// Lines that look for something private, and errors about a file. Reads everything that is on the disk afterwards.
    #[test]
    fn what_never_reaches_the_disk() {
        struct Secret;
        impl Provider for Secret {
            fn id(&self) -> &str {
                "secret"
            }
            fn commands(&self) -> Vec<CommandInfo> {
                ["look", "alias"].map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() }).into()
            }
            fn accepts(&self, line: &str) -> bool {
                line.starts_with('$')
            }
            fn private(&self, command: &str) -> bool {
                command.starts_with("look")
            }
            fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
                out.text(&call.rest);
                Ok(())
            }
        }
        let dir = crate::testing::Folder::new();
        let (store, problem) = crate::Database::open(&dir.0);
        assert_eq!(problem, None);
        let aliases = [("l", "look"), ("ll", "echo 1 && l"), ("loop", "loop2 && loop2"), ("loop2", "echo 2")]
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .into();
        let config = crate::config::Config { aliases, ..Default::default() };
        let (engine, rx) = Engine::new(config, Arc::new(store), vec![Arc::new(Echo), Arc::new(Secret)]);
        for line in [
            "look xyzzy", "l xyzzy", "ll xyzzy", "echo xyzzy && look 1", "echo 1 && look xyzzy", "look xyzzy | echo", "look \"xyzzy",
            "echo 1 && && l xyzzy", " echo xyzzy", "lo\u{1}ok xyzzy", "\u{1} echo xyzzy",
        ] {
            let clean = line.replace('\u{1}', "");
            assert!(!engine.keeps(&clean), "{line}");
            for source in [Source::User, Source::Timer] {
                assert_eq!(done(&rx, engine.submit_from(line, source).unwrap()).0.input, clean.trim(), "the window shows it");
            }
        }
        // In another place the word means nothing. A shell and an alias take the whole line as it is.
        for line in ["echo look plugh", "echo \"1 && look plugh\"", "loop plugh", "$ echo && look plugh", "alias x = echo && look plugh"] {
            assert!(engine.keeps(line), "{line}");
            done(&rx, engine.submit(line).unwrap());
        }
        for kind in [Kind::File, Kind::Web] {
            let row = Item {
                kind,
                action: Action::Activate(Value::Null),
                provider: "secret".into(),
                ..Echo.search(&Query::new("xyzzy.pdf")).remove(0)
            };
            engine.activate(&row, 0, Activation::default());
            let failed = loop {
                if let Event::Entry(e) = rx.recv_blocking().unwrap()
                    && e.input == "xyzzy.pdf"
                    && e.state != State::Running
                {
                    break e;
                }
            };
            assert!(matches!(&failed.state, State::Failed(why) if why.contains("can't be opened")));
        }
        // What a provider starts later for such a line.
        let out = engine.launch(" echo", Source::User, Activation::default()).unwrap();
        assert!(out.private() && out.scratch().private() && !engine.entry("a", Source::Timer).private());
        engine.finish(&engine.private_entry("xyzzy", Source::Timer), Ok(()));
        engine.shared.store.flush();
        assert_eq!(engine.history(20).len(), 5);
        let files: Vec<Vec<u8>> = std::fs::read_dir(&dir.0).unwrap().map(|f| std::fs::read(f.unwrap().path()).unwrap()).collect();
        let on_disk = |word: &str| files.iter().any(|f| f.windows(word.len()).any(|w| w == word.as_bytes()));
        assert!(on_disk("plugh") && !on_disk("xyzzy"));
    }

    /// Perhaps a password that was meant for another window. The store notes all that it ever gets, because what is deleted later can stay in
    /// its files.
    #[test]
    fn lines_that_nobody_knows() {
        #[derive(Default)]
        struct Spy(Memory, Mutex<String>);
        impl Store for Spy {
            fn save(&self, entry: &Entry) {
                *self.1.lock().unwrap() += &format!("{entry:?}\n");
                self.0.save(entry);
            }
            fn typed(&self, line: &str) {
                *self.1.lock().unwrap() += &format!("typed {line}\n");
                self.0.typed(line);
            }
            fn load(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry> {
                self.0.load(before, limit)
            }
            fn history(&self, limit: usize) -> Vec<String> {
                self.0.history(limit)
            }
            fn remove(&self, id: EntryId) {
                self.0.remove(id);
            }
            fn clear(&self) {
                self.0.clear();
            }
            fn forget(&self, line: Option<&str>) {
                self.0.forget(line);
            }
        }
        /// Its hint and what it accepts may break.
        struct Broken;
        impl Provider for Broken {
            fn id(&self) -> &str {
                "broken"
            }
            fn hint(&self, line: &str) -> Option<String> {
                assert!(!line.contains("broken"));
                None
            }
        }
        let aliases = [
            ("two", "say 1 && up"),
            ("typo", "sya"),
            ("deep", "say 1 && typo"),
            ("long", "two && two && two && two && two"),
            ("longer", "long && long && long && long && long"),
            ("longest", "longer && longer && longer"),
            ("me", "me"),
            ("say", "say hello"),
        ];
        let aliases = aliases.map(|(a, b)| (a.to_string(), b.to_string())).into();
        let store = Arc::new(Spy::default());
        let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(Words::default()), Arc::new(Broken)];
        let (engine, rx) = Engine::new(crate::config::Config { aliases, ..Default::default() }, store.clone(), providers);
        for line in [
            "xyzzy", "xyzzy one two", "Say xyzzy", "say 1 && xyzzy", "xyzzy && say 1", "say 1 | xyzzy | up", "say 1 && fail && xyzzy",
            "typo xyzzy", "deep xyzzy", "say|xyzzy", "xyzzy&&say", "say \"xyzzy", "say xyzzy |", "say xyzzy && && say 1", "| xyzzy",
            "me xyzzy", "xyzzy $ ls", "xyzzy\n", "say 1 && weather tokyo && xyzzy", "broken xyzzy",
        ] {
            assert!(engine.keeps(line), "{line}: the arrow key brings it back");
            for source in [Source::User, Source::Timer] {
                let e = done(&rx, engine.submit_from(line, source).unwrap()).0;
                assert!(e.input == line.trim() && matches!(e.state, State::Failed(_)), "the window shows it: {e:?}");
            }
        }
        // Nobody can say what is in this one: it runs too many commands. So the arrow key leaves it out too.
        assert!(!engine.keeps("longest xyzzy"));
        done(&rx, engine.submit("longest xyzzy").unwrap());
        assert_eq!((store.1.lock().unwrap().as_str(), engine.history(9).len(), engine.log(None, 9).len()), ("", 0, 0));
        // These have somebody who runs them, or who knows what to do about them.
        let known = [
            "say 1", "two 1", "say a | up", "say \"xyzzy && sya\"", "$ xyzzy | sya", "say 1 && $ xyzzy && sya", "$xyzzy", "2 && xyzzy",
            "weather tokyo", "say 1 && weather tokyo", "long 1", "fail xyzzy",
        ];
        for line in known {
            done(&rx, engine.submit(line).unwrap());
        }
        let saved: Vec<String> = engine.log(None, 99).into_iter().rev().map(|e| e.input).collect();
        assert_eq!(saved, known);
        assert_eq!(engine.history(99).into_iter().rev().collect::<Vec<_>>(), known);
    }

    #[test]
    fn asked_again_at_once() {
        /// Takes its time when it is asked again.
        struct Again;
        impl Provider for Again {
            fn id(&self) -> &str {
                "again"
            }
            fn search(&self, q: &Query) -> Vec<Item> {
                if q.round > 0 {
                    std::thread::sleep(PATIENCE * 3);
                }
                Echo.search(&Query::new(&q.round.to_string()))
            }
        }
        let (engine, rx) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Again)]);
        let next = || match rx.recv_blocking().unwrap() {
            Event::Results { items, whole, .. } => (items.iter().map(|i| i.title.clone()).collect::<Vec<_>>(), whole),
            other => panic!("{other:?}"),
        };
        engine.search("x");
        while next() != (vec!["0".into()], true) {}
        std::thread::sleep(PATIENCE / 2);
        engine.search_again();
        let start = Instant::now();
        // The timer of the first round goes off now. It must not show anything, and what was there stays until there is something new.
        assert_eq!((next(), start.elapsed() >= PATIENCE), ((vec!["0".into()], false), true));
        assert_eq!(next(), (vec!["1".into()], true));
    }

    #[test]
    fn a_stuck_provider_holds_nothing_back() {
        struct Stuck(Mutex<std::sync::mpsc::Receiver<()>>);
        impl Provider for Stuck {
            fn id(&self) -> &str {
                "stuck"
            }
            fn search(&self, _: &Query) -> Vec<Item> {
                let _ = self.0.lock().unwrap().recv_timeout(Duration::from_secs(10));
                vec![]
            }
        }
        let (go, wait) = std::sync::mpsc::channel();
        let (engine, rx) =
            Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Stuck(Mutex::new(wait))), Arc::new(Echo)]);
        for text in ["a", "b"] {
            let (number, before) = (engine.search(text), Instant::now());
            let title = loop {
                let Event::Results { search, items, whole } = rx.recv_blocking().unwrap() else { panic!() };
                assert_eq!((search, whole), (number, false));
                // On a busy machine the other one may be late too.
                if let Some(first) = items.first() {
                    break first.title.clone();
                }
            };
            assert_eq!(title, text);
            assert!(before.elapsed() < Duration::from_secs(2));
        }
        go.send(()).unwrap();
        drop(go);
        assert!(matches!(rx.recv_blocking().unwrap(), Event::Results { search: 2, whole: true, .. }));
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(Line::plain("a\x1b[31m\tb\u{202e}c\r\n").text(), "a[31m    bc");
        let same = [
            "Firefox", "Firefox\u{200b}", "Fire\u{ad}fox", "\u{200f}Firefox", "Fire\u{2028}fox", "\u{3164}Firefox", "Firefox\u{e0041}",
            "\u{2067}Firefox", "Fire\u{200d}fox", "Fire\u{200c}fox", "Firefox\u{fe0f}", "Fire\u{34f}fox", "\u{feff}Firefox",
            "Firefox\u{200d}\u{200d}",
        ];
        assert!(same.iter().all(|s| Line::plain(s).text() == "Firefox"));
        // Persian, Hindi, a family, a flag, the flag of Wales, a heart, a key, Arabic with a mark, Korean, Chinese.
        for whole in [
            "می\u{200c}خواهم", "क्\u{200d}ष", "👨\u{200d}👩\u{200d}👧", "🏳\u{fe0f}\u{200d}🌈",
            "🏴\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}", "❤\u{fe0f}", "1\u{fe0f}\u{20e3}", "مُحَمَّد", "한국어", "火狐 é",
        ] {
            assert_eq!(Line::plain(whole).text(), whole);
        }
        assert_eq!(Line::plain("👨\u{200d}\u{200d}👩\u{200c}👧 می\u{200c}").text(), "👨\u{200d}👩👧 می", "one joiner is enough");
    }
}
