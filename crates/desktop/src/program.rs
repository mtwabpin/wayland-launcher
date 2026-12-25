//! Runs a small helper program and waits for what it says.
use std::io::{ErrorKind, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

pub enum Failed {
    /// It isn't installed.
    Missing,
    /// It says so itself, or didn't end in time.
    Said(String),
}

/// Its output. `command` is the program and its arguments.
pub fn run(command: &[&str], patience: Duration) -> Result<String, Failed> {
    let said = |e: std::io::Error| Failed::Said(e.to_string());
    let start = Command::new(command[0]).args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = start.map_err(|e| if e.kind() == ErrorKind::NotFound { Failed::Missing } else { said(e) })?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (send, receive) = channel();
    std::thread::spawn(move || {
        // One after the other is enough: these programs write a line or two of errors, never a full pipe.
        let mut text = [vec![], vec![]];
        let _ = (out.read_to_end(&mut text[0]), err.read_to_end(&mut text[1]));
        let _ = send.send(text.map(|t| String::from_utf8_lossy(&t).into_owned()));
    });
    let Ok([text, errors]) = receive.recv_timeout(patience) else {
        let _ = (child.kill(), child.wait());
        return Err(Failed::Said("it doesn't answer".into()));
    };
    match child.wait().map_err(said)?.success() {
        true => Ok(text),
        false => Err(Failed::Said(
            errors.lines().chain(text.lines()).rfind(|l| !l.trim().is_empty()).unwrap_or("it gives no reason").trim().into(),
        )),
    }
}
