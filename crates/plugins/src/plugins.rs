//! The plugins as one part of the launcher: their commands, search results and log entries.
use crate::background::{Background, tell_as, unattended};
use crate::db::Db;
use crate::files::User;
use crate::host::{Host, Plugin, Status};
use crate::places::For;
use crate::process::{End, Wake};
use crate::run::{Limits, Run, Stop};
use crate::screen::Target;
use crate::{api, ask, files, hint, keys, kolahal, manage, outside, page, saved, values};
use launcher_core::config::Config;
use launcher_core::saved::undo::Keep;
use launcher_core::{
    Action, Activation, After, Call, CommandInfo, Engine, Icon, Item, Kind, NAME, Output, PageEvent, Provider, Query, Source, paths,
};
use launcher_http::Http;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Weak, mpsc};
use std::time::{Duration, Instant};

pub struct Options {
    /// Where installed plugins live, one folder each.
    pub folder: PathBuf,
    /// The plugins that come with the launcher, one folder each. The user adds them by name.
    pub shipped: Option<PathBuf>,
    /// None: remember nothing.
    pub database: Option<PathBuf>,
    /// Folders with the launcher's own files. No plugin gets one, or a folder around one.
    pub own: Vec<PathBuf>,
    /// The program that runs plugins.
    pub worker: PathBuf,
    pub http: Http,
    /// For the keys that a plugin needs. It gets only its own.
    pub secrets: Arc<dyn launcher_core::Secrets>,
    /// How long a command may work.
    pub work: Duration,
}

impl Default for Options {
    fn default() -> Options {
        let data = paths::data();
        let own = [paths::config(), data.clone(), paths::state(), paths::cache()].into_iter();
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute());
        // The worker lies beside the launcher itself.
        let here = std::env::current_exe().and_then(|p| p.canonicalize()).unwrap_or_default();
        Options {
            folder: data.join("plugins"),
            database: Some(data.join("plugins.sqlite")),
            own: own.chain(runtime).collect(),
            shipped: here.parent().and_then(Path::parent).map(|p| p.join("share").join(NAME).join("plugins")).filter(|p| p.is_dir()),
            worker: here.with_file_name(format!("{NAME}-worker")),
            http: Http::default(),
            secrets: Arc::new(launcher_core::secrets::NoSecrets),
            work: Duration::from_secs(5),
        }
    }
}

pub struct Plugins {
    host: Arc<Host>,
    background: Arc<Background>,
}

impl Drop for Plugins {
    fn drop(&mut self) {
        self.background.stop();
    }
}

impl Plugins {
    /// Is there a worker for the next search of this plugin?
    #[cfg(feature = "testing")]
    pub fn waits(&self, plugin: &str) -> bool {
        self.host.waits(plugin)
    }
    /// Commands that run and pages that are open.
    #[cfg(feature = "testing")]
    pub fn busy(&self) -> usize {
        self.host.places.used(For::User)
    }
    /// Timers and events that run.
    #[cfg(feature = "testing")]
    pub fn busy_later(&self) -> usize {
        self.host.places.used(For::Later)
    }
    pub fn new(options: Options) -> Result<Plugins, String> {
        Plugins::of(User::now(), options)
    }
    pub fn of(user: User, options: Options) -> Result<Plugins, String> {
        files::private_folder(&options.folder)?;
        let mut own = options.own;
        own.push(options.folder.clone());
        // With the launcher in ~/.local/bin this would be the user's own folder, and whatever lies there would count as official.
        let shipped = options.shipped.filter(|s| files::apart(s, &own).is_ok());
        let db = Db::open(options.database.as_deref())?;
        let mut host = Host::new(options.folder, shipped, own, user, db, options.http, &options.worker, options.work)?;
        host.secrets = options.secrets;
        let host = Arc::new(host);
        Ok(Plugins { background: Background::new(host.clone()), host })
    }

