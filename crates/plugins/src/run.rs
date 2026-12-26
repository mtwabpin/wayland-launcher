//! One run of a plugin: its worker, the clock, the limits, and the answers to what it asks.
use crate::host::{Host, Plugin};
use crate::places::Place;
use crate::process::{End, GONE, MEMORY, Wake, Worker};
use crate::screen::{Screen, Target};
use crate::{api, base};
use launcher_core::Activation;
use launcher_core::entry::clean;
use launcher_wire::{self as wire, Event, Start};
use serde_json::Value;
use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// How much one event may use.
#[derive(Clone, Copy)]
pub struct Limits {
    /// The processor time it may use. Time on the clock would punish a plugin for a busy computer.
    pub work: Duration,
    /// Everything together.
    pub total: Duration,
    /// What it may send, in bytes and in calls.
    pub bytes: usize,
    pub calls: usize,
}

impl Limits {
    /// For what nobody waits for: these stand in line.
    pub const LATER: Duration = Duration::from_secs(60);
    /// How long a worker may take to get ready for a search.
    pub const PREPARE: Duration = Duration::from_secs(3);
    pub const SEARCH: Limits = Limits { work: Duration::from_millis(150), total: Duration::from_millis(1500), bytes: 1 << 20, calls: 1000 };
}

/// More time for the worker to notice its limit by itself, which gives the same answer without killing it in the middle.
const GRACE: Duration = Duration::from_millis(50);

/// A worker that lets the launcher wait this many times as long without using its time isn't busy but stuck.
const PATIENCE: u32 = 5;
/// So often a run that works and asks for nothing sees whether it still may.
const LOOK: Duration = Duration::from_secs(1);

/// So long a run goes on after the user has closed its page, when it would have to wait otherwise: for what it is doing, and for its `closed`.
/// Without an end it would keep its place, and nobody knows of it.
const LAST: Duration = Duration::from_secs(3);
/// So long a run in the background waits in all, because its plugin has used more of the launcher than it gets. Few of them have a place at a time.
const RESTS: Duration = Duration::from_secs(10);
/// And so long when another one could run in its place.
const RESTS_BEFORE_OTHERS: Duration = Duration::from_secs(1);

/// How long a worker may take to start. It needs some 10 ms, but the kernel can hold up every new sandbox for many seconds when the computer is
/// very busy, and then waiting is better than an error. After `SLOW` the user reads why nothing happens.
const START: Duration = Duration::from_secs(30);
const SLOW: Duration = Duration::from_secs(3);

/// A worker that is ready for its script.
fn start(host: &Host, lang: &'static str, wake: &Wake, slow: impl FnOnce()) -> Result<Worker, Stop> {
    let (began, mut slow) = (Instant::now(), Some(slow));
    let order = host.spawner.order(lang).map_err(Stop::NoStart)?;
    let mut worker = None;
    loop {
        if wake.stopped() {
            return Err(Stop::Worker(End::Stopped));
        }
        if began.elapsed() >= START {
            return Err(Stop::Slow);
        }
        if began.elapsed() >= SLOW
            && let Some(slow) = slow.take()
        {
            slow();
        }
        match &mut worker {
            None => match order.recv_timeout(Duration::from_millis(10)) {
                Ok(new) => worker = Some(new.map_err(Stop::NoStart)?),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Stop::NoStart(GONE.into())),
            },
            Some(new) => match new.wait_ready(began + if slow.is_some() { SLOW } else { START }, wake) {
                Ok(()) => return Ok(worker.take().expect("just used")),
                Err(End::TimeLimit) => {}
                Err(end) => return Err(Stop::Worker(end)),
            },
        }
    }
}

/// The processor time that this thread has used.
fn ours() -> Duration {
    // SAFETY: `timespec` is made of numbers, so all zeros is one.
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: the call writes one `timespec`, and `t` is one.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// Why a run ended without a result.
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    /// The script stopped with an error.
    Error(String),
    TimeLimit(Duration),
    Memory,
    Flood,
    Worker(End),
    /// There was no worker at all.
    NoStart(String),
    /// Nor here, but only because the computer was too busy.
    Slow,
    /// What the user decided can't be read.
    Unknown(String),
    /// Its page is closed, and it didn't come to an end.
    Closed,
    /// In the background, and it would have to wait for too long.
    Busy,
}

