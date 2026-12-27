//! What all runs share: the plugins that are there, what the user decided about them, and the parts that do things for them.
use crate::ask::{self, Question};
use crate::base::Turns;
use crate::db::{Choice, Db, Step};
use crate::files::{self, Held, User};
use crate::manifest::{self, Manifest};
use crate::outside::Shown;
use crate::pace::Pace;
use crate::page::Message;
use crate::places::{For, Place, Places, Queue, Turn};
use crate::process::{End, Spawner, Wake};
use crate::run::{Limits, Run, Stop};
use crate::{ID, keys, kolahal, manage};
use launcher_core::secrets::NoSecrets;
use launcher_core::{Activation, Engine, Entry, EntryId, Event, Line, PageEvent, Secrets, Source, Tone};
use launcher_http::Http;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

/// How many failed runs in a row pause a plugin.
const TRIES: u32 = 5;
/// Pages that are open at the same time. The window shows one; more can only be left over.
const PAGES: usize = 4;

/// A plugin that is loaded. A changed plugin.toml makes a new one.
pub struct Plugin {
    pub id: String,
    pub folder: PathBuf,
    /// Where the user added it: a folder, the name of one that comes with the launcher, or nothing for the launcher's own folder.
    pub place: PathBuf,
    /// It came with the launcher. By where it is: anybody can give a plugin the same id or name.
    pub shipped: bool,
    /// Which folder this is, and the folder itself, whatever lies at its path later. Open only while the plugin is on, or nobody could unmount
    /// the disk that it is on.
    pub stamp: String,
    home: Option<Held>,
    /// None: plugin.toml can't be used, and `error` says why.
    pub manifest: Option<Manifest>,
    pub error: String,
    choice: Mutex<Choice>,
}

enum Page {
    /// Leads to the worker that shows it.
    Plugin(String, Sender<Message>, Arc<Wake>),
    Question(Box<Question>),
    Own(Handler),
}

/// What a page of the launcher itself does with an event. It gets the number of the page.
pub type Handler = Arc<dyn Fn(&Arc<Host>, u64, PageEvent, &Activation) + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    On,
    Off,
    /// The user has to agree to its permissions first, to all or to those that an update added.
    Asks(Vec<&'static str>),
    Paused,
    Broken(String),
}

/// Names that would look like the launcher itself.
#[rustfmt::skip]
const RESERVED: [&str; 10] = [
    launcher_core::NAME, "launcher", "plugin", "plugins", "permission", "permissions", "keyring", "settings", "system", "updates",
];
/// Names of the launcher's own parts and commands. A plugin with one of them would seem to be that part, whatever it says.
const PARTS: &str = "launcher permission keyring key password secret setting preference option system desktop computer notification notice update \
    upgrade security backup restore agenda calendar cal reminder remind alarm clock timer stopwatch date time calc calculator convert app window \
    workspace focus close file find open info folder clipboard codes code alias config help history log clear undo theme font shader wallpaper \
    lock logout suspend poweroff reboot shutdown battery bluetooth wifi vpn network brightness volume sound output input mic mute play playing \
    pause skip previous profile assistant ask screentime dictate speak say speech echo web maps wiki yt screen user account session admin root umbriel noctalia \
    storage disk data installs fetch";

impl Plugin {
    pub fn name(&self) -> &str {
        self.manifest.as_ref().map_or(&self.id, |m| &m.name)
    }
    /// Its name in a question of the launcher. The author can have written a whole sentence, so the quotes are only ours, and it has an end.
    pub fn quoted(&self) -> String {
        let mut letters = self.name().chars().filter(|c| !"\"“”„‟″‶＂〝〞❝❞".contains(*c));
        let start: String = letters.by_ref().take(40).collect();
        format!("“{}{}”", start.trim(), if letters.next().is_some() { "…" } else { "" })
    }
    /// Its name where nothing else says that a plugin speaks, such as in a notification.
    pub fn signature(&self) -> String {
        if self.shipped { self.name().into() } else { format!("{} (plugin)", self.name()) }
    }
    pub fn choice(&self) -> Choice {
        self.choice.lock().unwrap().clone()
    }
    /// Its own files are read only through this.
    pub fn held(&self) -> Result<&Held, String> {
        self.home.as_ref().ok_or_else(|| format!("{} can't be opened", self.folder.display()))
    }
    /// Is it still what lies at its path?
    pub fn there(&self) -> bool {
        self.home.as_ref().map_or_else(|| files::stamp_at(&self.folder) == self.stamp, |h| h.lies_at(&self.folder))
    }
    /// Why no other plugin can lie here: this one may use the folder, now or when the user switches it on again.
    fn reaches(&self, real: &Path) -> Option<String> {
        let given = self.choice().folders.into_iter().find(|f| files::near(real, f))?;
        Some(format!(
            "{} may use {}, so it could change this plugin. Choose another folder, or type “plugin deny {} files” first",
            self.name(),
            given.display(),
            self.id
        ))
    }
    /// Its folder was gone in between, but not what it stored.
    pub fn leftover(&self) -> Option<String> {
        let c = self.choice.lock().unwrap();
        let old = c.agreed.is_none() && c.place.is_some();
        old.then(|| format!("What an earlier “{0}” stored is still there. If you agree, the plugin that is in {1} now can read it. “plugin forget {0} yes” deletes it", self.id, self.folder.display()))
    }
    /// Do its commands count? Nobody gets a word of the prompt, which can be the name of an app, before the user agreed.
    pub fn speaks(&self) -> bool {
        self.manifest.is_some() && self.choice().agreed.is_some() && self.status() != Status::Off
    }
    pub fn status(&self) -> Status {
        let Some(m) = &self.manifest else { return Status::Broken(self.error.clone()) };
        let choice = self.choice.lock().unwrap();
        match &choice.agreed {
            None => Status::Asks(m.permissions.wants().iter().map(|w| w.id).collect()),
            Some(_) if !choice.on => Status::Off,
            Some(old) if !m.permissions.more_than(old).is_empty() => Status::Asks(m.permissions.more_than(old)),
            Some(_) if choice.paused => Status::Paused,
            Some(_) => Status::On,
        }
    }
    /// Its manifest if it may run now, or what the user can do about it.
    pub fn ready(&self) -> Result<&Manifest, String> {
        let (name, id) = (self.name(), &self.id);
        match self.status() {
            Status::On => Ok(self.manifest.as_ref().expect("checked by status")),
            Status::Off => Err(format!("{name} is switched off. Type “plugin enable {id}” to switch it on")),
            Status::Asks(_) => Err(format!(
                "{name} needs your permission first. Type “plugin info {id}” to see what it wants, and “plugin allow {id}” to agree"
            )),
            Status::Paused => Err(format!(
                "{name} is paused because it failed {TRIES} times in a row. “plugin log {id}” shows why, “plugin enable {id}” starts it again"
            )),
            Status::Broken(e) => Err(format!("{name} can't be used: {e}")),
        }
    }
}

/// What of this saved choice counts for the plugin that was added as `place` and whose folder is `stamp`.
fn belongs(choice: Choice, place: &Path, stamp: &str) -> Choice {
    // One that comes with the launcher moves with every update.
    let same = choice.folder == stamp || !place.as_os_str().is_empty() && place.is_relative();
    if choice.place.as_deref() == Some(place) && (choice.agreed.is_none() || same) {
        return choice;
    }
    if choice.place.as_ref().is_some_and(|p| p != place) {
        return Choice::default();
    }
    // An older launcher didn't keep the place, so nobody knows whose data this is.
    let unknown = choice.agreed.is_some() || choice.on;
    Choice { place: unknown.then(|| place.into()), ..choice.ended() }
}

/// Does the user allow this now, by what is saved?
fn may(db: &Step, plugin: &Plugin, permission: &'static str) -> Result<(), String> {
    let choice = belongs(db.choice(&plugin.id)?, &plugin.place, &plugin.stamp);
    plugin.manifest.as_ref().ok_or("not allowed")?.permissions.check(&choice, permission)
}

