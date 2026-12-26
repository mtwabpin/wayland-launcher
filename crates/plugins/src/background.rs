//! What plugins do without being asked: timers, events, and reading a plugin again when somebody saved it.
use crate::db::Plan;
use crate::host::{Host, Plugin, Status};
use crate::manifest::When;
use crate::pace::Pace;
use crate::places::For;
use crate::process::Wake;
use crate::run::{Limits, Run, Stop};
use crate::screen::Target;
use crate::{manage, time};
use launcher_core::Source;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{CString, c_int};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// When a timer didn't get what it needs, such as the internet, it tries again after this many seconds.
const RETRY: i64 = 300;
/// When there was no room for another thread, what waits for one tries again after this many seconds.
const SHORTAGE: i64 = 5;
/// The clock of a wait stands still while the computer sleeps, so no wait is longer than this many seconds.
const NAP: i64 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Job {
    plugin: String,
    /// "timer", "event", "schedule": the planned run that is due, or "check": see whether the plugin still loads.
    kind: &'static str,
    name: String,
}

#[derive(Default)]
struct Jobs {
    waiting: VecDeque<Job>,
    running: Vec<Job>,
    retry: HashMap<Job, i64>,
    /// When each timer ran last here. The database has it too, but not when the disk is full, and then the timer would be due again at once.
    last: HashMap<Job, i64>,
}

impl Jobs {
    fn add(&mut self, job: Job) {
        // One that is still busy isn't started again.
        if !self.waiting.contains(&job) && !self.running.contains(&job) {
            self.waiting.push_back(job);
        }
    }
    /// One timer and one event of a plugin at a time. Those that wait for a slow server hold up their own plugin, not the others.
    /// And only one of them for a plugin that has little left of what it may use.
    fn free(&self, job: &Job, pace: &Pace) -> bool {
        let low = pace.low(&job.plugin);
        !self.running.iter().any(|r| r.plugin == job.plugin && (low || r.kind == job.kind))
    }
    /// Those that could start now: their plugin owes the launcher nothing, see pace.rs. The others keep their place in the line.
    fn ready(&self, pace: &Pace) -> Vec<usize> {
        let ready = |j: &Job| self.free(j, pace) && pace.owes(&j.plugin).is_zero();
        let mut all: Vec<usize> = (0..self.waiting.len()).filter(|i| ready(&self.waiting[*i])).collect();
        // Whoever has used less goes first, in whole seconds: among most plugins, and within one, it is the order in which they came.
        all.sort_by_key(|i| pace.used(&self.waiting[*i].plugin).as_secs());
        all
    }
}

pub struct Background {
    host: Arc<Host>,
    wake: Arc<Wake>,
    jobs: Mutex<Jobs>,
}

