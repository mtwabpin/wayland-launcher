//! The commands `wallpaper` and `shader`, wallpapers among the search results, and everything the wallpaper process has to be told.
use crate::{Choice, Gallery, Look, Saved, client, gallery::Entry, settings, size, thumbs};
use launcher_core::config::Config;
use launcher_core::ipc::Wallpaper;
use launcher_core::{Action, Block, Call, CommandInfo, Engine, Icon, Item, Kind, Output, Provider, Query, paths};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

/// Below apps that match as well, above commands that only have the word in their description.
const NAMED: i32 = 595;
/// The user has typed "wallpaper" or "shader set", so it is one of these.
const LISTED: i32 = 1490;

#[derive(Default)]
pub struct Shaders {
    shared: Arc<Shared>,
    /// To the thread that talks to the wallpaper, because nothing here may wait for it.
    jobs: OnceLock<Sender<Job>>,
}

#[derive(Default)]
struct Shared {
    engine: OnceLock<Weak<Engine>>,
    gallery: Gallery,
    /// What the wallpaper remembers, somewhere else in tests.
    state: Option<PathBuf>,
    /// Every shader with the place of its small picture.
    list: Mutex<Arc<Vec<(Entry, PathBuf)>>>,
    /// What the list was made from.
    seen: Mutex<Option<(Stamp, Look)>>,
    /// Live values from plugins, kept for a wallpaper that starts later.
    values: Mutex<BTreeMap<String, f32>>,
    monitors: Mutex<Vec<Monitor>>,
    /// The window was opened since they were looked up.
    old_monitors: AtomicBool,
    /// Only one thread may start the process.
    starting: Mutex<()>,
    /// The shaders and theme whose small pictures were asked for last.
    pictured: Mutex<Vec<PathBuf>>,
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
    Values(BTreeMap<String, f32>),
}

impl Shaders {
    /// Live numbers for shaders: "weather.rain" = 0.4. For plugins and the battery.
    pub fn values(&self, values: BTreeMap<String, f32>) {
        self.tell(Job::Values(values));
    }

    fn tell(&self, job: Job) {
        if let Some(jobs) = self.jobs.get() {
            let _ = jobs.send(job);
        }
    }
}

