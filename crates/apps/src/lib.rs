//! Apps: desktop entries, icons, search, and starting programs.
//!
//! `tools` and `files` use this crate for the last of these: a `$` command gets the same clean environment as an app (`child_environment`),
//! and a found file opens in the app for its kind (`open_file`).
mod commands;
mod desktop;
mod details;
mod env;
mod exec;
mod file;
mod files;
mod icons;
mod kinds;
mod memory;
mod saved;
mod scope;
mod search;
mod start;
#[cfg(test)]
mod testing;
mod url;
mod web;

pub use details::Details;
pub use files::{open_file, open_terminal};
pub use url::{file_address, open_url};

use desktop::{App, Found, Session};
use env::Env;
use icons::Places;
use launcher_core::config::{self, Config};
use launcher_core::matching::{Search, Texts};
use launcher_core::saved::undo::Keep;
use launcher_core::{Action, Activation, After, Call, CommandInfo, Engine, Icon, Item, Kind, Output, Provider, Query, complain, lock};
use memory::Memory;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

/// More than anybody looks at.
const MAX_RESULTS: usize = 50;
const ID: &str = "apps";

pub struct Apps(Arc<Inner>);

struct Inner {
    env: Env,
    apps: Mutex<Arc<Vec<Ready>>>,
    /// Apps that are never offered, but have windows like any other.
    helpers: Mutex<Arc<Vec<Ready>>>,
    /// What the list was made from. Held while the list is made anew, so that two don't cross, but not while a folder is read.
    found: Mutex<Option<(Vec<Found>, Places)>>,
    looking: (Mutex<Looking>, Condvar),
    /// Where the icons were the last time.
    icons: PathBuf,
    /// A copy of what is in `state`. Searches need it, so it is never held while the disk works.
    memory: Mutex<Memory>,
    state: PathBuf,
    saving: Mutex<()>,
    terminal: Mutex<Vec<String>>,
    /// The address of a web search, empty when the user doesn't want any.
    web: Mutex<String>,
    /// What to show below an empty prompt, and whether an example needs an app.
    row: Mutex<(config::Apps, bool)>,
    /// Searches with a command of their own, by its name.
    searches: Mutex<BTreeMap<String, String>>,
    engine: OnceLock<Weak<Engine>>,
}

/// Whether somebody looks for apps now.
#[derive(Default)]
struct Looking {
    since: Option<Instant>,
    /// Somebody else wanted to look meanwhile.
    again: bool,
}

/// When somebody else has looked for apps for so long, a command goes on without waiting for the end.
const WAITS: Duration = Duration::from_secs(5);

/// After a panic the next one may look.
struct Ends<'a>(&'a Inner);
impl Drop for Ends<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            *lock(&self.0.looking.0) = Looking::default();
            self.0.looking.1.notify_all();
        }
    }
}

/// An app with everything a search needs, so that a search never touches the disk.
struct Ready {
    app: App,
    /// The user's name for it, or its own.
    title: String,
    pinned: bool,
    hidden: bool,
    /// Another one has the same title, so this one shows its id too.
    twin: bool,
    icon: Icon,
    texts: Texts,
}

impl Default for Apps {
    fn default() -> Apps {
        Apps::new()
    }
}

impl Apps {
    /// Reads nothing big: the apps are looked for on a thread of their own once the engine starts.
    pub fn new() -> Apps {
        Apps::with(Env::current(), launcher_core::paths::state().join("apps.json"), launcher_core::paths::cache().join("icons.json"))
    }

    fn with(env: Env, state: PathBuf, icons: PathBuf) -> Apps {
        // An empty memory does no harm: it is never saved over a file that couldn't be read.
        let memory = Memory::read(&state).unwrap_or_else(|e| {
            complain(format!("{} can't be read: {e}", state.display()));
            Memory::default()
        });
        Apps(Arc::new(Inner {
            env,
            apps: Mutex::default(),
            helpers: Mutex::default(),
            found: Mutex::default(),
            looking: Default::default(),
            icons,
            memory: Mutex::new(memory),
            state,
            saving: Mutex::default(),
            terminal: Mutex::default(),
            web: Mutex::default(),
            row: Mutex::default(),
            searches: Mutex::default(),
            engine: OnceLock::new(),
        }))
    }