impl Stop {
    /// One clear line for the log. None when the user stopped it.
    pub fn describe(&self, name: &str) -> Option<String> {
        let seconds = |d: &Duration| if d.as_secs() == 0 { format!("{} ms", d.as_millis()) } else { format!("{} s", d.as_secs()) };
        Some(match self {
            Stop::Error(text) => {
                let text: Vec<String> = text.lines().take(5).map(|l| clean(l).chars().take(500).collect()).collect();
                format!("{name}: {}", text.join("\n"))
            }
            Stop::TimeLimit(limit) => format!("{name} took longer than {} and was stopped", seconds(limit)),
            Stop::Memory => format!("{name} needed more than {MEMORY} MB of memory and was stopped"),
            Stop::Flood => format!("{name} wrote or asked too much and was stopped"),
            Stop::NoStart(why) => format!("{name} could not start: {why}"),
            Stop::Slow => format!("{name} didn't start within {} s, because the computer is very busy. Try again", START.as_secs()),
            Stop::Unknown(why) => format!("{name} was stopped, because nobody knows whether it still may run: {why}"),
            Stop::Busy => format!("{name} has kept the launcher busy for too long and was stopped"),
            Stop::Closed => format!("{name} was stopped {} s after its page was closed", LAST.as_secs()),
            Stop::Worker(End::Stopped) => return None,
            Stop::Worker(End::Refused(why)) => format!("{name} didn't run, because its sandbox could not be closed: {}", clean(why)),
            Stop::Worker(end) => format!("{name} crashed ({})", describe(end)),
        })
    }
}

fn describe(end: &End) -> String {
    match end {
        End::Signal(n) => format!("signal {n}"),
        End::Exit(n) => format!("exit code {n}"),
        End::Protocol(what) => (*what).into(),
        End::TimeLimit | End::Stopped | End::Refused(_) => "stopped".into(),
    }
}

pub struct Run {
    pub host: Arc<Host>,
    pub plugin: Arc<Plugin>,
    pub screen: Screen,
    pub wake: Arc<Wake>,
    /// Lets the browser come to the front, once.
    pub activation: Activation,
    worker: Worker,
    /// After the worker, so that it is free when that is gone.
    place: Place,
    /// So long it has waited in all.
    rested: Duration,
    /// The user started this, so it may open a page.
    pub asked: bool,
    /// When the user did what this is about: a command, a result, or something on a page. Not for a tick of a page that is open.
    pub user: Option<Instant>,
    /// What the user typed for this must not reach the disk. What the plugin stores itself is its own business.
    pub private: bool,
    /// A search. What is typed and not sent yet may be half a password, so the launcher itself writes nothing about it to the disk.
    pub typing: bool,
    /// Counts for the event at hand.
    pub used: Used,
    /// Keys that it has asked for, see keys.rs.
    pub keys: Vec<crate::keys::Held>,
    /// From the web, for its page.
    pub pictures: crate::pictures::Pictures,
    /// And what it does with the plugin's own database.
    pub base: crate::base::Part,
    end: Instant,
    total: Duration,
    /// Its page is closed and it waits no more. It ends here, whatever comes.
    last: Option<Instant>,
    /// When the processor time of this thread gets here, the launcher has worked long enough for the event at hand.
    enough: Duration,
    /// Until where the launcher's work for this plugin is counted, see pace.rs: a thread, and its processor time then.
    counted: (ThreadId, Duration),
    /// What other threads did for it, and isn't counted yet.
    elsewhere: Cell<Duration>,
}