impl Provider for Shaders {
    fn id(&self) -> &str {
        "shaders"
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.shared.engine.set(engine);
        let (jobs, todo) = channel();
        let shared = self.shared.clone();
        if std::thread::Builder::new().name("wallpaper".into()).spawn(move || shared.work(&todo)).is_ok() {
            let _ = self.jobs.set(jobs);
        }
    }
    fn configure(&self, config: &Arc<Config>) {
        self.tell(Job::Settings(config.clone()));
    }
    fn opened(&self) {
        self.tell(Job::Window);
    }
    fn closed(&self) {
        self.tell(Job::Window);
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [
            ("wallpaper", "[<name>|<picture>|off] [on <monitor>]", "Shows a shader or a picture behind the windows, such as “wallpaper koi speed=0.5”"),
            ("shader", "list | set <setting>=<value> | export <name>", "Shaders: all of them, settings of the wallpaper, and images made from them"),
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
        let mut found: Vec<(usize, u32, &(Entry, PathBuf))> = list.iter().filter_map(|e| {
            let at = matches(&e.0, wanted)?;
            Some((at.0, at.1, e))
        }).collect();
        found.sort_by_key(|f| f.0);
        if score == LISTED && shared.old_monitors.swap(false, Relaxed) {
            self.tell(Job::Monitors);
        }
        let monitors = shared.monitors.lock().unwrap().clone();
        let letters = wanted.chars().count() as u32;
        let mut items: Vec<Item> = found.iter().enumerate().map(|(i, (_, at, e))| {
            let matched = if wanted.is_empty() || *at == u32::MAX { vec![] } else { (*at..at + letters).collect() };
            Item { matched, score: score - i as i32, ..item(e, &monitors) }
        }).collect();
        if score == LISTED && "off".starts_with(wanted) {
            items.push(Item { score: score - items.len() as i32, ..off() });
        }
        if found.iter().any(|(_, _, (e, picture))| !e.header.needs_photo && !picture.exists()) {
            shared.clone().picture();
        }
        items
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let args: Vec<&str> = call.args.iter().map(String::as_str).collect();
        match (call.name.as_str(), args.as_slice()) {
            ("wallpaper", []) | ("shader", [] | ["list"]) => self.shared.show_list(out),
            ("wallpaper", args) | ("shader", ["set", args @ ..]) => self.shared.set(args, out),
            ("shader", ["export", args @ ..]) => self.shared.export(args, out),
            (_, [other, ..]) => Err(format!("“shader {other}” isn't a command. There are: shader list, shader set, shader export")),
            _ => Err("this can't be run".into()),
        }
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

fn item((e, picture): &(Entry, PathBuf), monitors: &[Monitor]) -> Item {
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
        id: format!("shader:{}", e.id), title: e.title.clone(), subtitle: "Wallpaper".into(), kind: Kind::Command, matched: vec![], score: 0, action, more,
        icon: if picture.exists() { Icon::File(picture.clone()) } else { Icon::Builtin("command".into()) }, provider: String::new(),
    }
}

fn off() -> Item {
    Item {
        id: "shader:off".into(), title: "No wallpaper".into(), subtitle: "Turns it off on every monitor".into(), icon: Icon::Builtin("command".into()),
        kind: Kind::Command, matched: vec![], score: 0, action: Action::Run("wallpaper off".into()), more: vec![], provider: String::new(),
    }
}

/// "~/x" as the shell has it, and anything else from the home folder, where a launcher has no better place to start.
fn full(path: &str) -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    match path.strip_prefix('~') {
        Some("") => home,
        Some(rest) if rest.starts_with('/') => home.join(&rest[1..]),
        _ => home.join(path),
    }
}

/// What people call a shader, a picture or a colour, as `Gallery::find` wants it.
fn spec(list: &[(Entry, PathBuf)], words: &[&str]) -> Result<String, String> {
    let text = words.join(" ");
    if let [one] = words {
        if one.starts_with("color:") || one.starts_with('#') {
            return Ok(format!("color:{}", one.trim_start_matches("color:")));
        }
        let path = one.strip_prefix("photo:").unwrap_or(one);
        if path.contains('/') || path != *one {
            let file = full(path);
            let shader = file.extension().is_some_and(|e| e == "frag" || e == "glsl");
            return Ok(if shader { file.to_string_lossy().into_owned() } else { format!("photo:{}", file.display()) });
        }
    }
    let same = |e: &&(Entry, PathBuf)| e.0.id == text || e.0.id == text.replace(' ', "-") || e.0.title.eq_ignore_ascii_case(&text);
    list.iter().find(same).map(|e| e.0.id.clone()).ok_or_else(|| format!("there is no shader called “{text}”. “shader list” shows them all"))
}

impl Shared {
    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.get()?.upgrade()
    }

    fn saved(&self) -> Saved {
        Saved::load(self.state.as_ref().unwrap_or(&Saved::path()))
    }