    /// Name and icon of the app that a window belongs to, by the window's app id. From memory, so it may be asked at any time.
    pub fn of_window(&self, app_id: &str) -> Option<(String, Icon)> {
        let wanted = small_id(app_id);
        if wanted.is_empty() {
            return None;
        }
        let last = |id: &str| id.rsplit('.').next().unwrap_or_default().to_string();
        let (apps, helpers) = (self.0.apps(), self.0.helpers());
        let find = |fits: &dyn Fn(&str, &Ready) -> bool| apps.iter().chain(helpers.iter()).find(|r| fits(&small_id(&r.app.id), r));
        let found = find(&|id, _| id == wanted)
            .or_else(|| find(&|_, r| r.app.window.to_lowercase() == wanted))
            // "firefox" and "org.mozilla.firefox" are the same, "org.a.viewer" and "org.b.viewer" are not.
            .or_else(|| find(&|id, _| last(id) == wanted || id == last(&wanted)))?;
        Some((found.title.clone(), found.icon.clone()))
    }
}

/// Without ".desktop", in small letters.
fn small_id(id: &str) -> String {
    let id = id.to_lowercase();
    id.strip_suffix(".desktop").unwrap_or(&id).into()
}

/// The score of an app whose whole name was typed. More than a command with something behind it has.
const NAMED: i32 = 1600;

impl Inner {
    /// Looks for apps, if anything changed since the last time. That takes a few milliseconds when nothing did, but a folder on another computer may never
    /// answer. So only one looks at a time, and whoever comes meanwhile goes on with the list as it is when that look has taken `most`. An error: there is no
    /// list yet.
    fn refresh(&self, most: Duration) -> Result<(), String> {
        let (looking, ended) = &self.looking;
        let mut now = lock(looking);
        if let Some(since) = now.since {
            // Something may have changed in a folder that it has seen already.
            now.again = true;
            let none = self.apps().is_empty();
            // The first look may have to wait for a disk that sleeps.
            let most = if none { most * 3 } else { most };
            let wait = most.saturating_sub(since.elapsed());
            let now = ended.wait_timeout_while(now, wait, |l| l.since.is_some()).unwrap_or_else(PoisonError::into_inner).0;
            let none = now.since.is_some() && self.apps().is_empty();
            return if none {
                Err("the folders with the apps don't answer. One of them may be on another computer".into())
            } else {
                Ok(())
            };
        }
        now.since = Some(Instant::now());
        drop(now);
        let _ends = Ends(self);
        loop {
            self.look_for_apps();
            let mut now = lock(looking);
            if !std::mem::take(&mut now.again) {
                now.since = None;
                ended.notify_all();
                return Ok(());
            }
        }
    }

    /// Only for `refresh`.
    fn look_for_apps(&self) {
        let data_dirs = desktop::data_dirs(&self.env);
        let now = Some((desktop::find(&data_dirs), Places::new(&self.env, &data_dirs)));
        let Some((files, places)) = now.as_ref().filter(|_| *lock(&self.found) != now) else { return };
        let apps = desktop::load(files, &Session::new(&self.env));
        // The apps first, with the icons known so far: from this run, or else from the last one. Looking for icons takes much longer.
        let names = || apps.iter().map(|a| a.icon.as_str()).filter(|i| !i.is_empty());
        let old = icons::remembered(&self.icons, names());
        let mut known = old.clone();
        {
            let _alone = lock(&self.found);
            for r in self.apps().iter().chain(self.helpers().iter()) {
                if let Icon::File(file) = &r.icon {
                    known.insert(r.app.icon.clone(), Some(file.clone()));
                }
            }
            self.publish(apps.iter().cloned(), &known);
        }
        let icons = icons::resolve(names(), places);
        if names().any(|name| known.get(name) != icons.get(name)) {
            let _alone = lock(&self.found);
            self.publish(apps.iter().cloned(), &icons);
        }
        if old != icons
            && let Err(e) = icons::remember(&self.icons, &icons)
        {
            complain(format!("can't save where the icons are in {}: {e}", self.icons.display()));
        }
        *lock(&self.found) = now; // Only now: if something goes wrong before, the next look tries again.
    }

