//! The commands `wallpaper` and `shader`, wallpapers among the search results, and everything the wallpaper process has to be told.
//! What happens on the open page is in `provider/events.rs`, and the theme with the colours of the wallpaper in `provider/theme.rs`.
mod backup;
mod events;
mod theme;

use crate::follow::{clock, followed, let_follow, numbers};
use crate::{
    Choice, Follow, Gallery, Look, Param, Saved, client, date,
    gallery::{Entry, is_shader},
    page, settings, size,
    thumbs::{self, Small},
    why,
};
use launcher_core::config::Config;
use launcher_core::ipc::Wallpaper;
use launcher_core::saved::undo::Keep;
use launcher_core::theme::Theme;
use launcher_core::{
    Action, Activation, Block, Call, CommandInfo, Engine, Event, Icon, Item, Kind, Line, Output, PageEvent, Provider, Query, Tone, paths,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

/// The provider's name in the engine.
pub const ID: &str = "shaders";
/// Below apps that match as well, above commands that only have the word in their description.
const NAMED: i32 = 595;
/// The user has typed "wallpaper" or "shader set", so it is one of these.
const LISTED: i32 = 1490;

#[derive(Default)]
pub struct Shaders {
    shared: Arc<Shared>,
    /// To the thread that talks to the wallpaper, because nothing here may wait for it. It ends when this is gone.
    jobs: OnceLock<Arc<Sender<Job>>>,
}

#[derive(Default)]
struct Shared {
    engine: OnceLock<Weak<Engine>>,
    /// The same, for what that thread and others find out themselves.
    jobs: OnceLock<Weak<Sender<Job>>>,
    gallery: Gallery,
    /// What the wallpaper remembers, somewhere else in tests.
    state: Option<PathBuf>,
    /// Every shader with its small picture.
    list: Mutex<Arc<Vec<(Entry, Small)>>>,
    /// What the list was made from.
    seen: Mutex<Option<(Stamp, Look)>>,
    /// The numbers of plugins as they are now, also for a wallpaper that starts later.
    values: Mutex<BTreeMap<String, f32>>,
    /// They have changed, and a job for that is on its way. No second one is needed.
    news: AtomicBool,
    /// Those that the wallpaper has kept from before this start. They count only for a moment, see `EARLY`.
    kept: Mutex<BTreeMap<String, f32>>,
    /// For the colours that a theme can have from the wallpaper.
    search: Mutex<theme::Search>,
    /// The wallpaper hasn't got the theme in use yet, see `tell_theme`.
    owed: AtomicBool,
    /// The theme that it got last. The settings can change again between a look at them and what is said.
    told: Mutex<Option<Theme>>,
    monitors: Mutex<Vec<Monitor>>,
    /// The window was opened since they were looked up.
    old_monitors: AtomicBool,
    /// Only one thread may start the process.
    starting: Mutex<()>,
    /// It has crashed before, and was started again.
    crashed: AtomicBool,
    /// The small pictures that were asked for last.
    pictured: Mutex<Vec<PathBuf>>,
    page: Mutex<Option<page::State>>,
    wishes: Mutex<Wishes>,
}

/// What the page wants to show next, by monitor.
#[derive(Default)]
struct Wishes {
    next: BTreeMap<Option<String>, Choice>,
    /// A thread is at work on them.
    busy: bool,
}

type Stamp = Vec<(PathBuf, Option<std::time::SystemTime>)>;

/// As `launcher-wallpaper monitors` prints it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Monitor {
    pub name: String,
    /// In pixels, the way it is turned.
    pub width: u32,
    pub height: u32,
}

enum Job {
    Settings(Arc<Config>),
    /// The window has opened or closed. What is true now counts, not the order in which these arrive.
    Window,
    Monitors,
    /// The numbers of plugins have changed. What they are when this is done counts.
    Values,
    /// Another wallpaper is on, or another photo, or its file has changed.
    Colours,
}

/// At most ten times a second the wallpaper hears of new numbers. It goes there softly anyway, and a plugin can give thousands.
const BETWEEN: Duration = Duration::from_millis(100);
/// So long after the start of the launcher the numbers from before still count. By then each plugin that gives one at the start has had its turn, and a
/// wallpaper with three boats for three todos doesn't lose them for a moment at each login.
const EARLY: Duration = Duration::from_secs(10);

const NOT_STARTED: &str = "The wallpaper couldn't be started. The page “wallpaper” tries again";

/// Puts off the job for the numbers until its time has come. The others don't wait for it.
#[derive(Default)]
struct Pace {
    /// When the wallpaper heard of numbers.
    last: Option<Instant>,
    /// There are new ones.
    waits: bool,
    /// Then those from before the start are over.
    early: Option<Instant>,
}

impl Pace {
    /// None: the launcher ends.
    fn next(&mut self, todo: &Receiver<Job>) -> Option<Job> {
        loop {
            let paced = self.waits.then(|| self.last.map_or_else(Instant::now, |last| last + BETWEEN));
            let job = match paced.into_iter().chain(self.early).min() {
                None => todo.recv().ok()?,
                Some(at) if at <= Instant::now() => {
                    let early = self.early.filter(|early| *early > Instant::now());
                    *self = Pace { last: Some(Instant::now()), waits: false, early };
                    return Some(Job::Values);
                }
                Some(at) => match todo.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return None,
                },
            };
            match job {
                Job::Values => self.waits = true,
                other => return Some(other),
            }
        }
    }
}

impl Shaders {
    /// Whether somebody is there who does it.
    fn tell(&self, job: Job) -> bool {
        self.jobs.get().is_some_and(|jobs| jobs.send(job).is_ok())
    }
}