    /// The thread that keeps the wallpaper up to date.
    fn work(self: Arc<Shared>, todo: &Receiver<Job>) {
        let mut config: Option<Arc<Config>> = None;
        while let Ok(job) = todo.recv() {
            match job {
                Job::Settings(new) => {
                    let old = config.replace(new.clone());
                    self.look(&new);
                    match old {
                        None => self.begin(&new),
                        Some(old) if client::running() => {
                            if old.theme != new.theme {
                                self.say(&Wallpaper::Theme { theme: new.theme.clone() });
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
                        self.say(&self.window());
                    }
                    if let Some(c) = config.as_ref().filter(|_| self.engine().is_some_and(|e| e.visible())) {
                        self.look(c); // A shader file may be new.
                        self.old_monitors.store(true, Relaxed);
                    }
                }
                Job::Monitors => drop(self.look_at_monitors()),
                Job::Values(values) => {
                    self.values.lock().unwrap().extend(values.clone());
                    if client::running() {
                        self.say(&Wallpaper::Values { values });
                    }
                }
            }
        }
    }

    /// For news that nobody waits for. An error has no place to go: the wallpaper says what is wrong when the user asks for something.
    fn say(&self, message: &Wallpaper) {
        let _ = client::ask(message);
    }

    /// The blurred window lies over the wallpaper, and blurring a moving picture costs more than the picture itself.
    fn window(&self) -> Wallpaper {
        let why = "panel".into();
        if self.engine().is_some_and(|e| e.visible()) { Wallpaper::Pause { why } } else { Wallpaper::Resume { why } }
    }

    /// At the start of the launcher: finds the wallpaper that still runs, or starts the one the user has chosen.
    fn begin(&self, config: &Config) {
        if client::running() {
            // After an update the old version would stay until the next login.
            let status = client::ask(&Wallpaper::Status).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
            let theirs = status.and_then(|s| Some(PathBuf::from(s["program"].as_str()?)));
            match client::program().canonicalize() {
                Ok(ours) if theirs.is_some_and(|t| t != ours) => client::quit(),
                // One that crashed while its window was open has left the wallpaper paused.
                _ => return self.greet(config),
            }
        }
        if self.saved().any() {
            let _ = self.ensure(config);
        }
    }

    fn greet(&self, config: &Config) {
        self.say(&Wallpaper::Theme { theme: config.theme.clone() });
        self.say(&Wallpaper::Power { power: config.wallpaper.clone() });
        self.say(&self.window());
        let values = self.values.lock().unwrap().clone();
        if !values.is_empty() {
            self.say(&Wallpaper::Values { values });
        }
    }

    /// Starts the wallpaper process if there is none. It stays when the launcher ends.
    fn ensure(&self, config: &Config) -> Result<(), String> {
        let _one = self.starting.lock().unwrap();
        if client::running() {
            return Ok(());
        }
        let program = client::program();
        let fail = |e: std::io::Error| format!("can't start {}: {e}", program.display());
        let mut command = Command::new(&program);
        command.arg("run").stdin(Stdio::null()).stdout(Stdio::null());
        // SAFETY: setsid may be called between fork and exec.
        unsafe { command.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
        let mut child = command.spawn().map_err(fail)?;
        let start = Instant::now();
        while !client::running() {
            if let Some(status) = child.try_wait().map_err(fail)? {
                return Err(format!("the wallpaper ended right away ({status}). “{} run” in a terminal says why", program.display()));
            }
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the wallpaper didn't start within 5 seconds".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Somebody has to take note when it ends one day.
        let _ = std::thread::Builder::new().name("wallpaper-end".into()).spawn(move || child.wait());
        self.greet(config);
        Ok(())
    }

    /// Reads the shaders, if there is something new.
    fn look(&self, config: &Config) {
        let look = Look::from(&config.theme);
        let seen = Some((self.gallery.stamp(), look.clone()));
        if std::mem::replace(&mut *self.seen.lock().unwrap(), seen.clone()) == seen {
            return;
        }
        let entries = self.gallery.list().into_iter();
        let list = entries.filter_map(|e| Some((e.clone(), thumbs::path(&self.gallery.find(&e.id).ok()?, &look)))).collect();
        *self.list.lock().unwrap() = Arc::new(list);
        self.search_again();
    }

    /// There is something else to find now, or a picture for it.
    fn search_again(&self) {
        if let Some(engine) = self.engine().filter(|e| e.visible()) {
            engine.search_again();
        }
    }

    /// Has the missing small pictures made, once for each set of shaders and each theme.
    fn picture(self: Arc<Shared>) {
        let wanted: Vec<PathBuf> = self.list.lock().unwrap().iter().map(|e| e.1.clone()).collect();
        if std::mem::replace(&mut *self.pictured.lock().unwrap(), wanted.clone()) == wanted {
            return;
        }
        let Some(engine) = self.engine() else { return };
        let theme = engine.config().theme.clone();
        drop(engine);
        let _ = std::thread::Builder::new().name("pictures".into()).spawn(move || {
            let _ = thumbs::request(&self.gallery, &theme, || self.search_again());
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
        let engine = self.engine().ok_or("the launcher is about to end")?;
        let monitors = self.monitors.lock().unwrap().clone();
        let items = || {
            let list = self.list.lock().unwrap().clone();
            Block::List(list.iter().map(|e| item(e, &monitors)).collect())
        };
        let block = out.block(items());
        // The first time, the small pictures take a few seconds.
        thumbs::request(&self.gallery, &engine.config().theme, || out.set(block, items()))
    }

    fn set(&self, args: &[&str], out: &Output) -> Result<(), String> {
        let engine = self.engine().ok_or("the launcher is about to end")?;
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
                return Err("there is no wallpaper to turn off".into());
            }
            Wallpaper::Set { output, shader: "off".into(), params: BTreeMap::new(), photo: None }
        } else if words.is_empty() {
            // Settings for what is on now. The others stay as they are.
            let now = match &output {
                Some(o) => saved.wanted(o),
                None => saved.all.as_ref().filter(|c| !c.off()).or(saved.monitors.values().find(|c| !c.off())),
            };
            let now = now.ok_or("there is no wallpaper yet. “wallpaper koi” shows one")?;
            let mut params = now.params.clone();
            params.extend(settings(&crate::Header::parse(&self.gallery.find(&now.shader)?.text), &pairs)?);
            Wallpaper::Set { output, shader: now.shader.clone(), params, photo: photo.take().or(now.photo.clone()) }
        } else {
            let shader = spec(&self.list.lock().unwrap(), &words)?;
            let params = settings(&crate::Header::parse(&self.gallery.find(&shader)?.text), &pairs)?;
            Wallpaper::Set { output, shader, params, photo }
        };
        self.ensure(&engine.config())?;
        let problems = client::ask(&message)?;
        if !problems.is_empty() {
            out.text(&problems);
        }
        if !self.saved().any() {
            client::quit(); // Nothing left to show.
        }
        Ok(())
    }

    fn export(&self, args: &[&str], out: &Output) -> Result<(), String> {
        let engine = self.engine().ok_or("the launcher is about to end")?;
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
            return Err("which shader? For example: shader export koi --size 3840x2160 -o koi.png".into());
        }
        let shader = spec(&self.list.lock().unwrap(), &words)?;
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
        for (w, h) in &sizes {
            let size = format!("{w}x{h}");
            let to = target(file.as_deref(), &shader, &size, sizes.len() > 1);
            let mut command = Command::new(client::program());
            command.args(["export", &shader, "--size", &size, "--theme", &theme, "-o"]).arg(&to).args(&pass);
            let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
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
                return Err(if error.trim().is_empty() { "the image wasn't finished".into() } else { error.trim().into() });
            }
            out.block(Block::Image(to.clone()));
            out.dim(&format!("{size}, {}", to.display()));
        }
        Ok(())
    }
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
        let s = Shaders { shared: Arc::new(Shared { gallery: Gallery { folders: vec![] }, state, ..Shared::default() }), jobs: OnceLock::new() };
        s.shared.look(&Config::default());
        *s.shared.pictured.lock().unwrap() = s.shared.list.lock().unwrap().iter().map(|e| e.1.clone()).collect(); // so that nothing starts
        s
    }

    #[test]
    fn finds_wallpapers_by_what_people_type() {
        let s = shaders();
        let found = |text: &str| s.search(&Query::new(text)).iter().map(|i| i.id.trim_start_matches("shader:").to_string()).collect::<Vec<_>>();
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
        assert!(one(&["nothing", "here"]).unwrap_err().contains("“nothing here”"));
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
        assert!(run("wallpaper nothing").contains("no shader called"));
        assert!(run("wallpaper koi nope=1").contains("no setting"));
        assert!(run("wallpaper koi speed=fast").contains("is a number from"));
        assert!(run("shader set speed=1").contains("no wallpaper yet"));
        assert!(run("wallpaper off").contains("no wallpaper to turn off"));
        assert!(run("shader dance").contains("shader list"));
        assert!(run("shader export").contains("which shader"));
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