    /// Makes the list for searches, and tells the window that there is another one.
    fn publish(&self, apps: impl Iterator<Item = App>, icons: &icons::Files) {
        let icon = |name: &str| match icons.get(name) {
            Some(Some(file)) => Icon::File(file.clone()),
            None if !name.is_empty() => Icon::Builtin(String::new()), // Not looked for yet. The window leaves the place empty.
            _ => Icon::Builtin("app".into()),
        };
        let mut ready: Vec<Ready> = {
            let memory = lock(&self.memory);
            let make = |app: App| {
                let title = memory.names.get(&app.id).unwrap_or(&app.name).clone();
                let (pinned, hidden) = (memory.pinned.contains(&app.id), memory.hidden.contains(&app.id));
                Ready { icon: icon(&app.icon), texts: search::texts(&app, &title), title, pinned, hidden, twin: false, app }
            };
            apps.map(make).collect()
        };
        ready.sort_by_cached_key(|r| (r.title.to_lowercase(), r.app.id.clone())); // What a search finds equally good stays in this order.
        let (mut apps, helpers): (Vec<Ready>, Vec<Ready>) = ready.into_iter().partition(|r| r.app.shown);
        let titles: Vec<String> = apps.iter().map(|r| r.title.to_lowercase()).collect();
        for (i, app) in apps.iter_mut().enumerate() {
            app.twin = titles.get(i + 1) == Some(&titles[i]) || (i > 0 && titles[i - 1] == titles[i]); // They are sorted by it.
        }
        *lock(&self.apps) = Arc::new(apps);
        *lock(&self.helpers) = Arc::new(helpers);
        if let Some(engine) = self.engine.get().and_then(Weak::upgrade) {
            engine.search_again(); // What is on the screen is from before.
        }
    }

    /// Something the user wants to have different. Shown at once, and kept.
    fn change(&self, change: impl Fn(&mut Memory)) -> Result<(), String> {
        let _no_loading = lock(&self.found);
        let saved = self.remember(change);
        self.show();
        saved.map_err(|e| format!("this works until the launcher ends, but it couldn't be saved in {}: {e}", self.state.display()))
    }

    /// What is in the memory counts from now on. Only while holding `found`.
    fn show(&self) {
        let (apps, helpers) = (self.apps(), self.helpers());
        let all = || apps.iter().chain(helpers.iter());
        let known = all().filter_map(|r| match &r.icon {
            Icon::File(file) => Some((r.app.icon.clone(), Some(file.clone()))),
            Icon::Builtin(name) if name.is_empty() => None,
            _ => Some((r.app.icon.clone(), None)),
        });
        let known = known.collect();
        self.publish(all().map(|r| r.app.clone()), &known);
    }

    /// In the file, or at least in the memory of this launcher.
    fn remember(&self, change: impl Fn(&mut Memory)) -> std::io::Result<()> {
        let _one_at_a_time = lock(&self.saving);
        let updated = Memory::update(&self.state, &change);
        let mut memory = lock(&self.memory);
        updated.map(|new| *memory = new).inspect_err(|_| change(&mut memory))
    }

    /// The apps that fit, best first, each with its score and the letters of its name that matched. All of them for an empty text.
    fn find<'a>(&self, apps: &'a [Ready], text: &str, hidden: bool) -> Vec<(i32, &'a Ready, Vec<u32>)> {
        let mut search = Search::new(text);
        let empty = text.trim().is_empty();
        let now = memory::now();
        let memory = lock(&self.memory);
        let mut hits = vec![];
        for ready in apps.iter().filter(|r| r.hidden == hidden) {
            let used = memory.use_of(&ready.app.id, now);
            let much = used / (used + 4.0); // 0 to 1. The first openings count most.
            if let Some(place) = memory.pinned.iter().position(|id| empty && *id == ready.app.id) {
                hits.push((1000 - place.min(99) as i32, used, ready, vec![]));
            } else if empty {
                let score = if used > 0.0 { 500 + (400.0 * much) as i32 } else { 100 };
                hits.push((score, used, ready, vec![]));
            } else if let Some(hit) = search.hit(&ready.texts) {
                // Somebody who types "web browser" wants one, and not the command "web" with a word behind it.
                let named = [&ready.title, &ready.app.name, &ready.app.generic].into_iter().any(|n| search.names(n));
                hits.push((if named { NAMED } else { hit.score } + (80.0 * much) as i32, used, ready, hit.matched));
            }
        }
        let length = |r: &Ready| if empty { 0 } else { r.title.len() };
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)).then(length(a.2).cmp(&length(b.2))));
        hits.into_iter().map(|(score, _, ready, matched)| (score, ready, matched)).collect()
    }

    /// Whether a line that starts with this word is a command or an alias.
    fn runs(&self, word: &str) -> bool {
        let engine = self.engine.get().and_then(Weak::upgrade);
        engine.is_some_and(|e| e.config().aliases.contains_key(word) || e.commands().iter().any(|c| c.name == word))
    }

    fn search_web(&self, command: &str, template: &str, text: &str, activation: &Activation) -> Result<(), String> {
        let address = web::address(command, template, text)?;
        let terminal = lock(&self.terminal).clone();
        url::open(&self.env, &terminal, activation.token.as_deref(), &address)
    }

    fn apps(&self) -> Arc<Vec<Ready>> {
        lock(&self.apps).clone()
    }

    fn helpers(&self) -> Arc<Vec<Ready>> {
        lock(&self.helpers).clone()
    }

    /// Starts an app or one of its actions, and remembers that it was used.
    fn open(self: &Arc<Self>, ready: &Ready, action: Option<&str>, activation: &Activation) -> Result<(), String> {
        let app = &ready.app;
        let (what, exec) = match action {
            None => (ready.title.clone(), &app.exec),
            Some(id) => {
                let action = app.actions.iter().find(|a| a.id == id).ok_or_else(|| format!("{} no longer offers this", ready.title))?;
                (format!("{}: {}", ready.title, action.name), &action.exec)
            }
        };
        let terminal = lock(&self.terminal).clone();
        start_app(&self.env, &terminal, app, exec, None, activation.token.as_deref())
            .map_err(|why| format!("{what} couldn't start: {why}"))?;
        // Without room for another thread this start isn't counted. The app is running, and that is what matters.
        let (me, id) = (self.clone(), app.id.clone());
        let _ = std::thread::Builder::new().spawn(move || {
            if let Err(e) = me.remember(|m| m.opened(&id, memory::now())) {
                complain(format!("can't save that an app was opened: {e}"));
            }
        });
        Ok(())
    }
}

