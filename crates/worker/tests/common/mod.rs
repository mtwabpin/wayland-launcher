//! A launcher without a window, with plugins in a folder of its own, and a small web server that stands in for the internet.
#![allow(dead_code)]
use launcher_core::config::Config;
use launcher_core::secrets::InMemory;
use launcher_core::{Activation, Engine, Entry, Event, Item, Provider, Secrets, State, store::Memory};
use launcher_plugins::{Http, Options, Plugins, User};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Launcher {
    pub engine: Arc<Engine>,
    pub plugins: Arc<Plugins>,
    pub events: async_channel::Receiver<Event>,
    pub dir: PathBuf,
    /// Events that were not about the entry somebody waited for.
    pub others: Mutex<Vec<Event>>,
    pub log: Arc<Memory>,
    pub keyring: Arc<dyn Secrets>,
}

pub fn worker() -> PathBuf {
    env!("CARGO_BIN_EXE_launcher-worker").into()
}

/// The official plugins, in this repository.
pub fn shipped() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins").canonicalize().unwrap()
}

pub fn folder() -> PathBuf {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let n = NUMBER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("plugins-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("launcher/plugins")).unwrap();
    dir.canonicalize().unwrap()
}

impl Launcher {
    pub fn new(dir: PathBuf, http: Http) -> Launcher {
        Launcher::with(dir, http, worker(), Duration::from_secs(5))
    }
    /// `work`: how long a command may work.
    pub fn with(dir: PathBuf, http: Http, worker: PathBuf, work: Duration) -> Launcher {
        Launcher::beside(Some(shipped()), dir, http, worker, work)
    }
    /// Without the official plugins, so that a test can have one with such a name.
    pub fn bare(dir: PathBuf, http: Http) -> Launcher {
        Launcher::beside(None, dir, http, worker(), Duration::from_secs(5))
    }
    pub fn beside(shipped: Option<PathBuf>, dir: PathBuf, http: Http, worker: PathBuf, work: Duration) -> Launcher {
        // Never the real home of whoever runs the tests.
        let home = dir.join("home");
        let user = User::new(|name| (name == "HOME").then(|| home.clone().into()), dir.join("etc"));
        Launcher::of(user, shipped, dir, http, worker, work)
    }
    pub fn of(user: User, shipped: Option<PathBuf>, dir: PathBuf, http: Http, worker: PathBuf, work: Duration) -> Launcher {
        Launcher::start(user, shipped, dir, http, worker, work, Arc::default(), Arc::new(InMemory::default()), vec![])
    }
    pub fn with_keyring(keyring: Arc<dyn Secrets>, dir: PathBuf, http: Http) -> Launcher {
        let home = dir.join("home");
        let user = User::new(|name| (name == "HOME").then(|| home.clone().into()), dir.join("etc"));
        Launcher::start(user, None, dir, http, worker(), Duration::from_secs(5), Arc::default(), keyring, vec![])
    }
    /// With the official plugins, and with other parts of the launcher after them.
    pub fn among(more: Vec<Arc<dyn Provider>>, dir: PathBuf, http: Http) -> Launcher {
        Launcher::among_all(Some(shipped()), more, dir, http)
    }
    pub fn among_all(shipped: Option<PathBuf>, more: Vec<Arc<dyn Provider>>, dir: PathBuf, http: Http) -> Launcher {
        let home = dir.join("home");
        let user = User::new(|name| (name == "HOME").then(|| home.clone().into()), dir.join("etc"));
        Launcher::start(user, shipped, dir, http, worker(), Duration::from_secs(5), Arc::default(), Arc::new(InMemory::default()), more)
    }
    /// End it and start a new one with the same files and log. The plugins in the folder “shipped” come with it.
    pub fn again(self, between: impl FnOnce(&Path)) -> Launcher {
        self.again_with(Http::default(), between)
    }
    pub fn again_with(mut self, http: Http, between: impl FnOnce(&Path)) -> Launcher {
        let (dir, log, keyring) = (std::mem::take(&mut self.dir), self.log.clone(), self.keyring.clone());
        drop(self);
        between(&dir);
        let home = dir.join("home");
        let user = User::new(|name| (name == "HOME").then(|| home.clone().into()), dir.join("etc"));
        let shipped = Some(dir.join("shipped")).filter(|s| s.is_dir());
        Launcher::start(user, shipped, dir, http, worker(), Duration::from_secs(5), log, keyring, vec![])
    }
    #[allow(clippy::too_many_arguments)]
    fn start(
        user: User,
        shipped: Option<PathBuf>,
        dir: PathBuf,
        http: Http,
        worker: PathBuf,
        work: Duration,
        log: Arc<Memory>,
        keyring: Arc<dyn Secrets>,
        more: Vec<Arc<dyn Provider>>,
    ) -> Launcher {
        let home = dir.join("launcher");
        let options = Options {
            folder: home.join("plugins"),
            shipped,
            database: Some(home.join("plugins.sqlite")),
            own: vec![home],
            worker,
            secrets: keyring.clone(),
            http,
            work,
        };
        let plugins = Arc::new(Plugins::of(user, options).unwrap());
        // The plugins come last, as in the launcher itself.
        let all = [more, vec![plugins.clone() as Arc<dyn Provider>]].concat();
        let (engine, events) = Engine::new(Config::default(), log.clone(), all);
        Launcher { engine, plugins, events, dir, others: Default::default(), log, keyring }
    }

    /// Put a plugin into the folder and let the launcher see it.
    pub fn install(&self, id: &str, manifest: &str, files: &[(&str, &str)]) {
        write(&self.dir.join("launcher/plugins").join(id), id, manifest, files);
        self.run("plugin reload");
    }

    pub fn event(&self) -> Event {
        let end = Instant::now() + Duration::from_secs(60); // The kernel alone can hold up a new sandbox for 10.
        loop {
            match self.events.try_recv() {
                Ok(e) => return e,
                Err(_) if Instant::now() > end => panic!("nothing happened for 60 seconds"),
                Err(_) => std::thread::sleep(Duration::from_micros(200)),
            }
        }
    }
    /// The next event that `pick` wants. The others are kept in `others`.
    pub fn wait<T>(&self, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
        loop {
            let e = self.event();
            if let Some(t) = pick(&e) {
                return t;
            }
            self.others.lock().unwrap().push(e);
        }
    }
    pub fn finished(&self, id: i64) -> Entry {
        self.wait(|e| match e {
            Event::Entry(e) if e.id == id && e.state != State::Running => Some(Entry::clone(e)),
            _ => None,
        })
    }
    pub fn run(&self, line: &str) -> Entry {
        self.finished(self.engine.submit(line).unwrap())
    }
    /// The text of a command that must work.
    pub fn text(&self, line: &str) -> String {
        let e = self.run(line);
        assert_eq!(e.state, State::Done, "{line}: {}", e.text());
        e.text()
    }
    pub fn error(&self, line: &str) -> String {
        match self.run(line).state {
            State::Failed(e) => e,
            s => panic!("{line}: {s:?}"),
        }
    }
    /// Nobody agreed to this plugin, or not any more. Its commands don't exist.
    pub fn asks(&self, id: &str) -> bool {
        self.text(&format!("plugin info {id}")).contains(&format!("“plugin allow {id}” to agree"))
    }
    /// All results for this text.
    pub fn search(&self, text: &str) -> Vec<Item> {
        let n = self.engine.search(text);
        self.wait(|e| match e {
            Event::Results { search, items, .. } if *search == n && !items.is_empty() => Some(items.clone()),
            _ => None,
        })
    }
    pub fn activate(&self, item: &Item) {
        self.engine.activate(item, 0, Activation::default());
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn write(folder: &Path, id: &str, manifest: &str, files: &[(&str, &str)]) {
    std::fs::create_dir_all(folder).unwrap();
    let main = files[0].0;
    let mut name = id.to_string();
    name[..1].make_ascii_uppercase();
    let head = format!("id = \"{id}\"\nname = \"{name}\"\nversion = \"1.0\"\napi = 1\nmain = \"{main}\"\n");
    std::fs::write(folder.join("plugin.toml"), head + manifest).unwrap();
    for (name, text) in files {
        std::fs::write(folder.join(name), text).unwrap();
    }
}

pub fn wait(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Every host name leads here too. It keeps every request from the beginning, gives them all the same answer, and none while it holds.
pub struct Web {
    asked: Mutex<Vec<String>>,
    pub hold: AtomicBool,
    pub answer: Mutex<&'static str>,
}
impl Web {
    pub fn start(answer: &'static str) -> (Arc<Web>, Http) {
        let (web, listener) = (
            Arc::new(Web { asked: Mutex::default(), hold: AtomicBool::new(false), answer: Mutex::new(answer) }),
            TcpListener::bind("127.0.0.1:0").unwrap(),
        );
        let (me, at) = (web.clone(), listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let web = me.clone();
                std::thread::spawn(move || {
                    let Some((head, _)) = request(&mut BufReader::new(stream.try_clone().unwrap())) else { return };
                    web.asked.lock().unwrap().push(head.split(' ').nth(1).unwrap_or_default().into());
                    let start = Instant::now();
                    while web.hold.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(5) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let answer = *web.answer.lock().unwrap();
                    let _ = write!(&stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}", answer.len());
                });
            }
        });
        (web, Http::with_server(at))
    }
    pub fn count(&self, path: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|p| *p == path).count()
    }
}

/// Every host name leads here. Counts its requests.
pub fn server() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (at, count) = (listener.local_addr().unwrap(), Arc::new(AtomicUsize::new(0)));
    let counter = count.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let counter = counter.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                while let Some((head, body)) = request(&mut reader) {
                    counter.fetch_add(1, Ordering::Relaxed);
                    if answer(&mut &stream, &head, &body).is_none() {
                        return;
                    }
                }
            });
        }
    });
    (at, count)
}

