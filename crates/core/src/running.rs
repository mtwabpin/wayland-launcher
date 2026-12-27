//! A command at work: its log entry, and what the window doesn't know about it yet.
use crate::engine::{Event, Shared};
use crate::entry::{Block, Entry, EntryId, Line, State, Tone, clean};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The longest a Text or Output block may get. Older lines go first.
pub const MAX_LINES: usize = 10_000;
/// While a command runs, a block may get this much longer, because each cut moves all the lines that stay.
const SLACK: usize = 1_000;
/// Output reaches the window at most this often.
const BATCH: Duration = Duration::from_millis(16);
/// With this many events waiting, the window can't keep up. Changes are then put together until it can.
const BUSY: usize = 64;
/// How often the output of a long command is saved while it runs.
const SAVE: Duration = Duration::from_secs(10);
/// So many private entries that failed are remembered.
const FAILED: usize = 100;

/// `Output` is its public face.
pub struct Running {
    pub(crate) id: EntryId,
    shared: Arc<Shared>,
    inner: Mutex<Inner>,
    stop: AtomicBool,
    on_stop: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    ended: Condvar,
}

struct Inner {
    entry: Entry,
    /// Not in the log: removed by the user, or only the first half of a pipe.
    hidden: bool,
    /// Never written to the disk.
    private: bool,
    /// The window needs the whole entry. Otherwise `changes` by block number are enough.
    whole: bool,
    changes: BTreeMap<usize, Change>,
    /// A thread sends the next batch.
    helper: bool,
    saved: Instant,
}

/// What `Event::Lines` says, for one block.
#[derive(Default)]
struct Change {
    lines: Vec<Line>,
    dropped: usize,
    replaced: usize,
}

impl Inner {
    /// Cut off the start of a block that is longer than `max`.
    fn cut(&mut self, number: usize, max: usize) {
        let Some(Block::Text(all) | Block::Output(all)) = self.entry.blocks.get_mut(number) else { return };
        let over = all.len().saturating_sub(max);
        all.drain(..over);
        if let Some(c) = self.changes.get_mut(&number) {
            c.dropped += over;
            // Lines that the window would add and drop in one go needn't be sent.
            let useless = c.lines.len().saturating_sub(all.len());
            c.lines.drain(..useless);
            c.dropped -= useless;
        }
    }
}

impl Running {
    pub(crate) fn new(shared: Arc<Shared>, entry: Entry, hidden: bool, private: bool) -> Arc<Running> {
        let inner = Inner { entry, hidden, private, whole: false, changes: BTreeMap::new(), helper: false, saved: Instant::now() };
        Arc::new(Running {
            id: inner.entry.id,
            shared,
            inner: Mutex::new(inner),
            stop: AtomicBool::new(false),
            on_stop: Mutex::default(),
            ended: Condvar::new(),
        })
    }

    pub(crate) fn scratch(&self) -> Arc<Running> {
        let entry = Entry { blocks: vec![], ..self.entry() };
        Running::new(self.shared.clone(), entry, true, self.private())
    }

    pub(crate) fn private(&self) -> bool {
        self.lock().private
    }

    pub(crate) fn source(&self) -> crate::Source {
        self.lock().entry.source.clone()
    }

    pub(crate) fn block(self: &Arc<Self>, block: Block) -> usize {
        let mut inner = self.lock();
        let number = inner.entry.blocks.len();
        if inner.entry.state == State::Running {
            inner.entry.blocks.push(block);
            self.whole(&mut inner);
        }
        number
    }

    pub(crate) fn set(self: &Arc<Self>, number: usize, block: Block) {
        let mut inner = self.lock();
        if inner.entry.state == State::Running
            && let Some(b) = inner.entry.blocks.get_mut(number)
        {
            *b = block;
            self.whole(&mut inner);
        }
    }