impl Provider for Shaders {
    fn id(&self) -> &str {
        ID
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.shared.engine.set(engine);
        let (jobs, todo) = channel();
        let shared = self.shared.clone();
        if std::thread::Builder::new().name("wallpaper".into()).spawn(move || shared.work(&todo)).is_ok() {
            let jobs = Arc::new(jobs);
            let _ = self.shared.jobs.set(Arc::downgrade(&jobs));
            let _ = self.jobs.set(jobs);
        }
    }
    fn configure(&self, config: &Arc<Config>) {
        self.tell(Job::Settings(config.clone()));
    }
    fn values(&self, values: &BTreeMap<String, f32>) {
        launcher_core::lock(&self.shared.values).clone_from(values);
        // Before the start nobody is there yet. It looks at the numbers itself then.
        if !self.shared.news.swap(true, SeqCst) && !self.tell(Job::Values) {
            self.shared.news.store(false, SeqCst);
        }
    }
    fn opened(&self) {
        self.tell(Job::Window);
    }
    fn closed(&self) {
        self.tell(Job::Window);
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [
            (
                "wallpaper",
                "[<name>|<picture>|off] [on <monitor>]",
                "Opens the gallery, or shows a shader or picture right away: “wallpaper koi speed=0.5”",
            ),
            (
                "shader",
                "list | set <setting>=<value> | follow <setting> <value> | play <name> | export <name>",
                "Shaders: all of them, settings of the wallpaper and what they follow, one that plays once, and images made from them",
            ),
        ]
        .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
        .into()
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let text = query.text.trim().to_lowercase();
        let named = |words: &str| text.strip_prefix(words).filter(|rest| rest.is_empty() || rest.starts_with(' ')).map(str::trim);
        let (wanted, score) = match named("wallpaper") {
            Some(rest) => (rest, LISTED),
            None if text.chars().count() >= 3 => (text.as_str(), NAMED),
            None => return vec![],
        };
        let shared = &self.shared;
        let list = shared.list.lock().unwrap().clone();
        let mut found: Vec<(usize, u32, &(Entry, Small))> = list
            .iter()
            .filter_map(|e| {
                let at = matches(&e.0, wanted)?;
                Some((at.0, at.1, e))
            })
            .collect();
        found.sort_by_key(|f| f.0);
        if score == LISTED && shared.old_monitors.swap(false, Relaxed) {
            self.tell(Job::Monitors);
        }
        let monitors = shared.monitors.lock().unwrap().clone();
        let letters = wanted.chars().count() as u32;
        let mut items: Vec<Item> = found
            .iter()
            .enumerate()
            .map(|(i, (_, at, e))| {
                let matched = if wanted.is_empty() || *at == u32::MAX { vec![] } else { (*at..at + letters).collect() };
                Item { matched, score: score - i as i32, ..item(e, &monitors) }
            })
            .collect();
        if score == LISTED && "off".starts_with(wanted) {
            items.push(Item { score: score - items.len() as i32, ..off() });
        }
        if found.iter().any(|(_, _, (e, small))| e.header.draws_alone() && !small.path.exists()) {
            shared.clone().picture();
        }
        items
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let args: Vec<&str> = call.args.iter().map(String::as_str).collect();
        match (call.name.as_str(), args.as_slice()) {
            ("wallpaper", []) => self.shared.open_page(call.activation.press),
            ("shader", [] | ["list"]) => self.shared.show_list(out),
            ("wallpaper", args) | ("shader", ["set", args @ ..]) => self.shared.set(args, out),
            ("shader", ["export", args @ ..]) => self.shared.export(args, out),
            ("shader", ["follow", args @ ..]) => self.shared.follow(args, out),
            ("shader", ["play", args @ ..]) => self.shared.play(args, out),
            (_, [other, ..]) => Err(format!("“shader {other}” isn't a command. There are: shader list, set, follow, play and export")),
            _ => Err("This can't be run".into()),
        }
    }

    fn page_event(&self, _page: u64, event: PageEvent, _: &Activation) {
        self.shared.page_event(event);
    }

    fn save(&self, folder: &Path) -> Result<Option<String>, String> {
        self.shared.save_in(folder)
    }
    fn look(&self, folder: &Path) -> Result<Vec<launcher_core::Found>, String> {
        self.shared.look_in(folder)
    }
    fn restore(&self, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
        self.shared.restore_from(folder, wanted, keep)
    }
    fn undo(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        self.shared.undo_from(from, keep)
    }
}

/// How well a shader fits, lower is better, and where in the title. A name that fits only by its short form has no place.
fn matches(e: &Entry, wanted: &str) -> Option<(usize, u32)> {
    let title = e.title.to_lowercase();
    if wanted.is_empty() || title.starts_with(wanted) {
        return Some((0, 0));
    }
    if e.id.replace(['-', '_'], " ").starts_with(&wanted.replace(['-', '_'], " ")) {
        return Some((1, u32::MAX));
    }
    let word = title.match_indices(wanted).find(|(i, _)| title[..*i].ends_with(' '))?;
    Some((2, title[..word.0].chars().count() as u32))
}

fn item((e, small): &(Entry, Small), monitors: &[Monitor]) -> Item {
    let line = format!("wallpaper {}", e.id);
    // One that needs a picture waits for its path.
    let action = if e.header.needs_photo { Action::Fill("wallpaper ~/".into()) } else { Action::Run(line.clone()) };
    let mut more: Vec<(String, Action)> = vec![];
    if !e.header.needs_photo {
        if monitors.len() > 1 {
            more.extend(monitors.iter().map(|m| (format!("Only on {}", m.name), Action::Run(format!("{line} on {}", m.name)))));
        }
        more.push(("Save as an image".into(), Action::Run(format!("shader export {}", e.id))));
    }
    Item {
        id: format!("shader:{}", e.id),
        title: e.title.clone(),
        subtitle: String::new(),
        kind: Kind::Wallpaper,
        matched: vec![],
        score: 0,
        action,
        more,
        icon: if small.path.exists() { Icon::File(small.path.clone()) } else { Icon::Builtin("command".into()) },
        choice: Default::default(),
        provider: String::new(),
    }
}

fn off() -> Item {
    Item {
        id: "shader:off".into(),
        title: "No wallpaper".into(),
        subtitle: "Turns it off on every monitor".into(),
        icon: Icon::Builtin("command".into()),
        kind: Kind::Wallpaper,
        matched: vec![],
        score: 0,
        action: Action::Run("wallpaper off".into()),
        more: vec![],
        choice: Default::default(),
        provider: String::new(),
    }
}