#[derive(Default)]
pub struct Used {
    pub requests: usize,
    pub loaded: usize,
    pub notes: usize,
    pub links: usize,
    pub programs: usize,
    /// Of the line above the log, of numbers, dates and planned runs.
    pub changes: usize,
    /// Of the launcher.
    pub commands: usize,
    /// In the user's lists.
    pub entries: usize,
    /// The keyring was asked for keys from before the launcher started.
    pub looked: bool,
    /// The web didn't answer: the reason why this run failed may not be the plugin's fault.
    pub offline: bool,
    /// Its time was over while it had to wait for the launcher.
    pub waited: bool,
}

impl Run {
    /// A line for the plugin's own log, which is on the disk.
    pub fn note(&self, line: &str) {
        if !self.private {
            self.host.note(&self.plugin, line);
        }
    }

    /// Start a worker and let it read the plugin's main file.
    pub fn new(host: &Arc<Host>, plugin: &Arc<Plugin>, target: Target, wake: Arc<Wake>, place: Place, limits: Limits) -> Result<Run, Stop> {
        // First, so that nobody can switch it off unnoticed while its worker starts.
        host.watch(&plugin.id, &wake);
        if !host.current(plugin) {
            return Err(Stop::Worker(End::Stopped));
        }
        let main = plugin.manifest.as_ref().map_or("", |m| &m.main);
        let lang = if main.ends_with(".js") { "js" } else { "lua" };
        let source = plugin.held().and_then(|h| h.code(main)).map_err(Stop::Error)?;
        // The only place that starts a worker.
        let off = || if host.off() { Err(Stop::NoStart(crate::OFF.into())) } else { Ok(()) };
        off()?;
        let private = match &target {
            Target::Entry(out) => out.private(),
            Target::Later { private, .. } => *private,
            Target::Nowhere => false,
        };
        let screen = Screen::new(target, wake.clone()); // Before the start, so that Stop reaches it.
        let worker = start(host, lang, &wake, || screen.slow())?;
        if plugin.ready().is_err() {
            return Err(Stop::Worker(End::Stopped));
        }
        // The list of plugins may not know yet that there is another folder, or that somebody moved this one to where another plugin may write.
        let there = plugin.there();
        let reach = host.within_reach(plugin).or_else(|| host.unfit(plugin)).filter(|_| there);
        if reach.is_some() || !there {
            host.reload();
            crate::manage::refresh(host);
            return Err(Stop::NoStart(reach.unwrap_or("its folder was exchanged. Try again".into())));
        }
        off()?; // Switched off before this run was in the list of those to stop.
        let mut run = Run {
            host: host.clone(),
            plugin: plugin.clone(),
            screen,
            wake,
            activation: Activation::default(),
            worker,
            place,
            rested: Duration::ZERO,
            asked: false,
            user: None,
            private,
            typing: false,
            used: Used::default(),
            keys: vec![],
            pictures: Default::default(),
            base: Default::default(),
            end: Instant::now(),
            total: Duration::ZERO,
            last: None,
            enough: Duration::ZERO,
            counted: (std::thread::current().id(), ours()),
            elsewhere: Cell::default(),
        };
        let may = |id| plugin.manifest.as_ref().is_some_and(|m| m.permissions.check(&plugin.choice(), id).is_ok());
        let header = plugin.manifest.as_ref().and_then(|m| m.kolahal.as_ref());
        let kolahal = header.map_or(Value::Null, |h| h.start(&plugin.id, plugin.name(), may));
        let start = Start { file: main.into(), source, settings: host.settings(plugin), kolahal, ms: limits.work.as_millis() as u64 };
        run.send(wire::START, &serde_json::to_vec(&start).expect("JSON"), limits)?;
        run.base = Default::default();
        Ok(run)
    }

    /// Call one of its handlers and answer what it asks meanwhile.
    pub fn event(&mut self, kind: &str, name: &str, args: Vec<Value>, limits: Limits) -> Result<Value, Stop> {
        let event = Event { kind: kind.into(), name: name.into(), args, ms: limits.work.as_millis() as u64 };
        self.used = Used::default();
        let result = self.send(wire::EVENT, &serde_json::to_vec(&event).expect("JSON"), limits);
        self.screen.flush();
        self.base = Default::default(); // Others may change the database again, however this ended.
        self.keys.iter_mut().for_each(crate::keys::Held::lose);
        result
    }