pub struct Host {
    /// Where installed plugins live, one folder each.
    pub folder: PathBuf,
    /// The plugins that come with the launcher. The user adds them by name.
    pub shipped: Option<PathBuf>,
    /// Folders of the launcher that no plugin may ever get.
    pub own: Vec<PathBuf>,
    pub user: User,
    pub db: Db,
    pub http: Http,
    pub secrets: Arc<dyn Secrets>,
    pub known: keys::Known,
    pub spawner: Spawner,
    pub places: Arc<Places>,
    pub pace: Pace,
    queue: Arc<Queue>,
    pub turns: Turns,
    pub shown: Shown,
    /// Plugins whose lists another plugin has changed. They hear of it.
    pub changed: Mutex<BTreeSet<String>>,
    /// The setting `plugins` is off: nothing is read and no worker starts. So it is until the settings say something else.
    off: AtomicBool,
    work: Duration,
    pub engine: OnceLock<Weak<Engine>>,
    plugins: RwLock<BTreeMap<String, Arc<Plugin>>>,
    /// Workers that have already read their plugin's main file and wait for a search.
    waiting: Mutex<Vec<Run>>,
    /// And those that are reading it.
    preparing: Mutex<Vec<(String, Arc<Wake>)>>,
    pages: Mutex<BTreeMap<u64, Page>>,
    last_page: AtomicU64,
    /// Runs that are under way, by plugin.
    active: Mutex<Vec<(String, Weak<Wake>)>>,
    /// Held while the list of plugins or a decision of the user changes.
    changing: Mutex<()>,
    /// What `explain` said since the start, by plugin, and which entry that is.
    said: Mutex<BTreeMap<String, (String, EntryId)>>,
    /// The id of the `Engine::trouble` that tells of plugins now, and why each of them doesn't work.
    trouble: Mutex<Option<(String, BTreeMap<String, Option<String>>)>>,
    /// Wakes the thread behind timers and events: something changed.
    pub bell: Arc<Wake>,
}

/// From here on the user reads why nothing happens.
const LONG: Duration = Duration::from_secs(3);

/// For how long somebody has to wait.
fn about(time: Duration) -> String {
    match time.as_secs() + 1 {
        s @ 0..100 => format!("about {s} s"),
        s => format!("about {} minutes", s.div_ceil(60)),
    }
}

/// Does a word have letters of more than one alphabet? “Тodo” with a Russian Т looks like “Todo”. Words in Chinese, Japanese and Korean do have Latin
/// letters in them.
fn mixes(word: &str) -> bool {
    let alphabet = |c: char| match c {
        // Letters that are drawn like Latin ones and are others: 𝐓odo, Ｔodo, ᴛodo.
        '\u{250}'..='\u{2af}' | '\u{1d00}'..='\u{1dbf}' | '\u{2100}'..='\u{214f}' | '\u{24b6}'..='\u{24e9}' => 9,
        '\u{ff21}'..='\u{ff5a}' | '\u{1d400}'..='\u{1d7ff}' | '\u{1f130}'..='\u{1f189}' => 9,
        '\0'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' => 1,
        '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}' => 2,
        '\u{400}'..='\u{52f}' | '\u{1c80}'..='\u{1c8f}' | '\u{2de0}'..='\u{2dff}' | '\u{a640}'..='\u{a69f}' => 3,
        '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' => 0,
        '\u{ff66}'..='\u{ffdc}' | '\u{20000}'..='\u{3ffff}' => 0,
        _ => 4,
    };
    let all: BTreeSet<i32> = word.chars().filter(|c| c.is_alphabetic()).map(alphabet).filter(|a| *a != 0).collect();
    all.len() > 1 || all.contains(&9)
}

impl Host {
    pub fn new(
        folder: PathBuf,
        shipped: Option<PathBuf>,
        own: Vec<PathBuf>,
        user: User,
        db: Db,
        http: Http,
        worker: &Path,
        work: Duration,
    ) -> Result<Host, String> {
        Ok(Host {
            folder,
            shipped,
            own,
            user,
            db,
            http,
            secrets: Arc::new(NoSecrets),
            known: Default::default(),
            work,
            spawner: Spawner::new(worker),
            places: Arc::default(),
            pace: Pace::default(),
            queue: Arc::default(),
            turns: Turns::default(),
            shown: Shown::default(),
            changed: Mutex::default(),
            off: AtomicBool::new(true),
            engine: OnceLock::new(),
            plugins: RwLock::default(),
            waiting: Mutex::default(),
            preparing: Mutex::default(),
            pages: Mutex::default(),
            last_page: AtomicU64::new(0),
            active: Mutex::default(),
            changing: Mutex::default(),
            said: Mutex::default(),
            trouble: Mutex::default(),
            bell: Wake::new()?,
        })
    }

    pub fn send(&self, event: Event) {
        if let Some(e) = self.engine.get().and_then(Weak::upgrade) {
            e.send(event);
        }
    }
    pub fn engine(&self) -> Weak<Engine> {
        self.engine.get().cloned().unwrap_or_default()
    }

    /// For everything but a search, which has to be quick.
    pub fn limits(&self) -> Limits {
        Limits { work: self.work, total: Duration::from_secs(120), bytes: 8 << 20, calls: 10_000 }
    }

    // ---------- the list ----------

    pub fn plugins(&self) -> Vec<Arc<Plugin>> {
        self.plugins.read().unwrap().values().cloned().collect()
    }
    pub fn plugin(&self, id: &str) -> Option<Arc<Plugin>> {
        self.plugins.read().unwrap().get(id).cloned()
    }
    /// The same, for whoever wants to do something with it: with what the user decided until now, also in another session.
    pub fn fresh(&self, id: &str) -> Result<Option<Arc<Plugin>>, String> {
        if let Some(p) = self.plugin(id) {
            self.look(&p)?;
        }
        Ok(self.plugin(id))
    }
    pub fn by_command(&self, name: &str) -> Option<Arc<Plugin>> {
        let has = |p: &&Arc<Plugin>| p.speaks() && p.manifest.as_ref().is_some_and(|m| m.commands.iter().any(|c| c.name == name));
        self.plugins.read().unwrap().values().find(has).cloned()
    }

    /// The folder of a plugin that comes with the launcher.
    pub fn official(&self, name: &str) -> Option<PathBuf> {
        let folder = self.shipped.as_ref()?.join(name);
        (manifest::is_word(name) && folder.join("plugin.toml").is_file()).then_some(folder)
    }
    /// One that the user hasn't added, by its exact name.
    pub fn offer(&self, name: &str) -> Option<Plugin> {
        if self.off() {
            return None;
        }
        let folder = self.official(name).filter(|_| self.plugin(name).is_none())?;
        Some(self.read(folder, name.into(), name)).filter(|p| p.manifest.is_some())
    }
    /// Those that the user hasn't added.
    pub fn available(&self) -> Vec<Plugin> {
        let Some(all) = self.shipped.as_ref().and_then(|s| std::fs::read_dir(s).ok()) else { return vec![] };
        let mut all: Vec<Plugin> = all.flatten().filter_map(|e| self.offer(&e.file_name().to_string_lossy())).collect();
        all.sort_by(|a, b| a.id.cmp(&b.id));
        all
    }

    /// Why a new plugin can't have this id.
    pub fn reserved(&self, id: &str) -> Option<String> {
        if RESERVED.contains(&id) {
            return Some(format!("the id “{id}” can't be used. Give the plugin another one"));
        }
        self.official(id).map(|_| format!("“{id}” is a plugin that comes with the launcher. Give yours another id"))
    }
    /// A plugin with such a name could speak for somebody else, in a notification for example.
    pub fn borrowed(&self, written: &str) -> bool {
        // “To-do.” is “todo”, and “Reminders” are “reminder”.
        let bare = |name: &str| name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        let one = |name: &str| bare(name).trim_end_matches('s').to_string();
        let (whole, name) = (bare(written), one(written));
        whole.is_empty()
            || written.split(|c: char| !c.is_alphanumeric()).any(mixes)
            || RESERVED.iter().copied().chain(PARTS.split_whitespace()).any(|n| one(n) == name)
            || [&written.trim().to_lowercase().replace(' ', "-"), &whole, &name, &format!("{name}s")]
                .iter()
                .any(|n| self.official(n).is_some())
    }