fn request(reader: &mut impl BufRead) -> Option<(String, Vec<u8>)> {
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        head += &line;
    }
    let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((head, body))
}

fn answer(mut out: impl Write, head: &str, body: &[u8]) -> Option<()> {
    let mut first = head.lines().next()?.split(' ');
    let (method, path) = (first.next()?, first.next()?);
    let mut reply = |status: &str, more: &str, body: &[u8]| -> Option<()> {
        // In one piece: two would wait for each other on the way.
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n{more}\r\n", body.len());
        out.write_all(&[head.as_bytes(), body].concat()).ok()
    };
    match path.split_once('?').unwrap_or((path, "")) {
        ("/json", _) => {
            reply("200 OK", "Content-Type: application/json\r\nSet-Cookie: a=b\r\n", br#"{"rain": [0, null, 2.5], "ok": true}"#)
        }
        ("/to", target) => reply("302 Found", &format!("Location: {target}\r\n"), b""),
        ("/keep", target) => reply("307 Temporary Redirect", &format!("Location: {target}\r\n"), b""),
        ("/loop", _) => reply("302 Found", "Location: /loop\r\n", b""),
        ("/echo", _) => {
            let mut lines: Vec<&str> = head.lines().skip(1).collect();
            lines.sort_by_key(|l| l.to_lowercase());
            reply("200 OK", "", format!("{method}\n{}\n{}", lines.join("\n").to_lowercase(), String::from_utf8_lossy(body)).as_bytes())
        }
        ("/objects", _) => reply("200 OK", "", format!("[{}0]", r#"{"a":0},"#.repeat(500_000)).as_bytes()),
        ("/big", _) => reply("200 OK", "", &vec![b'x'; 5 << 20]),
        ("/slow", _) => {
            std::thread::sleep(Duration::from_secs(3));
            None
        }
        ("/hang", _) => {
            std::thread::sleep(Duration::from_secs(60));
            None
        }
        ("/drip", _) => {
            write!(out, "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n").ok()?;
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(100));
                out.write_all(b"x").and_then(|_| out.flush()).ok()?;
            }
            None
        }
        ("/broken", _) => out.write_all(b"\xff\x00 nonsense\r\n\r\n").ok().and(None),
        ("/chunked", _) => {
            write!(out, "HTTP/1.1 103 Early Hints\r\nLink: x\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n")
                .ok()?;
            std::thread::sleep(Duration::from_millis(20));
            write!(out, "7;x=y\r\n, world\r\n0\r\n\r\n").ok()
        }
        ("/until-close", _) => write!(out, "HTTP/1.1 200 OK\r\n\r\nall of it").ok().and(None),
        ("/cut", _) => write!(out, "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nonly this").ok().and(None),
        ("/cut-chunk", _) => write!(out, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n50\r\nonly this").ok().and(None),
        ("/endless-chunk", _) => {
            write!(out, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5;").ok()?;
            while out.write_all(&[b'x'; 1000]).is_ok() {}
            None
        }
        ("/headers", _) => {
            write!(out, "HTTP/1.1 200 OK\r\n").ok()?;
            while write!(out, "A: {}\r\n", "x".repeat(1000)).is_ok() {}
            None
        }
        ("/packed", _) => reply("200 OK", "Content-Encoding: gzip\r\n", b"\x1f\x8b"),
        ("/empty", _) => write!(out, "HTTP/1.1 204 No Content\r\n\r\n").ok(),
        ("/v1/search", query) if query.contains("name=Nowhere") => reply("200 OK", "", br#"{"generationtime_ms":0.1}"#),
        ("/v1/search", query) if query.contains("name=Broken") => reply("500 Internal Server Error", "", b""),
        ("/v1/search", query) => {
            let name = if query.contains("name=New+York") { "New York" } else { "Utrecht" };
            reply(
                "200 OK",
                "",
                format!(
                    r#"{{"results":[{{"id":1,"name":"{name}","latitude":52.09083,"longitude":5.12222,"country":"The Netherlands"}}]}}"#
                )
                .as_bytes(),
            )
        }
        ("/v1/forecast", _) => reply("200 OK", "", forecast().as_bytes()),
        ("/website", _) => reply(
            "200 OK",
            "",
            br#"<html><link rel="stylesheet" href="x"><link rel="alternate" type="application/rss+xml" href="/feed"></html>"#,
        ),
        ("/feed", _) => reply("200 OK", "", FEED.as_bytes()),
        // A good feed, then for a moment an empty one, then something else. Slow from the second time on.
        ("/moment", _) => {
            static TIMES: AtomicUsize = AtomicUsize::new(0);
            let n = TIMES.fetch_add(1, Ordering::Relaxed);
            if n > 0 {
                std::thread::sleep(Duration::from_millis(400));
            }
            reply("200 OK", "", [FEED, "<rss><channel><title>Moment</title></channel></rss>", "{}"][n.min(2)].as_bytes())
        }
        _ => reply("404 Not Found", "", b"nothing here"),
    }
}

/// As Open-Meteo answers: two days, with rain from the hour after next, for three hours.
fn forecast() -> String {
    let hour = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() / 3600 * 3600;
    let times: Vec<u64> = (0..48).map(|i| hour + i * 3600 - 7200).collect();
    let rain: Vec<f64> = (0..48)
        .map(|i| match i {
            4 => 0.5,
            5 => 2.5,
            6 => 1.0,
            _ => 0.0,
        })
        .collect();
    serde_json::json!({
        "timezone": "UTC", "current": { "time": hour, "temperature_2m": 11.4, "apparent_temperature": 9.0, "weather_code": 61, "wind_speed_10m": 18.4 },
        "hourly": { "time": times, "temperature_2m": vec![10.6; 48], "precipitation": rain, "weather_code": vec![3; 48] },
        "daily": { "time": [hour, hour + 86400], "weather_code": [61, 3], "temperature_2m_max": [12.5, 13.0], "temperature_2m_min": [10.5, null], "precipitation_sum": [10.5, 0.0] },
    }).to_string()
}

pub const FEED: &str = r#"<?xml version="1.0"?><rss version="2.0"><channel><title>News</title>
<item><title>First &amp; best</title><link>https://news.example.org/1</link><pubDate>Thu, 24 Dec 2026 17:30:00 +0000</pubDate><guid>one</guid></item>
<item><title>Second</title><link>https://news.example.org/2</link></item></channel></rss>"#;

/// A program for a test, written by another process. A file that is open for writing can't be started, and a test beside this one that starts a
/// process in that moment hands our open files on to it.
pub fn script(at: &Path, text: &str) {
    let write = "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\"";
    let done = std::process::Command::new(tool("sh")).arg("-c").arg(write).arg(at).arg(text).status().unwrap();
    assert!(done.success());
}

/// Where a program of the system is.
pub fn tool(name: &str) -> String {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path).map(|p| p.join(name)).find(|p| p.exists()).unwrap().display().to_string()
}
