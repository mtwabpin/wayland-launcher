//! Talks to the wallpaper process.
use launcher_core::ipc::{Connection, Failure, Response, Wallpaper};
use std::path::PathBuf;
use std::time::Duration;

/// The code with which the wallpaper ends after a reset of the graphics card, if it can't start itself again, or if there is no shader to
/// blame, because then it would start again for ever. Nobody wanted that, so the launcher takes it for a crash.
pub const NOT_BACK: i32 = 102;

/// The program that draws everything: next to the running one, else in PATH.
pub fn program() -> PathBuf {
    let name = format!("{}-wallpaper", launcher_core::NAME);
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf()));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = beside.into_iter().chain(std::env::split_paths(&path)).map(|folder| folder.join(&name)).find(|p| p.is_file());
    found.unwrap_or_else(|| name.into())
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
        Err(Failure::NotRunning) => Err("No wallpaper is running".into()),
        Err(Failure::Other(e)) => Err(format!("The wallpaper: {e}")),
    }
}

/// Ends the wallpaper, and waits until it is gone.
pub fn quit() {
    if let Ok(mut c) = Connection::open("wallpaper") {
        let limit = Duration::from_secs(3);
        let _ = c.ask::<_, Response>(&Wallpaper::Quit, Some(limit));
        c.closed(limit);
    }
}