    /// Why a plugin can't lie here: another one may use this folder, and could change it.
    pub fn reached(&self, real: &Path) -> Option<String> {
        self.plugins().iter().find_map(|p| p.reaches(real))
    }
    /// Why it can't run with a folder that it was given once.
    pub fn unfit(&self, plugin: &Plugin) -> Option<String> {
        let writes = plugin.manifest.as_ref()?.permissions.writes();
        let why = plugin.choice().folders.iter().find_map(|f| self.user.fit(&files::existing(f), writes).err())?;
        Some(format!("{why}. Type “plugin allow {} files <folder>” to give it another one", plugin.id))
    }
    /// The same for one that is there, wherever its folder has been moved to.
    pub fn within_reach(&self, plugin: &Plugin) -> Option<String> {
        let real = plugin.home.as_ref()?.real()?;
        self.plugins().iter().filter(|p| p.id != plugin.id).find_map(|p| p.reaches(&real))
    }

    /// Folders that no plugin may get: the launcher's own, and those of plugins.
    pub fn taken(&self) -> Vec<PathBuf> {
        self.own.iter().chain(&self.shipped).cloned().chain(self.plugins().iter().map(|p| p.folder.clone())).collect()
    }

    /// Read all plugin folders again.
    pub fn reload(&self) {
        let _changing = self.changing.lock().unwrap();
        self.read_all();
    }
    /// Only while holding `changing`.
    fn read_all(&self) {
        if self.off() {
            return self.replace(BTreeMap::new());
        }
        crate::catalogue::settle(self);
        self.end_rights();
        let mut found = vec![];
        for (place, id) in self.db.linked() {
            // One that came with the launcher is remembered by its name, because its folder moves with every update. A launcher without
            // such a folder must not look for that name wherever it was started.
            let whole = self.shipped.as_ref().map(|s| s.join(&place)).or_else(|| place.is_absolute().then(|| place.clone()));
            let Some(folder) = whole else { continue };
            let p = self.read(folder, place.clone(), &id);
            if id.is_empty() && p.manifest.is_some() {
                let _ = self.db.link(&place, &p.id); // Added before the id was kept.
            }
            found.push(p);
        }
        // Without those that begin with a dot: somebody is still filling them.
        let whole = |e: &std::fs::DirEntry| !e.file_name().as_encoded_bytes().starts_with(b".");
        let folders = std::fs::read_dir(&self.folder).map(|d| d.flatten().filter(whole).map(|e| e.path()).filter(|p| p.is_dir()).collect());
        let mut folders: Vec<PathBuf> = folders.unwrap_or_default();
        folders.sort();
        found.extend(folders.into_iter().map(|f| self.read(f, PathBuf::new(), "")));
        let reach = |p: &Plugin| {
            let real = files::existing(&p.folder);
            found.iter().filter(|o| !std::ptr::eq(*o, p)).find_map(|o| o.reaches(&real))
        };
        let reached: Vec<Option<String>> = found.iter().map(reach).collect();
        for (p, why) in found.iter_mut().zip(reached) {
            let Some(why) = why else { continue };
            (p.manifest, p.error) = (None, why);
            // The other one may have changed its code already, so what the user agreed to doesn't count any more.
            let choice = p.choice.get_mut().unwrap();
            if choice.agreed.is_some() {
                *choice = std::mem::take(choice).ended();
                let _ = self.db.choose(&p.id, choice);
            }
        }
        // Two never share an id, or one could use what the user gave to the other. The one that the user agreed to stays.
        found.sort_by_key(|p| !p.choice.lock().unwrap().agreed.is_some());
        let mut all = BTreeMap::<String, Arc<Plugin>>::new();
        for mut p in found {
            if let Some(first) = all.get(&p.id) {
                let error = format!("there is another plugin with the id “{}”, in {}", p.id, first.folder.display());
                let free =
                    (2..).map(|n| format!("{}-{n}", p.id)).find(|id| !all.contains_key(id) && self.db.choice(id) == Choice::default());
                p = Plugin { id: free.expect("one of them is free"), manifest: None, error, choice: Mutex::default(), ..p };
            }
            // The same one goes on, with its runs. One that changed or is gone stops.
            let old = self.plugin(&p.id).filter(|o| {
                o.there()
                    && o.home.is_some() == p.home.is_some()
                    && o.choice() == p.choice()
                    && (&o.folder, &o.place, &o.manifest, &o.error) == (&p.folder, &p.place, &p.manifest, &p.error)
            });
            all.insert(p.id.clone(), old.unwrap_or_else(|| Arc::new(p)));
        }
        self.replace(all);
        self.explain();
    }

    /// Why a plugin that was on doesn't work now.
    pub fn trouble(&self, p: &Plugin) -> Option<String> {
        let choice = p.choice();
        if !choice.on {
            return None;
        }
        match p.status() {
            Status::Asks(_) if choice.agreed.is_none() => Some(format!(
                "{} is off until you agree again: its folder is another one now, or an older {} didn't remember which one it was. Type “plugin info {}” to see what it wants",
                p.name(),
                launcher_core::NAME,
                p.id
            )),
            Status::Asks(_) | Status::Broken(_) => p.ready().err(),
            _ => self.unfit(p),
        }
    }
    /// One entry in the log for each plugin with trouble, as long as it has it. Otherwise the user would only find that a command or a timer
    /// does nothing any more. Only while holding `changing`.
    fn explain(&self) {
        let Some(engine) = self.engine().upgrade() else { return };
        let now: BTreeMap<String, String> = self.plugins().iter().filter_map(|p| Some((p.id.clone(), self.trouble(p)?))).collect();
        let mut said = self.said.lock().unwrap();
        let about = |id: &str| format!("{} {id}", manage::COMMAND);
        let take_out = |id: &str, entry: EntryId| {
            // The number can belong to something else: after the log was cleared, or in the log of another session.
            let ours = |e: &Entry| {
                e.id == entry && e.input == about(id) && matches!(&e.source, Source::Plugin { id, .. } if id == launcher_core::NAME)
            };
            if engine.log(Some(entry + 1), 1).iter().any(ours) {
                engine.remove(entry);
                self.db.untell(id, entry);
            }
        };
        let own: Vec<_> = said.iter().map(|(id, (_, entry))| (id.clone(), *entry)).collect();
        said.retain(|id, (why, _)| now.get(id) == Some(why));
        for (id, entry) in own.into_iter().chain(self.db.told()).filter(|(id, _)| !said.contains_key(id)) {
            take_out(&id, entry);
        }
        for (id, why) in now {
            if said.contains_key(&id) {
                continue;
            }
            let line = Line::toned(&crate::plugins::sentence(why.clone()), Tone::Warn);
            let entry = engine.notice(&about(&id), vec![line]);
            // The number comes with the entry, so a launcher that is killed right here leaves an entry that nobody takes out. The log is written
            // by a thread of its own, so mostly the entry is lost then too.
            for other in self.db.tell(&id, entry) {
                take_out(&id, other); // Written at the same moment by another launcher that still has this log.
            }
            said.insert(id, (why, entry));
        }
        drop(said);
        self.tell_trouble(&engine);
    }

    /// One line for all plugins that were on and don't work now, also when the settings leave out the log. A broken folder would fill the window otherwise.
    /// Only ids are in it, because a plugin chooses its name itself.
    fn tell_trouble(&self, engine: &Engine) {
        let paused = |p: &Plugin| matches!(p.status(), Status::Paused);
        let all: Vec<_> = self.plugins().into_iter().filter(|p| paused(p) || self.trouble(p).is_some()).collect();
        let new = match all.as_slice() {
            [] => None,
            [p] if paused(p) => {
                let text =
                    format!("The plugin {} is paused, because it failed {TRIES} times in a row. “plugin log {}” says why", p.id, p.id);
                Some((format!("{} {}", manage::COMMAND, p.id), text))
            }
            [p] => Some((
                format!("{} {}", manage::COMMAND, p.id),
                format!("The plugin {} doesn't work now. “plugin info {}” says why", p.id, p.id),
            )),
            many => Some((ID.into(), format!("{} plugins don't work now. “plugin” says which", many.len()))),
        };
        let mut old = self.trouble.lock().unwrap();
        let why: BTreeMap<_, _> = all.iter().map(|p| (p.id.clone(), self.trouble(p))).collect();
        // Another one is news, or another reason, also when the words stay the same.
        let known = |before: &BTreeMap<_, _>| why.iter().all(|(id, why)| before.get(id) == Some(why));
        if let Some((gone, _)) = old.take().filter(|(id, before)| new.as_ref().is_none_or(|new| new.0 != *id) || !known(before)) {
            engine.trouble(&gone, None);
        }
        if let Some((id, text)) = new {
            engine.trouble(&id, Some(Line::toned(&text, Tone::Warn)));
            *old = Some((id, why));
        }
    }

