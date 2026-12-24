//! Connects the window, the providers and the log. The window calls these functions and listens to `Event`s; nothing here blocks it.
use crate::entry::{Block, Entry, EntryId, Line, Source, State, Tone};
use crate::page::{Card, Page, PageEvent};
use crate::provider::{Activation, After, Call, CommandInfo, Output, Provider, Query};
use crate::store::Store;
use crate::{Action, Item};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The longest a Text or Output block may get. Older lines go first.
pub const MAX_LINES: usize = 10_000;
/// Output reaches the window at most this often.
const BATCH: Duration = Duration::from_millis(16);

#[derive(Clone, Debug)]
pub enum Event {
    /// Results for search number `search`, best first. May come more than once for one search, when slow providers answer.
    /// Ignore numbers older than the newest one `Engine::search` returned.
    Results { search: u64, items: Vec<Item> },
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
    Config(Arc<crate::config::Config>),
    /// Open this page, or replace the one with the same provider and id.
    Page(Arc<Page>),
    /// Replace one card of an open page, so that focus and scrolling stay.
    Card { provider: String, page: u64, card: Card },
    ClosePage { provider: String, page: u64 },
    /// A desktop notification, and an http(s) address for the browser. The window hands both to `launcher_app::outside`.
    Notify { title: String, text: String },
    Open(String),
    Quit,
}

pub struct Engine {
    providers: Vec<Arc<dyn Provider>>,
    commands: Mutex<HashMap<String, usize>>,
    visible: AtomicBool,
    boxes: Vec<Arc<Mailbox>>,
    latest: Arc<AtomicU64>,
    shared: Arc<Shared>,
    at_end: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

struct Shared {
    events: async_channel::Sender<Event>,
    store: Arc<dyn Store>,
    config: Mutex<Arc<crate::config::Config>>,
    results: Mutex<Results>,
    running: Mutex<BTreeMap<EntryId, Arc<Running>>>,
    last_id: AtomicI64,
}

/// The newest query for one provider. An older one that wasn't started yet is simply replaced.
#[derive(Default)]
struct Mailbox(Mutex<Option<Query>>, Condvar);

#[derive(Default)]
struct Results {
    search: u64,
    waiting: usize,
    by_provider: Vec<Vec<Item>>,
}

impl Shared {
    fn send(&self, event: Event) {
        let _ = self.events.try_send(event); // Unbounded. It fails only when the window is gone.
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
        let last = store.load(None, 1).first().map_or(0, |e| e.id);
        let shared = Arc::new(Shared {
            events,
            store,
            config: Mutex::new(Arc::new(config)),
            results: Mutex::default(),
            running: Mutex::default(),
            last_id: AtomicI64::new(last),
        });
        let boxes: Vec<Arc<Mailbox>> = providers.iter().map(|_| Arc::default()).collect();
        for (i, (p, b)) in providers.iter().zip(&boxes).enumerate() {
            let (p, b, shared, all) = (p.clone(), Arc::downgrade(b), shared.clone(), providers.len());
            let run = move || {
                while let Some(mail) = b.upgrade() {
                    let mut slot = mail.0.lock().unwrap();
                    if slot.is_none() {
                        // Wakes up now and then to notice that the engine is gone.
                        slot = mail.1.wait_timeout(slot, Duration::from_secs(30)).unwrap().0;
                    }
                    let Some(query) = slot.take() else { continue };
                    drop(slot);
                    let mut items = guard(|| Ok(p.search(&query))).unwrap_or_default();
                    items.iter_mut().for_each(|item| item.provider = p.id().into());
                    shared.answer(i, all, p.slow(), &query, items);
                }
            };
            std::thread::Builder::new().name(format!("search-{}", i)).spawn(run).expect("a thread");
        }
        let engine = Engine {
            providers, commands: Mutex::default(), visible: AtomicBool::new(false), boxes, latest: Arc::default(), shared,
            at_end: Mutex::default(),
        };
        let engine = Arc::new(engine);
        let config = engine.config();
        for p in &engine.providers {
            p.start(Arc::downgrade(&engine));
            p.configure(&config);
        }
        engine.refresh_commands();
        (engine, receiver)
    }

    /// Ask all providers for their commands again.
    pub fn refresh_commands(&self) {
        let mut commands = HashMap::new();
        for (i, p) in self.providers.iter().enumerate() {
            for c in p.commands() {
                commands.entry(c.name).or_insert(i);
            }
        }
        *self.commands.lock().unwrap() = commands;
    }

    // ---------- the prompt ----------

