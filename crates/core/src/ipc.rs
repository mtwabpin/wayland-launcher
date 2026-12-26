//! Messages to the running launcher: one JSON object per line over `paths::socket("")`, and one line back.
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The path of a socket may have 107 bytes at most, and a runtime folder can be longer than that. Seen from the opened folder it is short.
pub(crate) fn near<T>(path: &Path, open: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    let (true, Some(dir), Some(name)) = (path.as_os_str().len() > 100, path.parent(), path.file_name()) else { return open(path) };
    let dir = std::fs::File::open(dir)?;
    open(&Path::new("/proc/self/fd").join(dir.as_raw_fd().to_string()).join(name))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
#[rustfmt::skip]
pub enum Request {
    /// The token is what the compositor put into XDG_ACTIVATION_TOKEN for the key binding, if it did.
    Toggle { #[serde(default)] token: Option<String> },
    Show { #[serde(default)] token: Option<String>, #[serde(default)] text: Option<String> },
    Hide,
    /// Run a line as if typed. `wait` answers only when it has finished, with its text.
    Run { line: String, #[serde(default)] wait: bool, #[serde(default)] token: Option<String> },
    /// The same, and show the window. Only the page of such a line may take the keyboard, and only if the window was hidden.
    RunAndShow { line: String, #[serde(default)] wait: bool, #[serde(default)] token: Option<String> },
    Status,
    Reload,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    /// The error, or the text of a command.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub visible: bool,
}

/// Messages to the wallpaper process, the same way, over `paths::socket("wallpaper")`. The crate `launcher-wallpaper` carries them out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
#[rustfmt::skip]
pub enum Wallpaper {
    /// Several reasons can hold at once ("panel", "battery"). It moves again when none is left.
    Pause { why: String },
    Resume { why: String },
    /// `shader`: a name from the gallery, a path, "color:#1d2021", "photo:/path/to/picture.jpg" or "off". Without `output`: every monitor.
    /// The same shader again only changes its parameters.
    Set {
        #[serde(default)] output: Option<String>,
        shader: String,
        #[serde(default)] params: BTreeMap<String, f32>,
        #[serde(default)] photo: Option<PathBuf>,
        /// What the user lets follow a value: "boats" -> "todo.open", "speed" -> "battery * 0.02". Without a value the number in `params` counts.
        #[serde(default)] follow: BTreeMap<String, String>,
    },
    /// Show a shader with `@once` over the wallpaper, one time.
    Play {
        shader: String,
        #[serde(default)] params: BTreeMap<String, f32>,
        #[serde(default)] photo: Option<PathBuf>,
    },
    Power { power: crate::config::Power },
    /// Live numbers by name: "weather.rain" = 0.4. A parameter with `@follow weather.rain` takes them. These are all that plugins give now: the
    /// wallpaper forgets the others, and what followed them has its own value again.
    Values { values: BTreeMap<String, f32> },
    Theme { theme: crate::theme::Theme },
    Status,
    Quit,
}

/// A connection to the running launcher, or to one of its parts.
pub struct Connection(BufReader<Timed>);

#[derive(Debug)]
pub enum Failure {
    /// Nobody listens on the socket.
    NotRunning,
    Other(String),
}

impl Connection {
    /// `part` as in `paths::socket`: "" for the launcher itself.
    pub fn open(part: &str) -> Result<Connection, Failure> {
        let path = crate::paths::socket(part)
            .ok_or_else(|| Failure::Other("XDG_RUNTIME_DIR isn't set, so there is no place for the socket".into()))?;
        Connection::open_at(&path)
    }

    pub(crate) fn open_at(path: &Path) -> Result<Connection, Failure> {
        let stream = near(path, |p| UnixStream::connect(p)).map_err(|e| match e.kind() {
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => Failure::NotRunning,
            _ => Failure::Other(format!("can't connect to {}: {e}", path.display())),
        })?;
        if !same_user(&stream) {
            return Err(Failure::Other(format!("{} belongs to another user", path.display())));
        }
        Ok(Connection(BufReader::new(Timed::new(stream))))
    }

    /// Send one message and get the answer. `limit` None waits as long as it takes.
    pub fn ask<R: Serialize, A: DeserializeOwned>(&mut self, request: &R, limit: Option<Duration>) -> Result<A, Failure> {
        let other = |e: io::Error| {
            Failure::Other(match e.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut => "it doesn't answer".into(),
                _ => format!("the connection broke: {e}"),
            })
        };
        let mut line = serde_json::to_vec(request).map_err(|e| Failure::Other(e.to_string()))?;
        line.push(b'\n');
        self.0.get_mut().limit(limit);
        match self.0.get_mut().write_all(&line) {
            Err(e) if e.kind() == ErrorKind::BrokenPipe => {} // It hung up, but may have said why.
            result => result.map_err(other)?,
        }
        line.clear();
        self.0.read_until(b'\n', &mut line).map_err(other)?;
        if line.is_empty() {
            return Err(Failure::Other("it closed the connection without an answer".into()));
        }
        serde_json::from_slice(&line).map_err(|e| Failure::Other(format!("its answer makes no sense: {e}")))
    }

    /// Wait until the other side is gone, for example after `Request::Quit`. False when the time is over first.
    pub fn closed(mut self, limit: Duration) -> bool {
        self.0.get_mut().limit(Some(limit));
        loop {
            match self.0.read(&mut [0; 64]) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
            }
        }
    }
}

/// A socket with one time limit for everything that follows, however slowly the other side sends or reads.
pub(crate) struct Timed {
    pub stream: UnixStream,
    until: Option<Instant>,
}

impl Timed {
    pub fn new(stream: UnixStream) -> Timed {
        Timed { stream, until: None }
    }
    pub fn limit(&mut self, limit: Option<Duration>) {
        self.until = limit.map(|l| Instant::now() + l);
    }
    fn left(&self) -> io::Result<Option<Duration>> {
        let Some(until) = self.until else { return Ok(None) };
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() { Err(ErrorKind::TimedOut.into()) } else { Ok(Some(left)) }
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(self.left()?)?;
        self.stream.read(buf)
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(self.left()?)?;
        self.stream.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn same_user(stream: &UnixStream) -> bool {
    rustix::net::sockopt::socket_peercred(stream).is_ok_and(|peer| peer.uid == rustix::process::geteuid())
}