/// "~/x" as the shell has it, and anything else from the home folder, where a launcher has no better place to start.
pub(crate) fn full(path: &str) -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    match path.strip_prefix('~') {
        Some("") => home,
        Some(rest) if rest.starts_with('/') => home.join(&rest[1..]),
        _ => home.join(path),
    }
}

/// What people call a shader, a picture or a colour, as `Gallery::find` wants it.
fn spec(list: &[(Entry, Small)], words: &[&str]) -> Option<String> {
    let text = words.join(" ");
    if let [one] = words {
        if one.starts_with("color:") || one.starts_with('#') {
            return Some(format!("color:{}", one.trim_start_matches("color:")));
        }
        let path = one.strip_prefix("photo:").unwrap_or(one);
        if path.contains('/') || path != *one {
            let file = full(path);
            return Some(if is_shader(&file) { file.to_string_lossy().into_owned() } else { format!("photo:{}", file.display()) });
        }
    }
    let same = |e: &&(Entry, Small)| e.0.id == text || e.0.id == text.replace(' ', "-") || e.0.title.eq_ignore_ascii_case(&text);
    list.iter().find(same).map(|e| e.0.id.clone())
}

impl Shared {
    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.get()?.upgrade()
    }

    fn saved(&self) -> Saved {
        Saved::load(&self.file())
    }

    fn file(&self) -> PathBuf {
        self.state.clone().unwrap_or_else(Saved::path)
    }

    /// The same before the first wallpaper is started. A file that can't be read looks as if nobody had chosen one, so none would start,
    /// and nobody would say why the screen stays empty. While none runs, nobody else writes the file, so it can be put aside here.
    fn open_saved(&self) -> Saved {
        let _one = self.starting.lock().unwrap();
        if client::running() {
            return self.saved();
        }
        let (saved, damaged) = Saved::open(&self.file());
        if let Some((text, engine)) = damaged.zip(self.engine()) {
            let then = "There is no wallpaper until you choose one on the page “wallpaper”.";
            engine.notice("wallpaper", [text.as_str(), then].map(|l| Line::toned(l, Tone::Warn)).into());
            self.trouble(Some("There is no wallpaper until you choose one: its file couldn't be read"));
        }
        saved
    }

    /// The thread that keeps the wallpaper up to date.
    fn work(self: Arc<Shared>, todo: &Receiver<Job>) {
        let mut config: Option<Arc<Config>> = None;
        let mut told = String::new();
        let mut pace = Pace::default();
        while let Some(job) = pace.next(todo) {
            match job {
                Job::Settings(new) => {
                    self.read_shaders(&new);
                    self.keep();
                    // The colours first, if they are known, or the wallpaper would fade to the plain ones and then to its own.
                    self.colours(&new);
                    let new = self.engine().map_or(new, |e| e.config());
                    match config.replace(new.clone()) {
                        None => {
                            self.begin(&new);
                            pace.early = (!launcher_core::lock(&self.kept).is_empty()).then(|| Instant::now() + EARLY);
                        }
                        Some(old) if client::running() => {
                            if self.owed.load(Relaxed) || launcher_core::lock(&self.told).as_ref() != Some(&new.theme) {
                                self.tell_theme();
                            }
                            if old.wallpaper != new.wallpaper {
                                self.say(&Wallpaper::Power { power: new.wallpaper.clone() });
                            }
                        }
                        Some(_) => {}
                    }
                }
                Job::Window => {
                    if client::running() {
                        self.say(&self.pause_or_resume());
                    }
                    if let Some(c) = config.as_ref().filter(|_| self.engine().is_some_and(|e| e.visible())) {
                        self.why_another(&mut told);
                        self.read_shaders(c); // A shader file may be new.
                        self.keep();
                        self.old_monitors.store(true, Relaxed);
                    }
                }
                Job::Monitors => drop(self.look_at_monitors()),
                Job::Values => {
                    // Before they are read: what changes from now on needs another job.
                    self.news.store(false, SeqCst);
                    if pace.early.is_none() {
                        launcher_core::lock(&self.kept).clear();
                    }
                    if client::running() {
                        self.say(&Wallpaper::Values { values: self.numbers() });
                    }
                    let known = self.page.lock().unwrap().is_some().then(|| self.known());
                    if let Some(known) = known {
                        self.update(|p| if p.new_values(known) { vec![p.preview(), p.settings()] } else { vec![] });
                    }
                }
                Job::Colours => {
                    config.iter().for_each(|c| self.colours(c));
                    if self.owed.load(Relaxed) {
                        self.tell_theme();
                    }
                }
            }
        }
    }

    /// For news that nobody waits for. An error has no place to go: the wallpaper says what is wrong when the user asks for something.
    fn say(&self, message: &Wallpaper) {
        let _ = client::ask(message);
    }

    /// A wallpaper that doesn't work any more has another one in its place since the last start. Says why, once.
    fn why_another(&self, told: &mut String) {
        let status = client::ask(&Wallpaper::Status).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or_default();
        let another = status["screens"].as_array().is_some_and(|all| all.iter().any(|s| s["instead"] == true));
        let why = status["error"].as_str().filter(|_| another).unwrap_or_default();
        if !why.is_empty()
            && why != told.as_str()
            && let Some(engine) = self.engine()
        {
            let first = "Your wallpaper doesn't work, so another one is on for now:";
            engine.notice("wallpaper", [first].into_iter().chain(why.lines().take(5)).map(|l| Line::toned(l, Tone::Warn)).collect());
        }
        *told = why.into();
    }

    /// The blurred window lies over the wallpaper, and blurring a moving picture costs more than the picture itself.
    fn pause_or_resume(&self) -> Wallpaper {
        let why = "panel".into();
        if self.engine().is_some_and(|e| e.visible()) { Wallpaper::Pause { why } } else { Wallpaper::Resume { why } }
    }

    /// At the start of the launcher: finds the wallpaper that still runs, or starts the one the user has chosen.
    fn begin(self: &Arc<Shared>, config: &Config) {
        let running = client::running();
        let status: Option<Value> =
            running.then(|| client::ask(&Wallpaper::Status).ok()).flatten().and_then(|s| serde_json::from_str(&s).ok());
        let mut kept = status.as_ref().map_or_else(|| self.saved().values, |s| floats(&s["values"]));
        // The others it finds out itself.
        kept.retain(|name, v| name.contains('.') && v.is_finite());
        *launcher_core::lock(&self.kept) = kept;
        if running {
            // After an update the old version would stay until the next login.
            let theirs = status.and_then(|s| Some(PathBuf::from(s["program"].as_str()?)));
            match client::program().canonicalize() {
                Ok(ours) if theirs.is_some_and(|t| t != ours) => client::quit(),
                // One that crashed while its window was open has left the wallpaper paused.
                _ => return self.greet(config),
            }
        }
        if self.open_saved().any() && self.ensure(config).is_err() {
            self.trouble(Some(NOT_STARTED));
        }
    }

    fn greet(&self, config: &Config) {
        self.tell_theme();
        self.say(&Wallpaper::Power { power: config.wallpaper.clone() });
        self.say(&self.pause_or_resume());
        // Also when there are none: it may still have one of a plugin that is gone.
        self.say(&Wallpaper::Values { values: self.numbers() });
    }

    /// The numbers of plugins. These are all that there are now: one that isn't among them was taken back.
    fn numbers(&self) -> BTreeMap<String, f32> {
        let mut all = launcher_core::lock(&self.kept).clone();
        all.extend(launcher_core::lock(&self.values).clone());
        all
    }

    /// All values there are: what the wallpaper finds out itself, if it runs, the time of day, and what plugins say.
    fn known(&self) -> BTreeMap<String, f32> {
        let mut all: BTreeMap<String, f32> = clock(date(None)[3]).map(|(name, v)| (name.to_string(), v)).into();
        let status = client::ask(&Wallpaper::Status).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or_default();
        // Those of plugins may have changed since it heard of them.
        all.extend(floats(&status["values"]).into_iter().filter(|(name, _)| !name.contains('.')));
        all.extend(self.numbers());
        all
    }

    /// What the window shows as long as there is no wallpaper although the user has chosen one.
    fn trouble(&self, text: Option<&str>) {
        if let Some(engine) = self.engine() {
            engine.trouble("wallpaper", text.map(|t| Line::toned(t, Tone::Warn)));
        }
    }

    /// Starts the wallpaper process if there is none. It stays when the launcher ends.
    fn ensure(self: &Arc<Shared>, config: &Config) -> Result<(), String> {
        let _one = self.starting.lock().unwrap();
        if client::running() {
            self.trouble(None);
            return Ok(());
        }
        let program = client::program();
        let fail = |e: std::io::Error| format!("Can't start {}: {}", program.display(), why(&e));
        let mut command = Command::new(&program);
        command.arg("run").stdin(Stdio::null()).stdout(Stdio::null());
        // SAFETY: setsid may be called between fork and exec.
        unsafe { command.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
        let mut child = command.spawn().map_err(fail)?;
        let start = Instant::now();
        while !client::running() {
            if let Some(status) = child.try_wait().map_err(fail)?.filter(|_| !client::running()) {
                return Err(format!("The wallpaper ended right away ({status}). “{} run” in a terminal says why", program.display()));
            }
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The wallpaper didn't start within 5 seconds".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.trouble(None); // Before anybody can say that it has ended.
        // Somebody has to take note when it ends one day.
        let shared = self.clone();
        let _ = std::thread::Builder::new().name("wallpaper-end".into()).spawn(move || match child.wait() {
            Ok(status) if crashed(&status) => shared.start_again(status),
            // Ours also ends when somebody else has started one at the same moment.
            Ok(status) if never_began(&status, start.elapsed()) && !client::running() => shared.trouble(Some(NOT_STARTED)),
            _ => {}
        });
        self.greet(config);
        Ok(())
    }

    /// After a crash the background would stay empty without a word. Only once, because the next crash may take less time than the start.
    fn start_again(self: &Arc<Shared>, status: ExitStatus) {
        let Some(engine) = self.engine().filter(|_| self.saved().any()) else { return };
        const OFF: &str = "The wallpaper crashed, and there is none now. Choose one on the page “wallpaper”";
        let text = if self.crashed.swap(true, Relaxed) {
            self.trouble(Some(OFF));
            "The wallpaper crashed again, so it stays off now. Choose one on the page “wallpaper” to start it.".into()
        } else {
            match self.ensure(&engine.config()) {
                Ok(()) => "The wallpaper crashed and was started again.".into(),
                Err(e) => {
                    self.trouble(Some(OFF));
                    format!("The wallpaper crashed and couldn't start again: {e}")
                }
            }
        };
        engine.notice("wallpaper", vec![Line::toned(&text, Tone::Warn), Line::toned(&format!("How it ended: {status}"), Tone::Dim)]);
    }

    /// Reads the shaders, if there is something new.
    fn read_shaders(self: &Arc<Shared>, config: &Config) {
        let look = Look::from(&steady(&config.theme));
        let now = Some((self.gallery.stamp(), look.clone()));
        // Held to the end: whoever asks meanwhile wants the new list.
        let mut seen = self.seen.lock().unwrap();
        if *seen == now {
            return;
        }
        *seen = now;
        let entries = self.gallery.list().into_iter();
        let list = entries.filter_map(|e| Some((e.clone(), Small::find(&self.gallery, &e.id, &look)?))).collect();
        *self.list.lock().unwrap() = Arc::new(list);
        self.search_again();
        let mut page = self.page.lock().unwrap();
        if let (Some(state), Some(engine)) = (page.as_mut(), self.engine()) {
            state.new_list(self.shaders(&self.saved(), &look));
            engine.page(ID, state.page());
            drop(page);
            self.clone().picture();
        }
    }

    /// There is something else to find now, or a picture for it.
    fn search_again(&self) {
        if let Some(engine) = self.engine().filter(|e| e.visible()) {
            engine.search_again();
        }
    }

    /// The search results show the pictures as files.
    fn keep(&self) {
        self.list.lock().unwrap().iter().for_each(|e| e.1.keep());
    }

    /// Has the missing small pictures made, once for each set of shaders and photos, and each theme.
    fn picture(self: Arc<Shared>) {
        let Some(engine) = self.engine() else { return };
        let theme = steady(&engine.config().theme);
        drop(engine);
        let others = self.page.lock().unwrap().as_ref().map(page::State::others).unwrap_or_default();
        let of_others = others.iter().filter_map(|o| Small::find(&self.gallery, o, &Look::from(&theme)));
        let wanted: Vec<PathBuf> =
            self.list.lock().unwrap().iter().map(|e| e.1.clone()).chain(of_others).filter(|s| !s.is_builtin()).map(|s| s.path).collect();
        if std::mem::replace(&mut *self.pictured.lock().unwrap(), wanted.clone()) == wanted {
            return;
        }
        let _ = std::thread::Builder::new().name("pictures".into()).spawn(move || {
            let _ = thumbs::request(&self.gallery, &theme, &others, || {
                self.search_again();
                self.update(|p| if p.new_pictures() { vec![p.gallery()] } else { vec![] });
            });
        });
    }

    fn look_at_monitors(&self) -> Vec<Monitor> {
        let found = Command::new(client::program()).arg("monitors").stdin(Stdio::null()).stderr(Stdio::null()).output();
        let found = found.ok().and_then(|o| serde_json::from_slice::<Vec<Monitor>>(&o.stdout).ok()).unwrap_or_default();
        *self.monitors.lock().unwrap() = found.clone();
        found
    }

    fn show_list(self: &Arc<Shared>, out: &Output) -> Result<(), String> {
        let saved = self.saved();
        let name = |c: &Choice| if c.off() { "none".into() } else { c.shader.clone() };
        let mut now: Vec<String> = saved.all.iter().map(|c| format!("Wallpaper: {}", name(c))).collect();
        now.extend(saved.monitors.iter().map(|(m, c)| format!("On {m}: {}", name(c))));
        out.text(&if now.is_empty() { "No wallpaper yet. Enter on one of these shows it.".into() } else { now.join("\n") });
        let engine = self.engine().ok_or("The launcher is about to end")?;
        let monitors = self.monitors.lock().unwrap().clone();
        let items = || {
            let list = self.list.lock().unwrap().clone();
            Block::List(list.iter().map(|e| item(e, &monitors)).collect())
        };
        let block = out.block(items());
        // The first time, those of the user's own shaders take a moment.
        thumbs::request(&self.gallery, &steady(&engine.config().theme), &[], || out.set(block, items()))
    }

    fn set(self: &Arc<Shared>, args: &[&str], out: &Output) -> Result<(), String> {
        let engine = self.engine().ok_or("The launcher is about to end")?;
        let (args, output) = match args {
            [args @ .., "on", monitor] => (args, Some(monitor.to_string())),
            _ => (args, None),
        };
        let mut photo = args.iter().find_map(|a| a.strip_prefix("photo=")).map(full);
        let args = args.iter().filter(|a| !a.starts_with("photo="));
        let (pairs, words): (Vec<&str>, Vec<&str>) = args.partition(|a| a.contains('=') && !a.contains('/'));
        let saved = self.saved();
        let message = if words == ["off"] {
            if !saved.any() {
                return Err("There is no wallpaper to turn off".into());
            }
            Choice { shader: "off".into(), ..Choice::default() }.message(output)
        } else if words.is_empty() {
            // Settings for what is on now. The others stay as they are.
            let mut now = current(&saved, output.as_deref())?.clone();
            let new = settings(&self.gallery.find(&now.shader)?.header(), &pairs)?;
            // A number ends what a setting follows.
            now.follow.retain(|name, _| !new.contains_key(name));
            now.params.extend(new);
            now.photo = photo.take().or(now.photo);
            now.message(output)
        } else {
            let shader = spec(&self.list.lock().unwrap(), &words);
            let shader =
                shader.ok_or_else(|| format!("There is no wallpaper called “{}”. “wallpaper” alone shows them all", words.join(" ")))?;
            let params = settings(&self.gallery.find(&shader)?.header(), &pairs)?;
            Choice { shader, params, photo, ..Choice::default() }.message(output)
        };
        drop(engine);
        self.put_on(&message, out)
    }

    fn put_on(self: &Arc<Shared>, message: &Wallpaper, out: &Output) -> Result<(), String> {
        let problems = self.show(message)?;
        if !problems.is_empty() {
            out.text(&problems);
        }
        let saved = self.saved();
        self.update(|p| {
            p.new_saved(saved);
            vec![p.gallery()]
        });
        Ok(())
    }

    /// `shader follow`, `shader follow boats todo.open`, `shader follow speed battery * 0.02`, `shader follow speed off`.
    fn follow(self: &Arc<Shared>, args: &[&str], out: &Output) -> Result<(), String> {
        let (args, output) = match args {
            [args @ .., "on", monitor] => (args, Some(monitor.to_string())),
            _ => (args, None),
        };
        let mut now = current(&self.saved(), output.as_deref())?.clone();
        let (header, known) = (self.gallery.find(&now.shader)?.header(), self.known());
        let Some((name, words)) = args.split_first() else {
            if header.params.is_empty() {
                return Err("This wallpaper has no settings that could follow something".into());
            }
            let numbers = numbers(&header, &now.params, &now.follow, &known);
            let row = |p: &Param| {
                let follows = followed(p, &now.params, &now.follow).map(|f| f.to_string()).unwrap_or_default();
                vec![p.id.clone(), numbers.get(&p.id).map(|v| short(*v)).unwrap_or_default(), follows]
            };
            let head = ["Setting", "Now", "Follows"].map(String::from).into();
            out.block(Block::Table { head, rows: header.params.iter().map(row).collect() });
            let known: Vec<String> = known.iter().take(100).map(|(name, v)| format!("{name} {}", short(*v))).collect();
            out.dim(&format!("Values now: {}.", known.join(", ")));
            let first = &header.params[0].id;
            out.dim(&format!("“shader follow {first} battery” lets one follow a value, and “shader follow {first} off” ends it."));
            return Ok(());
        };
        let Some(p) = header.params.iter().find(|p| p.id == *name) else {
            let names: Vec<&str> = header.params.iter().map(|p| p.id.as_str()).collect();
            return Err(format!("This wallpaper has no setting “{name}”, only {}", names.join(", ")));
        };
        let to = match words {
            [] => Some(p.follow.clone().ok_or_else(|| format!("What should it follow? For example: shader follow {name} battery"))?),
            ["off"] => None,
            words => {
                let text = words.join(" ");
                let wrong = || format!("“{text}” isn't something to follow. It looks like battery, todo.open, or battery * 0.02 + 1");
                Some(Follow::plain(&text, p).ok_or_else(wrong)?)
            }
        };
        let said = match &to {
            Some(f) if known.contains_key(&f.value) => format!("{name} follows {f}."),
            Some(f) => format!("{name} will follow {f} as soon as there is such a value."),
            None => format!("{name} follows nothing now."),
        };
        let_follow(&mut now, p, to);
        self.put_on(&now.message(output), out)?;
        out.text(&said);
        Ok(())
    }

    /// `shader play hearts`: over the wallpaper, once.
    fn play(self: &Arc<Shared>, args: &[&str], out: &Output) -> Result<(), String> {
        let mut photo = args.iter().find_map(|a| a.strip_prefix("photo=")).map(full);
        let args = args.iter().filter(|a| !a.starts_with("photo="));
        let (pairs, words): (Vec<&str>, Vec<&str>) = args.partition(|a| a.contains('=') && !a.contains('/'));
        let list = self.list.lock().unwrap().clone();
        let Some(shader) = spec(&list, &words).filter(|_| !words.is_empty()) else {
            let all: Vec<&str> = list.iter().filter(|e| e.0.header.once.is_some()).map(|e| e.0.id.as_str()).collect();
            let there =
                if all.is_empty() { "There is none yet: it is one with “// @once 6” in its file".into() } else { all.join(", ") };
            return Err(format!("Which one that plays once? {there}"));
        };
        let header = self.gallery.find(&shader)?.header();
        if header.once.is_none() {
            return Err(format!(
                "“{}” doesn't play once, it goes on for ever. “wallpaper {}” puts it on",
                words.join(" "),
                words.join(" ")
            ));
        }
        if !self.saved().any() {
            return Err("It plays over the wallpaper, and there is none. “wallpaper koi” shows one".into());
        }
        let engine = self.engine().ok_or("The launcher is about to end")?;
        self.ensure(&engine.config())?;
        let problems = client::ask(&Wallpaper::Play { params: settings(&header, &pairs)?, shader, photo: photo.take() })?;
        if !problems.is_empty() {
            out.text(&problems);
        }
        // Behind the window nobody would see it, and the wallpaper stands still.
        engine.send(Event::Hide);
        Ok(())
    }

    /// Has the wallpaper show something else, and says what is wrong with it.
    fn show(self: &Arc<Shared>, message: &Wallpaper) -> Result<String, String> {
        let engine = self.engine().ok_or("The launcher is about to end")?;
        self.ensure(&engine.config())?;
        let problems = client::ask(message)?;
        // Nothing left to show. What the file says doesn't count for one that couldn't be saved.
        if matches!(message, Wallpaper::Set { shader, .. } if shader == "off") && !self.saved().any() {
            client::quit();
        }
        self.other_colours(&engine);
        Ok(problems)
    }

    /// All shaders, and those from elsewhere that are on now.
    fn shaders(&self, saved: &Saved, look: &Look) -> Vec<(Entry, Small)> {
        let mut list = self.list.lock().unwrap().to_vec();
        for c in saved.all.iter().chain(saved.monitors.values()).filter(|c| !c.off() && !c.shader.starts_with("photo:")) {
            if !list.iter().any(|e| e.0.id == c.shader)
                && let (Ok(source), Some(small)) = (self.gallery.find(&c.shader), Small::find(&self.gallery, &c.shader, look))
            {
                let entry = Entry { id: c.shader.clone(), title: name(&c.shader), header: source.header(), path: source.path };
                list.insert(0, (entry, small));
            }
        }
        list
    }

    // ---------- images ----------

    fn export(&self, args: &[&str], out: &Output) -> Result<(), String> {
        let engine = self.engine().ok_or("The launcher is about to end")?;
        let (mut words, mut pass, mut file, mut sizes) = (vec![], vec![], None, vec![]);
        let mut args = args.iter();
        while let Some(&arg) = args.next() {
            let mut value = || args.next().copied().ok_or_else(|| format!("{arg} needs a value"));
            match arg {
                "-o" => file = Some(full(value()?)),
                "--size" => sizes.push(size(value()?)?),
                "--at" | "--hour" => pass.extend([arg.to_string(), value()?.to_string()]),
                "--photo" => pass.extend([arg.to_string(), full(value()?).to_string_lossy().into_owned()]),
                "--transparent" => pass.push(arg.into()),
                a if a.starts_with('-') => {
                    return Err(format!("“{a}” isn't known. There are -o, --size, --at, --hour, --photo and --transparent"));
                }
                a if a.contains('=') && !a.contains('/') => pass.extend(["--param".into(), a.to_string()]),
                a => words.push(a),
            }
        }
        if words.is_empty() {
            return Err("Which shader? For example: shader export koi --size 3840x2160 -o koi.png".into());
        }
        let shader = spec(&self.list.lock().unwrap(), &words);
        let shader = shader.ok_or_else(|| format!("There is no shader called “{}”. “shader list” shows them all", words.join(" ")))?;
        if sizes.is_empty() {
            // One image for each monitor, exactly its size.
            sizes = self.look_at_monitors().iter().map(|m| (m.width, m.height)).collect();
            sizes.sort();
            sizes.dedup();
        }
        if sizes.is_empty() {
            sizes.push((1920, 1080));
        }
        let theme = serde_json::to_string(&engine.config().theme).map_err(|e| e.to_string())?;
        // An image has the colours of the theme, as the wallpaper itself.
        for (w, h) in &sizes {
            let size = format!("{w}x{h}");
            let to = target(file.as_deref(), &shader, &size, sizes.len() > 1);
            let mut command = Command::new(client::program());
            command.args(["export", &shader, "--size", &size, "--theme", &theme, "-o"]).arg(&to).args(&pass);
            let child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
            let mut child = child.map_err(|e| format!("Can't start {}: {}", client::program().display(), why(&e)))?;
            let mut errors = child.stderr.take().unwrap();
            let child = Arc::new(Mutex::new(child));
            let stop = child.clone();
            out.on_stop(move || drop(stop.lock().unwrap().kill()));
            let mut error = String::new();
            let _ = errors.read_to_string(&mut error);
            let ok = child.lock().unwrap().wait().is_ok_and(|s| s.success());
            if out.stopped() {
                return Ok(());
            }
            if !ok {
                return Err(if error.trim().is_empty() { "The image wasn't finished".into() } else { error.trim().into() });
            }
            out.block(Block::Image(to.clone()));
            out.dim(&format!("{size}, {}", to.display()));
        }
        Ok(())
    }
}

/// What is on now, on one monitor or on any.
fn current<'a>(saved: &'a Saved, output: Option<&str>) -> Result<&'a Choice, String> {
    let now = match output {
        Some(o) => saved.wanted(o),
        None => saved.all.as_ref().filter(|c| !c.off()).or(saved.monitors.values().find(|c| !c.off())),
    };
    now.ok_or_else(|| "There is no wallpaper yet. “wallpaper koi” shows one".into())
}