    /// The new list. What is no longer in it stops.
    fn replace(&self, all: BTreeMap<String, Arc<Plugin>>) {
        let old = std::mem::replace(&mut *self.plugins.write().unwrap(), all);
        for (id, p) in old {
            if self.plugin(&id).is_none_or(|new| !Arc::ptr_eq(&new, &p)) {
                self.retire(&p);
            }
        }
        self.drop_waiting(None);
        self.bell.ring();
    }

    /// It is no longer in the list. Whoever still holds it, such as a slow search, can do nothing with it any more. This and `current` do the
    /// same twice, on purpose: either is enough, and no test notices when one is gone. Keep both.
    fn retire(&self, plugin: &Plugin) {
        *plugin.choice.lock().unwrap() = Choice::default();
        self.stop(&plugin.id);
        self.take_back(&plugin.id);
    }
    /// Is it the one in the list? Whoever works for it asks this after `watch`: it leaves the list first and is stopped then, so one of the two
    /// always notices. Not superfluous beside `retire`, see there.
    pub fn current(&self, plugin: &Plugin) -> bool {
        self.plugins.read().unwrap().get(&plugin.id).is_some_and(|p| std::ptr::eq(Arc::as_ptr(p), plugin))
    }

    pub fn off(&self) -> bool {
        self.off.load(Ordering::SeqCst)
    }
    /// Switched off, everything stops at once and the list is empty. True: they are on from now.
    pub fn switch(&self, on: bool) -> bool {
        let new = self.off.swap(!on, Ordering::SeqCst) == on;
        if new {
            self.reload();
            if let Some(e) = self.engine().upgrade() {
                e.refresh_commands();
            }
        }
        new && on
    }

    /// Delete everything about a plugin. `reload` finds it again, as a new one, if it is still there. Returns what the user should read when its keys
    /// couldn't be deleted.
    pub fn forget(&self, id: &str) -> Result<Option<String>, String> {
        let changing = self.changing.lock().unwrap();
        let old = self.plugins.write().unwrap().remove(id);
        old.iter().for_each(|p| self.retire(p));
        self.db.forget(id).inspect_err(|_| self.read_all())?; // Then all of it is still there.
        drop(changing);
        // “backup undo” would bring it back.
        if let Some(e) = self.engine().upgrade() {
            e.forgotten("plugins", id);
        }
        // Last, and without a lock: the user may have to open the keyring. Nobody can use its keys any more, or save another one.
        Ok(keys::forget(self, id))
    }

    /// Exchange everything about these plugins, for a backup that comes back. While `work` does that, none of them runs or stores anything.
    pub fn exchange<T>(&self, ids: &[String], work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let _changing = self.changing.lock().unwrap();
        let old: Vec<_> = {
            let mut all = self.plugins.write().unwrap();
            ids.iter().filter_map(|id| all.remove(id)).collect()
        };
        old.iter().for_each(|p| self.retire(p));
        let done = work();
        self.read_all();
        done
    }

    /// Whoever deletes a plugin's folder is done with it, or has exchanged it. If there is one again, it has to ask.
    fn end_rights(&self) {
        for (id, place) in self.db.places() {
            let folder = if place.as_os_str().is_empty() { self.folder.join(&id) } else { place };
            // Those that come with the launcher have only a name, and stay.
            if !folder.is_absolute() {
                continue;
            }
            let loaded = self.plugin(&id).filter(|p| p.folder == folder);
            // A number like that of the old folder doesn't make another one the same: the one that is loaded is still held. But that says nothing about
            // a choice for a later folder, which an update of ours has put there.
            let ended = |old: &Choice| {
                let gone = loaded.as_ref().is_some_and(|p| p.stamp == old.folder && !p.there());
                old.agreed.is_some() && (gone || files::stamp_at(&folder) != old.folder)
            };
            if ended(&self.db.choice(&id)) {
                // Once more, in one step with the change: the launcher in another session may be exchanging the folder and the choice just now.
                let end = |old: Choice| ended(&old).then(|| old.ended());
                let _ = self.db.change_choice(&id, end);
            }
        }
    }

    /// `id`: the one it had when the user added it. Empty: the name of its folder.
    fn read(&self, folder: PathBuf, place: PathBuf, id: &str) -> Plugin {
        let base = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (own, held) = (place.as_os_str().is_empty(), Held::open(&folder));
        let stamp = held.as_ref().map(Held::stamp).unwrap_or_default();
        let mut read = held.as_ref().map_err(String::clone).and_then(|h| kolahal::manifest(h, &base));
        if let Ok(m) = &mut read
            && self.official(&place.to_string_lossy()).is_none()
            && self.borrowed(&m.name)
        {
            m.name = m.id.clone();
        }
        // What it may do and has stored belongs to its id. So the id can't change, and nobody else can have it.
        let read = read.and_then(|m| match id {
            "" if own && m.id != base => Err(format!("its folder must have the name of its id, “{}”", m.id)),
            "" => Ok(m),
            id if m.id != id => {
                Err(format!("its id is “{}” now and was “{id}” when you added it. If this is right, remove it and add it again", m.id))
            }
            _ => Ok(m),
        });
        let id = match &read {
            Ok(m) => m.id.clone(),
            Err(_) => launcher_core::entry::clean(if id.is_empty() { &base } else { id }),
        };
        let choice = self.db.choice(&id);
        let read = read.and_then(|m| match &choice.place {
            Some(p) if *p != place => {
                Err(format!("an earlier plugin “{id}” left its data here. Type “plugin forget {id} yes” to delete that first"))
            }
            None if own => self.reserved(&id).map_or(Ok(m), Err),
            _ => Ok(m),
        });
        let choice = belongs(choice, &place, &stamp);
        let (manifest, error) = read.map_or_else(|e| (None, e), |m| (Some(m), String::new()));
        let home = held.ok().filter(|_| choice.active());
        let shipped = self.shipped.is_some() && folder.parent() == self.shipped.as_deref();
        Plugin { choice: Mutex::new(choice), id, folder, place, shipped, stamp, home, manifest, error }
    }

    /// `work` while the list stays as it is, if this plugin is still in it and its folder the same. It mustn't call anything that changes the list.
    /// Whoever changes a choice asks this first and not in the step of the database: `keep` holds the list and then waits for the database, so the
    /// other way round both could wait for each other for ever.
    pub fn still<T>(&self, plugin: &Plugin, work: impl FnOnce() -> T) -> Option<T> {
        let _changing = self.changing.lock().unwrap();
        (self.current(plugin) && plugin.there()).then(work)
    }

    /// Change what the user decided about a plugin. Takes effect at once, also for runs that are under way.
    pub fn decide(&self, plugin: &Plugin, change: impl FnOnce(&mut Choice)) -> Result<(), String> {
        let _changing = self.changing.lock().unwrap();
        let changed = || format!("{} changed in this moment. Try again", plugin.name());
        // The last run of a plugin that is gone must not write its permissions back, and nobody agrees to a folder that came just now.
        if !self.current(plugin) || !plugin.there() {
            self.read_all();
            return Err(changed());
        }
        let (mut new, mut another) = (Choice::default(), false);
        // From what is saved now, not from the copy in memory: another session can have taken something away since.
        self.db.change_choice(&plugin.id, |saved| {
            another = saved.place.as_ref().is_some_and(|p| *p != plugin.place);
            if another {
                return None;
            }
            let old = belongs(saved, &plugin.place, &plugin.stamp);
            new = old.clone();
            change(&mut new);
            if new.agreed.is_some() {
                (new.place, new.folder) = (Some(plugin.place.clone()), plugin.stamp.clone());
            }
            (new != old).then(|| new.clone())
        })?;
        if another {
            // The user agreed to another one with this id, perhaps in another session. The new list says why this one can't be used.
            self.read_all();
            manage::refresh(self);
            let now = self.plugins().into_iter().find(|p| (&p.folder, &p.place) == (&plugin.folder, &plugin.place));
            return Err(now.map(|p| p.error.clone()).filter(|e| !e.is_empty()).unwrap_or_else(changed));
        }
        self.take(plugin, new);
        Ok(())
    }

