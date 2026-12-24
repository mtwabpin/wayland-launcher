//! A small socket: one line in, one line out. `ctl pause`, `resume`, `status`, `shader`, `max-fps`, `reset`, `quit`.

use crate::args::{self, Args};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub enum Request {
    Pause,
    Resume,
    Status,
    Quit,
    /// Start counting frames from zero.
    Reset,
    MaxFps(f64),
    /// A shader, and the monitor it is for (all when missing).
    Shader(String, Option<String>),
}

pub fn default_path() -> Result<PathBuf, String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set. Use --socket")?;
    Ok(Path::new(&dir).join("shader-wallpaper.sock"))
}

pub fn listen(path: &Path) -> Result<UnixListener, String> {
    if UnixStream::connect(path).is_ok() {
        return Err(format!("a wallpaper is already running at {}", path.display()));
    }
    let _ = std::fs::remove_file(path); // left over from a crash
    // Only this user may connect, whatever folder the socket is in.
    let old = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o177));
    let l = UnixListener::bind(path);
    rustix::process::umask(old);
    let l = l.map_err(|e| format!("{}: {e}", path.display()))?;
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(l)
}

/// Reads one request. A client that sends nothing is given up on quickly, because the wallpaper waits for it.
pub fn read(stream: &UnixStream) -> Result<Request, String> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));
    let mut line = String::new();
    BufReader::new(stream.take(4096)).read_line(&mut line).map_err(|e| e.to_string())?;
    // Words are separated by tabs, so a path may hold spaces.
    let words: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
    match words[..] {
        ["pause"] => Ok(Request::Pause),
        ["resume"] => Ok(Request::Resume),
        ["status"] => Ok(Request::Status),
        ["quit"] => Ok(Request::Quit),
        ["reset"] => Ok(Request::Reset),
        ["max-fps", n] => args::parse("max-fps", n, 0.1, 1000.0).map(Request::MaxFps),
        ["shader", s] => Ok(Request::Shader(s.into(), None)),
        ["shader", s, output] => Ok(Request::Shader(s.into(), Some(output.into()))),
        _ => Err(format!("unknown request: {}", words.join(" "))),
    }
}

pub fn reply(mut stream: UnixStream, text: &str) {
    let _ = stream.write_all(text.as_bytes()).and_then(|()| stream.write_all(b"\n"));
}

pub fn ask(mut a: Args) -> Result<(), String> {
    let path = a.text("--socket")?.map_or_else(default_path, |s| Ok(s.into()))?;
    let mut words = vec![];
    while let Some(w) = a.word() {
        words.push(w);
    }
    a.finish()?;
    // The wallpaper has its own working folder, so give it the whole path. A plain name is one from the gallery.
    if words.first().is_some_and(|w| w == "shader") && let Some(s) = words.get_mut(1) && s.contains(['/', '.']) && let Ok(full) = std::fs::canonicalize(&*s) {
        *s = full.to_string_lossy().into_owned();
    }
    let mut stream = UnixStream::connect(&path).map_err(|e| format!("no wallpaper at {}: {e}", path.display()))?;
    writeln!(stream, "{}", words.join("\t")).map_err(|e| e.to_string())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).map_err(|e| e.to_string())?;
    let answer = answer.trim_end();
    match answer.strip_prefix("error: ") {
        Some(e) => Err(e.into()),
        None => {
            println!("{answer}");
            Ok(())
        }
    }
}

pub fn escape(s: &str) -> String {
    s.chars().flat_map(|c| match c {
        '"' | '\\' => vec!['\\', c],
        '\n' => vec!['\\', 'n'],
        c if c.is_control() => vec![' '],
        c => vec![c],
    }).collect()
}