    /// Run a command of a plugin into an entry.
    fn command(&self, plugin: &Arc<Plugin>, name: &str, args: Vec<Value>, activation: &Activation, out: &Output) -> Result<(), String> {
        let now = Instant::now(); // Others can be running, and then this waits for its turn.
        plugin.ready()?;
        let (host, limits, wake) = (&self.host, self.host.limits(), Wake::new()?);
        let stop = wake.clone();
        out.on_stop(move || stop.stop());
        // Until this is done, or its page stays open without it.
        let turn = host.turn(plugin, &wake, limits.total, |line| out.dim(&line));
        let run = turn
            .as_ref()
            .map_err(Stop::clone)
            .and_then(|_| host.place(For::User))
            .and_then(|place| Run::new(host, plugin, Target::Entry(out.clone()), wake, place, limits));
        let result = run.and_then(|mut run| {
            (run.activation, run.asked, run.user) = (activation.clone(), true, Some(now));
            let value = run.event("command", name, args, self.host.limits()).inspect_err(|_| leave(&run))?;
            // A command can simply return its text.
            match value {
                Value::String(text) => out.text(&text),
                Value::Number(n) => out.text(&n.to_string()),
                _ => {}
            }
            stay(run);
            Ok(())
        });
        // The plugin was exchanged, or taken away. What the list says about that may be older than that.
        let ended = |stop: &Stop| match stop {
            Stop::NoStart(_) => !plugin.there(),
            stop => *stop == Stop::Worker(End::Stopped) && !out.stopped(),
        };
        if result.as_ref().is_err_and(ended) {
            self.host.reload();
        }
        let trouble = || self.host.plugin(&plugin.id).filter(|p| !Arc::ptr_eq(p, plugin)).and_then(|p| self.host.trouble(&p));
        match result {
            Err(Stop::NoStart(_)) if trouble().is_some() => Err(trouble().unwrap_or_default()),
            Err(stop) => match stop.describe(plugin.name()) {
                Some(line) => {
                    if !out.private() {
                        self.host.note(plugin, &format!("command {name}: {line}"));
                    }
                    Err(line)
                }
                None if out.stopped() => Ok(()),
                // Often the plugin in the list now can say more than that.
                None => Err(self
                    .host
                    .plugin(&plugin.id)
                    .and_then(|p| self.host.trouble(&p))
                    .unwrap_or_else(|| format!("{} was stopped, because it was switched off or changed", plugin.name()))),
            },
            Ok(()) => Ok(()),
        }
    }

    /// The part of the line that this plugin wants to search for.
    fn wanted<'a>(&self, plugin: &Plugin, text: &'a str) -> Option<&'a str> {
        let search = plugin.manifest.as_ref()?.search.as_ref()?;
        let text = text.trim();
        let rest = if search.prefix.is_empty() {
            // A shell command may hold a password, and isn't a search.
            Some(text).filter(|t| !t.starts_with('$'))?
        } else {
            text.strip_prefix(&search.prefix)?.strip_prefix(' ')?.trim_start()
        };
        if rest.chars().count() < search.min {
            return None;
        }
        self.host.look(plugin).ok()?;
        plugin.ready().ok()?.permissions.check(&plugin.choice(), "search").ok()?;
        Some(rest)
    }
}

/// The page of a run that ended well stays open, and its worker with it.
fn stay(run: Run) {
    if run.screen.page.is_some() {
        std::thread::spawn(move || page::stay(run));
    }
}
fn leave(run: &Run) {
    if let Some(p) = &run.screen.page {
        page::close(&run.host, p.id);
    }
}