    /// Start a search and get its number. Results arrive as events.
    pub fn search(&self, text: &str) -> u64 {
        let number = self.latest.fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut r = self.shared.results.lock().unwrap();
            let fast = self.providers.iter().filter(|p| !p.slow()).count();
            *r = Results { search: number, waiting: fast, by_provider: vec![vec![]; self.providers.len()] };
        }
        for b in &self.boxes {
            *b.0.lock().unwrap() = Some(Query { text: text.into(), number, latest: self.latest.clone() });
            b.1.notify_one();
        }
        number
    }

    /// Enter on an item: `0` is its main action, `n` is number n - 1 of `item.more`.
    pub fn activate(self: &Arc<Self>, item: &Item, action: usize, activation: Activation) {
        let action = if action == 0 { Some(&item.action) } else { item.more.get(action - 1).map(|m| &m.1) };
        match action.cloned() {
            None => {}
            Some(Action::Run(line)) => drop(self.submit(&line)),
            Some(Action::Fill(text)) => self.shared.send(Event::Fill(text)),
            Some(Action::Copy(text)) => {
                self.shared.send(Event::Copy(text));
                self.shared.send(Event::Hide);
            }
            Some(Action::Activate(data)) => {
                let (me, title) = (self.clone(), item.title.clone());
                let Some(p) = self.providers.iter().find(|p| p.id() == item.provider).cloned() else { return };
                std::thread::spawn(move || match guard(|| p.activate(&data, &activation)) {
                    Ok(After::Hide) => me.shared.send(Event::Hide),
                    Ok(After::Stay) => {}
                    Err(e) => me.failure(&title, &e),
                });
            }
        }
    }

    /// Run a line and get the id of its log entry. None for an empty line.
    pub fn submit(self: &Arc<Self>, line: &str) -> Option<EntryId> {
        self.submit_from(line, Source::User)
    }

    pub fn submit_from(self: &Arc<Self>, line: &str, source: Source) -> Option<EntryId> {
        self.launch(line, source).map(|out| out.0.id)
    }

