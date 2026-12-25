//! The whole launcher without a window, for tests: it only listens to its socket. Ends by itself after 30 seconds.
use launcher_core::Event;
use std::time::Duration;

fn main() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(30));
        std::process::exit(9);
    });
    let (engine, events) = launcher_assembly::start().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    while let Ok(event) = events.recv_blocking() {
        match event {
            Event::Quit => break,
            Event::Show { .. } => engine.opened(),
            Event::Reveal(press) => {
                let _ = press.send(if engine.visible() { 0 } else { engine.press() });
                engine.opened();
            }
            Event::Hide => engine.closed(),
            _ => {}
        }
    }
    engine.end();
}