impl Background {
    pub fn new(host: Arc<Host>) -> Arc<Background> {
        Arc::new(Background { wake: host.bell.clone(), host, jobs: Mutex::default() })
    }

    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        let (me, watch) = (self.clone(), Watch::new()?);
        std::thread::Builder::new().name("plugins".into()).spawn(move || me.work(watch)).map(drop).map_err(|e| e.to_string())
    }

    pub fn stop(&self) {
        self.wake.stop();
    }

    /// Tell the plugins that asked for this event.
    pub fn event(&self, name: &str) {
        self.host.plugins().iter().for_each(|p| self.tell(p, name));
        self.wake.ring();
    }
    fn tell(&self, p: &Plugin, name: &str) {
        if p.ready().is_ok_and(|m| m.events.iter().any(|e| e == name)) {
            self.jobs.lock().unwrap().add(Job { plugin: p.id.clone(), kind: "event", name: name.into() });
        }
    }

    fn work(self: Arc<Self>, mut watch: Watch) {
        loop {
            watch.follow(&self.host);
            let now = time::now() as i64;
            for id in std::mem::take(&mut *self.host.changed.lock().unwrap()) {
                self.host.plugin(&id).iter().for_each(|p| self.tell(p, "changed"));
            }
            let next = [self.timers(now), self.plans(now), self.run_jobs(now)].into_iter().flatten().min();
            let wait = next.map_or(-1, |s| (s - time::now() as i64).clamp(0, NAP) as c_int * 1000);
            let changed = watch.wait(&self.wake, wait);
            if self.wake.stopped() {
                return;
            }
            if !changed.is_empty() {
                self.saved(&changed);
            }
        }
    }

    /// Queue the timers that are due. Returns when the next one is.
    fn timers(&self, now: i64) -> Option<i64> {
        let mut next: Option<i64> = None;
        let plugins = self.host.plugins();
        // Without those that are gone. One that comes later with the same id starts anew.
        self.jobs.lock().unwrap().last.retain(|job, _| plugins.iter().any(|p| p.id == job.plugin && p.ready().is_ok()));
        for p in plugins {
            let Ok(m) = p.ready() else { continue };
            for t in &m.timers {
                let job = Job { plugin: p.id.clone(), kind: "timer", name: t.name.clone() };
                let mut jobs = self.jobs.lock().unwrap();
                if jobs.running.contains(&job) {
                    continue; // Its end wakes this thread.
                }
                // The same user can have a launcher in another session, which writes to the same database, so a newer time there counts. One in
                // the future doesn't: it is from before the clock was set back, and a full disk keeps it.
                let saved = self.host.db.last_run(&p.id, &t.name);
                let last = match jobs.last.get(&job) {
                    Some(&own) => Some(saved.filter(|at| (own..=now).contains(at)).unwrap_or(own)),
                    None => saved,
                };
                let last = match (last, t.when) {
                    (Some(last), _) if last <= now => Some(last),
                    (None, When::Every(_)) => None,
                    // New, or the clock was set back: count from now.
                    _ => {
                        self.ran(&mut jobs, &job, now);
                        Some(now)
                    }
                };
                let again = jobs.retry.get_mut(&job).map_or(0, |again| {
                    // Not later, also after the clock was set back. It is kept, or it would move along with the clock.
                    *again = (*again).min(now + RETRY);
                    *again
                });
                let due = last.map_or(now, |l| t.when.next(l)).max(again);
                if due <= now {
                    jobs.add(job);
                } else {
                    next = Some(next.map_or(due, |n| n.min(due)));
                }
            }
        }
        next
    }

    /// The same with the runs that plugins have planned.
    fn plans(&self, now: i64) -> Option<i64> {
        let mut next: Option<i64> = None;
        for (id, due) in self.host.db.next_plans() {
            if self.host.plugin(&id).is_none_or(|p| p.ready().is_err()) {
                continue; // It comes when the plugin is on again.
            }
            let job = Job { plugin: id, kind: "schedule", name: String::new() };
            let mut jobs = self.jobs.lock().unwrap();
            if jobs.running.contains(&job) {
                continue;
            }
            let again = jobs.retry.get(&job).filter(|a| **a <= now + RETRY).copied();
            let due = due.max(again.unwrap_or(0));
            if due <= now {
                jobs.add(job);
            } else {
                next = Some(next.map_or(due, |n| n.min(due)));
            }
        }
        next
    }

    /// Returns when to look again, if some still wait and perhaps nothing else wakes this thread for them.
    fn run_jobs(self: &Arc<Self>, now: i64) -> Option<i64> {
        let plugins = self.host.plugins();
        let mut jobs = self.jobs.lock().unwrap();
        // What waits goes with its plugin.
        jobs.waiting.retain(|j| plugins.iter().any(|p| p.id == j.plugin && p.ready().is_ok()));
        loop {
            let (ready, full) = (jobs.ready(&self.host.pace), jobs.running.len() >= For::Later.places());
            self.host.places.want(if full { ready.len() } else { 0 });
            if full {
                return None; // The end of each of them wakes this thread.
            }
            let Some(&i) = ready.first() else {
                // How long a plugin has to wait changes with what others use. So this looks each second, until nobody waits for that.
                return jobs.waiting.iter().any(|j| jobs.free(j, &self.host.pace)).then_some(now + 1);
            };
            let (me, job) = (self.clone(), jobs.waiting[i].clone());
            let work = move || {
                let began = time::now() as i64;
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.run(&job))).is_err() {
                    me.ended(&job, began, false); // Or the timer would be due again at once, and crash again.
                }
                me.jobs.lock().unwrap().running.retain(|j| *j != job);
                me.wake.ring();
            };
            // `std::thread::spawn` would panic without room for it, and with it this thread, which all plugins need.
            if std::thread::Builder::new().spawn(work).is_err() {
                return Some(now + SHORTAGE);
            }
            // Only now, and still in time: at its end it needs the lock that is held here.
            let job = jobs.waiting.remove(i);
            jobs.running.extend(job);
        }
    }

    fn run(&self, job: &Job) {
        let host = &self.host;
        let began = time::now() as i64;
        let plugin = match host.fresh(&job.plugin) {
            Ok(Some(plugin)) => plugin,
            Ok(None) => return,
            Err(_) => return self.ended(job, began, true), // Nobody knows whether it may.
        };
        if host.unfit(&plugin).is_some() {
            host.reload(); // The log says it once, and it doesn't count as a failure of the plugin.
            return self.ended(job, began, job.kind == "schedule"); // A planned run waits until the user has done something about it.
        }
        let Ok(manifest) = plugin.ready() else { return };
        let (Ok(wake), Ok(place)) = (Wake::new(), host.place(For::Later)) else { return self.ended(job, began, true) };
        let why = match job.kind {
            "timer" => manifest.timers.iter().find(|t| t.name == job.name).map(|t| t.when.to_string()).unwrap_or_default(),
            "schedule" => "it was planned".into(),
            "event" => crate::manifest::EVENTS.iter().find(|e| e.0 == job.name).map(|e| e.1.to_string()).unwrap_or_default(),
            _ => "it was saved".into(),
        };
        let source = Source::Plugin { id: plugin.id.clone(), why: why.clone() };
        let target = match job.kind {
            "check" => Target::Nowhere,
            _ => Target::Later { engine: host.engine(), input: plugin.name().into(), source, private: false, made: None },
        };
        // Only one launcher gets it.
        let plan = match job.kind {
            "schedule" => match host.keep(&plugin, true, |db| db.take_plan(&plugin.id)) {
                Ok(Some(plan)) => Some(plan),
                Ok(None) => return self.ended(job, began, false),
                Err(_) => return self.ended(job, began, true),
            },
            _ => None,
        };
        let limits = Limits { total: Limits::LATER, ..host.limits() };
        let mut run = match Run::new(host, &plugin, target, wake, place, limits) {
            Ok(run) => run,
            Err(stop) if job.kind == "check" => {
                return stop.describe(plugin.name()).into_iter().for_each(|line| tell(host, &plugin, &why, line));
            }
            Err(stop) => {
                self.ended(job, began, stop == Stop::Slow);
                self.plan_ended(&plugin, plan.as_ref(), stop == Stop::Slow);
                return unattended(host, &plugin, &why, &Err(stop), false, false)
                    .into_iter()
                    .for_each(|line| tell(host, &plugin, &why, line));
            }
        };
        if job.kind == "check" {
            return;
        }
        let result = match &plan {
            Some(p) => {
                let data: serde_json::Value = serde_json::from_str(&p.data).unwrap_or_default();
                run.event("event", "schedule", vec![serde_json::json!({ "name": p.name, "at": p.at, "data": data })], limits)
            }
            None => run.event(job.kind, &job.name, vec![], limits),
        };
        let result = result.map(drop);
        self.ended(job, began, result.is_err() && run.used.offline);
        self.plan_ended(&plugin, plan.as_ref(), result.is_err() && run.used.offline);
        let told = unattended(host, &plugin, &why, &result, run.used.offline, false);
        // In the entry that it made itself every error is shown.
        let line = result.err().and_then(|stop| stop.describe(plugin.name())).filter(|_| run.screen.made());
        run.screen.finish(told.or(line));
    }

    /// The planned run is over, or comes again. When the launcher ends in the middle, nobody says so, and the next one starts it once more.
    fn plan_ended(&self, plugin: &Plugin, plan: Option<&Plan>, soon: bool) {
        let ending = self.host.engine().upgrade().is_none_or(|e| e.ending());
        if let Some(plan) = plan.filter(|_| !ending) {
            let again = soon.then(|| time::now() as i64 + RETRY);
            let _ = self.host.keep(plugin, true, |db| db.plan_ended(&plugin.id, plan, again));
        }
    }

    /// `soon`: it wasn't a real run, and is worth another try.
    fn ended(&self, job: &Job, began: i64, soon: bool) {
        let mut jobs = self.jobs.lock().unwrap();
        match job.kind {
            "timer" => {}
            // The time when it is due again is with the plan. This is for when nobody could look at it.
            "schedule" => {
                let _ = if soon { jobs.retry.insert(job.clone(), began + RETRY) } else { jobs.retry.remove(job) };
                return;
            }
            _ => return,
        }
        if soon {
            jobs.retry.insert(job.clone(), began + RETRY);
        } else {
            jobs.retry.remove(job);
            self.ran(&mut jobs, job, began);
        }
    }

    fn ran(&self, jobs: &mut Jobs, timer: &Job, at: i64) {
        self.host.db.ran(&timer.plugin, &timer.name, at);
        jobs.last.insert(timer.clone(), at);
    }

    /// Somebody saved something in these folders.
    fn saved(&self, folders: &[PathBuf]) {
        self.host.reload();
        manage::refresh(&self.host);
        for p in self.host.plugins().iter().filter(|p| folders.contains(&p.folder)) {
            if p.choice().failures > 0 {
                let _ = self.host.decide(p, |c| (c.failures, c.paused) = (0, false));
            }
            match p.status() {
                Status::On => self.jobs.lock().unwrap().add(Job { plugin: p.id.clone(), kind: "check", name: String::new() }),
                // Without a plugin.toml somebody is still copying it.
                Status::Broken(e) if self.host.trouble(p).is_none() && p.folder.join("plugin.toml").exists() => {
                    tell(&self.host, p, "it was saved", format!("{}: {e}", p.name()))
                }
                _ => {}
            }
        }
    }
}

