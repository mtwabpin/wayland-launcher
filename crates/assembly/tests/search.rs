//! The time from a key press until the results are there, with all providers and 500 apps. The window has its own share of the time.
use launcher_core::Event;
use std::time::{Duration, Instant};

#[test]
fn search_is_fast() {
    let folder = std::env::temp_dir().join(format!("app-{}", std::process::id()));
    let apps = folder.join("data/applications");
    std::fs::create_dir_all(&apps).unwrap();
    for i in 0..500 {
        let (a, b) = (["Fire", "Text", "Photo", "Mail", "Disk"][i % 5], ["Viewer", "Editor", "Manager", "Player"][i % 4]);
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={a} {b} {i}\nComment=Looks at {b} number {i}\nKeywords=thing;{a}{i};\nExec=true\n"
        );
        std::fs::write(apps.join(format!("app{i}.desktop")), text).unwrap();
    }
    // SAFETY: the only test in this program, and nothing else runs yet that reads the environment.
    unsafe {
        for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("XDG_")) {
            std::env::remove_var(name);
        }
        std::env::set_var("WAYLAND_DISPLAY", "test");
        for (name, value) in [("HOME", "home"), ("XDG_DATA_DIRS", "data"), ("XDG_RUNTIME_DIR", "run"), ("XDG_CONFIG_DIRS", "etc")] {
            std::fs::create_dir_all(folder.join(value)).unwrap();
            std::env::set_var(name, folder.join(value));
        }
    }
    let (engine, events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    drop(std::panic::take_hook()); // Its own hides the numbers below.
    engine.opened();

    // The last event of a search has the results of every provider.
    let search = |text: &str| {
        let start = Instant::now();
        let number = engine.search(text);
        let (mut first, mut last, mut count) = (None, start.elapsed(), 0);
        while start.elapsed() < Duration::from_millis(400) {
            let Ok(event) = events.try_recv() else {
                std::thread::sleep(Duration::from_micros(200));
                continue;
            };
            if let Event::Results { search, items, .. } = event
                && search == number
            {
                last = start.elapsed();
                first.get_or_insert(last);
                count = items.len();
            }
        }
        println!("{text:>12}: first {:>9.2?}, all {last:>9.2?}, {count} results", first.unwrap_or_default());
        (first.expect("results"), last, count)
    };
    search("warm up");
    let times: Vec<_> =
        ["f", "fi", "fire", "fire viewer", "zzz", "2+2", "12 km in mi", "help", "$ ls", ""].iter().map(|t| search(t)).collect();
    engine.end();
    let _ = std::fs::remove_dir_all(&folder);
    assert!(times[2].2 > 0 && times[5].2 > 0);
    // Far more than it takes, because the machine may be busy.
    assert!(times.iter().all(|t| t.1 < Duration::from_millis(300)), "{times:?}");
}