/// The environment for a program that another part of the launcher starts in `dir`: the launcher's own, without what is only meant for the launcher.
pub fn child_environment(dir: &Path) -> Vec<(OsString, OsString)> {
    start::environment(&Env::current(), dir, None).0
}

/// Runs an Exec line of an app.
fn start_app(
    ours: &Env,
    terminal: &[String],
    app: &App,
    exec: &str,
    opens: Option<exec::Opens>,
    token: Option<&str>,
) -> Result<(), String> {
    let file = app.file.to_string_lossy();
    let mut args = exec::expand(exec, &exec::Fields { icon: &app.icon, name: &app.name, file: &file, opens })?;
    let path = ours.dirs("PATH", "");
    let mut program = exec::find(&args[0], &path).map_err(|missing| match missing {
        exec::Missing::NotThere => format!("the program {} isn't installed", named(&args[0])),
        exec::Missing::NotAProgram => format!("{} isn't a program", named(&args[0])),
    })?;
    if app.terminal {
        // The full path, so that a terminal can't take the program for one of its own options.
        args[0] = program.to_string_lossy().into_owned();
        let before;
        (program, before) = start::terminal(terminal, &path)?;
        args.splice(0..0, before);
    }
    let home = Some(ours.home()).filter(|h| h.is_dir()).unwrap_or_else(|| "/".into());
    let dir = if app.dir.is_empty() { home } else { home.join(&app.dir) };
    let env = start::environment(ours, &dir, token);
    let start = start::Start { program: &program, args: &args, dir: &dir, env };
    let place = |pid| {
        scope::place(&start.env, &app.id, pid);
    };
    start::detached(&start, place).map_err(|failed| explain(failed, &program, &dir))
}

/// A word from the file of an app, in a sentence of the launcher. Such a word can be a sentence too, so the quotes are only ours.
fn named(word: &str) -> String {
    let mut text = word.chars().filter(|c| !"“”".contains(*c) && !c.is_control());
    let start: String = text.by_ref().take(60).collect();
    format!("“{start}{}”", if text.next().is_some() { "…" } else { "" })
}

fn explain(failed: start::Failed, program: &Path, dir: &Path) -> String {
    let (program, dir) = (named(&program.to_string_lossy()), named(&dir.to_string_lossy()));
    match failed {
        start::Failed::Folder(e) if e.kind() == ErrorKind::NotFound => format!("its folder {dir} doesn't exist"),
        start::Failed::Folder(e) => format!("its folder {dir} can't be used ({e})"),
        // The file was there a moment ago, so this is about what it needs to run.
        start::Failed::Program(e) if e.kind() == ErrorKind::NotFound => {
            format!("{program} needs a program loader or interpreter that isn't installed")
        }
        start::Failed::Program(e) if e.raw_os_error() == Some(libc::ENOEXEC) => format!("{program} isn't made for this system"),
        start::Failed::Program(e) => format!("{program}: {e}"),
    }
}