    /// See whether the user has decided something about this plugin in another session: the launcher there has the same database, but can't
    /// tell this one. Every run asks here before it hands anything to a plugin. An error means that nobody knows, and then nothing may run.
    pub fn look(&self, plugin: &Plugin) -> Result<(), String> {
        if plugin.manifest.is_none() {
            return Ok(()); // It can't do anything, whatever is saved.
        }
        let saved = || self.db.saved_choice(&plugin.id).map(|c| belongs(c, &plugin.place, &plugin.stamp));
        if saved()? == *plugin.choice.lock().unwrap() {
            return Ok(());
        }
        let _changing = self.changing.lock().unwrap();
        // Once more: perhaps `decide` was only half done, or somebody else has seen it too.
        let now = saved()?;
        if self.current(plugin) && now != plugin.choice() {
            self.take(plugin, now);
        }
        Ok(())
    }

    /// From now on this is what the user decided. Only while holding `changing`.
    fn take(&self, plugin: &Plugin, new: Choice) {
        if new.active() != plugin.home.is_some() {
            self.read_all(); // Its folder has to be opened or closed, so there is a new one in the list now.
            return manage::refresh(self); // Its commands come or go with that.
        }
        *plugin.choice.lock().unwrap() = new;
        if plugin.status() != Status::On {
            self.stop(&plugin.id);
            self.take_back(&plugin.id);
        }
        self.drop_waiting(Some(&plugin.id));
        self.bell.ring();
        self.explain();
    }

    /// Something that a plugin stores (`writes`) or reads. Not when it is no longer in the list, or was forgotten in another session: the next
    /// one with its id would find it, or it would read what that one has stored.
    pub fn keep<T>(&self, plugin: &Plugin, writes: bool, work: impl FnOnce(&Step) -> Result<T, String>) -> Result<T, String> {
        self.keep_after(plugin, |_| Ok(()), writes, work)
    }
    /// With a first `look`, see `Db::step_after`.
    pub fn keep_after<T>(
        &self,
        plugin: &Plugin,
        look: impl FnOnce(&Step) -> Result<(), String>,
        writes: bool,
        work: impl FnOnce(&Step) -> Result<T, String>,
    ) -> Result<T, String> {
        let gone = || Err(format!("{} isn't there any more", plugin.name()));
        // `forget` takes the plugin out of the list before it deletes anything, and waits for this lock.
        let all = self.plugins.read().unwrap();
        if all.get(&plugin.id).is_none_or(|p| !std::ptr::eq(Arc::as_ptr(p), plugin)) {
            return gone();
        }
        self.db.step_after(look, writes, |db| match belongs(db.choice(&plugin.id)?, &plugin.place, &plugin.stamp).agreed {
            Some(_) => work(db),
            None => gone(),
        })
    }
    /// Something with what another plugin has stored, the `owner`, for one that has the `permission` for that. Both are asked in one step with it.
    pub fn keep_for<T>(
        &self,
        plugin: &Plugin,
        permission: &'static str,
        owner: &Plugin,
        writes: bool,
        work: impl FnOnce(&Step) -> Result<T, String>,
    ) -> Result<T, String> {
        let all = self.plugins.read().unwrap();
        for p in [plugin, owner] {
            if all.get(&p.id).is_none_or(|o| !std::ptr::eq(Arc::as_ptr(o), p)) {
                return Err(format!("{} isn't there any more", p.name()));
            }
        }
        self.db.step(writes, |db| {
            may(db, plugin, permission)?;
            let theirs = belongs(db.choice(&owner.id)?, &owner.place, &owner.stamp);
            if theirs.active() { work(db) } else { Err(format!("{} is switched off", owner.name())) }
        })
    }
    /// Asked right before something in another part of the launcher that needs a `permission`. Not in one step with it: that part has locks of its
    /// own, and nothing of what it does is found by the next plugin with this id.
    pub fn permitted(&self, plugin: &Plugin, permission: &'static str) -> Result<(), String> {
        self.keep(plugin, false, |db| may(db, plugin, permission))
    }
    /// A line for “plugin log”.
    pub fn note(&self, plugin: &Plugin, line: &str) {
        let _ = self.keep(plugin, true, |db| {
            db.note(&plugin.id, line);
            Ok(())
        });
    }

    /// Settings with the defaults for those the user hasn't changed.
    pub fn settings(&self, plugin: &Plugin) -> serde_json::Value {
        let mut saved = self.db.settings(&plugin.id);
        let all = plugin.manifest.iter().flat_map(|m| &m.settings);
        all.map(|s| (s.name.clone(), saved.remove(&s.name).unwrap_or_else(|| s.default.clone()))).collect::<serde_json::Map<_, _>>().into()
    }

    /// Count how a run that nobody watched ended. Returns a line for the log when the user should know: at the first failure, and when
    /// the plugin is paused.
    pub fn count(&self, plugin: &Plugin, error: Option<&str>) -> Option<String> {
        let before = plugin.choice.lock().unwrap().failures;
        let Some(error) = error else {
            if before > 0 {
                let _ = self.decide(plugin, |c| c.failures = 0);
            }
            return None;
        };
        let mut failures = before + 1; // If the database can't be read.
        let _ = self.decide(plugin, |c| {
            failures = 0;
            // Another session can have switched it off or forgotten it meanwhile. Then nobody counts any more.
            if c.active() {
                failures = c.failures + 1;
                (c.failures, c.paused) = (failures, c.paused || failures >= TRIES);
            }
        });
        let (name, id) = (plugin.name(), &plugin.id);
        match failures {
            1 => Some(error.into()),
            TRIES => {
                Some(format!("{error}\n{name} failed {TRIES} times in a row and is paused. Type “plugin enable {id}” to start it again"))
            }
            _ => None,
        }
    }

    // ---------- runs ----------

    /// Before a plugin takes one of the few places for what the user has started, it waits until it doesn't owe the launcher any time, see pace.rs,
    /// and with little left of what it may use also until the one before is done. Others can run meanwhile. `tell` hears when that takes long.
    pub fn turn(&self, plugin: &Plugin, wake: &Arc<Wake>, most: Duration, tell: impl FnOnce(String)) -> Result<Turn, Stop> {
        self.watch(&plugin.id, wake);
        let (turn, end, mut tell) = (self.queue.join(&plugin.id, wake), Instant::now() + most, Some(tell));
        loop {
            let (wait, now) = (self.pace.owes(&plugin.id), Instant::now());
            let first = !self.pace.low(&plugin.id) || turn.is_first();
            if wait.is_zero() && first {
                return Ok(turn);
            }
            if now + wait >= end {
                let again = if first { format!("in {}", about(wait)) } else { "when its other commands are done".into() };
                return Err(Stop::NoStart(format!("it has kept the launcher busy. Try again {again}")));
            }
            let when = if first { format!("in {}", about(wait)) } else { "when its command before this one is done".into() };
            if (!first || wait > LONG)
                && let Some(tell) = tell.take()
            {
                tell(format!("{} has kept the launcher busy, and starts {when}", plugin.name()));
            }
            // The end of the one before rings.
            let next = now + Duration::from_secs(1);
            wake.sleep(if first { next.min(now + wait) } else { next });
            if wake.stopped() || !self.current(plugin) || plugin.ready().is_err() {
                return Err(Stop::Worker(End::Stopped));
            }
        }
    }
    pub fn place(&self, what: For) -> Result<Place, Stop> {
        self.places
            .take(what)
            .ok_or_else(|| Stop::NoStart("too many plugins are busy. Close a page, or try again when one has finished".into()))
    }
    /// None when all are busy until `end`, or nobody wants this search any more.
    pub fn place_for_search(&self, end: Instant, wake: &Wake) -> Option<Place> {
        while !wake.stopped() && Instant::now() < end {
            if let Some(place) = self.places.take(For::Search) {
                return Some(place);
            }
            // One that only waits makes room.
            let mut all = self.waiting.lock().unwrap();
            let oldest = (!all.is_empty()).then(|| all.remove(0));
            drop(all);
            if oldest.is_none() {
                self.places.wait();
            }
        }
        None
    }