    pub(crate) fn rewrite(self: &Arc<Self>, number: usize, last: usize, lines: Vec<Line>) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        // After the end, the entry is saved and stays as it is.
        if inner.entry.state != State::Running {
            return;
        }
        let Some(Block::Text(all) | Block::Output(all)) = inner.entry.blocks.get_mut(number) else { return };
        let last = last.min(all.len());
        all.truncate(all.len() - last);
        if !inner.whole && !inner.hidden {
            let c = inner.changes.entry(number).or_default();
            // What the window hasn't seen yet can go quietly.
            let unseen = last.min(c.lines.len());
            c.lines.truncate(c.lines.len() - unseen);
            c.replaced += last - unseen;
            c.lines.extend(lines.iter().cloned());
        }
        all.extend(lines);
        if all.len() > MAX_LINES + SLACK {
            inner.cut(number, MAX_LINES);
        }
        self.changed(inner);
    }

    fn whole(self: &Arc<Self>, inner: &mut Inner) {
        inner.whole = true;
        inner.changes.clear();
        self.changed(inner);
    }

    /// The first change goes out at once, later ones in batches.
    fn changed(self: &Arc<Self>, inner: &mut Inner) {
        if inner.helper || inner.hidden {
            return;
        }
        self.flush(inner);
        let me = self.clone();
        let help = move || {
            loop {
                std::thread::sleep(BATCH);
                let mut inner = me.lock();
                if inner.changes.is_empty() && !inner.whole {
                    inner.helper = false;
                    return;
                }
                me.flush(&mut inner);
                if inner.saved.elapsed() > SAVE && !inner.hidden {
                    inner.saved = Instant::now();
                    me.save(&inner);
                }
            }
        };
        inner.helper = std::thread::Builder::new().name("output".into()).spawn(help).is_ok();
    }

    fn save(&self, inner: &Inner) {
        match inner.private {
            true => self.shared.store.hold(&inner.entry),
            false => self.shared.store.save(&inner.entry),
        }
    }

    fn flush(&self, inner: &mut Inner) {
        if self.shared.events.len() + self.shared.unseen.load(Ordering::Relaxed) >= BUSY {
            return;
        }
        if std::mem::take(&mut inner.whole) {
            self.shared.send(Event::Entry(Arc::new(inner.entry.clone())));
        }
        for (block, c) in std::mem::take(&mut inner.changes) {
            self.shared.send(Event::Lines { id: self.id, block, lines: c.lines, dropped: c.dropped, replaced: c.replaced });
        }
    }

    pub(crate) fn finish(&self, result: Result<(), String>) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        if inner.entry.state != State::Running {
            return;
        }
        inner.changes.clear();
        inner.whole = false;
        (0..inner.entry.blocks.len()).for_each(|i| inner.cut(i, MAX_LINES));
        inner.entry.state = match result {
            _ if self.stopped() => State::Stopped,
            Ok(()) => State::Done,
            Err(error) => {
                let error = crate::sentence(&error);
                inner.entry.blocks.push(Block::Text(error.lines().map(|l| Line::toned(l, Tone::Error)).collect()));
                State::Failed(clean(&error))
            }
        };
        if inner.private && matches!(inner.entry.state, State::Failed(_)) {
            let mut private = self.shared.private.lock().unwrap();
            private.insert(self.id);
            if private.len() > FAILED {
                private.pop_first();
            }
        }
        if !inner.hidden {
            self.save(inner);
            self.shared.send(Event::Entry(Arc::new(inner.entry.clone())));
        }
        self.shared.running.lock().unwrap().remove(&self.id);
        drop(guard);
        self.ended.notify_all();
        // What was meant to be stopped is gone: nobody may stop it now.
        self.on_stop.lock().unwrap().clear();
    }

    /// The entry when it has finished, or None when it is still running after `limit`.
    pub(crate) fn wait(&self, limit: Duration) -> Option<Entry> {
        let running = |inner: &mut Inner| inner.entry.state == State::Running;
        let inner = self.ended.wait_timeout_while(self.lock(), limit, running).unwrap().0;
        (inner.entry.state != State::Running).then(|| inner.entry.clone())
    }

    pub(crate) fn entry(&self) -> Entry {
        self.lock().entry.clone()
    }

    /// The same, or None when it isn't in the log.
    pub(crate) fn shown(&self) -> Option<Entry> {
        let inner = self.lock();
        (!inner.hidden).then(|| inner.entry.clone())
    }

    /// Take it out of the log for good. It can still run to its end.
    pub(crate) fn hide(&self) {
        let mut inner = self.lock();
        if inner.hidden {
            return;
        }
        inner.hidden = true;
        inner.whole = false;
        inner.changes.clear();
        self.shared.store.remove(self.id);
        self.shared.send(Event::Removed(self.id));
    }

    /// Put it back after the log was cleared.
    pub(crate) fn again(self: &Arc<Self>) {
        let mut inner = self.lock();
        if inner.entry.state == State::Running && !inner.hidden {
            self.save(&inner);
            self.whole(&mut inner);
        }
    }

    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let actions = std::mem::take(&mut *self.on_stop.lock().unwrap());
        actions.into_iter().for_each(|a| a());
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

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, Output, Source, store::Memory};
    use async_channel::Receiver;

    /// A window that only does what the events say.
    #[derive(Default)]
    struct Window(Vec<Vec<Line>>);

    impl Window {
        fn apply(&mut self, event: Event) {
            match event {
                Event::Entry(e) => {
                    self.0 = e.blocks.iter().map(|b| if let Block::Output(l) = b { l.clone() } else { vec![] }).collect();
                }
                Event::Lines { block, lines, dropped, replaced, .. } => {
                    let all = &mut self.0[block];
                    all.truncate(all.len().checked_sub(replaced).expect("more replaced than there is"));
                    all.extend(lines);
                    all.drain(..dropped);
                }
                _ => {}
            }
        }
        /// Until everything has arrived.
        fn settle(&mut self, events: &Receiver<Event>, running: &Running) {
            loop {
                while let Ok(e) = events.try_recv() {
                    self.apply(e);
                }
                let inner = running.lock();
                if !inner.helper && events.is_empty() {
                    let blocks = inner.entry.blocks.iter().map(|b| if let Block::Output(l) = b { l.clone() } else { vec![] });
                    assert!(self.0 == blocks.collect::<Vec<_>>(), "the window shows something else than the entry");
                    return;
                }
                drop(inner);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn start() -> (Arc<Engine>, Receiver<Event>, Output) {
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let out = engine.entry("test", Source::User);
        (engine, events, out)
    }

    fn numbered(from: usize, count: usize) -> Vec<Line> {
        (from..from + count).map(|i| Line::plain(&i.to_string())).collect()
    }

    #[test]
    fn lines_alone_are_enough() {
        // Simple random numbers, the same on each run.
        let mut seed = 7u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        let (_engine, events, out) = start();
        let mut window = Window::default();
        // What it should be, computed the slow way, without any limit.
        let mut model = [vec![], vec![]];
        out.block(Block::Output(vec![]));
        out.block(Block::Output(vec![]));
        window.settle(&events, &out.0);
        let mut next = 0;
        for _ in 0..4000 {
            let b = random(2);
            let count = [0, 1, 1, 1, 3, 40, 900][random(7)];
            let last = [0, 0, 0, 1, 2, 60, 1200][random(7)].min(model[b].len()).min(MAX_LINES);
            let lines = numbered(next, count);
            next += count;
            let keep = model[b].len() - last;
            model[b].truncate(keep);
            model[b].extend(lines.iter().cloned());
            out.rewrite(b, last, lines);
            if random(3) == 0
                && let Ok(e) = events.try_recv()
            {
                window.apply(e);
            }
            if random(400) == 0 {
                window.settle(&events, &out.0);
            }
        }
        // A single huge one, and then the end.
        out.append(0, numbered(next, 25_000));
        model[0].extend(numbered(next, 25_000));
        window.settle(&events, &out.0);
        out.0.finish(Ok(()));
        let entry = out.0.entry();
        for (block, model) in entry.blocks.iter().zip(&model) {
            let Block::Output(lines) = block else { panic!() };
            assert_eq!(lines.len(), MAX_LINES.min(model.len()));
            assert!(lines[..] == model[model.len() - lines.len()..]);
        }
    }

    #[test]
    fn a_window_that_hangs_costs_little() {
        let (_engine, events, out) = start();
        let block = out.block(Block::Output(vec![]));
        let progress = out.block(Block::Progress { value: 0.0, label: String::new() });
        let before = Instant::now();
        for i in 0..200_000 {
            out.append(block, numbered(i, 1));
            if i % 50 == 0 {
                out.set(progress, Block::Progress { value: i as f32, label: String::new() });
            }
        }
        // Far more than the 100,000 lines a second we want, even on a busy machine and without optimisation.
        assert!(before.elapsed() < Duration::from_secs(2), "{:?}", before.elapsed());
        assert!(events.len() <= BUSY + 2, "{} events wait", events.len());
        let mut window = Window::default();
        window.settle(&events, &out.0);
        assert_eq!(window.0[0].last().unwrap().text(), "199999");
    }

    #[test]
    fn the_end_is_the_end() {
        let (engine, events, out) = start();
        let block = out.block(Block::Output(vec![]));
        let called = Arc::new(AtomicBool::new(false));
        let c = called.clone();
        out.on_stop(move || c.store(true, Ordering::Relaxed));
        engine.finish(&out, Err("no\u{1b}[31m".into()));
        engine.finish(&out, Ok(()));
        out.append(block, numbered(0, 1));
        out.text("late");
        engine.stop(out.0.id);
        out.0.stop();
        assert!(!called.load(Ordering::Relaxed));
        let last = std::iter::from_fn(|| events.try_recv().ok()).last().unwrap();
        let Event::Entry(e) = last else { panic!("{last:?}") };
        assert_eq!((e.state.clone(), e.text().as_str()), (State::Failed("no[31m".into()), "no[31m"));
        assert_eq!(*e, engine.log(None, 1)[0]);
        assert_eq!(*e, out.0.entry());
    }

    #[test]
    fn removed_and_cleared_while_running() {
        let (engine, events, out) = start();
        let block = out.block(Block::Output(vec![]));
        let other = engine.entry("other", Source::User);
        engine.clear();
        assert_eq!(engine.log(None, 9).iter().map(|e| e.input.as_str()).collect::<Vec<_>>(), ["other", "test"]);
        engine.remove(out.0.id);
        assert!(out.stopped());
        out.append(block, numbered(0, 9));
        engine.finish(&out, Ok(()));
        engine.finish(&other, Ok(()));
        assert_eq!(engine.log(None, 9).len(), 1);
        let mut after = std::iter::from_fn(|| events.try_recv().ok()).skip_while(|e| !matches!(e, Event::Removed(_)));
        assert!(after.all(|e| !matches!(e, Event::Entry(e) if e.id == out.0.id)));
    }
}
