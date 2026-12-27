//! Connects the window, the providers and the log. The window calls these functions and listens to `Event`s.
//!
//! Most of them return at once. These don't, so an open window calls them on another thread: `log` and `history` wait for the disk,
//! `submit` and `activate` ask the providers first, and `end` waits for the commands that still run.
//!
//! What happens to a typed line, from `submit` to its last command, is in `engine/lines.rs`.
mod aside;
mod lines;
mod results;

use crate::config::ALWAYS_ON;
use crate::entry::{Block, Entry, EntryId, Line, Source, State};
use crate::page::{Card, Page, PageEvent};
use crate::provider::{Activation, After, CommandInfo, Output, Provider, Query};
use crate::saved::undo::Keep;
use crate::store::Store;
use crate::turn::Turn;
use crate::{Action, Item};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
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
    /// `Copy` for a code or a password: marked as a secret for clipboard managers, never in our own history, and gone after 30 seconds if it is still
    /// there. The window hands it to `launcher_assembly::outside`.
    CopySecret(crate::Secret),
    /// The window answers with the names of all fonts that it can draw. Whoever asks waits only for a moment: there may be no window.
    Fonts(std::sync::mpsc::SyncSender<Vec<String>>),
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
    /// Show only these entries of the log, or all of them again. Comes from `log only plugins` and `log all`.
    Filter(Option<Arc<crate::find::Filter>>),
    /// All lines that stay until they are taken back, in their order. While the settings show a line only on the page `status`, a new text of it
    /// doesn't come here, or a plugin that counts seconds would keep the window busy for nothing.
    Status(Arc<Vec<Status>>),
    /// A desktop notification, and an http(s) address for the browser. The window hands both to `launcher_assembly::outside`.
    /// `buttons` are what is written on each, and the line that it runs: ("In 10 minutes", "remind 10m tea").
    Notify { title: String, text: String, buttons: Vec<(String, String)> },
    Open { url: String, activation: Activation },
    Quit,
}

/// A line that stays until it is taken back: what a plugin says with `status`, or a trouble of the launcher.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub provider: String,
    /// Whose it is, among those of the provider: the id of a plugin.
    pub id: String,
    pub line: Line,
    /// What Enter or a click does.
    pub action: Option<Action>,
    /// Something of the launcher itself has failed or waits for the user, see `Engine::trouble`. Never a plugin's.
    pub trouble: bool,
    /// Of a trouble: another number each time that it comes, so that one with the same words as the last one is still another. The window may never
    /// see the moment in between.
    pub nth: u64,
}

/// Where the user has changed a setting.
#[derive(Clone, Copy)]
pub enum By<'a> {
    /// With a command, and this is what it writes to.
    Command(&'a Output),
    /// On a page of the launcher, never on one of a plugin: nobody checks this.
    Page,
}

pub struct Engine {
    providers: Vec<Arc<dyn Provider>>,
    visible: AtomicBool,
    /// How many providers are still busy with `closed`.
    closing: Arc<AtomicUsize>,
    boxes: Vec<Arc<Mailbox>>,
    latest: Arc<AtomicU64>,
    pub(crate) shared: Arc<Shared>,
    ending: AtomicBool,
    /// Held while the providers are told about new settings or asked for their commands, so that the newest answer wins.
    configuring: Mutex<()>,
    refreshing: Mutex<()>,
    page_events: Vec<Arc<Mutex<PageEvents>>>,
    turn: Mutex<Turn>,
    on_reload: Mutex<Option<Arc<Reload>>>,
    on_setting: Mutex<Option<Arc<Setting>>>,
    on_restored: Mutex<Option<Arc<Restored>>>,
    on_forgotten: Mutex<Option<Arc<Forgotten>>>,
    at_end: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    status: Mutex<Vec<Status>>,
    /// How many troubles there have been.
    troubles: AtomicU64,
    on_lines: Mutex<Option<Arc<Lines>>>,
    values: Mutex<BTreeMap<String, f32>>,
    around: Mutex<crate::theme::Around>,
}

type Reload = dyn Fn() -> Result<(), String> + Send + Sync;
type Setting = dyn Fn(&str, serde_json::Value) -> Result<(), String> + Send + Sync;
type Restored = dyn Fn() + Send + Sync;
type Lines = dyn Fn() + Send + Sync;
type Forgotten = dyn Fn(&str, &str) + Send + Sync;

