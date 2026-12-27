//! Settings for what isn't there yet. The tests inside the crate know them all, so this one looks from outside, as the launcher does.
use launcher_core::{Settings, settings::keys};

#[test]
fn nobody_can_switch_on_what_is_not_there_yet() {
    let names: Vec<&str> = keys::all().map(|k| k.name).collect();
    assert!(names.contains(&"theme") && names.contains(&"clipboard") && names.contains(&"backup.every"), "{names:?}");
    // Whoever adds one of them takes it out of `LATER` and out of here.
    for later in ["catalogues", "notifications.log", "screen_time.on", "codes"] {
        assert!(!names.contains(&later) && keys::find(later).is_none(), "{later}");
        assert!(!keys::top().contains(&later.split('.').next().unwrap()), "{later}");
        // A backup from a later version can't bring it either.
        assert!(keys::never_restored(later), "{later}");
    }
    let dir = std::env::temp_dir().join(format!("later-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "glass = 0.2\ncodes = true\n[screen_time]\non = true\n").unwrap();
    let all = Settings::new(vec![dir.clone()], dir.join("state")).read(&Default::default());
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((all.config.glass, all.config.codes, all.config.screen_time.on), (0.2, false, false));
    assert_eq!(all.problems.len(), 2, "it says so: {:?}", all.problems);
}

/// An assistant and a voice were planned once. Nobody has to tidy up their file because they never came.
#[test]
fn what_was_given_up_is_passed_over() {
    let dir = std::env::temp_dir().join(format!("gone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let read = |text: &str| {
        std::fs::write(dir.join("config.toml"), text).unwrap();
        Settings::new(vec![dir.clone()], dir.join("state")).read(&Default::default())
    };
    let old = read("glass = 0.2\n[assistant]\non = true\nmodel = 'x'\n[speech]\nvoice = 'anna'\nspeed = 9\n[wallpaper]\nidle = 60\n");
    assert_eq!((old.config.glass, old.config.wallpaper.idle, old.problems), (0.2, 60, vec![]));
    let wrong = read("assistent = 1\n[assistant]\non = true\n[speach]\nvoice = 'anna'\n").problems;
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(wrong.len() == 2 && wrong[0].contains("“assistent”") && wrong[1].contains("“speach”"), "{wrong:?}");
    assert!(keys::find("assistant.on").is_none() && !keys::top().contains(&"speech"));
}