impl Ready {
    fn item(&self, score: i32, matched: Vec<u32>) -> Item {
        let app = &self.app;
        let open = |action: Option<&str>| Action::Activate(json!({ "app": app.id, "action": action }));
        let run = |command: &str| Action::Run(format!("{command} {}", commands::quoted(&app.id)));
        let mut more: Vec<(String, Action)> = app.actions.iter().map(|a| (a.name.clone(), open(Some(&a.id)))).collect();
        more.push(if self.pinned { ("Unpin".into(), run("unpin")) } else { ("Pin".into(), run("pin")) });
        more.push(("Rename…".into(), Action::Fill(format!("rename {} ", commands::quoted(&app.id)))));
        more.push(if self.hidden { ("Unhide".into(), run("unhide")) } else { ("Hide".into(), run("hide")) });
        more.push(("Info".into(), run("info")));
        Item {
            id: app.id.clone(),
            title: self.title.clone(),
            subtitle: match (self.twin, if app.generic.is_empty() { &app.comment } else { &app.generic }) {
                (false, about) => about.clone(),
                (true, about) if about.is_empty() => app.id.clone(),
                (true, about) => format!("{} · {about}", app.id),
            },
            icon: self.icon.clone(),
            kind: Kind::App,
            matched,
            score,
            action: open(None),
            more,
            choice: Default::default(),
            provider: ID.into(),
        }
    }
}

impl Provider for Apps {
    fn id(&self) -> &str {
        ID
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.0.engine.set(engine);
        let inner = self.0.clone();
        if std::thread::Builder::new().spawn(move || inner.refresh(Duration::ZERO)).is_err() {
            let _ = self.0.refresh(Duration::ZERO);
        }
    }

    fn configure(&self, config: &Arc<Config>) {
        *lock(&self.0.terminal) = config.terminal.clone();
        *lock(&self.0.web) = config.web_search.clone();
        *lock(&self.0.row) = (config.window.apps, config.window.hints);
        *lock(&self.0.searches) = config.searches.clone();
    }

    fn opened(&self) {
        let _ = self.0.refresh(Duration::ZERO);
    }

    fn finds(&self) -> &'static [&'static str] {
        &["apps", "web"]
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        // "open fire" finds the same as "fire".
        let text = query.text.trim_start();
        let text = text.strip_prefix("open ").filter(|t| !t.trim().is_empty()).unwrap_or(text);
        let (most, only_pinned) = match *lock(&self.0.row) {
            _ if !text.trim().is_empty() => (MAX_RESULTS, false),
            (config::Apps::Used, _) => (MAX_RESULTS, false),
            (config::Apps::Pinned, _) => (MAX_RESULTS, true),
            (config::Apps::Off, true) => (1, false),
            (config::Apps::Off, false) => return vec![],
        };
        let apps = self.0.apps();
        let found = self.0.find(&apps, text, false).into_iter().filter(|(_, ready, _)| ready.pinned || !only_pinned).take(most);
        let found = found.map(|(score, ready, matched)| ready.item(score, matched));
        let web = (!lock(&self.0.web).is_empty() && web::offers(&query.text, |word| self.0.runs(word))).then(|| web::row(&query.text));
        found.chain(web).collect()
    }

    fn commands(&self) -> Vec<CommandInfo> {
        let mut all = commands::list();
        all.extend(web::commands(&lock(&self.0.searches)));
        all
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        self.0.command(call, out)
    }

    fn save(&self, folder: &Path) -> Result<Option<String>, String> {
        self.save_in(folder).map(|()| None)
    }
    fn look(&self, folder: &Path) -> Result<Vec<launcher_core::Found>, String> {
        self.look_in(folder)
    }
    fn restore(&self, folder: &Path, _: &[String], keep: &Keep) -> Result<Option<String>, String> {
        self.restore_from(folder, keep).map(Some)
    }
    fn undo(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        self.undo_from(from, keep)
    }

    /// The data only names an app and one of its actions, or the words of a web search. What to run always comes from the desktop file.
    fn activate(&self, data: &Value, activation: &Activation) -> Result<After, String> {
        if let Some(text) = data["web"].as_str() {
            let template = lock(&self.0.web).clone();
            self.0.search_web("web", &template, text, activation)?;
            return Ok(After::Hide);
        }
        let id = data["app"].as_str().unwrap_or_default();
        let apps = self.0.apps();
        let ready = apps.iter().find(|r| r.app.id == id).ok_or("this app is no longer installed")?;
        self.0.open(ready, data["action"].as_str(), activation)?;
        Ok(After::Hide)
    }
}

#[cfg(test)]
mod tests;