impl When {
    /// The first time after `last`, in seconds since 1970.
    fn next(self, last: i64) -> i64 {
        match self {
            When::Every(seconds) => last + seconds as i64,
            When::At(minutes) => time::daily(last, minutes),
        }
    }
}

/// Keep count of a run that nobody watched. Returns what the user should read about it.
pub fn unattended(host: &Host, plugin: &Plugin, why: &str, result: &Result<(), Stop>, offline: bool, private: bool) -> Option<String> {
    let line = match result {
        Ok(()) => return host.count(plugin, None),
        Err(stop) => stop.describe(plugin.name())?,
    };
    if !private {
        host.note(plugin, &format!("{why}: {line}"));
    }
    // Without internet every plugin that needs it fails, and on a stalled computer every one. That says nothing about the plugin.
    if offline || *result == Err(Stop::Slow) { None } else { host.count(plugin, Some(&line)) }
}

/// An entry in the log about something that went wrong.
pub fn tell(host: &Host, plugin: &Plugin, why: &str, line: String) {
    tell_as(host, plugin, why, line, false);
}
/// `private`: it must not reach the disk.
pub fn tell_as(host: &Host, plugin: &Plugin, why: &str, line: String, private: bool) {
    if let Some(engine) = host.engine().upgrade() {
        let source = Source::Plugin { id: plugin.id.clone(), why: why.into() };
        let out = if private { engine.private_entry(plugin.name(), source) } else { engine.entry(plugin.name(), source) };
        engine.finish(&out, Err(crate::plugins::sentence(line)));
    }
}

