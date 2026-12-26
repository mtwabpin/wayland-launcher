//! What `plugin get` can bring has a word that is still free in the launcher, with all its parts. A plugin comes after them, so typing a word that
//! is taken would never reach it.
use launcher_plugins::kolahal;

#[test]
fn every_plugin_of_the_list_has_a_word_of_its_own() {
    let folder = std::env::temp_dir().join(format!("names-{}", std::process::id()));
    // SAFETY: the only test in this program, and nothing else runs yet that reads the environment.
    unsafe {
        for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("XDG_")) {
            std::env::remove_var(name);
        }
        std::env::set_var("WAYLAND_DISPLAY", "names");
        for (name, value) in [("HOME", "home"), ("XDG_DATA_DIRS", "data"), ("XDG_RUNTIME_DIR", "run"), ("XDG_CONFIG_DIRS", "etc")] {
            std::fs::create_dir_all(folder.join(value)).unwrap();
            std::env::set_var(name, folder.join(value));
        }
    }
    let (engine, _events) = launcher_assembly::start().unwrap_or_else(|e| panic!("{e}"));
    let commands: Vec<String> = engine.commands().into_iter().map(|c| c.name).collect();
    engine.end();
    let _ = std::fs::remove_dir_all(&folder);
    drop(std::panic::take_hook()); // Its own hides the message below.

    let list = include_str!("../../plugins/src/catalogue/list.json");
    let names: Vec<&str> = list.split("\"name\": \"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
    assert!(names.len() > 100 && commands.len() > 50, "{} plugins, {} commands", names.len(), commands.len());
    let taken: Vec<&str> = names.into_iter().filter(|n| kolahal::id(n).is_none_or(|id| commands.contains(&id))).collect();
    assert!(taken.is_empty(), "the launcher has these words: {taken:?}. TAKEN in plugins/src/kolahal.rs gives them another one");
}