/// One search in one plugin.
fn search_one(host: &Arc<Host>, plugin: &Arc<Plugin>, text: &str, private: bool, wake: &Arc<Wake>) -> Vec<Item> {
    let (mut offline, end) = (false, Instant::now() + Limits::SEARCH.total);
    let waiting = loop {
        if let Some(run) = host.take_waiting(&plugin.id) {
            break Some(run);
        }
        // A second worker of the same plugin wouldn't be ready sooner, and would take the place of another one.
        if !host.prepares(&plugin.id) {
            break None;
        }
        if wake.stopped() || Instant::now() > end {
            return vec![];
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let result = match waiting {
        Some(mut run) => {
            #[cfg(feature = "testing")]
            crate::testing::taken(&plugin.id);
            run.wake = wake.clone();
            host.watch(&plugin.id, wake);
            if host.current(&run.plugin) { Ok(run) } else { Err(Stop::Worker(End::Stopped)) }
        }
        None => match host.place_for_search(end, wake) {
            Some(place) => {
                Run::new(host, plugin, Target::Nowhere, wake.clone(), place, Limits { total: Limits::SEARCH.total, ..host.limits() })
            }
            None => return vec![],
        },
    };
    let result = result.and_then(|mut run| {
        (run.private, run.typing) = (private, true);
        let value = run.event("event", "search", vec![text.into()], Limits::SEARCH);
        // A search is short, and one that only came too late says nothing about the plugin either.
        offline = run.used.offline || run.used.waited;
        values::items_of(&value?, plugin, private).map_err(Stop::Error)
    });
    prepare(host, plugin);
    // The words of the plugin can repeat what was typed, so they are only in the window.
    let words = matches!(result, Err(Stop::Error(_)));
    if words && !private {
        host.note(plugin, "search: it stopped with an error, which isn't kept, because it may hold what was typed");
    }
    if let Some(line) = unattended(host, plugin, "search", &result.as_ref().map(drop).map_err(Stop::clone), offline, private || words) {
        tell_as(host, plugin, "search", line, private || words);
    }
    result.unwrap_or_default()
}

/// Whoever types “weather” wants the weather, and can't know that “plugin add weather” comes first.
fn offer(p: Plugin) -> Item {
    let about = p.manifest.as_ref().map_or("", |m| &m.about);
    Item {
        title: format!("Add {}", p.name()),
        subtitle: format!("{about}. This plugin comes with the launcher"),
        icon: Icon::Builtin("plugin".into()),
        kind: Kind::Plugin,
        score: 900,
        action: Action::Activate(json!({ "add": p.id })),
        id: format!("{}:add:{}", crate::ID, p.id),
        matched: vec![],
        more: vec![],
        choice: Default::default(), // It only asks for the permissions.
        provider: crate::ID.into(),
    }
}

/// Have a worker ready for the next key.
fn prepare(host: &Arc<Host>, plugin: &Arc<Plugin>) {
    let open = || host.engine().upgrade().is_some_and(|e| e.visible());
    if !open() {
        return;
    }
    let Some(mine) = host.prepare(&plugin.id) else { return };
    let limits = Limits { total: Limits::PREPARE, ..host.limits() };
    if let Ok(place) = host.place(For::Search)
        && let Ok(run) = Run::new(host, plugin, Target::Nowhere, mine.wake.clone(), place, limits)
    {
        host.park(run);
    }
    drop(mine);
    if !open() {
        host.drop_waiting(Some(&plugin.id)); // The window went away in this moment.
    }
}

/// What the log says when somebody wants a plugin and the setting is off.
pub const OFF: &str = "Plugins are off. To use them, remove “plugins = false” from config.toml";

/// Takes the place of `Plugins` while the setting `plugins` is off. Nothing of a plugin is read or started: this only answers.
pub struct Off;

impl Provider for Off {
    fn id(&self) -> &str {
        crate::ID
    }
    fn commands(&self) -> Vec<CommandInfo> {
        vec![CommandInfo { usage: String::new(), about: "Plugins are off in the settings".into(), ..manage::info() }]
    }
    fn run(&self, _: &Call, _: &Output) -> Result<(), String> {
        Err(OFF.into())
    }
    fn hint(&self, line: &str) -> Option<String> {
        hint::off(line)
    }
    /// Their database can't be opened, perhaps because the disk is full. What was kept has to wait until it can.
    fn undo(&self, _: &Path, _: &Keep) -> Result<Option<String>, String> {
        Err("the database of the plugins can't be opened".into())
    }
}

impl Provider for Plugins {
    fn id(&self) -> &str {
        crate::ID
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.host.engine.set(engine);
        if let Err(e) = self.background.start() {
            launcher_core::complain(format!("timers and events of plugins don't work: {e}"));
        }
    }

    fn configure(&self, config: &Arc<Config>) {
        if self.host.switch(config.plugins) {
            self.background.event("start");
        }
    }

    fn hint(&self, line: &str) -> Option<String> {
        if self.host.off() { hint::off(line) } else { hint::on(&self.host, line) }
    }

    fn slow(&self) -> bool {
        true
    }
    fn finds(&self) -> &'static [&'static str] {
        &["plugins"]
    }

    fn private(&self, command: &str) -> bool {
        keys::typed(&self.host, command)
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let engine = self.host.engine().upgrade();
        if engine.as_ref().is_some_and(|e| e.secret_so_far(&query.text)) {
            return vec![]; // It is for a part of the launcher that keeps it to itself, such as a key for 2FA codes, or it may become a password.
        }
        let private = engine.is_some_and(|e| !e.keeps(&query.text));
        let (tx, rx) = mpsc::channel();
        let mut wakes = vec![];
        for (i, plugin) in self.host.plugins().into_iter().enumerate() {
            let Some(text) = self.wanted(&plugin, &query.text).map(String::from) else { continue };
            let Ok(wake) = Wake::new() else { continue };
            wakes.push(wake.clone());
            let (host, tx) = (self.host.clone(), tx.clone());
            std::thread::spawn(move || tx.send((i, search_one(&host, &plugin, &text, private, &wake))));
        }
        drop(tx);
        // In the order of the plugins and not of their answers, or results would jump about from key to key.
        let (mut found, end) = (BTreeMap::new(), Instant::now() + Limits::SEARCH.total);
        loop {
            match rx.recv_timeout(Duration::from_millis(5)) {
                Ok((i, items)) => drop(found.insert(i, items)),
                Err(RecvTimeoutError::Timeout) if !query.cancelled() && Instant::now() <= end => {}
                Err(_) => break,
            }
        }
        wakes.iter().for_each(|w| w.stop());
        if query.cancelled() {
            return vec![];
        }
        found.into_values().flatten().chain(self.host.offer(query.text.trim()).map(offer)).collect()
    }

    fn commands(&self) -> Vec<CommandInfo> {
        if self.host.off() {
            return Off.commands();
        }
        let mut all = vec![manage::info()];
        for p in self.host.plugins() {
            if !p.speaks() {
                continue;
            }
            if p.manifest.as_ref().is_some_and(|m| m.kolahal.is_some()) && !all.iter().any(|c| c.name == kolahal::GUI) {
                all.push(kolahal::gui());
            }
            for c in p.manifest.iter().flat_map(|m| &m.commands) {
                let about = if c.about.is_empty() { p.name().to_string() } else { format!("{} · {}", c.about, p.name()) };
                all.push(CommandInfo { name: c.name.clone(), usage: c.usage.clone(), about });
            }
        }
        all
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        self.answer(call, out).map_err(sentence)
    }

    /// Enter on a result or a row that a plugin made.
    fn activate(&self, data: &Value, activation: &Activation) -> Result<After, String> {
        let private = data["private"] == true;
        match self.enter(data, private, activation) {
            // The launcher would save the error together with the title of the row.
            Err(e) if private && let Some(plugin) = data["plugin"].as_str().and_then(|id| self.host.plugin(id)) => {
                tell_as(&self.host, &plugin, "you chose a row of it", e, true);
                Ok(After::Stay)
            }
            result => result.map_err(sentence),
        }
    }

    fn page_event(&self, page: u64, event: PageEvent, activation: &Activation) {
        self.host.page_event(page, event, activation);
    }

    fn save(&self, folder: &Path) -> Result<Option<String>, String> {
        saved::save(&self.host, folder)
    }
    fn look(&self, folder: &Path) -> Result<Vec<launcher_core::Found>, String> {
        saved::look(&self.host, folder)
    }
    fn restore(&self, folder: &Path, wanted: &[String], keep: &Keep) -> Result<Option<String>, String> {
        saved::restore(&self.host, folder, wanted, keep)
    }
    fn undo(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        saved::undo(&self.host, from, keep)
    }

    fn due(&self, from: i64, to: i64) -> Vec<launcher_core::Due> {
        outside::due(&self.host, from, to)
    }

    fn opened(&self) {
        self.host.shown();
        self.background.event("opened");
        for p in self.host.plugins() {
            if p.ready().is_ok_and(|m| m.search.is_some()) {
                let host = self.host.clone();
                std::thread::spawn(move || prepare(&host, &p)); // A slow one doesn't hold up the others.
            }
        }
    }

    fn closed(&self) {
        self.background.event("closed");
        self.host.stop_preparing();
        self.host.drop_waiting(None);
    }
}

/// Errors are written to follow a name or a place. Alone they begin with a capital letter.
pub fn sentence(text: String) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

impl Plugins {
    fn answer(&self, call: &Call, out: &Output) -> Result<(), String> {
        if self.host.off() {
            return Err(OFF.into());
        }
        if call.name == manage::COMMAND {
            return manage::run(&self.host, call, out);
        }
        if call.name == kolahal::GUI {
            return self.gui(call, out);
        }
        let gone = || format!("no plugin has the command “{}” any more", call.name);
        let plugin = self.host.by_command(&call.name).ok_or_else(gone)?;
        let plugin = self.host.fresh(&plugin.id)?.ok_or_else(gone)?;
        if let Status::Asks(_) = plugin.status() {
            // With a pipe the text from before it would be lost, so then the user types it again.
            ask::show(&self.host, &plugin, call.input.is_none().then_some(call.line.as_str()), call.activation.press, out);
        }
        let more = json!({ "rest": call.rest, "input": call.input });
        self.command(&plugin, &call.name, vec![json!(call.args), more], &call.activation, out)
    }

    /// `gui days-since`: the page of a shared plugin of Kolahal. Typed alone, its name writes to the log, as it does there.
    fn gui(&self, call: &Call, out: &Output) -> Result<(), String> {
        let name = call.args.first().ok_or("which one? Type “gui days-since”, or the name of another plugin made for Kolahal")?;
        let id = kolahal::id(name).unwrap_or_default();
        let plugin = self.host.fresh(&id)?.filter(|p| p.manifest.as_ref().is_some_and(|m| m.kolahal.is_some()));
        let plugin = plugin.ok_or_else(|| format!("there is no plugin “{}” made for Kolahal", launcher_core::entry::clean(name)))?;
        if let Status::Asks(_) = plugin.status() {
            ask::show(&self.host, &plugin, Some(&call.line), call.activation.press, out);
        }
        self.command(&plugin, kolahal::GUI, vec![json!(call.args[1..])], &call.activation, out)
    }

    fn enter(&self, data: &Value, private: bool, activation: &Activation) -> Result<After, String> {
        if let Some(id) = data["add"].as_str() {
            self.host
                .engine()
                .upgrade()
                .ok_or("the launcher is ending")?
                .submit_with(&format!("{} add {id}", manage::COMMAND), activation.clone());
            return Ok(After::Stay);
        }
        let Some(id) = data["plugin"].as_str() else { return Ok(After::Stay) }; // It does nothing.
        let plugin = self.host.fresh(id)?.ok_or_else(|| format!("the plugin “{id}” isn't there any more"))?;
        plugin.ready()?;
        let todo = &data["do"];
        if let Some(words) = todo["run"].as_array() {
            let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
            let Some((name, args)) = words.split_first() else { return Ok(After::Stay) };
            if self.host.by_command(name).is_none_or(|p| p.id != plugin.id) {
                return Err(format!("{} has no command “{name}”", plugin.name()));
            }
            let engine = self.host.engine().upgrade().ok_or("the launcher is ending")?;
            let line = words.join(" ");
            let out = if private { engine.private_entry(&line, Source::User) } else { engine.entry(&line, Source::User) };
            let result = self.command(&plugin, name, vec![json!(args), json!({ "rest": args.join(" ") })], activation, &out);
            engine.finish(&out, result);
            return Ok(After::Stay);
        }
        let choice = plugin.choice();
        let permissions = &plugin.manifest.as_ref().expect("it is ready").permissions;
        if let Some(text) = todo["copy"].as_str() {
            permissions.check(&choice, "copy")?;
            self.host.send(launcher_core::Event::Copy(api::copyable(text)));
            return Ok(After::Hide);
        }
        if let Some(link) = todo["open"].as_str() {
            permissions.check(&choice, "open")?;
            self.host.send(launcher_core::Event::Open { url: launcher_http::check_link(link)?, activation: activation.clone() });
            return Ok(After::Hide);
        }
        let now = Instant::now();
        let target = Target::Later { engine: self.host.engine(), input: plugin.name().into(), source: Source::User, private, made: None };
        let wake = Wake::new()?;
        // There is no entry that would say why nothing happens, so this doesn't take long.
        let turn = self.host.turn(&plugin, &wake, Duration::from_secs(3), |_| ());
        let run = turn
            .as_ref()
            .map_err(Stop::clone)
            .and_then(|_| self.host.place(For::User))
            .and_then(|place| Run::new(&self.host, &plugin, target, wake, place, self.host.limits()));
        let result = run.and_then(|mut run| {
            (run.activation, run.asked, run.user) = (activation.clone(), true, Some(now));
            let result = run.event("event", "activate", vec![todo["data"].clone()], self.host.limits());
            run.screen.finish(None);
            match &result {
                Ok(_) => stay(run),
                Err(_) => leave(&run),
            }
            result
        });
        match result {
            Ok(_) | Err(Stop::Worker(End::Stopped)) => Ok(After::Stay),
            Err(stop) => Err(stop.describe(plugin.name()).unwrap_or_default()),
        }
    }
}
