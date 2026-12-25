//! Apps: desktop entries, icons, search, and starting programs.
//!
//! `tools` and `files` use this crate for the last of these: a `$` command gets the same clean environment as an app (`child_environment`),
//! and a found file opens in the app for its kind (`open_file`).
mod commands;
mod desktop;
mod env;
mod exec;
mod file;
mod files;
mod icons;
mod kinds;
mod memory;
mod scope;
mod search;
mod start;
#[cfg(test)]
mod testing;
mod url;
mod web;

pub use files::{open_file, open_terminal};
pub use url::{file_address, open_url};

use desktop::{App, Found, Session};
use env::Env;
use icons::Places;
use launcher_core::config::Config;
use launcher_core::matching::{Search, Texts};
use launcher_core::{Action, Activation, After, Call, CommandInfo, Engine, Icon, Item, Kind, Output, Provider, Query, complain, lock};
use memory::Memory;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// More than anybody looks at.
const MAX_RESULTS: usize = 50;
const ID: &str = "apps";

pub struct Apps(Arc<Inner>);

struct Inner {
    env: Env,
    apps: Mutex<Arc<Vec<Ready>>>,
    /// Apps that are never offered, but have windows like any other.
    helpers: Mutex<Arc<Vec<Ready>>>,
    /// What the list was made from. Held while loading, so that two loads don't cross.
    found: Mutex<Option<(Vec<Found>, Places)>>,
    /// Where the icons were the last time.
    icons: PathBuf,
    /// A copy of what is in `state`. Searches need it, so it is never held while the disk works.
    memory: Mutex<Memory>,
    state: PathBuf,
    saving: Mutex<()>,
    terminal: Mutex<Vec<String>>,
    /// The address of a web search, empty when the user doesn't want any.
    web: Mutex<String>,
    engine: OnceLock<Weak<Engine>>,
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
            icons,
            memory: Mutex::new(memory),
            state,
            saving: Mutex::default(),
            terminal: Mutex::default(),
            web: Mutex::default(),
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
    /// Looks for apps, if anything changed since the last time. Takes a few milliseconds when nothing did.
    fn refresh(&self) {
        let mut found = lock(&self.found);
        let data_dirs = desktop::data_dirs(&self.env);
        let now = Some((desktop::find(&data_dirs), Places::new(&self.env, &data_dirs)));
        let Some((files, places)) = now.as_ref().filter(|_| *found != now) else { return };
        let apps = desktop::load(files, &Session::new(&self.env));
        // The apps first, with the icons known so far: from this run, or else from the last one. Looking for icons takes much longer.
        let names = || apps.iter().map(|a| a.icon.as_str()).filter(|i| !i.is_empty());
        let old = icons::remembered(&self.icons, names());
        let mut known = old.clone();
        for r in self.apps().iter().chain(self.helpers().iter()) {
            if let Icon::File(file) = &r.icon {
                known.insert(r.app.icon.clone(), Some(file.clone()));
            }
        }
        self.publish(apps.iter().cloned(), &known);
        let icons = icons::resolve(names(), places);
        if names().any(|name| known.get(name) != icons.get(name)) {
            self.publish(apps.iter().cloned(), &icons);
        }
        if old != icons
            && let Err(e) = icons::remember(&self.icons, &icons)
        {
            complain(format!("can't save where the icons are in {}: {e}", self.icons.display()));
        }
        *found = now; // Only now: if something goes wrong before, the next look tries again.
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
        let (apps, helpers) = (self.apps(), self.helpers());
        let all = || apps.iter().chain(helpers.iter());
        let known = all().filter_map(|r| match &r.icon {
            Icon::File(file) => Some((r.app.icon.clone(), Some(file.clone()))),
            Icon::Builtin(name) if name.is_empty() => None,
            _ => Some((r.app.icon.clone(), None)),
        });
        let known = known.collect();
        self.publish(all().map(|r| r.app.clone()), &known);
        saved.map_err(|e| format!("this works until the launcher ends, but it couldn't be saved in {}: {e}", self.state.display()))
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

    fn search_web(&self, text: &str, activation: &Activation) -> Result<(), String> {
        let address = web::address(&lock(&self.web), text)?;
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
        exec::Missing::NotThere => format!("the program {} isn't installed", args[0]),
        exec::Missing::NotAProgram => format!("{} isn't a program", args[0]),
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

fn explain(failed: start::Failed, program: &Path, dir: &Path) -> String {
    let program = program.display();
    match failed {
        start::Failed::Folder(e) if e.kind() == ErrorKind::NotFound => format!("its folder {} doesn't exist", dir.display()),
        start::Failed::Folder(e) => format!("its folder {} can't be used ({e})", dir.display()),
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
        if std::thread::Builder::new().spawn(move || inner.refresh()).is_err() {
            self.0.refresh();
        }
    }

    fn configure(&self, config: &Arc<Config>) {
        *lock(&self.0.terminal) = config.terminal.clone();
        *lock(&self.0.web) = config.web_search.clone();
    }

    fn opened(&self) {
        self.0.refresh();
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        // "open fire" finds the same as "fire".
        let text = query.text.trim_start();
        let text = text.strip_prefix("open ").filter(|t| !t.trim().is_empty()).unwrap_or(text);
        let apps = self.0.apps();
        let found = self.0.find(&apps, text, false).into_iter().take(MAX_RESULTS).map(|(score, ready, matched)| ready.item(score, matched));
        let web = (!lock(&self.0.web).is_empty() && web::offers(&query.text, |word| self.0.runs(word))).then(|| web::row(&query.text));
        found.chain(web).collect()
    }

    fn commands(&self) -> Vec<CommandInfo> {
        commands::list()
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        self.0.command(call, out)
    }

    /// The data only names an app and one of its actions, or the words of a web search. What to run always comes from the desktop file.
    fn activate(&self, data: &Value, activation: &Activation) -> Result<After, String> {
        if let Some(text) = data["web"].as_str() {
            self.0.search_web(text, activation)?;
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
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use testing::Folder;

    /// Its own home, data folders and PATH. Everything else of the environment stays out.
    fn apps(t: &Folder) -> Apps {
        let dir = |name: &str| t.path(name).into_os_string();
        let env = [
            ("HOME", dir("home")),
            ("XDG_DATA_HOME", dir("own")),
            ("XDG_DATA_DIRS", [dir("one"), dir("two"), dir("one")].join(":".as_ref())),
            ("PATH", dir("bin")),
            ("XDG_CONFIG_HOME", dir("config")),
            ("XDG_CONFIG_DIRS", dir("none")),
            ("DESKTOP_STARTUP_ID", "old".into()),
            ("XDG_CURRENT_DESKTOP", "umbriel".into()),
        ];
        std::fs::create_dir_all(t.path("home")).unwrap();
        Apps::with(Env(env.map(|(n, v)| (n.into(), v)).into()), t.path("state/apps.json"), t.path("cache/icons.json"))
    }

    fn entry(t: &Folder, path: &str, name: &str, rest: &str) {
        t.file(path, &format!("[Desktop Entry]\nType=Application\nName={name}\n{rest}\n"));
    }

    /// Until the counts are saved. Otherwise that would bring back the test's folder after its end.
    fn settle(apps: &Apps) {
        while Arc::strong_count(&apps.0) > 1 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Of the apps, without the row for the web.
    fn titles(apps: &Apps, text: &str) -> Vec<String> {
        apps.search(&Query::new(text)).into_iter().filter(|i| i.kind == Kind::App).map(|i| i.title).collect()
    }

    /// A program that writes down how it was started: arguments, environment, state, open files.
    fn witness(t: &Folder, name: &str) -> PathBuf {
        let out = t.path(name).with_extension("out");
        let sh = std::fs::canonicalize("/bin/sh").unwrap();
        t.script(name, &format!(
            "#!{}\nexec 9> '{out}.tmp'\nprintf 'arg:%s\\n' \"$0\" \"$@\" >&9\nwhile IFS= read -r l; do printf 'stat:%s\\n' \"$l\" >&9; done < /proc/$$/status\n\
             read -r l < /proc/$$/stat; printf 'ids:%s\\n' \"$l\" >&9\nexport -p >&9\nprintf 'cwd:%s\\n' \"$(pwd -P)\" >&9\n\
             {ls} -l /proc/$$/fd >&9\n{mv} '{out}.tmp' '{out}'\n",
            sh.display(), out = out.display(), ls = tool("ls"), mv = tool("mv"),
        ));
        out
    }

    fn tool(name: &str) -> String {
        exec::find(name, &Env::current().dirs("PATH", "")).unwrap().display().to_string()
    }

    fn wait(file: &Path) -> String {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(text) = std::fs::read_to_string(file) {
                return text;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{} was not written", file.display());
    }

    #[test]
    fn the_first_folder_wins_and_changes_are_noticed() {
        let t = Folder::new("folders");
        entry(&t, "own/applications/a.desktop", "Own A", "Exec=a");
        entry(&t, "one/applications/a.desktop", "Other A", "Exec=a");
        entry(&t, "own/applications/hidden.desktop", "Hidden", "Exec=a\nHidden=true");
        entry(&t, "two/applications/hidden.desktop", "Hidden", "Exec=a");
        entry(&t, "own/applications/broken.desktop", "Broken", "Exec=a \"");
        entry(&t, "two/applications/broken.desktop", "Repaired", "Exec=a");
        entry(&t, "one/applications/kde/sub/b.desktop", "In a folder", "Exec=a");
        entry(&t, "two/applications/kde-sub-b.desktop", "Same id", "Exec=a");
        let link = |to: &Path, at: &str| std::os::unix::fs::symlink(to, t.path(at)).unwrap();
        link(&t.path("one/applications"), "one/applications/loop");
        link(Path::new("/nowhere"), "own/applications/nowhere.desktop");
        link(Path::new("/dev/zero"), "own/applications/endless.desktop");
        std::fs::create_dir(t.path("own/applications/folder.desktop")).unwrap();
        let apps = apps(&t);
        assert_eq!(titles(&apps, ""), Vec::<String>::new());
        apps.opened();
        let all = titles(&apps, "");
        assert_eq!(all.iter().filter(|a| *a == "Own A").count(), 1);
        let ids: Vec<_> = apps.search(&Query::new("folder")).into_iter().map(|i| i.id).collect();
        assert!(ids.contains(&"kde-sub-b.desktop".to_string()), "{ids:?}");
        assert!(all.contains(&"Repaired".into()) && !all.contains(&"Same id".into()) && !all.contains(&"Hidden".into()), "{all:?}");

        entry(&t, "two/applications/new.desktop", "New one", "Exec=a\nIcon=new");
        t.file("two/icons/hicolor/scalable/apps/new.svg", "x");
        apps.opened();
        assert_eq!(apps.search(&Query::new("new"))[0].icon, Icon::File(t.path("two/icons/hicolor/scalable/apps/new.svg")));
        entry(&t, "two/applications/new.desktop", "Renamed", "Exec=a");
        apps.opened();
        assert_eq!((titles(&apps, "new").len(), titles(&apps, "renamed").len()), (0, 1));
    }

    #[test]
    #[rustfmt::skip]
    fn knows_whose_window_it_is() {
        let t = Folder::new("windows");
        for (id, name, rest) in [
            ("org.mozilla.firefox", "Firefox", "Exec=a\nIcon=fox"),
            ("code", "Editor", "Exec=a\nStartupWMClass=Code - OSS"),
            ("Calc", "Calculator", "Exec=a"),
            ("org.a.viewer", "Viewer A", "Exec=a"),
            ("helper", "Helper", "Exec=a\nNoDisplay=true"),
            ("hidden", "Hidden", "Exec=a\nHidden=true"),
            ("wrapped", "Wrapped", "Exec=a\nStartupWMClass=calc"),
        ] {
            entry(&t, &format!("one/applications/{id}.desktop"), name, rest);
        }
        let fox = t.file("one/icons/hicolor/scalable/apps/fox.svg", "x");
        let apps = apps(&t);
        assert_eq!(apps.of_window("code"), None); // Nothing is loaded yet.
        apps.opened();
        assert_eq!(apps.of_window("firefox"), Some(("Firefox".into(), Icon::File(fox))));
        let name = |id: &str| apps.of_window(id).map(|w| w.0).unwrap_or_default();
        for (id, want) in [
            ("org.mozilla.Firefox", "Firefox"), ("org.mozilla.firefox.desktop", "Firefox"), ("Code", "Editor"), ("code - oss", "Editor"), ("CALC", "Calculator"),
            ("org.example.Calc", "Calculator"), ("viewer", "Viewer A"), ("org.b.viewer", ""), ("helper", "Helper"), ("hidden", ""), ("", ""), (".", ""),
            ("org.", ""), (".desktop", ""), ("mozilla", ""),
        ] {
            assert_eq!(name(id), want, "{id:?}");
        }
        assert!(!titles(&apps, "").contains(&"Helper".to_string()));
        apps.0.change(|m| drop(m.names.insert("code.desktop".into(), "Mine".into()))).unwrap();
        assert_eq!((name("code"), name("helper")), ("Mine".into(), "Helper".into()));
    }

    #[test]
    fn a_panic_somewhere_is_not_the_end() {
        let t = Folder::new("poison");
        entry(&t, "one/applications/a.desktop", "One", "Exec=a");
        let apps = apps(&t);
        apps.opened();
        let crash = std::thread::scope(|s| {
            let hold = || {
                let inner = &apps.0;
                let _held = (
                    lock(&inner.found),
                    lock(&inner.apps),
                    lock(&inner.helpers),
                    lock(&inner.memory),
                    lock(&inner.saving),
                    lock(&inner.terminal),
                );
                panic!("on purpose");
            };
            s.spawn(hold).join()
        });
        assert!(crash.is_err() && apps.0.found.is_poisoned() && apps.0.memory.is_poisoned());
        entry(&t, "one/applications/b.desktop", "Two", "Exec=a");
        apps.configure(&Arc::new(Config::default()));
        apps.opened();
        assert_eq!(titles(&apps, ""), ["One", "Two"]);
    }

    /// Runs one of the ignored tests below in a process of its own, for what counts for a whole process.
    fn alone(test: &str, stderr: std::process::Stdio) {
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        let done = again.args(["--exact", &format!("tests::{test}"), "--ignored"]).stderr(stderr).output().unwrap();
        let said = String::from_utf8_lossy(&done.stdout);
        assert!(done.status.success() && said.contains("1 passed"), "{said}\n{}", String::from_utf8_lossy(&done.stderr));
    }

    #[test]
    fn in_processes_of_their_own() {
        alone("complains_to_nobody", std::fs::File::options().write(true).open("/dev/full").unwrap().into());
        alone("starts_with_few_descriptors", std::process::Stdio::piped());
    }

    /// With any number of free descriptors a program starts as it should, or says why it can't. It never runs with something missing.
    #[test]
    #[ignore]
    fn starts_with_few_descriptors() {
        let t = Folder::new("few");
        let out = witness(&t, "bin/show");
        entry(&t, "one/applications/s.desktop", "S", "Exec=show");
        let apps = apps(&t);
        apps.opened();
        // SAFETY: plain numbers in and out, in a process that runs nothing else.
        unsafe {
            let mut limit = std::mem::zeroed::<libc::rlimit>();
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
            limit.rlim_cur = 64;
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
        }
        let (mut started, mut refused) = (0, 0);
        for (free, closed_stdin) in (0..12).map(|n| (n, false)).chain([(20, true)]) {
            if closed_stdin {
                // SAFETY: nobody reads stdin here. Its number goes to one of the pipes.
                unsafe { libc::close(0) };
            }
            let mut keep = vec![];
            while let Ok(f) = std::fs::File::open("/dev/null") {
                keep.push(f);
            }
            keep.truncate(keep.len() - free);
            let result = apps.activate(&json!({ "app": "s.desktop" }), &Activation::default());
            drop(keep);
            settle(&apps);
            if let Err(e) = result {
                assert!(e.contains("Too many open files") && !out.exists(), "{free}: {e}");
                refused += 1;
                continue;
            }
            let said = wait(&out);
            let fds: Vec<_> =
                said.lines().filter(|l| l.contains(" -> ") && !l.contains("bin/show")).map(|l| l.rsplit(' ').next().unwrap()).collect();
            assert_eq!(fds, ["/dev/null"; 3], "{free}");
            std::fs::remove_file(&out).unwrap();
            started += 1;
        }
        assert!(started > 4 && refused > 2, "{started} {refused}");
    }

    #[test]
    #[ignore]
    fn complains_to_nobody() {
        let t = Folder::new("nobody");
        entry(&t, "one/applications/broken.desktop", "", "Exec=a");
        entry(&t, "one/applications/good.desktop", "Good", "Exec=a");
        t.file("state/apps.json", "nonsense");
        let apps = apps(&t);
        apps.opened();
        assert_eq!(titles(&apps, ""), ["Good"]);
    }

    /// An app with exactly this name comes before the command "web".
    #[test]
    fn a_whole_name_comes_before_a_command() {
        let t = Folder::new("named");
        entry(&t, "one/applications/f.desktop", "Zebra", "Exec=zebra\nGenericName=Web Browser");
        let own = launcher_core::Commands::new(launcher_core::Settings::new(vec![t.path("settings")], t.path("settings")));
        let apps = Arc::new(apps(&t));
        apps.opened();
        let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(own), apps];
        let (engine, events) = Engine::new(Config::default(), Arc::new(launcher_core::store::Memory::default()), providers);
        let best = |text: &str| {
            let search = engine.search(text);
            loop {
                if let launcher_core::Event::Results { search: s, items, whole: true } = events.recv_blocking().unwrap()
                    && s == search
                {
                    break items[0].id.clone();
                }
            }
        };
        let texts = ["web browser", "Web  Browser", "open web browser", "web browse", "web browsers", "web"];
        assert_eq!(texts.map(&best), ["f.desktop", "f.desktop", "f.desktop", "command:web", "command:web", "command:web"]);
    }

    #[test]
    fn searches_the_web_last_and_only_when_asked() {
        let t = Folder::new("web");
        let out = witness(&t, "bin/browser");
        // The strictest kind of entry: it puts the address into a longer argument.
        entry(&t, "one/applications/b.desktop", "Browser", "Exec=browser --open=%u\nMimeType=x-scheme-handler/https;");
        let apps = Arc::new(apps(&t));
        apps.opened();
        let config = Config { aliases: [("gs".to_string(), "web git status".to_string())].into(), ..Config::default() };
        let (engine, events) = Engine::new(config, Arc::new(launcher_core::store::Memory::default()), vec![apps.clone()]);
        let list = |text: &str| apps.search(&Query::new(text)).into_iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!((list("brow"), list("what's new?")), (vec!["b.desktop".to_string(), "web".into()], vec!["web".into()]));
        for none in ["", "$ ls", "open browser", "gs x", "brow | browser"] {
            assert!(!list(none).contains(&"web".into()), "{none}");
        }
        let opened = || {
            let said = wait(&out);
            std::fs::remove_file(&out).unwrap();
            said.lines().find_map(|l| l.strip_prefix("arg:--open=")).unwrap().to_string()
        };
        // Through the engine, as the window does it.
        let search = engine.search("a & $(b)");
        let items = loop {
            if let launcher_core::Event::Results { search: s, items, .. } = events.recv_blocking().unwrap()
                && s == search
            {
                break items;
            }
        };
        assert!(!out.exists()); // Typing sent nothing.
        engine.activate(items.last().unwrap(), 0, Activation { token: Some("tok".into()), ..Activation::default() });
        while !matches!(events.recv_blocking().unwrap(), launcher_core::Event::Hide) {}
        assert_eq!(opened(), "https://duckduckgo.com/?q=a%20%26%20%24%28b%29");
        // A line that nobody knows is never sent, however it gets here.
        let id = engine.submit("what's new?").unwrap();
        let end = loop {
            if let launcher_core::Event::Entry(e) = events.recv_blocking().unwrap()
                && e.id == id
                && e.state != launcher_core::State::Running
            {
                break e;
            }
        };
        assert!(end.text().contains("isn't a command or an app") && !out.exists(), "{end:?}");
        // By name, with the quotes that search engines know.
        engine.submit("web \"two words\" more");
        assert_eq!(opened(), "https://duckduckgo.com/?q=%22two%20words%22%20more");
        engine.submit("gs");
        assert_eq!(opened(), "https://duckduckgo.com/?q=git%20status");
        // Switched off.
        engine.set_config(Config { web_search: String::new(), ..Config::default() });
        assert_eq!(list("what's new?"), Vec::<String>::new());
        assert!(apps.activate(&json!({ "web": "a" }), &Activation::default()).unwrap_err().contains("switched off"));
    }

    /// The window must hear of it when icons are found, and a second start must know them at once.
    #[test]
    fn icons_are_there_from_the_start() {
        let t = Folder::new("icons-kept");
        entry(&t, "one/applications/a.desktop", "A", "Exec=a\nIcon=pic");
        entry(&t, "one/applications/b.desktop", "B", "Exec=a\nIcon=nowhere");
        entry(&t, "one/applications/c.desktop", "C", "Exec=a");
        let theme = |name: &str| {
            t.file(&format!("one/icons/{name}/index.theme"), "[Icon Theme]\nDirectories=64/apps\n[64/apps]\nSize=64\n");
            Icon::File(t.file(&format!("one/icons/{name}/64/apps/pic.png"), name))
        };
        let (first, second) = (theme("First"), theme("Second"));
        let choose = |name: &str| drop(t.file("config/gtk-3.0/settings.ini", &format!("[Settings]\ngtk-icon-theme-name={name}\n")));
        choose("First");
        // Every list the window gets, one after the other, without those that say the same again.
        let start = |ready: &[Icon]| {
            let apps = Arc::new(apps(&t));
            let loading = lock(&apps.0.found);
            let (engine, events) = Engine::new(Config::default(), Arc::new(launcher_core::store::Memory::default()), vec![apps.clone()]);
            engine.search("");
            drop(loading);
            let mut lists: Vec<Vec<Icon>> = vec![];
            while lists.last().is_none_or(|l| l != ready) {
                let start = Instant::now();
                match events.try_recv() {
                    Ok(launcher_core::Event::Results { items, .. }) if !items.is_empty() => {
                        lists.push(items.into_iter().map(|i| i.icon).collect())
                    }
                    _ => std::thread::sleep(Duration::from_millis(1)),
                }
                assert!(start.elapsed() < Duration::from_secs(5) && lists.len() < 10, "{lists:?}");
            }
            drop(lock(&apps.0.found)); // Until it has written down what it found.
            lists.dedup();
            (apps, engine, events, lists)
        };
        let (plain, later) = (|| Icon::Builtin("app".into()), || Icon::Builtin(String::new()));
        let full = |icon: &Icon| vec![icon.clone(), plain(), plain()];
        let (.., lists) = start(&full(&first));
        assert!(lists.iter().all(|l| *l == full(&first) || *l == [later(), later(), plain()]), "{lists:?}");
        let (.., lists) = start(&full(&first));
        assert_eq!(lists, [full(&first)], "known from the last time");
        // Another theme while no launcher runs: the old picture first, if its file is still there, then the new one.
        choose("Second");
        let (apps, engine, events, lists) = start(&full(&second));
        assert!(lists.iter().all(|l| *l == full(&first) || *l == full(&second)), "{lists:?}");
        // And while it runs, noticed when the window opens.
        while events.try_recv().is_ok() {}
        choose("First");
        engine.opened();
        let wait = Instant::now();
        while !matches!(events.try_recv(), Ok(launcher_core::Event::Results { items, .. }) if items[0].icon == first) {
            assert!(wait.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(apps);
        // A folder that can't be written costs only the memory for the next time.
        std::fs::remove_dir_all(t.path("cache")).unwrap();
        t.file("cache", "");
        let (.., lists) = start(&full(&first));
        assert_eq!(lists.last(), Some(&full(&first)));
    }

    #[test]
    fn two_apps_with_one_name_can_be_told_apart() {
        let t = Folder::new("twins");
        entry(&t, "one/applications/org.mozilla.firefox.desktop", "Firefox", "Exec=a\nGenericName=Web Browser");
        entry(&t, "own/applications/aaa.desktop", "firefox", "Exec=a");
        entry(&t, "one/applications/other.desktop", "Other", "Exec=a\nComment=Something");
        let apps = Arc::new(apps(&t));
        apps.opened();
        let mut about: Vec<_> = apps.search(&Query::new("")).into_iter().map(|i| i.subtitle).collect();
        about.sort();
        assert_eq!(about, ["Something", "aaa.desktop", "org.mozilla.firefox.desktop · Web Browser"]);
        // A command by name doesn't choose one of them silently. By id it does.
        let list = apps.0.apps();
        let named = |text: &str| apps.0.named(&list, text, false).map(|r| r.app.id.as_str());
        assert_eq!(
            named("Firefox"),
            Err("there are several apps called Firefox. Name one by its id: aaa.desktop, org.mozilla.firefox.desktop".into())
        );
        assert_eq!(
            (named("aaa"), named("org.mozilla.firefox"), named("other")),
            (Ok("aaa.desktop"), Ok("org.mozilla.firefox.desktop"), Ok("other.desktop"))
        );
        // Once one of them is hidden, the name is clear again.
        apps.0.change(|m| assert!(m.hidden.insert("aaa.desktop".into()))).unwrap();
        let list = apps.0.apps();
        let named = |hidden: bool| apps.0.named(&list, "Firefox", hidden).map(|r| r.app.id.as_str());
        assert_eq!((named(false), named(true)), (Ok("org.mozilla.firefox.desktop"), Ok("aaa.desktop")));
    }

    #[test]
    fn changes_from_another_session_stay() {
        let t = Folder::new("sessions");
        for id in ["a", "b"] {
            entry(&t, &format!("one/applications/{id}.desktop"), id, "Exec=a");
        }
        let (one, two) = (apps(&t), apps(&t));
        one.opened();
        two.opened();
        one.0.change(|m| m.pinned.push("b.desktop".into())).unwrap();
        two.0.change(|m| drop(m.names.insert("a.desktop".into(), "Mine".into()))).unwrap();
        one.0.change(|m| m.pinned.push("a.desktop".into())).unwrap();
        for apps in [one, apps(&t)] {
            apps.opened();
            assert_eq!(titles(&apps, ""), ["b", "Mine"]);
        }
        // A folder that can't be written: it works here, and says that it isn't kept.
        let broken = Apps::with(apps(&t).0.env.clone(), t.path("one/applications/a.desktop/apps.json"), t.path("cache/icons.json"));
        broken.opened();
        assert!(broken.0.change(|m| m.pinned.push("b.desktop".into())).unwrap_err().contains("couldn't be saved"));
        assert_eq!(titles(&broken, "")[0], "b");
    }

    #[test]
    fn one_strange_folder_does_not_hide_the_others() {
        let t = Folder::new("loops");
        t.file("own/applications/keep", "");
        for i in 0..10 {
            std::os::unix::fs::symlink(".", t.path(&format!("own/applications/l{i}"))).unwrap();
        }
        std::os::unix::fs::symlink("..", t.path("own/applications/up")).unwrap();
        entry(&t, "own/applications/a.desktop", "Once", "Exec=a");
        entry(&t, "own/applications/z/z/z/deep.desktop", "Deep", "Exec=a");
        for i in 0..11_000 {
            t.file(&format!("own/applications/m/{i}"), "");
        }
        entry(&t, "one/applications/firefox.desktop", "Firefox", "Exec=a");
        // Two links to the same folder, and the folder itself, each in a data folder of its own: the ids differ, so all count.
        std::fs::create_dir_all(t.path("two/applications")).unwrap();
        std::os::unix::fs::symlink(t.path("one/applications"), t.path("two/applications/other")).unwrap();
        let apps = apps(&t);
        let start = Instant::now();
        apps.opened();
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        let ids: Vec<_> = apps.search(&Query::new("")).into_iter().map(|i| i.id).collect();
        for id in ["a.desktop", "firefox.desktop", "other-firefox.desktop"] {
            assert_eq!(ids.iter().filter(|i| *i == id).count(), 1, "{id}: {ids:?}");
        }
        assert_eq!(titles(&apps, "once"), ["Once"]);
    }

    /// Pipes, devices and files without end in all the places we read. Each would stop or fill the launcher if it were simply read.
    #[test]
    fn strange_files_do_no_harm() {
        let t = Folder::new("strange");
        entry(&t, "two/applications/good.desktop", "Good", "Exec=a\nIcon=pic\nMimeType=x-scheme-handler/https;");
        t.file("two/icons/hicolor/scalable/apps/pic.svg", "x");
        t.file("own/applications/keep", "");
        t.pipe("own/applications/pipe.desktop");
        std::fs::File::create(t.path("own/applications/sparse.desktop")).unwrap().set_len(200 << 30).unwrap();
        t.file("own/icons/hicolor/scalable/apps/keep", "");
        t.pipe("own/icons/hicolor/scalable/apps/pic.svg");
        t.pipe("own/applications/mimeapps.list");
        t.file("config/gtk-4.0/keep", "");
        t.pipe("config/gtk-4.0/settings.ini");
        std::os::unix::fs::symlink("/dev/zero", t.path("config/mimeapps.list")).unwrap();
        for (i, index) in ["pipe", "sparse", "endless"].into_iter().enumerate() {
            let at = format!("one/icons/hicolor{}/index.theme", if i == 0 { "" } else { index });
            t.file(&at, "");
            std::fs::remove_file(t.path(&at)).unwrap();
            match i {
                0 => t.pipe(&at),
                1 => std::fs::File::create(t.path(&at)).unwrap().set_len(200 << 30).unwrap(),
                _ => std::os::unix::fs::symlink("/dev/zero", t.path(&at)).unwrap(),
            }
            t.file("config/gtk-3.0/settings.ini", &format!("[Settings]\ngtk-icon-theme-name=hicolor{index}\n"));
            let (apps, (tell, done)) = (apps(&t), std::sync::mpsc::channel());
            std::thread::spawn(move || {
                apps.opened();
                let browser = url::open(&apps.0.env, &[], None, "https://a.example").unwrap_err();
                let _ = tell.send((apps.search(&Query::new("")), browser));
            });
            let (items, browser) = done.recv_timeout(Duration::from_secs(10)).expect("an answer in time");
            assert_eq!(items.len(), 1, "{index}");
            assert_eq!(items[0].icon, Icon::File(t.path("two/icons/hicolor/scalable/apps/pic.svg")), "{index}");
            assert!(browser.contains("program a isn't installed"), "{browser}"); // It was found, although the lists are nonsense.
        }
    }

    #[test]
    fn starts_a_program_on_its_own() {
        let t = Folder::new("start");
        let out = witness(&t, "bin/show");
        // A systemd that takes note of whether the program was still held back. The process is a copy of ours until then.
        let (sh, readlink) = (std::fs::canonicalize("/bin/sh").unwrap(), tool("readlink"));
        t.script(
            "bin/busctl",
            &format!(
                "#!{}\nfor p; do case $last in 1) {readlink} /proc/$p/exe >> '{}' ;; esac; last=$p; done; exit 1\n",
                sh.display(),
                t.path("held").display()
            ),
        );
        entry(
            &t,
            "one/applications/show.desktop",
            "Show \"$HOME\"",
            "Icon=pic\nExec=show \"a  b\" ; $(x) %U %c %i 100%%\nActions=two;\n[Desktop Action two]\nName=Two\nExec=show two",
        );
        let apps = apps(&t);
        apps.opened();
        let item = apps.search(&Query::new("show")).remove(0);
        // Something that would be inherited if nobody took care: an open file without close-on-exec, and an ignored signal.
        let leak = std::fs::File::open("/dev/zero").unwrap();
        // SAFETY: a plain change of a flag on our own descriptor.
        unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&leak), libc::F_SETFD, 0) };
        let Action::Activate(data) = &item.action else { panic!() };
        assert_eq!(apps.activate(data, &Activation { token: Some("token-1".into()), ..Activation::default() }), Ok(After::Hide));
        let said = wait(&out);
        assert_eq!(wait(&t.path("held")).trim(), std::env::current_exe().unwrap().to_str().unwrap());
        let lines = |prefix: &str| said.lines().filter_map(|l| l.strip_prefix(prefix)).collect::<Vec<_>>();

        assert_eq!(lines("arg:")[1..], ["a  b", ";", "$(x)", "Show \"$HOME\"", "--icon", "pic", "100%"]);
        assert_eq!(lines("cwd:"), [std::fs::canonicalize(t.path("home")).unwrap().to_str().unwrap()]);
        assert!(said.contains("XDG_ACTIVATION_TOKEN=") && said.contains("token-1") && !said.contains("old"), "{said}");
        let fds: Vec<_> =
            said.lines().filter(|l| l.contains(" -> ") && !l.contains("bin/show")).map(|l| l.rsplit(' ').next().unwrap()).collect();
        assert_eq!(fds, ["/dev/null"; 3]);
        let status = |name: &str| lines("stat:").iter().find_map(|l| l.strip_prefix(name)).unwrap().trim().to_string();
        // The shell of the script ignores SIGQUIT (4) by itself.
        assert_eq!((status("SigBlk:"), status("SigIgn:").trim_end_matches('4')), ("0".repeat(16), &*"0".repeat(15)));
        // pid (name) state parent group session terminal: its own session, no terminal, and not our child.
        let after = lines("ids:")[0].rsplit_once(") ").unwrap().1;
        let numbers: Vec<i64> = after.split(' ').skip(1).take(4).map(|n| n.parse().unwrap()).collect();
        let pid: i64 = lines("ids:")[0].split(' ').next().unwrap().parse().unwrap();
        assert_eq!((numbers[1], numbers[2], numbers[3]), (pid, pid, 0));
        assert_ne!(numbers[0], std::process::id() as i64);

        std::fs::remove_file(&out).unwrap();
        let Action::Activate(data) = &item.more[0].1 else { panic!() };
        apps.activate(data, &Activation::default()).unwrap();
        let said = wait(&out);
        assert!(said.contains("arg:two") && !said.contains("TOKEN") && !said.contains("STARTUP_ID"), "{said}");

        // Used twice now, so it comes first, also after a restart.
        entry(&t, "one/applications/a.desktop", "A", "Exec=a");
        settle(&apps);
        for apps in [apps, self::apps(&t)] {
            apps.opened();
            assert_eq!(titles(&apps, ""), ["Show \"$HOME\"", "A"]);
        }
    }

    /// Every start has pipes that all others forked at that moment get a copy of.
    #[test]
    fn many_starts_at_once() {
        let t = Folder::new("many");
        let sh = std::fs::canonicalize("/bin/sh").unwrap();
        t.script("bin/busctl", &format!("#!{}\nexit 1\n", sh.display()));
        t.script("bin/one", &format!("#!{}\necho x >> '{}'\n", sh.display(), t.path("count").display()));
        entry(&t, "one/applications/one.desktop", "One", "Exec=one");
        let apps = apps(&t);
        apps.opened();
        let start = Instant::now();
        std::thread::scope(|s| {
            (0..40).for_each(|_| drop(s.spawn(|| apps.activate(&json!({ "app": "one.desktop" }), &Activation::default()).unwrap())));
        });
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        while wait(&t.path("count")).lines().count() < 40 {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        settle(&apps);
    }

    #[test]
    fn opens_a_terminal_and_uses_the_folder() {
        let t = Folder::new("in-terminal");
        let out = witness(&t, "bin/myterm");
        t.script("bin/top", "");
        std::fs::create_dir_all(t.path("work here")).unwrap();
        entry(&t, "one/applications/top.desktop", "Top", &format!("Exec=top -x\nTerminal=true\nPath={}", t.path("work here").display()));
        let apps = apps(&t);
        apps.configure(&Arc::new(Config { terminal: vec!["myterm".into(), "--run".into()], ..Config::default() }));
        apps.opened();
        apps.activate(&json!({ "app": "top.desktop" }), &Activation::default()).unwrap();
        let said = wait(&out);
        let args: Vec<_> = said.lines().filter_map(|l| l.strip_prefix("arg:")).skip(1).collect();
        assert_eq!(args, ["--run", t.path("bin/top").to_str().unwrap(), "-x"]);
        assert!(said.contains("work here"));
        settle(&apps);
    }

    #[test]
    fn says_why_something_did_not_start() {
        let t = Folder::new("errors");
        t.file("bin/data", "x");
        t.script("bin/noloader", "#!/nowhere/interpreter\n");
        t.script("bin/garbage", "\u{1}\u{2}garbage");
        for (name, rest) in [
            ("missing", "Exec=not-there"),
            ("full", "Exec=/nowhere/x"),
            ("data", "Exec=/etc/passwd"),
            ("loader", "Exec=noloader"),
            ("garbage", "Exec=garbage"),
            ("folder", "Exec=garbage\nPath=/nowhere/at all"),
            ("term", "Exec=garbage\nTerminal=true"),
        ] {
            entry(&t, &format!("one/applications/{name}.desktop"), name, rest);
        }
        let apps = apps(&t);
        apps.opened();
        for (id, said) in [
            ("missing", "missing couldn't start: the program not-there isn't installed"),
            ("full", "full couldn't start: the program /nowhere/x isn't installed"),
            ("data", "data couldn't start: /etc/passwd isn't a program"),
            ("loader", "interpreter that isn't installed"),
            ("garbage", "isn't made for this system"),
            ("folder", "its folder /nowhere/at all doesn't exist"),
            ("term", "Set one with `terminal` in the settings"),
            ("../x", "no longer installed"),
        ] {
            let error = apps.activate(&json!({ "app": format!("{id}.desktop") }), &Activation::default()).unwrap_err();
            assert!(error.ends_with(said), "{id}: {error}");
        }
        for data in [
            json!(null),
            json!(3),
            json!({ "app": ["missing.desktop"] }),
            json!({ "exec": "sh" }),
            json!({ "app": "missing.desktop", "action": "x" }),
        ] {
            assert!(apps.activate(&data, &Activation::default()).is_err());
        }
        assert!(!t.path("state/apps.json").exists()); // What didn't start isn't counted.
    }

    #[test]
    fn commands_change_what_is_shown() {
        let t = Folder::new("commands");
        let out = witness(&t, "bin/web");
        entry(&t, "one/applications/web.desktop", "Web", "Exec=web");
        entry(&t, "one/applications/odd && \"id\".desktop", "Web Two", "Exec=a");
        entry(&t, "one/applications/mail.desktop", "Mail", "Exec=a");
        let apps = Arc::new(apps(&t));
        let (engine, events) = Engine::new(Config::default(), Arc::new(launcher_core::store::Memory::default()), vec![apps.clone()]);
        let say = |line: &str| {
            let id = engine.submit(line).unwrap();
            loop {
                if let launcher_core::Event::Entry(e) = events.recv_blocking().unwrap()
                    && e.id == id
                    && e.state != launcher_core::State::Running
                {
                    return (e.state == launcher_core::State::Done, e.text());
                }
            }
        };
        let good = |line: &str| {
            let (done, text) = say(line);
            assert!(done, "{line}: {text}");
            text
        };
        let bad = |line: &str| {
            let (done, text) = say(line);
            assert!(!done, "{line}: {text}");
            text
        };
        assert_eq!(good("apps"), "Mail\nWeb\nWeb Two");
        assert_eq!(good("apps web"), "Web\nWeb Two");

        // What the action menu offers works as it is.
        let more = |text: &str, what: &str| {
            let item = apps.search(&Query::new(text)).remove(0);
            match item.more.into_iter().find(|m| m.0 == what).unwrap().1 {
                Action::Run(line) | Action::Fill(line) => line,
                other => panic!("{other:?}"),
            }
        };
        assert!(good(&more("web two", "Pin")).starts_with("Web Two stays at the top"));
        good("pin web");
        assert_eq!(titles(&apps, ""), ["Web Two", "Web", "Mail"]);
        assert_eq!(titles(&apps, "web")[0], "Web"); // A search still puts the better match first.
        good(&more("web two", "Unpin"));
        assert!(bad("unpin web two").contains("isn't pinned"));

        good(&more("web two", "Hide"));
        assert_eq!((titles(&apps, "two").len(), good("apps"), good("unhide")), (0, "Mail\nWeb".into(), "Web Two".into()));
        assert!(
            bad("pin web two").contains("is hidden")
                && bad("unhide web").contains("isn't hidden")
                && bad("hide nonsense").contains("No app fits")
        );
        assert!(good(&format!("{}Net Zwei\u{7}", more("web", "Rename…"))).contains("called Net Zwei"));
        assert_eq!((titles(&apps, "zwei"), titles(&apps, "web")), (vec!["Net Zwei".to_string()], vec!["Net Zwei".into()]));

        // The list on the screen follows without another key press. A slow round may show less first, so only the last list counts.
        let search = engine.search("mail");
        let shows = |wanted: &[&str]| {
            let start = Instant::now();
            let mut last = vec![];
            while start.elapsed() < Duration::from_secs(5) {
                match events.try_recv() {
                    Ok(launcher_core::Event::Results { search: number, items, .. }) if number == search => {
                        last = items.into_iter().filter(|i| i.kind == Kind::App).map(|i| i.title).collect::<Vec<_>>();
                        if last == wanted {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            }
            panic!("shows {last:?} and not {wanted:?}");
        };
        shows(&["Mail"]);
        for (line, after) in
            [("rename mail Post", &["Post"][..]), ("hide mail", &[]), ("unhide mail", &["Post"]), ("rename mail", &["Mail"])]
        {
            engine.submit(line).unwrap();
            shows(after);
        }

        // Kept after a restart, and undone.
        let again = self::apps(&t);
        again.opened();
        assert_eq!(titles(&again, ""), ["Net Zwei", "Mail"]);
        good("unhide two && rename net zwei");
        assert_eq!(titles(&apps, ""), ["Web", "Mail", "Web Two"]);
        for line in ["open", "pin", "hide", "rename"] {
            assert!(bad(line).contains("Name an app"), "{line}");
        }
        assert!(bad(&format!("rename web {}", "x".repeat(200))).contains("too long"));

        good("open web");
        assert!(wait(&out).contains("arg:"));
        settle(&apps);
        assert_eq!(apps.search(&Query::new("open we"))[0].title, "Web");
        assert!(
            bad("open mail").contains("program a isn't installed")
                && bad("open file:///etc/passwd").contains("Only http")
                && bad("open https://a.example").contains("no browser")
        );
    }

    /// Reads the real folders of this machine, changes nothing and starts nothing: `cargo test -p launcher-apps real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_folders() {
        let t = Folder::new("real");
        let mut env = Env(std::env::vars_os().filter(|(n, _)| n != "XDG_CONFIG_HOME").collect());
        env.0.push(("XDG_CONFIG_HOME".into(), t.path("config").into()));
        let apps = Apps::with(env, t.path("apps.json"), t.path("cache/icons.json"));
        let time = |what: &str, f: &mut dyn FnMut()| {
            let start = Instant::now();
            f();
            println!("{what}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
        };
        time("load", &mut || apps.opened());
        time("look again", &mut || apps.opened());
        let all = apps.0.apps();
        println!(
            "{} files, {} apps, {} with an icon",
            lock(&apps.0.found).as_ref().unwrap().0.len(),
            all.len(),
            all.iter().filter(|r| matches!(r.icon, Icon::File(_))).count()
        );
        for r in all.iter().filter(|r| !matches!(r.icon, Icon::File(_))) {
            println!("  no icon file: {} wants {:?}", r.app.id, r.app.icon);
        }
        let path = apps.0.env.dirs("PATH", "");
        for r in all.iter() {
            let program = exec::parse(&r.app.exec).unwrap();
            if exec::find(&program, &path).is_err() {
                println!("  not installed: {} wants {program}", r.app.id);
            }
        }
        for text in ["", "f", "fire", "ff", "vsc", "term", "files", "set", "code"] {
            time(text, &mut || drop(apps.search(&Query::new(text))));
            println!(
                "  {:?}",
                apps.search(&Query::new(text)).iter().take(6).map(|i| format!("{} {}", i.score, i.title)).collect::<Vec<_>>()
            );
        }
    }
}
