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
mod tests;
