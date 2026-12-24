//! Talks to the wallpaper process.
use launcher_core::ipc::{Connection, Failure, Response, Wallpaper};
use std::path::PathBuf;
use std::time::Duration;

/// The program that draws everything, next to the running one or in PATH.
pub fn program() -> PathBuf {
    let name = format!("{}-wallpaper", launcher_core::NAME);
    let beside = std::env::current_exe().ok().map(|p| p.with_file_name(&name)).filter(|p| p.is_file());
    beside.unwrap_or_else(|| name.into())
}

pub fn running() -> bool {
    Connection::open("wallpaper").is_ok()
}

/// Sends one message and waits for the answer: its text, or what went wrong.
pub fn ask(message: &Wallpaper) -> Result<String, String> {
    // A little longer than the other side takes at most.
    let answer = Connection::open("wallpaper").and_then(|mut c| c.ask::<_, Response>(message, Some(Duration::from_secs(32))));
    match answer {
        Ok(Response { ok: true, text, .. }) => Ok(text),
        Ok(Response { text, .. }) => Err(text),
        Err(Failure::NotRunning) => Err("no wallpaper is running".into()),
        Err(Failure::Other(e)) => Err(format!("the wallpaper: {e}")),
    }
}