    fn send(&mut self, kind: u8, body: &[u8], limits: Limits) -> Result<Value, Stop> {
        self.may()?; // The worker of an open page can have started long ago.
        let mut looked = Instant::now();
        let end = Instant::now() + limits.total;
        (self.end, self.total) = (self.last.map_or(end, |last| last.min(end)), limits.total);
        self.rest()?;
        // What the launcher does for the plugin counts as the plugin's work, or a loop of large questions would be free.
        let used = |w: &Worker| w.used() + ours();
        let (before, mut waited) = (used(&self.worker), Duration::ZERO);
        let (mut bytes, mut calls) = (0, 0);
        self.worker.write(kind, &[body], Instant::now() + limits.work * PATIENCE, &self.wake).map_err(Stop::Worker)?;
        loop {
            if looked.elapsed() >= LOOK {
                self.may()?;
                looked = Instant::now();
            }
            let start = Instant::now();
            let work = (limits.work + GRACE).saturating_sub(used(&self.worker).saturating_sub(before));
            let patience = (limits.work * PATIENCE).saturating_sub(waited);
            if work.is_zero() || patience.is_zero() {
                return Err(Stop::TimeLimit(limits.work));
            }
            let end = self.end.min(start + work.max(GRACE / 10).min(patience)).min(looked + LOOK);
            let message = self.worker.next(Some(self.screen.due().map_or(end, |d| d.min(end))), &self.wake);
            waited += start.elapsed();
            let (kind, body) = match message {
                Ok(Some(m)) => m,
                Ok(None) => continue,
                Err(End::TimeLimit) if self.left().is_zero() => return Err(self.late()),
                Err(End::TimeLimit) => {
                    if self.screen.due().is_some_and(|d| d <= Instant::now()) {
                        self.screen.flush();
                    }
                    continue;
                }
                Err(e) => return Err(Stop::Worker(e)),
            };
            // A database counts its own.
            bytes += if kind == wire::PAGES { 0 } else { body.len() };
            calls += 1;
            if bytes > limits.bytes || calls > limits.calls {
                return Err(Stop::Flood);
            }
            match kind {
                wire::CALL | wire::PAGES => {
                    self.may()?;
                    looked = Instant::now();
                    self.enough = (before + limits.work + GRACE).saturating_sub(self.worker.used());
                    let answer = if kind == wire::CALL { api::answer(self, &body)? } else { base::answer(self, &body)? };
                    self.rest()?;
                    // A worker that doesn't read its answers is stopped by the same clock.
                    let until = self.end.min(Instant::now() + limits.work * PATIENCE);
                    let sent = match &answer {
                        Ok(data) if data.len() < wire::MAX_TO_WORKER - 1 => {
                            self.worker.write(wire::REPLY, &[&[0], data], until, &self.wake)
                        }
                        Ok(_) => self.worker.write(wire::REPLY, &[&[1], b"the answer is too long"], until, &self.wake),
                        Err(e) => self.worker.write(wire::REPLY, &[&[1], e.as_bytes()], until, &self.wake),
                    };
                    sent.map_err(|e| match e {
                        End::TimeLimit if self.left().is_zero() => self.late(),
                        End::TimeLimit => Stop::TimeLimit(limits.work),
                        e => Stop::Worker(e),
                    })?;
                }
                wire::DONE => {
                    let (status, rest) = body.split_first().ok_or(Stop::Worker(End::Protocol("short message")))?;
                    return match *status {
                        wire::DONE_OK => serde_json::from_slice(rest).map_err(|_| Stop::Worker(End::Protocol("not JSON"))),
                        wire::DONE_TIMEOUT => Err(Stop::TimeLimit(limits.work)),
                        wire::DONE_MEMORY => Err(Stop::Memory),
                        _ => Err(Stop::Error(String::from_utf8_lossy(rest).into())),
                    };
                }
                _ => return Err(Stop::Worker(End::Protocol("unknown message"))),
            }
        }
    }