    pub fn watch(&self, plugin: &str, wake: &Arc<Wake>) {
        let mut active = self.active.lock().unwrap();
        active.retain(|(_, w)| w.strong_count() > 0);
        active.push((plugin.into(), Arc::downgrade(wake)));
    }
    /// Stop everything that this plugin is doing.
    pub fn stop(&self, plugin: &str) {
        let active = self.active.lock().unwrap();
        active.iter().filter(|(id, _)| id == plugin).filter_map(|(_, w)| w.upgrade()).for_each(|w| w.stop());
        // Without its sender a page closes.
        self.pages.lock().unwrap().retain(|_, p| !matches!(p, Page::Plugin(id, ..) if id == plugin));
    }

    // ---------- pages ----------

    fn add_page(&self, page: Page) -> u64 {
        let id = self.last_page.fetch_add(1, Ordering::Relaxed) + 1;
        let mut all = self.pages.lock().unwrap();
        while all.len() >= PAGES {
            if let Some((_, Page::Plugin(.., wake))) = all.pop_first() {
                wake.close();
            }
        }
        all.insert(id, page);
        id
    }
    pub fn open_page(&self, plugin: &str, wake: &Arc<Wake>) -> (u64, Receiver<Message>) {
        let (tx, rx) = mpsc::channel();
        (self.add_page(Page::Plugin(plugin.into(), tx, wake.clone())), rx)
    }
    pub fn ask(&self, question: Question) -> u64 {
        self.add_page(Page::Question(Box::new(question)))
    }
    /// A page of the launcher itself that is about plugins. It is forgotten when the user closes it, or by `page::close`.
    pub fn own_page(&self, handler: Handler) -> u64 {
        self.add_page(Page::Own(handler))
    }
    pub fn forget_page(&self, id: u64) {
        self.pages.lock().unwrap().remove(&id);
    }
    pub fn page_event(self: &Arc<Self>, id: u64, event: PageEvent, activation: &Activation) {
        let mut pages = self.pages.lock().unwrap();
        match pages.get(&id) {
            Some(Page::Plugin(_, events, wake)) => {
                let closed = event == PageEvent::Closed;
                let _ = events.send(Message::Event(event, activation.clone(), Instant::now()));
                if closed {
                    wake.close(); // It can be busy with something else, and reads this only afterwards.
                }
            }
            Some(Page::Question(q)) => {
                let question = q.clone();
                drop(pages);
                ask::event(self, id, &question, event, activation);
            }
            Some(Page::Own(handler)) => {
                let handler = handler.clone();
                if event == PageEvent::Closed {
                    pages.remove(&id);
                }
                drop(pages); // It may open another page.
                handler(self, id, event, activation);
            }
            None => {}
        }
    }
    /// The window is there again.
    pub fn shown(&self) {
        for page in self.pages.lock().unwrap().values() {
            if let Page::Plugin(_, events, _) = page {
                let _ = events.send(Message::Shown);
            }
        }
    }

    // ---------- workers that wait ----------

    pub fn take_waiting(&self, plugin: &str) -> Option<Run> {
        let mut all = self.waiting.lock().unwrap();
        let i = all.iter().position(|r| r.plugin.id == plugin)?;
        Some(all.swap_remove(i))
    }
    #[cfg(feature = "testing")]
    pub fn waits(&self, plugin: &str) -> bool {
        self.waiting.lock().unwrap().iter().any(|r| r.plugin.id == plugin)
    }
    /// None: this plugin has a worker for the next search, or will have one in a moment.
    pub fn prepare(&self, plugin: &str) -> Option<Preparing<'_>> {
        let mut all = self.preparing.lock().unwrap();
        if all.iter().any(|(id, _)| id == plugin) || self.waiting.lock().unwrap().iter().any(|r| r.plugin.id == plugin) {
            return None;
        }
        let wake = Wake::new().ok()?;
        all.push((plugin.into(), wake.clone()));
        Some(Preparing { host: self, wake })
    }
    pub fn prepares(&self, plugin: &str) -> bool {
        self.preparing.lock().unwrap().iter().any(|(id, _)| id == plugin)
    }
    pub fn stop_preparing(&self) {
        self.preparing.lock().unwrap().iter().for_each(|(_, w)| w.stop());
    }
    pub fn park(&self, run: Run) {
        let mut all = self.waiting.lock().unwrap();
        if self.current(&run.plugin) && !all.iter().any(|r| r.plugin.id == run.plugin.id) {
            all.push(run);
        }
    }
    /// Those of one plugin, or all.
    pub fn drop_waiting(&self, plugin: Option<&str>) {
        let gone: Vec<Run> = {
            let mut all = self.waiting.lock().unwrap();
            let (gone, stay) = std::mem::take(&mut *all).into_iter().partition(|r| plugin.is_none_or(|p| r.plugin.id == p));
            *all = stay;
            gone
        };
        drop(gone); // Ends the processes, without holding the lock.
    }
}

