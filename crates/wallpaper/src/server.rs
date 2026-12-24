//! Hands the messages from the socket to the main loop.
use crate::wake::Wake;
use launcher_core::ipc::{Response, Wallpaper};
use launcher_core::server::{Error, Server, claim};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::time::Duration;

/// A message, and where its answer goes. A dropped sender is answered with an error.
pub struct Ask {
    pub message: Wallpaper,
    pub reply: SyncSender<Response>,
}

/// Keep the server for as long as messages are welcome: it also makes sure that there is only one wallpaper.
pub fn listen(wake: Wake) -> Result<(Server, Receiver<Ask>), String> {
    let (tx, asks) = channel();
    let send = move |tx: &Sender<Ask>, message| {
        let (reply, answer) = sync_channel(1);
        let _ = tx.send(Ask { message, reply });
        wake.wake();
        answer
    };
    let server = claim("wallpaper").and_then(|claim| {
        claim.serve(move |message, client| {
            if message == Wallpaper::Quit {
                // The process ends right away, so the answer goes first.
                let (tx, send) = (tx.clone(), send.clone());
                client.after(move || drop(send(&tx, Wallpaper::Quit)));
                return done("");
            }
            if let Err(e) = client.wait() {
                return e;
            }
            // Compiling a big shader for the first time takes a few seconds.
            send(&tx, message).recv_timeout(Duration::from_secs(30)).unwrap_or_else(|_| failed("The wallpaper didn't answer"))
        })
    });
    match server {
        Ok(server) => Ok((server, asks)),
        Err(Error::Running) => Err("A wallpaper is already running in this session".into()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn done(text: impl Into<String>) -> Response {
    Response { ok: true, text: text.into(), visible: false }
}

pub fn failed(text: &str) -> Response {
    Response { ok: false, text: text.into(), visible: false }
}