/// The folder itself went away.
const ITSELF: u32 = libc::IN_MOVE_SELF | libc::IN_DELETE_SELF;

/// Follows the plugins' folders.
struct Watch {
    fd: OwnedFd,
    folders: BTreeMap<PathBuf, c_int>,
}

impl Watch {
    fn new() -> Result<Watch, String> {
        // SAFETY: two flags go in, and a new descriptor or -1 comes out.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        if fd < 0 {
            return Err(format!("the plugin folders can't be followed: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: not below 0, so it is an open descriptor. It is new, and nobody else knows it.
        Ok(Watch { fd: unsafe { OwnedFd::from_raw_fd(fd) }, folders: BTreeMap::new() })
    }

    /// The folders that are there now: the one with all the plugins, and each plugin's own.
    fn follow(&mut self, host: &Host) {
        let mut now: Vec<PathBuf> = host.plugins().iter().map(|p| p.folder.clone()).collect();
        now.push(host.folder.clone());
        let fd = self.fd.as_raw_fd();
        self.folders.retain(|path, number| {
            let stays = now.contains(path);
            if !stays {
                // SAFETY: two numbers go in. One that is no watch any more, because its folder is gone, is only an error.
                unsafe { libc::inotify_rm_watch(fd, *number) };
            }
            stays
        });
        for path in now {
            let Ok(name) = CString::new(path.as_os_str().as_bytes()) else { continue };
            let mask = libc::IN_CLOSE_WRITE
                | libc::IN_CREATE
                | libc::IN_DELETE
                | libc::IN_MOVED_FROM
                | libc::IN_MOVED_TO
                | libc::IN_ONLYDIR
                | ITSELF;
            // Again for those we know: a folder that was deleted and made again needs a new one.
            // SAFETY: the name ends with a zero and lives until the call is done.
            let number = unsafe { libc::inotify_add_watch(fd, name.as_ptr(), mask) };
            if number >= 0 {
                self.folders.insert(path, number);
            }
        }
    }

    /// Wait for the bell, the time or a change. Returns the folders with changes that matter.
    fn wait(&mut self, wake: &Wake, ms: c_int) -> Vec<PathBuf> {
        let mut polls = [wake.fd(), self.fd.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: there are two entries, as the 2 says. Both descriptors stay open: one is in `wake`, the other in `self`.
        unsafe { libc::poll(polls.as_mut_ptr(), 2, ms) };
        wake.calm();
        let mut changed = self.read();
        // Editors save in several steps, and somebody may be copying a whole folder.
        while !changed.is_empty() && !wake.stopped() {
            std::thread::sleep(Duration::from_millis(100));
            let more = self.read();
            if more.is_empty() {
                break;
            }
            changed.extend(more);
        }
        changed
    }

    fn read(&self) -> Vec<PathBuf> {
        let mut changed = vec![];
        let mut buffer = [0u64; 1024]; // 8 KB: room for many events.
        loop {
            // SAFETY: the kernel writes at most as many bytes as `buffer` has, and any bytes are valid numbers.
            let n = unsafe { libc::read(self.fd.as_raw_fd(), buffer.as_mut_ptr().cast(), size_of_val(&buffer)) };
            if n <= 0 {
                return changed;
            }
            // SAFETY: the call has written `n` bytes to the start of `buffer`: more than 0, and not more than it has. Nobody writes there while
            // `rest` is used.
            let mut rest = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), n as usize) };
            while rest.len() >= size_of::<libc::inotify_event>() {
                // SAFETY: `rest` is long enough, as the loop has checked. An event holds only numbers, so any bytes are a valid one, at any
                // address.
                let event = unsafe { rest.as_ptr().cast::<libc::inotify_event>().read_unaligned() };
                let (record, more) = rest.split_at(size_of::<libc::inotify_event>() + event.len as usize);
                rest = more;
                let name = record[size_of::<libc::inotify_event>()..].split(|b| *b == 0).next().unwrap_or_default();
                let name = Path::new(std::ffi::OsStr::from_bytes(name));
                let ours = name.extension().is_some_and(|e| e == "lua" || e == "js" || e == "toml") || event.mask & libc::IN_ISDIR != 0;
                let hidden = name.as_os_str().as_bytes().starts_with(b".");
                if let Some((path, _)) =
                    self.folders.iter().find(|(_, n)| **n == event.wd).filter(|_| ours && !hidden || event.mask & ITSELF != 0)
                {
                    changed.push(path.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::testing::{Limit, alone};
    use crate::{Http, User};

    /// The plugin “clock”, with a timer that is due every 30 minutes.
    fn clock(dir: &Path) -> (Arc<Background>, Job) {
        std::fs::create_dir_all(dir.join("clock")).unwrap();
        let toml = "id = 'clock'\nname = 'Clock'\nversion = '1'\napi = 1\nmain = 'main.lua'\n[[timer]]\nname = 'fetch'\nevery = '30m'\n";
        std::fs::write(dir.join("clock/plugin.toml"), toml).unwrap();
        let (db, work) = (Db::open(Some(&dir.join("plugins.sqlite"))).unwrap(), Duration::from_secs(1));
        let host = Host::new(dir.into(), None, vec![], User::default(), db, Http::default(), Path::new("/nowhere"), work).unwrap();
        host.switch(true);
        allow(&host);
        (Background::new(Arc::new(host)), Job { plugin: "clock".into(), kind: "timer", name: "fetch".into() })
    }
    fn allow(host: &Host) {
        host.decide(&host.plugin("clock").unwrap(), |c| (c.on, c.agreed) = (true, Some(Default::default()))).unwrap();
    }

    /// When the timer is due next. None: now.
    fn due(b: &Background, now: i64) -> Option<i64> {
        let next = b.timers(now);
        let waits = b.jobs.lock().unwrap().waiting.pop_front().is_some();
        assert_ne!(next.is_some(), waits);
        next
    }

    /// What is in memory is newer than what a full disk kept, also after the clock was set back.
    #[test]
    fn when_a_timer_ran_last() {
        let dir = std::env::temp_dir().join(format!("last-run-{}", std::process::id()));
        let (b, job) = clock(&dir);
        let host = &b.host;
        let due = |now| due(&b, now);
        let forgets = |at| host.db.ran("clock", "fetch", at);
        assert_eq!(due(10_000), None);
        b.ended(&job, 10_000, false);
        forgets(1000);
        assert_eq!([due(10_001), due(11_799), due(11_800)], [Some(11_800), Some(11_800), None]);
        b.ended(&job, 11_800, false);
        // Set back by some hours: it counts from then on.
        forgets(11_800);
        assert_eq!(due(5000), Some(6800));
        forgets(11_800);
        assert_eq!([due(5060), due(6800)], [Some(6800), None]);

        // Another one with this id has never run.
        host.forget("clock").unwrap();
        host.reload();
        assert_eq!(b.timers(6800), None);
        assert!(b.jobs.lock().unwrap().last.is_empty());
        allow(host);
        assert_eq!(due(6801), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// One whose plugin has used too much of the launcher waits in the line, and the next one goes first.
    #[test]
    fn who_starts_next() {
        let (mut jobs, pace) = (Jobs::default(), Pace::default());
        let job = |plugin: &str, kind| Job { plugin: plugin.into(), kind, name: "x".into() };
        let all =
            [job("slow", "timer"), job("much", "event"), job("slow", "event"), job("a", "event"), job("b", "timer"), job("a", "timer")];
        // Those that come again while they wait are the same ones.
        all.iter().chain(&all).for_each(|j| jobs.add(j.clone()));
        assert_eq!((jobs.waiting.len(), jobs.ready(&pace)), (6, vec![0, 1, 2, 3, 4, 5]));
        pace.uses("slow", Duration::from_millis(5400));
        pace.uses("much", Duration::from_secs(3));
        pace.uses("b", Duration::from_millis(20));
        assert_eq!(jobs.ready(&pace), [3, 4, 5, 1]);
        // One event of a plugin at a time.
        jobs.running.extend(jobs.waiting.remove(3));
        jobs.add(job("a", "event"));
        jobs.add(Job { name: "y".into(), ..job("a", "event") });
        assert_eq!((jobs.waiting.len(), jobs.ready(&pace)), (6, vec![3, 4, 1]));
        // And nothing else, when it has little left.
        pace.uses("a", Duration::from_secs(4));
        assert_eq!(jobs.ready(&pace), [3, 1]);
        jobs.running.clear();
        assert_eq!(jobs.ready(&pace), [3, 1, 4, 5]);
    }

    /// The same user has a launcher in two sessions, and both use the same database.
    #[test]
    fn a_timer_of_two_launchers() {
        let dir = std::env::temp_dir().join(format!("two-launchers-{}", std::process::id()));
        let ((one, job), (two, _)) = (clock(&dir), clock(&dir));
        assert_eq!([due(&one, 10_000), due(&two, 10_000)], [None, None]);
        one.ended(&job, 10_000, false);
        assert_eq!([due(&one, 10_001), due(&two, 10_001)], [Some(11_800), Some(11_800)]);
        // The other one is quicker this time, and then this one again.
        two.ended(&job, 11_800, false);
        assert_eq!([due(&one, 11_801), due(&two, 11_801)], [Some(13_600), Some(13_600)]);
        one.ended(&job, 13_600, false);
        assert_eq!([due(&one, 13_601), due(&two, 13_601)], [Some(15_400), Some(15_400)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Switched off in one session, its timers rest in the other one too, although that one hasn't heard of it.
    #[test]
    fn a_timer_that_was_switched_off_elsewhere() {
        let dir = std::env::temp_dir().join(format!("off-elsewhere-{}", std::process::id()));
        let ((one, job), (two, _)) = (clock(&dir), clock(&dir));
        assert_eq!(due(&two, 10_000), None);
        one.host.decide(&one.host.plugin("clock").unwrap(), |c| c.on = false).unwrap();
        two.run(&job);
        assert_eq!((two.host.db.notes("clock", 10), two.host.db.last_run("clock", "fetch")), (vec![], None));
        assert_eq!(two.host.plugin("clock").unwrap().status(), Status::Off);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Whether it may run can't be read, so it waits. It isn't due again at once.
    #[test]
    fn a_timer_without_its_permissions() {
        let dir = std::env::temp_dir().join(format!("no-choice-{}", std::process::id()));
        let (b, job) = clock(&dir);
        rusqlite::Connection::open(dir.join("plugins.sqlite")).unwrap().execute_batch("DROP TABLE choice").unwrap();
        b.run(&job);
        let now = time::now() as i64;
        assert!(b.timers(now).is_some_and(|next| next > now + RETRY / 2), "it is due again at once");
        assert_eq!(b.host.db.last_run("clock", "fetch"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// “Again in 5 minutes” stays that, also when the clock is set back meanwhile.
    #[test]
    fn another_try_after_the_clock_was_set_back() {
        let dir = std::env::temp_dir().join(format!("set-back-{}", std::process::id()));
        let (b, job) = clock(&dir);
        b.ended(&job, 60_000, true);
        assert_eq!(due(&b, 60_001), Some(60_300));
        // By 50,000 seconds. The time doesn't move along with each look at the clock.
        assert_eq!([due(&b, 10_001), due(&b, 10_061), due(&b, 10_301)], [Some(10_301), Some(10_301), None]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Without a file descriptor for it a run can't even begin.
    #[test]
    fn a_timer_without_a_file_descriptor() {
        if !alone("background::tests::a_timer_without_a_file_descriptor") {
            return;
        }
        let dir = std::env::temp_dir().join(format!("no-files-{}", std::process::id()));
        let (b, job) = clock(&dir);
        let none = Limit::no_files();
        b.run(&job);
        drop(none);
        let now = time::now() as i64;
        assert!(b.timers(now).is_some_and(|next| next > now + RETRY / 2), "it is due again at once");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn daily_times() {
        // 24 December 2026, 07:00 here.
        let morning = time::from(&serde_json::json!({ "year": 2026, "month": 12, "day": 24, "hour": 7 }), None).unwrap() as i64;
        let at = When::At(7 * 60 + 30);
        assert_eq!(at.next(morning), morning + 1800);
        // It ran on time, a second late, or was missed while the computer slept.
        assert_eq!(at.next(morning + 1800), morning + 1800 + 86400);
        assert_eq!(at.next(morning + 1801), morning + 1800 + 86400);
        assert!(at.next(morning - 3 * 86400) < morning);
        assert_eq!(When::Every(1800).next(morning), morning + 1800);
    }
}