/// All commands, and who runs them. (`crate::Commands` is a provider: the launcher's own ones.)
#[derive(Default)]
struct CommandTable {
    all: Vec<CommandInfo>,
    /// Which provider runs it.
    by_name: HashMap<String, usize>,
}

pub(crate) struct Shared {
    pub events: async_channel::Sender<Event>,
    commands: Mutex<CommandTable>,
    /// `Provider::finds` and whether it is the plugins, for each provider.
    finds: Vec<(&'static [&'static str], bool)>,
    /// See `Engine::unseen`.
    pub unseen: Arc<AtomicUsize>,
    pub store: Arc<dyn Store>,
    config: Mutex<Arc<crate::config::Config>>,
    results: Mutex<Results>,
    /// A search has started, or the engine is gone.
    searching: Condvar,
    /// Never lock an entry while holding this.
    pub running: Mutex<BTreeMap<EntryId, Arc<Running>>>,
    /// Those of the last entries that failed which are kept off the disk, see `Engine::failed_privately`.
    pub private: Mutex<BTreeSet<EntryId>>,
    pub last_id: AtomicI64,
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
            commands: Mutex::default(),
            finds: providers.iter().map(|p| (p.finds(), p.id() == crate::PLUGINS)).collect(),
            unseen: Arc::default(),
            store,
            config: Mutex::new(Arc::new(config)),
            results: Mutex::default(),
            searching: Condvar::new(),
            running: Mutex::default(),
            private: Mutex::default(),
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
            visible: AtomicBool::new(false),
            closing: Arc::default(),
            boxes,
            latest: Arc::default(),
            shared,
            ending: AtomicBool::new(false),
            configuring: Mutex::default(),
            refreshing: Mutex::default(),
            page_events: providers.iter().map(|_| Arc::default()).collect(),
            turn: Mutex::default(),
            on_reload: Mutex::default(),
            on_setting: Mutex::default(),
            on_restored: Mutex::default(),
            on_forgotten: Mutex::default(),
            at_end: Mutex::default(),
            status: Mutex::default(),
            troubles: AtomicU64::default(),
            on_lines: Mutex::default(),
            values: Mutex::default(),
            around: Mutex::default(),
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
        let mut commands = CommandTable::default();
        // By name, whoever has it: no plugin can take the name of a command that was switched off.
        let config = self.config();
        let off = |name: &str| !ALWAYS_ON.contains(&name) && config.commands_off.iter().any(|n| n == name);
        for (i, p) in self.providers.iter().enumerate() {
            for c in guard(|| Ok(p.commands())).unwrap_or_default() {
                if !commands.by_name.contains_key(&c.name) && !off(&c.name) {
                    commands.by_name.insert(c.name.clone(), i);
                    commands.all.push(c);
                }
            }
        }
        *self.shared.commands.lock().unwrap() = commands;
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
        // What is typed to search the log is nobody else's business: a plugin could write it to the disk.
        let only = crate::find::is_search(&text).then_some(crate::find::ID);
        let shown = self.shared.shown(&text);
        let asked: Vec<usize> =
            (0..self.providers.len()).filter(|&i| shown.asks(i) && only.is_none_or(|id| self.providers[i].id() == id)).collect();
        for &i in &asked {
            let b = &self.boxes[i];
            b.0.lock().unwrap().query = Some(Query { text: text.clone(), number: search, round, latest: self.latest.clone() });
            b.1.notify_one();
        }
        let fast = asked.iter().filter(|&&i| !self.providers[i].slow()).count();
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
    /// Whether this entry has failed and never reaches the disk: a private line, or one with a command that nobody knows, which may be a password.
    /// Whoever tells of a failure outside the log mustn't repeat what was typed then.
    pub fn failed_privately(&self, id: EntryId) -> bool {
        self.shared.private.lock().unwrap().contains(&id)
    }

    /// An entry that is complete from the start, such as a notification. With `instead` it takes the place of that one, which must be complete too.
    /// A private one never reaches the disk.
    pub fn post(&self, instead: Option<EntryId>, input: &str, source: Source, blocks: Vec<Block>, private: bool) -> EntryId {
        let at = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64;
        let id = instead.unwrap_or_else(|| self.shared.last_id.fetch_add(1, Ordering::Relaxed) + 1);
        let entry = Entry { id, at, input: input.into(), source, state: State::Done, blocks };
        match private {
            true => self.shared.store.hold(&entry),
            false => self.shared.store.save(&entry),
        }
        self.shared.send(Event::Entry(Arc::new(entry)));
        id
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
        if let Some(r) = self.find_running(id) {
            r.stop();
        }
    }
    fn find_running(&self, id: EntryId) -> Option<Arc<Running>> {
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
            if let Some(r) = self.find_running(e.id) {
                *e = r.entry();
            }
        }
        all
    }
    pub fn remove(&self, id: EntryId) {
        match self.find_running(id) {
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
        self.forgotten(crate::saved::ID, crate::saved::log::KEPT_ENTRIES);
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
        self.forgotten(crate::saved::ID, crate::saved::log::KEPT_LINES);
    }

    // ---------- everything else ----------

    /// Other entries may come back into the log while this launcher runs, with numbers that it can't know. No new one gets one of those.
    pub fn skip_numbers(&self) {
        self.shared.last_id.fetch_add(1 << 32, Ordering::Relaxed);
    }

    /// For a window that puts events into a queue of its own: it keeps the number of those that wait there in this counter. While there are
    /// many, here or in the channel, the output of commands is held back and put together, or it would fill the memory when the window hangs.
    pub fn unseen(&self) -> Arc<AtomicUsize> {
        self.shared.unseen.clone()
    }
    pub fn commands(&self) -> Vec<CommandInfo> {
        self.shared.commands.lock().unwrap().all.clone()
    }
    /// The id of the provider that runs a command.
    pub fn runs(&self, command: &str) -> Option<&str> {
        let at = self.shared.commands.lock().unwrap().by_name.get(command).copied()?;
        Some(self.providers[at].id())
    }
    pub fn config(&self) -> Arc<crate::config::Config> {
        self.shared.config.lock().unwrap().clone()
    }
    pub fn set_config(&self, config: crate::config::Config) {
        let _one = self.configuring.lock().unwrap();
        let config = Arc::new(config);
        let old = std::mem::replace(&mut *self.shared.config.lock().unwrap(), config.clone());
        self.providers.iter().for_each(|p| configure(&**p, &config));
        if (&old.commands_off, &old.searches) != (&config.commands_off, &config.searches) {
            self.refresh_commands();
        }
        self.shared.send(Event::Config(config.clone()));
        let results = |c: &crate::config::Config| (c.window.apps, c.window.hints, c.window.hide.clone(), c.window.order.clone());
        if results(&old) != results(&config) {
            self.search_again();
        }
        if (old.window.lines, &old.window.lines_off) != (config.window.lines, &config.window.lines_off) {
            let all = self.status.lock().unwrap();
            if !all.is_empty() {
                self.send(Event::Status(Arc::new(all.clone())));
            }
            drop(all);
            self.lines_changed();
        }
    }
    /// Read the settings again. The text says what is wrong with them; everything else applies.
    pub fn reload(&self) -> Result<(), String> {
        let reload = self.on_reload.lock().unwrap().clone().ok_or("there are no settings to read")?;
        reload()
    }
    /// Change a setting as `config` does. `key` as in config.toml: "clipboard", "backup.folder". `value` is what the file would have: true, 5, "text",
    /// ["a", "b"]. `Value::Null` takes the change back. It is saved and applied when this returns, and the error is a sentence for the user. Never call it
    /// in `configure`.
    ///
    /// Only the user changes settings: it is refused when a plugin or a timer runs the line. The plugin host never calls this for a plugin.
    pub fn set_setting(&self, key: &str, value: impl Into<serde_json::Value>, by: By) -> Result<(), String> {
        if let By::Command(out) = by {
            only_the_user(out)?;
        }
        let set = self.on_setting.lock().unwrap().clone().ok_or("there are no settings to change")?;
        set(key, value.into())
    }
    pub(crate) fn on_setting(&self, action: impl Fn(&str, serde_json::Value) -> Result<(), String> + Send + Sync + 'static) {
        *self.on_setting.lock().unwrap() = Some(Arc::new(action));
    }
    /// After something of a backup came back, whichever part of the launcher it belongs to.
    pub(crate) fn on_restored(&self, action: impl Fn() + Send + Sync + 'static) {
        *self.on_restored.lock().unwrap() = Some(Arc::new(action));
    }
    pub fn on_reload(&self, action: impl Fn() -> Result<(), String> + Send + Sync + 'static) {
        *self.on_reload.lock().unwrap() = Some(Arc::new(action));
    }

    /// What a theme can follow, as it is now.
    pub fn around(&self) -> crate::theme::Around {
        self.around.lock().unwrap().clone()
    }
    /// It is different now: the desktop wants light programs, or the wallpaper has other colours. Reads the settings again if that is so. Not from
    /// `Provider::configure`, which is told about new settings while others wait, and not on the window's thread.
    pub fn surround(&self, change: impl FnOnce(&mut crate::theme::Around)) {
        let mut around = self.around.lock().unwrap();
        let before = around.clone();
        change(&mut around);
        let other = *around != before;
        drop(around);
        if other {
            // What is wrong with the settings was said when they were read first.
            let _ = self.reload();
        }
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

    /// Show this line, or change it. None takes it away. The settings say where the lines are.
    pub fn status(&self, provider: &str, id: &str, line: Option<(Line, Option<Action>)>) {
        self.line(provider, id, line, false);
    }

    /// A part of the launcher itself, `id`, has failed or can't go on without the user: "The backup of today failed". None: that is over, and whoever
    /// said it has to say this too. The window shows it even when the settings leave out the log, where it is told as well. Not for news, not for what
    /// the user sees anyway, and never with a text of a plugin.
    pub fn trouble(&self, id: &str, line: Option<Line>) {
        self.line(crate::NAME, id, line.map(|line| (line, None)), true);
    }

    fn line(&self, provider: &str, id: &str, line: Option<(Line, Option<Action>)>, trouble: bool) {
        let mut all = self.status.lock().unwrap();
        // Only now: whoever changes the settings sends all lines after that, and waits for the lock.
        let config = self.config();
        let seen = trouble || (config.window.lines != crate::config::Lines::Page && !config.window.lines_off.iter().any(|off| off == id));
        let at = all.iter().position(|s| s.provider == provider && s.id == id);
        let new = at.is_none() || line.is_none();
        match (at, line) {
            (None, None) => return,
            (Some(at), None) => drop(all.remove(at)),
            (at, Some((line, action))) => {
                let nth = match at {
                    Some(at) => all[at].nth,
                    None if trouble => self.troubles.fetch_add(1, Ordering::Relaxed) + 1,
                    None => 0,
                };
                let new = Status { provider: provider.into(), id: id.into(), line, action, trouble, nth };
                match at {
                    Some(at) if all[at] == new => return,
                    Some(at) => all[at] = new,
                    None => all.push(new),
                }
            }
        }
        if new || seen {
            self.send(Event::Status(Arc::new(all.clone())));
        }
        drop(all);
        self.lines_changed();
    }
    /// All of them as they are now.
    pub(crate) fn lines(&self) -> Vec<Status> {
        self.status.lock().unwrap().clone()
    }
    pub(crate) fn on_lines(&self, action: impl Fn() + Send + Sync + 'static) {
        *self.on_lines.lock().unwrap() = Some(Arc::new(action));
    }
    fn lines_changed(&self) {
        let hears = self.on_lines.lock().unwrap().clone();
        if let Some(action) = hears {
            action();
        }
    }

    /// Ask the other parts for something that only one of them has, see `Provider::answer`.
    pub fn request(&self, what: &str, data: &serde_json::Value) -> Result<serde_json::Value, String> {
        let one = |p: &Arc<dyn Provider>| guard(|| Ok(p.answer(what, data))).unwrap_or_else(|why| Some(Err(why)));
        self.providers.iter().find_map(one).unwrap_or_else(|| Err(format!("nobody here has {what}")))
    }

    /// Give a number away under this name, or take it back. All providers hear of it.
    pub fn give(&self, name: &str, value: Option<f32>) {
        let mut all = self.values.lock().unwrap();
        let before = match value {
            Some(value) => all.insert(name.into(), value),
            None => all.remove(name),
        };
        if before != value {
            // Still locked, so that nobody hears of an older state last.
            for p in &self.providers {
                let _ = guard(|| {
                    p.values(&all);
                    Ok(())
                });
            }
        }
    }

    /// What all providers have between these two times, the earliest first. It may take a moment, so not on the window's thread.
    pub fn due(&self, from: i64, to: i64) -> Vec<crate::Due> {
        let of = |p: &Arc<dyn Provider>| {
            let all = guard(|| Ok(p.due(from, to))).unwrap_or_default().into_iter();
            all.map(|due| crate::Due { provider: p.id().into(), ..due }).collect::<Vec<_>>()
        };
        let mut all: Vec<_> = self.providers.iter().flat_map(of).collect();
        all.sort_by(|a, b| (a.from, !a.whole_day, a.kind, &a.title).cmp(&(b.from, !b.whole_day, b.kind, &b.title)));
        all
    }

    /// Everybody's part of a backup. `folder` makes an empty folder for a provider, by its id.
    pub fn save(&self, folder: impl Fn(&str) -> Result<PathBuf, String>) -> Vec<(String, Result<Option<String>, String>)> {
        let one = |p: &Arc<dyn Provider>| (p.id().to_string(), folder(p.id()).and_then(|f| guard(|| p.save(&f))));
        self.providers.iter().map(one).collect()
    }
    pub fn has(&self, provider: &str) -> bool {
        self.providers.iter().any(|p| p.id() == provider)
    }
    /// What one provider would find in its part of a backup. Changes nothing.
    pub fn look(&self, provider: &str, folder: &Path) -> Result<Vec<crate::Found>, String> {
        let provider = self.providers.iter().find(|p| p.id() == provider).ok_or("nobody here knows this part")?;
        guard(|| provider.look(folder))
    }
    /// The way back, for those that `part` has something of: the folder, the ids of the pieces that the user wants, and where to write down how it was.
    pub fn restore(&self, part: impl Fn(&str) -> Option<(PathBuf, Vec<String>, Keep)>) -> Vec<(String, Result<Option<String>, String>)> {
        let one = |p: &Arc<dyn Provider>| part(p.id()).map(|(from, ids, keep)| (p.id().into(), guard(|| p.restore(&from, &ids, &keep))));
        self.restored(self.providers.iter().filter_map(one).collect(), |_| true)
    }
    /// The way back from that, for those that `part` has something of, the last one first: what it has kept, and where to write down how it is now.
    pub fn undo(&self, part: impl Fn(&str) -> Option<(PathBuf, Keep)>) -> Vec<(String, Result<Option<String>, String>)> {
        let one = |p: &Arc<dyn Provider>| part(p.id()).map(|(from, keep)| (p.id().into(), guard(|| p.undo(&from, &keep))));
        self.restored(self.providers.iter().rev().filter_map(one).collect(), Option::is_some)
    }
    fn restored(
        &self,
        done: Vec<(String, Result<Option<String>, String>)>,
        different: impl Fn(&Option<String>) -> bool,
    ) -> Vec<(String, Result<Option<String>, String>)> {
        let hears = self.on_restored.lock().unwrap().clone();
        if let Some(action) = hears.filter(|_| done.iter().any(|(_, result)| result.as_ref().is_ok_and(&different))) {
            action();
        }
        done
    }
    /// The user has deleted something for good. What `Provider::restore` has kept of it goes too: `what` in the folder of this provider.
    pub fn forgotten(&self, provider: &str, what: &str) {
        let hears = self.on_forgotten.lock().unwrap().clone();
        if let Some(action) = hears {
            action(provider, what);
        }
    }
    pub fn on_forgotten(&self, action: impl Fn(&str, &str) + Send + Sync + 'static) {
        *self.on_forgotten.lock().unwrap() = Some(Arc::new(action));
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
        // One more until all have been started, and before it counts as hidden: whoever sees that it is hidden sees that they are busy, too.
        let _all = Busy::one(&self.closing);
        self.visible.store(false, Ordering::SeqCst);
        self.typed(); // Whoever opens it again may want something else.
        for p in &self.providers {
            let (p, busy) = (p.clone(), Busy::one(&self.closing));
            let closed = move || {
                p.closed();
                drop(busy);
            };
            if let Err(e) = thread(closed) {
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

/// For commands that change settings.
pub(crate) fn only_the_user(out: &Output) -> Result<(), String> {
    match out.source() {
        Source::User if &*out.1 != crate::PLUGINS => Ok(()),
        _ => Err("only you can change settings, not a plugin or a timer".into()),
    }
}

/// `std::thread::spawn` panics when the system has no room for another thread, and that would take the window with it.
/// Counts as one while it lives, also when the thread it belongs to panics or never starts.
struct Busy(Arc<AtomicUsize>);
impl Busy {
    fn one(count: &Arc<AtomicUsize>) -> Busy {
        count.fetch_add(1, Ordering::SeqCst);
        Busy(count.clone())
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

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
        let mut items = self.shown(&r.text).arrange(&r.by_provider);
        // Below zero is what always belongs at the end, however much there is above it.
        let end = items.partition_point(|item| item.score >= 0);
        items.drain(end.min(200)..end);
        self.send(Event::Results { search: r.search, items, whole: r.waiting == 0 });
    }
}

#[cfg(test)]
mod tests;