    /// The same, for those who want to wait for the end: `Running::wait`.
    pub(crate) fn launch(self: &Arc<Self>, line: &str, source: Source) -> Option<Output> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let out = self.entry(line, source);
        let (me, mine, line) = (self.clone(), out.clone(), line.to_string());
        std::thread::spawn(move || {
            let result = guard(|| me.run_line(&line, &mine));
            me.finish(&mine, result);
        });
        Some(out)
    }

    /// The core track replaces this with the real parser: aliases, pipes, `&&`, quotes.
    fn run_line(&self, line: &str, out: &Output) -> Result<(), String> {
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim_start();
        let mut call = Call { line: line.into(), rest: rest.into(), ..Call::default() };
        let provider = self.commands.lock().unwrap().get(word).copied();
        if let Some(i) = provider {
            call.name = word.into();
            call.args = rest.split_whitespace().map(String::from).collect();
            return self.providers[i].run(&call, out);
        }
        match self.providers.iter().find(|p| p.accepts(line)) {
            Some(p) => p.run(&call, out),
            None => Err(format!("“{word}” isn't a command or an app")),
        }
    }

    /// A new log entry to write to, for work that didn't start from a line: a timer, a plugin. Call `finish` when it is done.
    pub fn entry(&self, input: &str, source: Source) -> Output {
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64;
        let id = self.shared.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        let entry = Entry { id, at: now, input: input.into(), source, state: State::Running, blocks: vec![] };
        self.shared.store.save(&entry);
        self.shared.send(Event::Entry(Arc::new(entry.clone())));
        let running = Arc::new(Running {
            id,
            shared: self.shared.clone(),
            entry: Mutex::new((entry, Pending::default())),
            stop: AtomicBool::new(false),
            on_stop: Mutex::default(),
            ended: Condvar::new(),
        });
        self.shared.running.lock().unwrap().insert(id, running.clone());
        Output(running)
    }

    pub fn finish(&self, out: &Output, result: Result<(), String>) {
        out.0.finish(result);
        self.shared.running.lock().unwrap().remove(&out.0.id);
    }

    fn failure(&self, input: &str, error: &str) {
        let out = self.entry(input, Source::User);
        self.finish(&out, Err(error.into()));
    }

    // ---------- the log ----------

    pub fn stop(&self, id: EntryId) {
        let running = self.shared.running.lock().unwrap().get(&id).cloned();
        if let Some(r) = running {
            r.stop.store(true, Ordering::Relaxed);
            let actions = std::mem::take(&mut *r.on_stop.lock().unwrap());
            actions.into_iter().for_each(|a| a());
        }
    }
    /// Running entries in the order they started. Ctrl+C in the prompt stops the last one.
    pub fn running(&self) -> Vec<EntryId> {
        self.shared.running.lock().unwrap().keys().copied().collect()
    }
    /// Older entries for scrolling back, newest first.
    pub fn log(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry> {
        self.shared.store.load(before, limit)
    }
    pub fn remove(&self, id: EntryId) {
        self.stop(id);
        self.shared.store.remove(id);
        self.shared.send(Event::Removed(id));
    }
    pub fn clear(&self) {
        self.shared.store.clear();
        self.shared.send(Event::Cleared);
    }
    /// Typed lines, newest first.
    pub fn history(&self, limit: usize) -> Vec<String> {
        self.shared.store.history(limit)
    }

    // ---------- everything else ----------

    pub fn commands(&self) -> Vec<CommandInfo> {
        self.providers.iter().flat_map(|p| p.commands()).collect()
    }
    pub fn config(&self) -> Arc<crate::config::Config> {
        self.shared.config.lock().unwrap().clone()
    }
    pub fn set_config(&self, config: crate::config::Config) {
        let config = Arc::new(config);
        *self.shared.config.lock().unwrap() = config.clone();
        self.providers.iter().for_each(|p| p.configure(&config));
        self.shared.send(Event::Config(config));
    }
    /// The window is about to show.
    pub fn opened(&self) {
        self.visible.store(true, Ordering::Relaxed);
        for p in &self.providers {
            let p = p.clone();
            std::thread::spawn(move || p.opened());
        }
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
        if let Some(p) = self.providers.iter().find(|p| p.id() == page.provider).cloned() {
            let id = page.id;
            std::thread::spawn(move || p.page_event(id, event));
        }
    }
    /// The window has hidden itself.
    pub fn closed(&self) {
        self.visible.store(false, Ordering::Relaxed);
        for p in &self.providers {
            let p = p.clone();
            std::thread::spawn(move || p.closed());
        }
    }
    pub fn visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }
    /// For the socket and for providers that need the window: show, hide, fill the prompt, quit.
    pub fn send(&self, event: Event) {
        self.shared.send(event);
    }

    /// Something to do at the very end: remove the socket, save the log.
    pub fn at_end(&self, action: impl FnOnce() + Send + 'static) {
        self.at_end.lock().unwrap().push(Box::new(action));
    }
    /// Call this last, when the window is gone and the program is about to end. Stops what is still running and tidies up,
    /// in a second at most.
    pub fn end(&self) {
        let running: Vec<_> = self.shared.running.lock().unwrap().values().cloned().collect();
        running.iter().for_each(|r| self.stop(r.id));
        let until = Instant::now() + Duration::from_millis(500);
        for r in running {
            r.wait(until.saturating_duration_since(Instant::now()));
        }
        let actions = std::mem::take(&mut *self.at_end.lock().unwrap());
        actions.into_iter().for_each(|a| a());
    }
}

/// A panic in one provider ends that call, not the launcher.
fn guard<T>(call: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .unwrap_or_else(|_| Err("this part of the launcher crashed. See its log for details".into()))
}

impl Shared {
    fn answer(&self, i: usize, all: usize, slow: bool, query: &Query, items: Vec<Item>) {
        let mut r = self.results.lock().unwrap();
        if r.search != query.number || r.by_provider.len() != all {
            return;
        }
        r.by_provider[i] = items;
        if !slow {
            r.waiting -= 1;
        }
        // The fast ones appear together, so that the list doesn't jump. Each slow one updates it.
        if r.waiting > 0 {
            return;
        }
        let mut items: Vec<Item> = r.by_provider.iter().flatten().cloned().collect();
        items.sort_by_key(|item| -item.score); // Stable: equal scores keep the order of the providers.
        items.truncate(200);
        self.send(Event::Results { search: r.search, items });
    }
}

/// A command at work. `Output` is its public face.
pub struct Running {
    id: EntryId,
    shared: Arc<Shared>,
    entry: Mutex<(Entry, Pending)>,
    stop: AtomicBool,
    on_stop: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    ended: Condvar,
}

/// Lines not sent to the window yet, all for one block.
#[derive(Default)]
struct Pending {
    block: usize,
    lines: Vec<Line>,
    dropped: usize,
    replaced: usize,
    since: Option<Instant>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.replaced == 0
    }
}

