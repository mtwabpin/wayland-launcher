//! The launcher without its window, for tests/nested.sh: runs lines from standard input and prints what comes of them. Besides commands
//! there are "?text" for a search, "open" and "close" for the window, "theme light" and "wait 0.5". Ends with its input, or after a minute.
use launcher_core::{Database, Engine, Query, Provider, State, config::Config};
use launcher_shader::Shaders;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        std::process::exit(124)
    });
    let (log, _) = Database::open(&launcher_core::paths::state());
    let shaders = Arc::new(Shaders::default());
    let (engine, _events) = Engine::new(Config::default(), Arc::new(log), vec![shaders.clone()]);
    for line in std::io::stdin().lines().map_while(Result::ok) {
        if let Some(text) = line.strip_prefix('?') {
            for i in shaders.search(&Query::new(text)) {
                println!("{} | {:?} | {:?} | {:?}", i.title, i.icon, i.action, i.more);
            }
        } else if let Some(seconds) = line.strip_prefix("wait ") {
            std::thread::sleep(Duration::from_secs_f64(seconds.parse().expect("seconds")));
        } else if line == "open" {
            engine.opened();
        } else if line == "close" {
            engine.closed();
        } else if line == "theme light" {
            let mut config = (*engine.config()).clone();
            (config.theme.light, config.theme.bg, config.theme.fg) = (true, 0xfbf1c7, 0x1d2021);
            engine.set_config(config);
        } else if let Some(id) = engine.submit(&line) {
            while engine.running().contains(&id) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let entry = engine.log(None, 1).remove(0);
            match entry.state {
                State::Failed(e) => println!("failed: {e}"),
                _ => println!("{}", entry.text()),
            }
        }
    }
    engine.end();
}
