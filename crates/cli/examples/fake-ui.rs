//! Stands in for the window program in the tests of the command: the real engine and socket, no window. It writes what it is told to
//! `$HOME/events` and ends by itself after 20 seconds.
use launcher_core::{Call, CommandInfo, Engine, Event, NAME, Output, Provider, server, store::Memory};
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

struct Echo;
impl Provider for Echo {
    fn id(&self) -> &str {
        "echo"
    }
    fn commands(&self) -> Vec<CommandInfo> {
        ["echo", "fail"].map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() }).into()
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        out.text(&call.rest);
        if call.name == "fail" { Err("it broke".into()) } else { Ok(()) }
    }
}

fn main() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(20));
        std::process::exit(9);
    });
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    if home.join("broken").exists() {
        eprintln!("no graphics card today");
        std::process::exit(3);
    }
    let claim = server::claim("").unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let mut file = std::fs::OpenOptions::new().append(true).create(true).open(home.join("events")).unwrap();
    let mut say = |text: &str| writeln!(file, "{text}").unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    say(&format!("start {args:?} token {:?} {NAME}", std::env::var("XDG_ACTIVATION_TOKEN").ok()));
    std::thread::sleep(Duration::from_millis(100)); // Like a window that takes a moment, so that others start meanwhile.
    let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Echo)]);
    server::start(claim, &engine).unwrap();
    while let Ok(event) = events.recv_blocking() {
        match event {
            Event::Quit => break,
            Event::Entry(_) | Event::Config(_) => continue,
            Event::Ready(ready) => {
                let _ = ready.send(()); // At once, like a window that has the keyboard.
                continue;
            }
            Event::Show { .. } => engine.opened(),
            Event::Reveal(ref press) => {
                let _ = press.send(if engine.visible() { 0 } else { engine.press() });
                engine.opened();
            }
            Event::Hide => engine.closed(),
            _ => {}
        }
        say(&format!("{event:?}"));
    }
    engine.end();
}