impl Running {
    pub(crate) fn block(&self, block: Block) -> usize {
        self.change(|e| {
            e.blocks.push(block);
            e.blocks.len() - 1
        })
    }
    pub(crate) fn set(&self, number: usize, block: Block) {
        self.change(|e| {
            if let Some(b) = e.blocks.get_mut(number) {
                *b = block;
            }
        });
    }
    fn change<T>(&self, change: impl FnOnce(&mut Entry) -> T) -> T {
        let (entry, pending) = &mut *self.entry.lock().unwrap();
        *pending = Pending::default(); // The whole entry goes out, with everything in it.
        let out = change(entry);
        self.shared.send(Event::Entry(Arc::new(entry.clone())));
        out
    }
    pub(crate) fn rewrite(self: &Arc<Self>, number: usize, last: usize, lines: Vec<Line>) {
        let mut state = self.entry.lock().unwrap();
        let (entry, pending) = &mut *state;
        let Some(Block::Text(all) | Block::Output(all)) = entry.blocks.get_mut(number) else { return };
        let last = last.min(all.len());
        all.truncate(all.len() - last);
        all.extend(lines.iter().cloned());
        let dropped = all.len().saturating_sub(MAX_LINES);
        all.drain(..dropped);
        if pending.block != number {
            self.flush(pending);
        }
        pending.block = number;
        // What the window hasn't seen yet can go quietly.
        let unseen = last.min(pending.lines.len());
        pending.lines.truncate(pending.lines.len() - unseen);
        pending.replaced += last - unseen;
        pending.lines.extend(lines);
        pending.dropped += dropped;
        // The first lines go out at once, later ones in batches. A helper sends the last batch.
        match pending.since {
            None => {
                self.flush(pending);
                pending.since = Some(Instant::now());
                let me = self.clone();
                std::thread::spawn(move || {
                    loop {
                        std::thread::sleep(BATCH);
                        let pending = &mut me.entry.lock().unwrap().1;
                        if pending.is_empty() {
                            pending.since = None;
                            return;
                        }
                        me.flush(pending);
                    }
                });
            }
            Some(_) if pending.lines.len() > MAX_LINES => self.flush(pending),
            Some(_) => {}
        }
    }
    fn flush(&self, pending: &mut Pending) {
        if !pending.is_empty() {
            let (lines, dropped) = (std::mem::take(&mut pending.lines), std::mem::take(&mut pending.dropped));
            let replaced = std::mem::take(&mut pending.replaced);
            self.shared.send(Event::Lines { id: self.id, block: pending.block, lines, dropped, replaced });
        }
    }
    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub(crate) fn on_stop(&self, action: Box<dyn FnOnce() + Send>) {
        let mut actions = self.on_stop.lock().unwrap();
        if self.stopped() {
            drop(actions);
            action();
        } else {
            actions.push(action);
        }
    }
    fn finish(&self, result: Result<(), String>) {
        self.change(|e| {
            e.state = match result {
                _ if self.stopped() => State::Stopped,
                Ok(()) => State::Done,
                Err(error) => {
                    e.blocks.push(Block::Text(error.lines().map(|l| Line::toned(l, Tone::Error)).collect()));
                    State::Failed(error)
                }
            };
        });
        self.shared.store.save(&self.entry.lock().unwrap().0);
        self.ended.notify_all();
    }
    /// The entry when it has finished, or None when it is still running after `limit`.
    pub(crate) fn wait(&self, limit: Duration) -> Option<Entry> {
        let running = |state: &mut (Entry, Pending)| state.0.state == State::Running;
        let state = self.ended.wait_timeout_while(self.entry.lock().unwrap(), limit, running).unwrap().0;
        (state.0.state != State::Running).then(|| state.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Icon, Kind, store::Memory};

    struct Echo;
    impl Provider for Echo {
        fn id(&self) -> &str {
            "echo"
        }
        fn search(&self, q: &Query) -> Vec<Item> {
            vec![Item {
                id: q.text.clone(), title: q.text.clone(), subtitle: String::new(), icon: Icon::None, kind: Kind::Command, matched: vec![],
                score: 1, action: Action::Run(format!("echo {}", q.text)), more: vec![], provider: String::new(),
            }]
        }
        fn commands(&self) -> Vec<CommandInfo> {
            ["echo", "count", "wait", "crash", "bar"].map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() }).into()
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
            if let Event::Results { search, items } = rx.recv_blocking().unwrap() && search == last {
                break items;
            }
        };
        assert_eq!((items[0].title.as_str(), items[0].provider.as_str()), ("fire", "echo"));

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
        assert_eq!(engine.history(3), ["nonsense x", "crash", "wait"]);
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(Line::plain("a\x1b[31m\tb\u{202e}c\r\n").text(), "a[31m    bc");
    }
}