/// The small pictures of the shaders don't take part when the theme has the colours of the wallpaper: with each new wallpaper all of them would
/// have to be drawn again.
fn steady(theme: &Theme) -> Theme {
    if theme.follows.wallpaper { Theme::plain(theme.light) } else { theme.clone() }
}

fn floats(values: &Value) -> BTreeMap<String, f32> {
    values.as_object().into_iter().flatten().filter_map(|(name, v)| Some((name.clone(), v.as_f64()? as f32))).collect()
}

/// A number for people: 0.25, and not 0.25000012.
fn short(v: f32) -> String {
    let text = format!("{v:.2}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').into() } else { text }
}

/// Whether the wallpaper process ended against its will: killed by a signal, with the code of a panic, or after a reset of the graphics
/// card. After `quit` and a signal to end the code is 0. With 1 it has said why, and that is mostly a compositor that is gone, because the
/// user logs out.
fn crashed(status: &ExitStatus) -> bool {
    status.signal().is_some() || matches!(status.code(), Some(101 | client::NOT_BACK))
}

/// Whether it had answered already, and then found no screen or no graphics card: it listens before it looks for them.
fn never_began(status: &ExitStatus, after: Duration) -> bool {
    status.code() == Some(1) && after < Duration::from_secs(10)
}

/// Where an image goes. Without a name into the pictures folder, and never over another file there.
fn target(asked: Option<&Path>, shader: &str, size: &str, several: bool) -> PathBuf {
    if let Some(file) = asked {
        let mut file = file.to_path_buf();
        if file.is_dir() {
            file.push(format!("{}-{size}.png", name(shader)));
        } else if several {
            file.set_file_name(format!("{}-{size}.png", file.file_stem().unwrap_or_default().to_string_lossy()));
        }
        return file;
    }
    let folder = [full("~/Pictures"), full("~")].into_iter().find(|p| p.is_dir()).unwrap_or_else(paths::state);
    let numbered = (2..).map(|n| folder.join(format!("{}-{size}-{n}.png", name(shader))));
    std::iter::once(folder.join(format!("{}-{size}.png", name(shader)))).chain(numbered).find(|p| !p.exists()).unwrap()
}

/// "/shaders/sky.frag" and "photo:/pictures/sky.jpg" make "sky".
fn name(shader: &str) -> String {
    let stem = Path::new(shader).file_stem().unwrap_or_default().to_string_lossy();
    stem.trim_start_matches("color:#").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::{Database, theme::Theme};

    fn shaders() -> Shaders {
        let state = Some("/nowhere/wallpaper.json".into());
        let s =
            Shaders { shared: Arc::new(Shared { gallery: Gallery { folders: vec![] }, state, ..Shared::default() }), ..Shaders::default() };
        s.shared.read_shaders(&Config::default());
        s
    }

    #[test]
    fn numbers_never_pile_up_and_nobody_waits_for_them() {
        let (s, (jobs, todo)) = (shaders(), channel());
        let give = |n: f32| s.values(&BTreeMap::from([("tides.high".into(), n)]));
        give(1.0); // Before the start.
        s.jobs.set(Arc::new(jobs)).unwrap();
        (0..1000).for_each(|n| give(n as f32));
        assert!(matches!(todo.try_recv(), Ok(Job::Values)) && todo.try_recv().is_err(), "one for all of them");
        assert_eq!(s.shared.values.lock().unwrap()["tides.high"], 999.0);

        // The wallpaper has just heard of some, so the next have to wait. What comes after them doesn't.
        let start = Instant::now();
        let mut pace = Pace { last: Some(start + Duration::from_secs(1)), ..Pace::default() };
        s.tell(Job::Values);
        s.tell(Job::Window);
        s.tell(Job::Monitors);
        assert!(matches!(pace.next(&todo), Some(Job::Window)) && matches!(pace.next(&todo), Some(Job::Monitors)));
        assert!(matches!(pace.next(&todo), Some(Job::Values)), "also when nothing comes after them");
        assert!(start.elapsed() >= Duration::from_secs(1) + BETWEEN);
        // Those from before the start end by themselves, once, and don't hold up new ones.
        let mut pace = Pace { early: Some(Instant::now() + Duration::from_millis(300)), ..Pace::default() };
        s.tell(Job::Values);
        assert!(matches!(pace.next(&todo), Some(Job::Values)) && pace.early.is_some());
        assert!(matches!(pace.next(&todo), Some(Job::Values)) && pace.early.is_none() && todo.try_recv().is_err());
        drop(s);
        assert!(pace.next(&todo).is_none());
    }

    #[test]
    fn finds_wallpapers_by_what_people_type() {
        let s = shaders();
        let found =
            |text: &str| s.search(&Query::new(text)).iter().map(|i| i.id.trim_start_matches("shader:").to_string()).collect::<Vec<_>>();
        assert_eq!(found("ko"), [""; 0]);
        assert_eq!(found("koi")[0], "koi");
        assert_eq!(found("rain")[0], "rain");
        assert!(found("rain").contains(&"rain-valley".into()), "{:?}", found("rain"));
        assert_eq!(found("Black H"), ["black-hole"]);
        assert_eq!(found("wallpaper koi"), ["koi"]);
        assert_eq!(found("wallpaper of"), ["off"]);
        let all = found("wallpaper");
        assert_eq!((all.len(), all.last().unwrap().as_str()), (crate::gallery::BUILTIN.len() + 1, "off"));
        assert_eq!(found("wallpapers"), [""; 0]);
        let items = s.search(&Query::new("wallpaper "));
        assert!(items.windows(2).all(|w| w[0].score > w[1].score) && items[0].score < 1500);
        // The matched letters are where they are in the title.
        for text in ["koi", "valley", "hole"] {
            for i in s.search(&Query::new(text)).iter().filter(|i| !i.matched.is_empty()) {
                let letters: String = i.matched.iter().map(|&n| i.title.chars().nth(n as usize).unwrap()).collect();
                assert_eq!(letters.to_lowercase(), text, "{}", i.title);
            }
        }
    }

    #[test]
    fn understands_names_pictures_and_colours() {
        let s = shaders();
        let list = s.shared.list.lock().unwrap().clone();
        let home = std::env::var("HOME").unwrap();
        let one = |words: &[&str]| spec(&list, words);
        assert_eq!(one(&["rain", "valley"]).unwrap(), "rain-valley");
        assert_eq!(one(&["Black", "Hole"]).unwrap(), "black-hole");
        assert_eq!(one(&["#204060"]).unwrap(), "color:#204060");
        assert_eq!(one(&["~/a b.jpg"]).unwrap(), format!("photo:{home}/a b.jpg"));
        assert_eq!(one(&["photo:/x/y.png"]).unwrap(), "photo:/x/y.png");
        assert_eq!(one(&["/x/sky.frag"]).unwrap(), "/x/sky.frag");
        assert_eq!(one(&["/x/sky.agsl"]).unwrap(), "/x/sky.agsl");
        assert!(one(&["nothing", "here"]).is_none());
    }

    #[test]
    fn images_never_replace_one_that_was_not_asked_for() {
        let dir = std::env::temp_dir().join(format!("target-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(target(Some(&dir), "/x/sky.frag", "2x3", false), dir.join("sky-2x3.png"));
        assert_eq!(target(Some(&dir.join("a.png")), "koi", "2x3", false), dir.join("a.png"));
        assert_eq!(target(Some(&dir.join("a.png")), "koi", "2x3", true), dir.join("a-2x3.png"));
        assert_eq!((name("photo:/p/sky.jpg"), name("color:#102030")), ("sky".into(), "102030".into()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn numbers_for_people() {
        assert_eq!([0.25000012, 100.0, 3.0, 0.1 + 0.2, -0.5, 0.0].map(short), ["0.25", "100", "3", "0.3", "-0.5", "0"]);
    }

    #[test]
    fn only_some_ends_are_crashes() {
        // As `wait` gives them: a signal, or the code in the second byte.
        let ends = [libc::SIGSEGV, libc::SIGKILL, 101 << 8, client::NOT_BACK << 8, 0, 1 << 8, 124 << 8].map(ExitStatus::from_raw);
        let soon = Duration::from_millis(80);
        assert_eq!(ends.map(|e| never_began(&e, soon)), [false, false, false, false, false, true, false]);
        assert!(!never_began(&ends[5], Duration::from_secs(3600)), "the user logs out");
        assert_eq!(ends.each_ref().map(crashed), [true, true, true, true, false, false, false]);
    }

    /// Everything that runs without the wallpaper process: errors, and what the commands say about themselves.
    #[test]
    fn mistakes_get_a_plain_answer() {
        let dir = std::env::temp_dir().join(format!("shaders-{}", std::process::id()));
        let (log, _) = Database::open(&dir);
        let config = Config { theme: Theme::default(), ..Config::default() };
        let (engine, _events) = Engine::new(config, Arc::new(log), vec![Arc::new(Quiet(shaders()))]);
        let run = |line: &str| {
            let id = engine.submit(line).unwrap();
            let start = Instant::now();
            while engine.running().contains(&id) {
                assert!(start.elapsed() < Duration::from_secs(10), "{line} hangs");
                std::thread::sleep(Duration::from_millis(5));
            }
            format!("{:?}", engine.log(None, 1)[0].state)
        };
        assert!(run("wallpaper nothing").contains("There is no wallpaper called “nothing”"));
        assert!(run("wallpaper koi nope=1").contains("no setting"));
        assert!(run("wallpaper koi speed=fast").contains("is a number from"));
        assert!(run("shader set speed=1").contains("no wallpaper yet"));
        assert!(run("wallpaper off").contains("no wallpaper to turn off"));
        assert!(run("shader dance").contains("shader list"));
        assert!(run("shader follow speed battery").contains("no wallpaper yet"));
        assert!(run("shader play").contains("Which one that plays once"));
        assert!(run("shader play koi").contains("“koi” doesn't play once"));
        assert!(run("shader export").contains("Which shader"));
        assert!(run("shader export koi --size 5").contains("3840x2160"));
        assert!(run("shader export koi --fast").contains("--transparent"));
        engine.end();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Doesn't start the thread, which would talk to a wallpaper that happens to run.
    struct Quiet(Shaders);
    impl Provider for Quiet {
        fn id(&self) -> &str {
            self.0.id()
        }
        fn start(&self, engine: Weak<Engine>) {
            let _ = self.0.shared.engine.set(engine);
        }
        fn commands(&self) -> Vec<CommandInfo> {
            self.0.commands()
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            self.0.run(call, out)
        }
    }
}