    /// The end of this run and of what it has started, if the user doesn't want it any more. Switched off here, it is stopped at once. But a
    /// launcher in another session can't stop it, so a run asks at every step and once a second: never while nothing runs.
    fn may(&self) -> Result<(), Stop> {
        let seen = self.host.look(&self.plugin);
        if seen.is_ok() && self.plugin.ready().is_ok() {
            return Ok(());
        }
        self.wake.stop();
        Err(seen.map_or_else(Stop::Unknown, |()| Stop::Worker(End::Stopped)))
    }

    /// Something that it asked for costs more than the time of this thread.
    pub fn costs(&self, time: Duration) {
        self.elsewhere.set(self.elsewhere.get() + time);
    }
    /// Count what the launcher has done for this plugin since the last time. Returns how long it has to wait for that.
    fn count(&mut self) -> Duration {
        let now = (std::thread::current().id(), ours());
        let before = std::mem::replace(&mut self.counted, now);
        // The thread of an open page is another one than that of the command which has opened it.
        let here = if before.0 == now.0 { now.1.saturating_sub(before.1) } else { Duration::ZERO };
        self.host.pace.uses(&self.plugin.id, here + self.elsewhere.take())
    }
    /// The plugin waits if it has used more than it gets. That is part of the time that the event at hand may take, and not of its work. When the
    /// user closes its page it gets the rest at once, but not for long. What that costs is counted like everything else.
    fn rest(&mut self) -> Result<(), Stop> {
        let (wait, start) = (self.count(), Instant::now());
        let (until, mut looked, before) = (start + wait, start, self.rested);
        // Longer than it may: then it doesn't keep its place until then.
        if self.place.is_later() && before + wait > RESTS {
            return Err(Stop::Busy);
        }
        while Instant::now() < until {
            if self.wake.closed() {
                let last = *self.last.get_or_insert_with(|| Instant::now() + LAST);
                self.end = self.end.min(last);
                return if self.left().is_zero() { Err(self.late()) } else { Ok(()) };
            }
            let due = self.screen.due();
            self.wake.sleep(due.into_iter().fold(until.min(self.end).min(looked + LOOK), Instant::min));
            if let Some(stop) = self.stopped() {
                return Err(stop);
            }
            if due.is_some_and(|d| d <= Instant::now()) {
                self.screen.flush();
            }
            if self.left().is_zero() {
                self.used.waited = true;
                return Err(self.late());
            }
            self.rested = before + start.elapsed();
            if self.place.is_later() && self.rested >= RESTS_BEFORE_OTHERS && self.host.places.give_way() {
                return Err(Stop::Busy);
            }
            if looked.elapsed() >= LOOK {
                self.may()?;
                looked = Instant::now();
            }
        }
        Ok(())
    }

    /// How long something the plugin asked for may take at most.
    pub fn left(&self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }

    /// Why there is no time left.
    fn late(&self) -> Stop {
        if self.last.is_some_and(|last| last <= Instant::now()) { Stop::Closed } else { Stop::TimeLimit(self.total) }
    }

    /// Is there still time for something that takes long and is done here? It is part of the plugin's work.
    pub fn goes_on(&self) -> bool {
        !self.wake.stopped() && !self.left().is_zero() && ours() < self.enough
    }
    /// If the user doesn't want it any more.
    pub fn stopped(&self) -> Option<Stop> {
        self.wake.stopped().then_some(Stop::Worker(End::Stopped))
    }

    /// Do something slow on another thread, so that stopping the run doesn't have to wait for it.
    pub fn slowly<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Result<T, Stop> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send((work(), ours())));
        let mut looked = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok((v, time)) => {
                    self.costs(time);
                    return Ok(v);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Stop::Error("this part of the launcher crashed".into()));
                }
                Err(_) if self.wake.stopped() => return Err(Stop::Worker(End::Stopped)),
                Err(_) if self.left().is_zero() => return Err(self.late()),
                Err(_) if looked.elapsed() >= LOOK => {
                    self.may()?;
                    looked = Instant::now();
                }
                Err(_) => {}
            }
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.count(); // What came of it was shown since the last time.
    }
}