pub struct Preparing<'a> {
    host: &'a Host,
    pub wake: Arc<Wake>,
}
impl Drop for Preparing<'_> {
    fn drop(&mut self) {
        self.host.preparing.lock().unwrap().retain(|(_, w)| !Arc::ptr_eq(w, &self.wake));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::Store;
    use launcher_core::store::Memory;

    /// As an older launcher wrote it.
    #[test]
    fn a_choice_without_a_place() {
        let dir = std::env::temp_dir().join(format!("choice-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bank")).unwrap();
        std::fs::write(dir.join("bank/plugin.toml"), "id = 'bank'\nname = 'Bank'\nversion = '1'\napi = 1\nmain = 'main.lua'\n").unwrap();
        let db = Db::open(None).unwrap();
        db.choose("bank", &Choice { on: true, agreed: Some(Default::default()), ..Choice::default() }).unwrap();
        let host =
            Host::new(dir.clone(), None, vec![], User::default(), db, Http::default(), Path::new("/nowhere"), Duration::from_secs(1))
                .unwrap();
        assert!(host.switch(true));
        let p = host.plugin("bank").unwrap();
        assert!(matches!(p.status(), Status::Asks(_)) && p.leftover().is_some(), "{:?}", p.status());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pages_of_the_launcher_itself() {
        let (dir, host, _) = two("own-page");
        let host = Arc::new(host);
        let (heard, hears) = mpsc::channel();
        let handler: Handler = Arc::new(move |host, id, event, _| {
            // It may open another one, or close this one.
            host.forget_page(host.own_page(Arc::new(|_, _, _, _| {})));
            heard.send((id, event)).unwrap();
        });
        let id = host.own_page(handler);
        for event in [PageEvent::Button("a".into()), PageEvent::Closed, PageEvent::Button("b".into())] {
            host.page_event(id, event, &Activation::default());
        }
        assert_eq!(hears.try_iter().collect::<Vec<_>>(), [(id, PageEvent::Button("a".into())), (id, PageEvent::Closed)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Somebody is still filling it.
    #[test]
    fn a_folder_that_begins_with_a_dot() {
        let (dir, host, _) = two("dot-folder");
        std::fs::rename(dir.join("bank"), dir.join(".bank")).unwrap();
        host.reload();
        assert!(host.plugins().is_empty());
        std::fs::rename(dir.join(".bank"), dir.join("bank")).unwrap();
        host.reload();
        assert_eq!(host.plugins().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same user has a launcher in two sessions, both with the plugin “bank” and the same database. The user agreed in the first one.
    fn two(name: &str) -> (PathBuf, Host, Host) {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bank")).unwrap();
        let toml = "id = 'bank'\nname = 'Bank'\nversion = '1'\napi = 1\nmain = 'main.lua'\n[permissions]\ncopy = { why = 'x' }\n";
        std::fs::write(dir.join("bank/plugin.toml"), toml).unwrap();
        let open = || {
            let (db, work) = (Db::open(Some(&dir.join("plugins.sqlite"))).unwrap(), Duration::from_secs(1));
            let host = Host::new(dir.clone(), None, vec![], User::default(), db, Http::default(), Path::new("/nowhere"), work).unwrap();
            host.switch(true);
            host
        };
        let one = open();
        allow(&one, "bank");
        let two = open();
        (dir, one, two)
    }
    fn bank(host: &Host) -> Arc<Plugin> {
        host.plugin("bank").unwrap()
    }
    fn allow(host: &Host, id: &str) {
        let p = host.plugin(id).unwrap();
        let agreed = p.manifest.as_ref().map(|m| m.permissions.clone());
        host.decide(&p, |c| (c.on, c.agreed, c.allowed) = (true, agreed, ["copy".to_string()].into())).unwrap();
    }

    /// A run in one session ends after the user took something away in the other. Counting it must not give that back.
    #[test]
    fn a_count_gives_nothing_back() {
        let (dir, one, two) = two("count-back");
        one.decide(&bank(&one), |c| c.allowed.clear()).unwrap();
        two.count(&bank(&two), Some("it failed"));
        let now = one.db.choice("bank");
        assert!(now.allowed.is_empty() && now.failures == 1, "a permission is back: {now:?}");
        assert!(bank(&two).choice().allowed.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_count_switches_nothing_on() {
        let (dir, one, two) = two("count-off");
        one.decide(&bank(&one), |c| c.on = false).unwrap();
        two.count(&bank(&two), Some("it failed"));
        let now = one.db.choice("bank");
        assert!(!now.on && now.agreed.is_some(), "it is on again: {now:?}");
        assert_eq!(bank(&two).status(), Status::Off);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_count_after_everything_was_forgotten() {
        let (dir, one, two) = two("count-forgotten");
        one.forget("bank").unwrap();
        two.count(&bank(&two), Some("it failed"));
        assert_eq!(one.db.choice("bank"), Choice::default());
        assert!(matches!(bank(&two).status(), Status::Asks(_)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failures_in_two_sessions_add_up() {
        let (dir, one, two) = two("count-both");
        let fails = |host: &Host| host.count(&bank(host), Some("it failed"));
        let said: Vec<_> = [&one, &two, &one, &two].into_iter().map(fails).collect();
        assert_eq!(one.db.choice("bank").failures, 4);
        assert_eq!(said, [Some("it failed".into()), None, None, None]);
        assert!(fails(&two).is_some_and(|t| t.contains("failed 5 times in a row and is paused")));
        assert_eq!((one.db.choice("bank").failures, bank(&two).status()), (5, Status::Paused));
        // Also at the same moment.
        std::thread::scope(|s| drop([&one, &two].map(|host| s.spawn(move || (0..50).for_each(|_| drop(fails(host)))))));
        assert_eq!(one.db.choice("bank").failures, 105);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The log has one entry about a plugin that doesn't work, and which one that is stands in the database.
    fn log_of(host: &Host, log: &Arc<Memory>) -> Arc<Engine> {
        let engine = Engine::new(Default::default(), log.clone(), vec![]).0;
        host.engine.set(Arc::downgrade(&engine)).unwrap();
        engine
    }
    fn said(log: &Memory) -> Vec<String> {
        log.load(None, 1000).iter().filter(|e| e.input == "plugin bank").map(|e| format!("{} {}", e.id, e.text())).collect()
    }
    fn write_toml(dir: &Path, name: &str) {
        let toml =
            format!("id = 'bank'\nname = 'Bank'\nversion = '1'\napi = 1\nmain = 'main.lua'\n[permissions]\n{name} = {{ why = 'x' }}\n");
        std::fs::write(dir.join("bank/plugin.toml"), toml).unwrap();
    }

    /// Two launchers find out at the same moment, and write into one log.
    #[test]
    fn found_out_by_two_at_once() {
        let (dir, one, two) = two("told-at-once");
        let log = Arc::new(Memory::default());
        let engine = log_of(&one, &log);
        two.engine.set(Arc::downgrade(&engine)).unwrap();
        for n in 0..60 {
            write_toml(&dir, &format!("nonsense-{n}"));
            std::thread::scope(|s| drop([&one, &two].map(|host| s.spawn(|| host.reload()))));
            assert_eq!(said(&log).len(), 1, "round {n}: {:?}", said(&log));
        }
        assert_eq!(one.trouble.lock().unwrap().clone().map(|t| t.0).as_deref(), Some("plugin bank"));
        write_toml(&dir, "copy");
        [&one, &two].into_iter().for_each(Host::reload);
        assert!(said(&log).is_empty(), "{:?}", said(&log));
        assert_eq!(*one.trouble.lock().unwrap(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// “2 plugins don't work now” can mean others than before.
    #[test]
    fn another_one_that_doesnt_work_is_news() {
        let (dir, one, _two) = two("told-anew");
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        one.engine.set(Arc::downgrade(&engine)).unwrap();
        let broken = |all: &[&str], what: &str| {
            for id in ["a", "b", "c", "d"] {
                std::fs::create_dir_all(dir.join(id)).unwrap();
                let what = if all.contains(&id) { what } else { "copy" };
                let toml = format!(
                    "id = '{id}'\nname = '{id}'\nversion = '1'\napi = 1\nmain = 'main.lua'\n[permissions]\n{what} = {{ why = 'x' }}\n"
                );
                std::fs::write(dir.join(id).join("plugin.toml"), toml).unwrap();
                std::fs::write(dir.join(id).join("main.lua"), "").unwrap();
            }
            one.reload();
            let all = std::iter::from_fn(|| events.try_recv().ok());
            let all = all.filter_map(|e| if let launcher_core::Event::Status(all) = e { Some(all) } else { None });
            all.map(|all| all.iter().map(|s| s.line.text()).collect::<String>()).collect::<Vec<_>>()
        };
        let says = |n: u32| format!("{n} plugins don't work now. “plugin” says which");
        assert_eq!(broken(&[], ""), [""; 0]);
        ["a", "b", "c", "d"].into_iter().for_each(|id| allow(&one, id));
        assert_eq!(broken(&["a", "b"], "nonsense"), [says(2)]);
        assert_eq!(broken(&["a", "b"], "nonsense"), [""; 0], "nothing new");
        assert_eq!(broken(&["b", "c"], "nonsense"), [String::new(), says(2)]);
        assert_eq!(broken(&["a", "b", "c"], "nonsense"), [String::new(), says(3)]);
        assert_eq!(broken(&["b", "c"], "nonsense"), [says(2)], "one works again, and nobody has to read that anew");
        assert_eq!(broken(&["b", "c"], "rubbish"), [String::new(), says(2)], "repaired, and wrong again");
        assert_eq!(broken(&[], ""), [""]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The launcher in the second session has a log of its own, in which the numbers mean something else. It must not take away what the first one
    /// knows about its log.
    #[test]
    fn found_out_by_two_with_their_own_logs() {
        let (dir, one, two) = two("told-in-two-logs");
        let logs = [Arc::new(Memory::default()), Arc::new(Memory::default())];
        let engines = (log_of(&one, &logs[0]), log_of(&two, &logs[1]));
        for _ in 0..3 {
            engines.1.notice("something else", vec![]);
        }
        write_toml(&dir, "nonsense");
        for host in [&one, &two, &one, &two] {
            host.reload();
        }
        let count = || logs.each_ref().map(|log| said(log).len());
        assert_eq!(count(), [1, 1]);
        // The first one starts anew, with the log that it had.
        drop((one, engines.0));
        let (db, work) = (Db::open(Some(&dir.join("plugins.sqlite"))).unwrap(), Duration::from_secs(1));
        let one = Host::new(dir.clone(), None, vec![], User::default(), db, Http::default(), Path::new("/nowhere"), work).unwrap();
        let _engine = log_of(&one, &logs[0]);
        one.switch(true);
        assert_eq!(count(), [1, 1], "{:?}", said(&logs[0]));
        write_toml(&dir, "copy");
        [&one, &two].into_iter().for_each(Host::reload);
        assert_eq!(count(), [0, 0], "{:?} {:?}", said(&logs[0]), said(&logs[1]));
        assert_eq!(logs[1].load(None, 9).len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An earlier plugin with this id left its data. It stays known whose data that is, or the new one could read it without a word. The second
    /// session has read the list before that, and still thinks that nothing is saved.
    #[test]
    fn what_belongs_to_another_one_stays() {
        let (dir, one, two) = two("not-its-own");
        one.forget("bank").unwrap();
        [&one, &two].into_iter().for_each(Host::reload);
        one.db.choose("bank", &Choice { on: true, place: Some("/old/bank".into()), ..Choice::default() }).unwrap();
        one.reload();
        assert!(matches!(bank(&one).status(), Status::Broken(why) if why.contains("left its data here")));
        assert!(matches!(bank(&two).status(), Status::Asks(_)));
        for host in [&one, &two] {
            let said = host.decide(&bank(host), |c| (c.on, c.agreed) = (true, Some(Default::default())));
            assert_eq!(one.db.choice("bank").place, Some("/old/bank".into()));
            assert!(said.is_err_and(|e| e.contains("left its data here")));
            assert!(host.decide(&bank(host), |c| c.on = false).is_err());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Nobody knows what is in there, so it stays as it is.
    #[test]
    fn a_decision_without_a_look_at_the_last_one() {
        let (dir, one, two) = two("count-unreadable");
        let db = rusqlite::Connection::open(dir.join("plugins.sqlite")).unwrap();
        let row = |name: &str| db.query_row(&format!("SELECT {name} FROM choice"), [], |r| r.get::<_, String>(0)).unwrap();
        one.decide(&bank(&one), |c| c.allowed.clear()).unwrap();
        let before = row("value");
        // The old name is what makes reading fail. Writing goes by the place of the column.
        db.execute_batch("ALTER TABLE choice RENAME COLUMN value TO other").unwrap();
        let said = two.decide(&bank(&two), |c| c.failures = 1);
        assert_eq!(row("other"), before);
        assert!(said.is_err_and(|e| e.starts_with("the plugin database: ")));
        assert!(two.look(&bank(&two)).is_err() && two.fresh("bank").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// One session forgets the plugin, and the user agrees to another one with its id. A run of the old one is still under way in the other
    /// session and hasn't looked again. It leaves nothing for the new one, and reads nothing of it.
    #[test]
    fn what_an_old_run_stores_and_reads() {
        let (dir, one, two) = two("old-run");
        let old = bank(&two);
        let set = |host: &Host, p: &Plugin, value: i32| host.keep(p, true, |db| db.set("bank", "key", &value.to_string()));
        let get = |host: &Host, p: &Plugin| host.keep(p, false, |db| db.get("bank", "key"));
        set(&two, &old, 1).unwrap();
        assert_eq!(get(&two, &old), Ok(Some("1".into())));
        one.forget("bank").unwrap();
        assert!(set(&two, &old, 2).is_err(), "it left something for the next one");
        std::fs::rename(dir.join("bank"), dir.join("old")).unwrap();
        std::fs::create_dir(dir.join("bank")).unwrap();
        std::fs::copy(dir.join("old/plugin.toml"), dir.join("bank/plugin.toml")).unwrap();
        one.reload();
        allow(&one, "bank");
        assert_eq!(get(&one, &bank(&one)), Ok(None));
        set(&one, &bank(&one), 3).unwrap();
        assert!(get(&two, &old).is_err() && set(&two, &old, 4).is_err());
        two.note(&old, "planted");
        assert_eq!((get(&one, &bank(&one)), one.db.notes("bank", 9)), (Ok(Some("3".into())), vec![]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Puts another folder in the place of the plugin's.
    fn exchange(dir: &Path) {
        std::fs::create_dir(dir.join("next")).unwrap();
        std::fs::copy(dir.join("bank/plugin.toml"), dir.join("next/plugin.toml")).unwrap();
        let old = (0..).map(|n| dir.join(format!("old-{n}"))).find(|p| !p.exists()).unwrap();
        std::fs::rename(dir.join("bank"), &old).unwrap();
        std::fs::remove_file(old.join("plugin.toml")).unwrap(); // It isn't a plugin any more.
        std::fs::rename(dir.join("next"), dir.join("bank")).unwrap();
    }

    /// An update of ours exchanges the folder and the choice in one step. The rights stay, also in the other session, which has the old one loaded.
    #[test]
    fn an_update_keeps_the_rights() {
        let (dir, one, two) = two("update-keeps");
        for _ in 0..2 {
            let updated = one.db.change_choice("bank", |old| {
                exchange(&dir);
                Some(Choice { folder: files::stamp_at(&dir.join("bank")), ..old })
            });
            updated.unwrap();
            // The other one looks by itself, or because something in the folder changed.
            two.look(&bank(&two)).unwrap();
            [&two, &one, &two].into_iter().for_each(Host::reload);
            for host in [&one, &two] {
                assert_eq!(bank(host).status(), Status::On);
                assert!(bank(host).choice().allowed.contains("copy") && bank(host).there());
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// While the other session makes updates, this one reads all plugins again and again. It never takes a folder that is there for a moment only
    /// for one that somebody has exchanged.
    #[test]
    fn an_update_beside_a_reload() {
        let (dir, one, two) = two("update-beside");
        std::thread::scope(|s| {
            let updates = s.spawn(|| {
                for _ in 0..30 {
                    let update = |old: Choice| {
                        assert!(old.agreed.is_some(), "the rights are gone");
                        exchange(&dir);
                        std::thread::sleep(Duration::from_millis(1));
                        Some(Choice { folder: files::stamp_at(&dir.join("bank")), ..old })
                    };
                    one.db.change_choice("bank", update).unwrap();
                }
            });
            while !updates.is_finished() {
                two.reload();
            }
            updates.join().unwrap();
        });
        [&one, &two].into_iter().for_each(Host::reload);
        assert_eq!((bank(&one).status(), bank(&two).status()), (Status::On, Status::On));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Somebody else exchanges it, in three ways. Nothing is left of the rights, whichever session sees it first.
    #[test]
    fn an_exchange_ends_the_rights() {
        for way in ["by hand", "with a link", "with the same number"] {
            for first in 0..2 {
                let (dir, one, two) = two(&format!("exchange-{first}-{}", way.replace(' ', "-")));
                let hosts = [&one, &two];
                match way {
                    "with a link" => {
                        exchange(&dir);
                        std::fs::rename(dir.join("bank"), dir.join("elsewhere")).unwrap();
                        std::os::unix::fs::symlink("elsewhere", dir.join("bank")).unwrap();
                    }
                    "by hand" => exchange(&dir),
                    // Some disks don't know when a folder was made, and give its number to the next one. Here: what is known of the old one fits the
                    // new one too, only the folder that is held isn't that.
                    _ => {
                        let held: Vec<_> = hosts.iter().map(|h| (Held::open(&dir.join("bank")).ok(), bank(h))).collect();
                        exchange(&dir);
                        let stamp = files::stamp_at(&dir.join("bank"));
                        one.db.change_choice("bank", |old| Some(Choice { folder: stamp.clone(), ..old })).unwrap();
                        for (host, (home, p)) in hosts.iter().zip(held) {
                            let choice = Choice { folder: stamp.clone(), ..p.choice() };
                            let (folder, place, manifest) = (p.folder.clone(), p.place.clone(), p.manifest.clone());
                            let same = Plugin {
                                id: p.id.clone(),
                                folder,
                                place,
                                shipped: false,
                                stamp: stamp.clone(),
                                home,
                                manifest,
                                error: String::new(),
                                choice: Mutex::new(choice),
                            };
                            host.plugins.write().unwrap().insert("bank".into(), Arc::new(same));
                        }
                    }
                }
                hosts[first].reload();
                hosts[1 - first].reload();
                for host in hosts {
                    assert!(matches!(bank(host).status(), Status::Asks(_)), "{way}: {:?}", bank(host).status());
                    assert!(bank(host).choice().allowed.is_empty() && bank(host).choice().on);
                }
                assert_eq!(one.db.choice("bank").agreed, None, "{way}");
                std::fs::remove_dir_all(&dir).unwrap();
            }
        }
    }
}
