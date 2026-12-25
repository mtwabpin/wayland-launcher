//! The socket of the running launcher. There is one launcher per Wayland session: whoever holds the lock file next to the socket.
use crate::ipc::{Request, Response, Timed, same_user};
use crate::{Activation, Engine, Event, NAME, Source, State};
use serde::de::DeserializeOwned;
use std::fmt;
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// The longest line a client may send.
const MAX_LINE: u64 = 64 * 1024;
/// How long a client may take to send a line, or to read an answer.
const TIME: Duration = Duration::from_secs(5);
/// How long `show` and `toggle` wait for the keyboard.
const READY: Duration = Duration::from_millis(200);
const MAX_CLIENTS: usize = 32;
/// Clients that wait for a command to finish are counted apart: they may wait for hours, and must not keep the key from working.
const MAX_WAITING: usize = 64;

#[derive(Debug)]
pub enum Error {
    /// Another launcher runs in this session.
    Running,
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Running => write!(f, "{NAME} is already running in this session"),
            Error::Other(e) => f.write_str(e),
        }
    }
}
impl std::error::Error for Error {}

/// The right to be the only one. Take it before opening the log or anything else that only one launcher may use. It ends with the process,
/// even after a crash.
pub struct Claim {
    lock: File,
    socket: PathBuf,
}

/// `part` as in `paths::socket`: "" for the launcher itself.
pub fn claim(part: &str) -> Result<Claim, Error> {
    let socket = crate::paths::socket(part);
    claim_at(socket.ok_or_else(|| Error::Other("XDG_RUNTIME_DIR isn't set, so there is no safe place for the socket".into()))?)
}

fn claim_at(socket: PathBuf) -> Result<Claim, Error> {
    let other = |what: &str, e: std::io::Error| Error::Other(format!("can't {what}: {e}"));
    let dir = socket.parent().unwrap();
    let about = fs::metadata(dir).map_err(|e| other(&format!("use {}", dir.display()), e))?;
    if about.uid() != rustix::process::geteuid().as_raw() || about.mode() & 0o022 != 0 {
        return Err(Error::Other(format!("{} must belong to you, and only you may write to it", dir.display())));
    }
    // The lock file stays for ever: removing it would let two launchers hold a lock on two different files.
    let path = socket.with_extension("lock");
    let lock = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(&path);
    let lock = lock.map_err(|e| other(&format!("open {}", path.display()), e))?;
    match lock.try_lock() {
        Ok(()) => Ok(Claim { lock, socket }),
        Err(TryLockError::WouldBlock) => Err(Error::Running),
        Err(TryLockError::Error(e)) => Err(other(&format!("lock {}", path.display()), e)),
    }
}

/// Listens until it is dropped, then removes the socket.
pub struct Server {
    listener: Arc<UnixListener>,
    socket: PathBuf,
    file: (u64, u64),
    ended: Arc<AtomicBool>,
    _lock: File,
}

impl Claim {
    /// Answer each request with `answer`, which runs on a thread for each client.
    pub fn serve<R: DeserializeOwned>(self, answer: impl Fn(R, &mut Client) -> Response + Send + Sync + 'static) -> Result<Server, Error> {
        // Whatever is at the path is left over from a crash, since we hold the lock. The new socket takes its place in one step, and only
        // after its rights are set, so nobody ever finds a half-made one.
        let new = self.socket.with_extension("new");
        let _ = fs::remove_file(&new);
        let listen = || {
            let listener = crate::ipc::near(&new, |p| UnixListener::bind(p))?;
            fs::set_permissions(&new, Permissions::from_mode(0o600))?;
            let about = fs::metadata(&new)?;
            fs::rename(&new, &self.socket)?;
            Ok((Arc::new(listener), (about.dev(), about.ino())))
        };
        let (listener, file) =
            listen().map_err(|e: std::io::Error| Error::Other(format!("can't listen on {}: {e}", self.socket.display())))?;
        let ended = Arc::new(AtomicBool::new(false));
        let (l, e, answer) = (listener.clone(), ended.clone(), Arc::new(answer));
        let accept = move || {
            let (clients, waiting) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            while !e.load(Ordering::Relaxed) {
                let Ok((stream, _)) = l.accept() else {
                    std::thread::sleep(Duration::from_millis(50)); // Too many open files, for example. Try again.
                    continue;
                };
                if !same_user(&stream) {
                    continue;
                }
                let Some(slot) = Slot::take(&clients, MAX_CLIENTS) else {
                    refuse(stream);
                    continue;
                };
                let (answer, waiting) = (answer.clone(), waiting.clone());
                let talk = move || Client { io: BufReader::new(Timed::new(stream)), _slot: slot, waiting, after: None }.talk(&*answer);
                let _ = std::thread::Builder::new().name("client".into()).spawn(talk);
            }
        };
        std::thread::Builder::new().name("socket".into()).spawn(accept).map_err(|e| Error::Other(e.to_string()))?;
        Ok(Server { listener, socket: self.socket, file, ended, _lock: self.lock })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Relaxed);
        if fs::symlink_metadata(&self.socket).is_ok_and(|m| (m.dev(), m.ino()) == self.file) {
            let _ = fs::remove_file(&self.socket);
        }
        let _ = rustix::net::shutdown(&*self.listener, rustix::net::Shutdown::Both); // Wakes up `accept`.
    }
}

fn refuse(mut stream: UnixStream) {
    let _ = stream.set_nonblocking(true);
    let _ = stream.write_all(&line(&error("too many connections at once. Try again")));
}

fn error(text: impl Into<String>) -> Response {
    Response { ok: false, text: text.into(), visible: false }
}

fn line(response: &Response) -> Vec<u8> {
    let mut line = serde_json::to_vec(response).expect("plain data");
    line.push(b'\n');
    line
}

struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(count: &Arc<AtomicUsize>, max: usize) -> Option<Slot> {
        let slot = Slot(count.clone());
        (count.fetch_add(1, Ordering::Relaxed) < max).then_some(slot)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Client {
    io: BufReader<Timed>,
    /// Nobody reads it, so its name begins with `_`. It holds one of the places for clients, or after `wait` one for those that wait, and
    /// gives it back when it is dropped.
    _slot: Slot,
    waiting: Arc<AtomicUsize>,
    after: Option<Box<dyn FnOnce()>>,
}

impl Client {
    fn talk<R: DeserializeOwned>(mut self, answer: &impl Fn(R, &mut Client) -> Response) {
        loop {
            self.io.get_mut().limit(Some(TIME));
            let mut text = vec![];
            match self.io.by_ref().take(MAX_LINE + 1).read_until(b'\n', &mut text) {
                Ok(n) if n > 0 => {}
                _ => return,
            }
            let long = text.len() as u64 > MAX_LINE;
            let response = if long {
                error(format!("the message is longer than {MAX_LINE} bytes"))
            } else {
                match serde_json::from_slice(&text) {
                    Ok(request) => answer(request, &mut self),
                    Err(e) => error(format!("this isn't a message I know: {e}")),
                }
            };
            self.io.get_mut().limit(Some(TIME));
            let sent = self.io.get_mut().write_all(&line(&response));
            if let Some(after) = self.after.take() {
                after();
            }
            if sent.is_err() || long {
                return;
            }
        }
    }

    /// Call this before an answer that may take long.
    pub fn wait(&mut self) -> Result<(), Response> {
        self._slot = Slot::take(&self.waiting, MAX_WAITING).ok_or_else(|| error("too many are waiting for a command already"))?;
        Ok(())
    }

    /// Do this when the answer is on its way.
    pub fn after(&mut self, action: impl FnOnce() + 'static) {
        self.after = Some(Box::new(action));
    }

    /// The client has closed the connection, so nobody waits for the answer.
    pub fn gone(&self) -> bool {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let mut fds = [PollFd::new(&self.io.get_ref().stream, PollFlags::empty())];
        poll(&mut fds, Some(&Timespec::default())).is_ok_and(|n| n > 0)
    }
}

/// Listen for the launcher itself. `Engine::end` closes the socket.
pub fn start(claim: Claim, engine: &Arc<Engine>) -> Result<(), Error> {
    let me = Arc::downgrade(engine);
    let server = claim.serve(move |request, client| match me.upgrade() {
        Some(engine) => answer(&engine, request, client),
        None => error(format!("{NAME} is about to end")),
    })?;
    engine.at_end(move || drop(server));
    Ok(())
}

fn shown(engine: &Engine, event: Event) {
    engine.send(event);
    ready(engine);
}

/// Whoever asked may type as soon as we answer, so the window must have the keyboard by then. A compositor that never gives it can't hold us up.
fn ready(engine: &Engine) {
    let (ready, wait) = std::sync::mpsc::sync_channel(1);
    engine.send(Event::Ready(ready));
    let _ = wait.recv_timeout(READY);
}

/// Shows the window for a line, and says which press of the user that is.
fn reveal(engine: &Engine) -> u64 {
    let (press, answer) = std::sync::mpsc::sync_channel(1);
    engine.send(Event::Reveal(press));
    answer.recv_timeout(READY).unwrap_or(0)
}

fn answer(engine: &Arc<Engine>, request: Request, client: &mut Client) -> Response {
    let mut text = String::new();
    let show = matches!(request, Request::RunAndShow { .. });
    match request {
        Request::Toggle { token } => shown(engine, Event::Toggle { token }),
        Request::Show { token, text } => shown(engine, Event::Show { token, text }),
        Request::Hide => engine.send(Event::Hide),
        Request::Quit => {
            let engine = engine.clone();
            client.after(move || engine.send(Event::Quit));
        }
        Request::Status => {}
        Request::Reload => {
            if let Err(e) = engine.reload() {
                return error(e);
            }
        }
        Request::Run { line, wait, token } | Request::RunAndShow { line, wait, token } => {
            if wait && let Err(e) = client.wait() {
                return e;
            }
            // Without `show` it can be a status bar, which knows nothing of the user, so nobody has pressed anything.
            let press = if show { reveal(engine) } else { 0 };
            let Some(out) = engine.launch(&line, Source::User, Activation { token, press, outside: true }) else {
                return error("there is nothing to run");
            };
            if show {
                ready(engine);
            }
            while wait && !client.gone() {
                if let Some(entry) = out.0.wait(Duration::from_millis(250)) {
                    text = entry.text();
                    if entry.state != State::Done {
                        return Response {
                            ok: false,
                            text: if text.is_empty() { "stopped".into() } else { text },
                            visible: engine.visible(),
                        };
                    }
                    break;
                }
            }
        }
    }
    Response { ok: true, text, visible: engine.visible() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::{Connection, Failure};
    use crate::testing::Folder;
    use crate::{Call, CommandInfo, Output, Provider, store::Memory};
    use std::sync::Barrier;
    use std::time::Instant;

    impl Folder {
        fn socket(&self) -> PathBuf {
            self.0.join("test.sock")
        }
        fn ask(&self, request: &Request) -> Response {
            Connection::open_at(&self.socket()).unwrap().ask(request, Some(TIME)).unwrap()
        }
    }

    struct Echo;
    impl Provider for Echo {
        fn id(&self) -> &str {
            "echo"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            ["echo", "wait", "press", "outside"].map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() }).into()
        }
        fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
            out.text(&match call.name.as_str() {
                "press" => call.activation.press.to_string(),
                "outside" => call.activation.outside.to_string(),
                _ => call.rest.clone(),
            });
            while call.name == "wait" && !out.stopped() {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        }
    }

    fn launcher(dir: &Folder) -> (Arc<Engine>, async_channel::Receiver<Event>) {
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Echo)]);
        start(claim_at(dir.socket()).unwrap(), &engine).unwrap();
        (engine, events)
    }

    /// Around the limit of 107 bytes, and far beyond. The new socket has a shorter name than the final one, so there was one length at which the
    /// launcher ran and nobody could reach it.
    #[test]
    fn long_paths() {
        let dir = Folder::new();
        let base = dir.socket().parent().unwrap().to_path_buf();
        for length in (100..=112usize).chain([200]) {
            let name = "launcher-wayland-0.sock";
            // Not where the folder for temporary files is long itself.
            let Some(fill @ 1..) = length.checked_sub(base.as_os_str().len() + name.len() + 2) else { continue };
            let deep = base.join("x".repeat(fill));
            fs::create_dir(&deep).unwrap();
            fs::set_permissions(&deep, Permissions::from_mode(0o700)).unwrap();
            let socket = deep.join(name);
            assert_eq!(socket.as_os_str().len(), length);
            let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Echo)]);
            start(claim_at(socket.clone()).unwrap(), &engine).unwrap();
            let status = Connection::open_at(&socket).and_then(|mut c| c.ask::<_, Response>(&Request::Status, Some(TIME)));
            assert!(status.is_ok_and(|s| s.ok), "{length}");
            assert!(matches!(claim_at(socket), Err(Error::Running)));
        }
    }

    #[test]
    fn requests() {
        let dir = Folder::new();
        let (engine, events) = launcher(&dir);
        assert_eq!(fs::metadata(dir.socket()).unwrap().mode() & 0o777, 0o600);

        let token = Some("abc".to_string());
        assert!(dir.ask(&Request::Toggle { token: token.clone() }).ok);
        assert!(matches!(events.try_recv(), Ok(Event::Toggle { token: t }) if t == token));
        assert!(matches!(events.try_recv(), Ok(Event::Ready(_))));
        assert!(dir.ask(&Request::Show { token: None, text: Some("fire".into()) }).ok);
        assert!(matches!(events.try_recv(), Ok(Event::Show { token: None, text: Some(t) }) if t == "fire"));
        // The answer waits for the window, which has the keyboard after 50 ms here.
        let ready = events.try_recv();
        assert!(matches!(ready, Ok(Event::Ready(_))));
        let start = std::time::Instant::now();
        std::thread::scope(|s| {
            let client = s.spawn(|| (dir.ask(&Request::Toggle { token: None }).ok, start.elapsed()));
            assert!(matches!(events.recv_blocking(), Ok(Event::Toggle { .. })));
            let Ok(Event::Ready(ready)) = events.recv_blocking() else { panic!("no question") };
            std::thread::sleep(Duration::from_millis(50));
            ready.send(()).unwrap();
            let (ok, time) = client.join().unwrap();
            assert!(ok && time >= Duration::from_millis(50), "{time:?}");
        });
        assert!(!dir.ask(&Request::Status).visible);
        engine.opened();
        assert!(dir.ask(&Request::Status).visible);
        assert!(dir.ask(&Request::Hide).ok && dir.ask(&Request::Quit).ok);
        assert!(matches!((events.recv_blocking(), events.recv_blocking()), (Ok(Event::Hide), Ok(Event::Quit))));

        // Several requests over one connection.
        let mut c = Connection::open_at(&dir.socket()).unwrap();
        let mut run = |line: &str, wait| c.ask::<_, Response>(&Request::Run { line: line.into(), wait, token: None }, Some(TIME)).unwrap();
        let r = run("echo one two", true);
        assert_eq!((r.ok, r.text.as_str()), (true, "one two"));
        let r = run("nonsense", true);
        assert!(!r.ok && r.text.contains("nonsense"));
        assert!(!run(" ", true).ok);
        assert!(run("wait", false).ok);
        assert_eq!(engine.running().len(), 1);

        // A command that is stopped at the end still gets its answer.
        let waiting = std::thread::scope(|s| {
            let t = s.spawn(|| dir.ask(&Request::Run { line: "wait x".into(), wait: true, token: None }));
            while engine.running().len() < 2 {
                std::thread::sleep(Duration::from_millis(2));
            }
            engine.end();
            t.join().unwrap()
        });
        assert_eq!((waiting.ok, waiting.text.as_str()), (false, "x"));
        assert!(!dir.socket().exists());
        assert!(matches!(Connection::open_at(&dir.socket()), Err(Failure::NotRunning)));
        launcher(&dir).0.end();
    }

    /// A line from outside is no press of the user, unless the window says so.
    #[test]
    fn lines_from_outside() {
        let dir = Folder::new();
        let (engine, events) = launcher(&dir);
        let run = || dir.ask(&Request::Run { line: "press".into(), wait: true, token: None }).text;
        assert_eq!(run(), "0");
        engine.opened();
        assert_eq!(run(), "0");
        let press = std::thread::scope(|s| {
            let client = s.spawn(|| dir.ask(&Request::RunAndShow { line: "press".into(), wait: true, token: None }).text);
            loop {
                match events.recv_blocking().unwrap() {
                    Event::Reveal(press) => press.send(7).unwrap(),
                    Event::Ready(ready) => break ready.send(()).unwrap(),
                    _ => {}
                }
            }
            client.join().unwrap()
        });
        assert_eq!(press, "7");
        assert_eq!(dir.ask(&Request::Run { line: "outside".into(), wait: true, token: None }).text, "true");
    }

    #[test]
    fn only_one_and_old_files() {
        let dir = Folder::new();
        drop(UnixListener::bind(dir.socket()).unwrap()); // What a crash leaves.
        assert!(matches!(Connection::open_at(&dir.socket()), Err(Failure::NotRunning)));
        let (engine, _events) = launcher(&dir);
        assert!(matches!(claim_at(dir.socket()), Err(Error::Running)));
        assert!(dir.ask(&Request::Status).ok);
        // Not ours any more: leave it.
        fs::remove_file(dir.socket()).unwrap();
        fs::write(dir.socket(), "somebody else's").unwrap();
        engine.end();
        assert!(dir.socket().exists());
        fs::set_permissions(&dir.0, Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(claim_at(dir.socket()), Err(Error::Other(_))));
    }

    #[test]
    fn many_start_at_once() {
        let dir = Folder::new();
        for _ in 0..20 {
            let barrier = Barrier::new(8);
            let engines: Vec<_> = std::thread::scope(|s| {
                let one = || {
                    barrier.wait();
                    let claim = claim_at(dir.socket()).ok()?;
                    let server = claim.serve(|_: Request, _| Response { ok: true, text: "here".into(), visible: false }).unwrap();
                    assert_eq!(dir.ask(&Request::Status).text, "here");
                    Some(server)
                };
                let all: Vec<_> = (0..8).map(|_| s.spawn(one)).collect();
                all.into_iter().filter_map(|t| t.join().unwrap()).collect()
            });
            assert_eq!(engines.len(), 1);
        }
    }

    #[test]
    fn broken_clients_dont_disturb() {
        let dir = Folder::new();
        let (engine, _events) = launcher(&dir);
        let raw = |bytes: &[u8]| {
            let mut s = UnixStream::connect(dir.socket()).unwrap();
            let _ = s.write_all(bytes); // Fails when the server has refused us already.
            s
        };
        let answer = |s: UnixStream| {
            let mut line = String::new();
            BufReader::new(s).read_line(&mut line).unwrap();
            serde_json::from_str::<Response>(&line).unwrap()
        };
        for bad in [&b"\n"[..], b"{}\n", b"[1,2\n", b"\xff\xfe\0\n", br#"{"do":"explode"}"#, br#"{"do":"run"}"#] {
            let s = raw(bad);
            s.shutdown(std::net::Shutdown::Write).unwrap();
            assert!(!answer(s).ok);
        }
        let r = answer(raw(&vec![b'x'; MAX_LINE as usize + 1]));
        assert!(!r.ok && r.text.contains("longer"));

        // Waiting for a command doesn't take a place away, and ends when the client goes.
        let line = serde_json::to_vec(&Request::Run { line: "wait".into(), wait: true, token: None }).unwrap();
        let waiting: Vec<_> = (0..MAX_CLIENTS + 5)
            .map(|_| {
                let (before, s) = (engine.running().len(), raw(&line));
                s.shutdown(std::net::Shutdown::Write).unwrap();
                while engine.running().len() == before {
                    std::thread::sleep(Duration::from_millis(1));
                }
                s
            })
            .collect();
        // Half a line, and then nothing.
        let mut slow: Vec<_> = (0..MAX_CLIENTS - 1).map(|_| raw(b"{\"do\":")).collect();
        let before = Instant::now();
        assert!(dir.ask(&Request::Status).ok);
        assert!(before.elapsed() < Duration::from_millis(500));
        // The answer above arrives a moment before its place is free again, so one more client may still be turned away.
        let r = (0..200)
            .map(|_| {
                slow.push(raw(b"x"));
                dir.ask(&Request::Status)
            })
            .find(|r| !r.ok)
            .expect("there is no limit");
        assert!(!r.ok && r.text.contains("too many"), "{r:?}");
        drop(slow);
        std::thread::sleep(Duration::from_millis(100));
        assert!(dir.ask(&Request::Status).ok);
        drop(waiting);
        engine.end();
    }
}
