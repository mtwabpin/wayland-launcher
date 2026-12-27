//! Tests of the whole crate: apps in folders of a test's own, started for real.
use super::*;
use std::time::{Duration, Instant};
use testing::Folder;

/// Its own home, data folders and PATH. Everything else of the environment stays out.
fn apps(t: &Folder) -> Apps {
    let dir = |name: &str| t.path(name).into_os_string();
    let env = [
        ("HOME", dir("home")),
        ("XDG_DATA_HOME", dir("own")),
        ("XDG_DATA_DIRS", [dir("one"), dir("two"), dir("one")].join(":".as_ref())),
        ("PATH", dir("bin")),
        ("XDG_CONFIG_HOME", dir("config")),
        ("XDG_CONFIG_DIRS", dir("none")),
        ("DESKTOP_STARTUP_ID", "old".into()),
        ("XDG_CURRENT_DESKTOP", "umbriel".into()),
    ];
    std::fs::create_dir_all(t.path("home")).unwrap();
    let apps = Apps::with(Env(env.map(|(n, v)| (n.into(), v)).into()), t.path("state/apps.json"), t.path("cache/icons.json"));
    apps.configure(&Arc::new(with_row(config::Apps::Used)));
    apps
}

fn with_row(row: config::Apps) -> Config {
    let mut config = Config::default();
    config.window.apps = row;
    config
}

fn entry(t: &Folder, path: &str, name: &str, rest: &str) {
    t.file(path, &format!("[Desktop Entry]\nType=Application\nName={name}\n{rest}\n"));
}

/// Until the counts are saved. Otherwise that would bring back the test's folder after its end.
fn settle(apps: &Apps) {
    while Arc::strong_count(&apps.0) > 1 {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Of the apps, without the row for the web.
fn titles(apps: &Apps, text: &str) -> Vec<String> {
    apps.search(&Query::new(text)).into_iter().filter(|i| i.kind == Kind::App).map(|i| i.title).collect()
}

/// A program that writes down how it was started: arguments, environment, state, open files.
fn witness(t: &Folder, name: &str) -> PathBuf {
    let out = t.path(name).with_extension("out");
    let sh = std::fs::canonicalize("/bin/sh").unwrap();
    t.script(name, &format!(
        "#!{}\nexec 9> '{out}.tmp'\nprintf 'arg:%s\\n' \"$0\" \"$@\" >&9\nwhile IFS= read -r l; do printf 'stat:%s\\n' \"$l\" >&9; done < /proc/$$/status\n\
         read -r l < /proc/$$/stat; printf 'ids:%s\\n' \"$l\" >&9\nexport -p >&9\nprintf 'cwd:%s\\n' \"$(pwd -P)\" >&9\n\
         {ls} -l /proc/$$/fd >&9\n{mv} '{out}.tmp' '{out}'\n",
        sh.display(), out = out.display(), ls = tool("ls"), mv = tool("mv"),
    ));
    out
}

fn tool(name: &str) -> String {
    exec::find(name, &Env::current().dirs("PATH", "")).unwrap().display().to_string()
}

fn wait(file: &Path) -> String {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if let Ok(text) = std::fs::read_to_string(file) {
            return text;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("{} was not written", file.display());
}

#[test]
fn the_first_folder_wins_and_changes_are_noticed() {
    let t = Folder::new("folders");
    entry(&t, "own/applications/a.desktop", "Own A", "Exec=a");
    entry(&t, "one/applications/a.desktop", "Other A", "Exec=a");
    entry(&t, "own/applications/hidden.desktop", "Hidden", "Exec=a\nHidden=true");
    entry(&t, "two/applications/hidden.desktop", "Hidden", "Exec=a");
    entry(&t, "own/applications/broken.desktop", "Broken", "Exec=a \"");
    entry(&t, "two/applications/broken.desktop", "Repaired", "Exec=a");
    entry(&t, "one/applications/kde/sub/b.desktop", "In a folder", "Exec=a");
    entry(&t, "two/applications/kde-sub-b.desktop", "Same id", "Exec=a");
    let link = |to: &Path, at: &str| std::os::unix::fs::symlink(to, t.path(at)).unwrap();
    link(&t.path("one/applications"), "one/applications/loop");
    link(Path::new("/nowhere"), "own/applications/nowhere.desktop");
    link(Path::new("/dev/zero"), "own/applications/endless.desktop");
    std::fs::create_dir(t.path("own/applications/folder.desktop")).unwrap();
    let apps = apps(&t);
    assert_eq!(titles(&apps, ""), Vec::<String>::new());
    apps.opened();
    let all = titles(&apps, "");
    assert_eq!(all.iter().filter(|a| *a == "Own A").count(), 1);
    let ids: Vec<_> = apps.search(&Query::new("folder")).into_iter().map(|i| i.id).collect();
    assert!(ids.contains(&"kde-sub-b.desktop".to_string()), "{ids:?}");
    assert!(all.contains(&"Repaired".into()) && !all.contains(&"Same id".into()) && !all.contains(&"Hidden".into()), "{all:?}");

    entry(&t, "two/applications/new.desktop", "New one", "Exec=a\nIcon=new");
    t.file("two/icons/hicolor/scalable/apps/new.svg", "x");
    apps.opened();
    assert_eq!(apps.search(&Query::new("new"))[0].icon, Icon::File(t.path("two/icons/hicolor/scalable/apps/new.svg")));
    entry(&t, "two/applications/new.desktop", "Renamed", "Exec=a");
    apps.opened();
    assert_eq!((titles(&apps, "new").len(), titles(&apps, "renamed").len()), (0, 1));
}

#[test]
#[rustfmt::skip]
fn knows_whose_window_it_is() {
    let t = Folder::new("windows");
    for (id, name, rest) in [
        ("org.mozilla.firefox", "Firefox", "Exec=a\nIcon=fox"),
        ("code", "Editor", "Exec=a\nStartupWMClass=Code - OSS"),
        ("Calc", "Calculator", "Exec=a"),
        ("org.a.viewer", "Viewer A", "Exec=a"),
        ("helper", "Helper", "Exec=a\nNoDisplay=true"),
        ("hidden", "Hidden", "Exec=a\nHidden=true"),
        ("wrapped", "Wrapped", "Exec=a\nStartupWMClass=calc"),
    ] {
        entry(&t, &format!("one/applications/{id}.desktop"), name, rest);
    }
    let fox = t.file("one/icons/hicolor/scalable/apps/fox.svg", "x");
    let apps = apps(&t);
    assert_eq!(apps.of_window("code"), None); // Nothing is loaded yet.
    apps.opened();
    assert_eq!(apps.of_window("firefox"), Some(("Firefox".into(), Icon::File(fox))));
    let name = |id: &str| apps.of_window(id).map(|w| w.0).unwrap_or_default();
    for (id, want) in [
        ("org.mozilla.Firefox", "Firefox"), ("org.mozilla.firefox.desktop", "Firefox"), ("Code", "Editor"), ("code - oss", "Editor"), ("CALC", "Calculator"),
        ("org.example.Calc", "Calculator"), ("viewer", "Viewer A"), ("org.b.viewer", ""), ("helper", "Helper"), ("hidden", ""), ("", ""), (".", ""),
        ("org.", ""), (".desktop", ""), ("mozilla", ""),
    ] {
        assert_eq!(name(id), want, "{id:?}");
    }
    assert!(!titles(&apps, "").contains(&"Helper".to_string()));
    apps.0.change(|m| drop(m.names.insert("code.desktop".into(), "Mine".into()))).unwrap();
    assert_eq!((name("code"), name("helper")), ("Mine".into(), "Helper".into()));
}

#[test]
fn a_panic_somewhere_is_not_the_end() {
    let t = Folder::new("poison");
    entry(&t, "one/applications/a.desktop", "One", "Exec=a");
    let apps = apps(&t);
    apps.opened();
    let crash = std::thread::scope(|s| {
        let hold = || {
            let inner = &apps.0;
            let _held = (
                lock(&inner.found),
                lock(&inner.apps),
                lock(&inner.helpers),
                lock(&inner.memory),
                lock(&inner.saving),
                lock(&inner.terminal),
            );
            panic!("on purpose");
        };
        s.spawn(hold).join()
    });
    assert!(crash.is_err() && apps.0.found.is_poisoned() && apps.0.memory.is_poisoned());
    entry(&t, "one/applications/b.desktop", "Two", "Exec=a");
    apps.configure(&Arc::new(with_row(config::Apps::Used)));
    apps.opened();
    assert_eq!(titles(&apps, ""), ["One", "Two"]);
}

/// Runs one of the ignored tests below in a process of its own, for what counts for a whole process.
fn alone(test: &str, stderr: std::process::Stdio) {
    let mut again = std::process::Command::new(std::env::current_exe().unwrap());
    let done = again.args(["--exact", &format!("tests::{test}"), "--ignored"]).stderr(stderr).output().unwrap();
    let said = String::from_utf8_lossy(&done.stdout);
    assert!(done.status.success() && said.contains("1 passed"), "{said}\n{}", String::from_utf8_lossy(&done.stderr));
}

#[test]
fn in_processes_of_their_own() {
    alone("complains_to_nobody", std::fs::File::options().write(true).open("/dev/full").unwrap().into());
    alone("starts_with_few_descriptors", std::process::Stdio::piped());
}

/// With any number of free descriptors a program starts as it should, or says why it can't. It never runs with something missing.
#[test]
#[ignore]
fn starts_with_few_descriptors() {
    let t = Folder::new("few");
    let out = witness(&t, "bin/show");
    entry(&t, "one/applications/s.desktop", "S", "Exec=show");
    let apps = apps(&t);
    apps.opened();
    // SAFETY: plain numbers in and out, in a process that runs nothing else.
    unsafe {
        let mut limit = std::mem::zeroed::<libc::rlimit>();
        libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
        limit.rlim_cur = 64;
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
    }
    let (mut started, mut refused) = (0, 0);
    for (free, closed_stdin) in (0..12).map(|n| (n, false)).chain([(20, true)]) {
        if closed_stdin {
            // SAFETY: nobody reads stdin here. Its number goes to one of the pipes.
            unsafe { libc::close(0) };
        }
        let mut keep = vec![];
        while let Ok(f) = std::fs::File::open("/dev/null") {
            keep.push(f);
        }
        keep.truncate(keep.len() - free);
        let result = apps.activate(&json!({ "app": "s.desktop" }), &Activation::default());
        drop(keep);
        settle(&apps);
        if let Err(e) = result {
            assert!(e.contains("Too many open files") && !out.exists(), "{free}: {e}");
            refused += 1;
            continue;
        }
        let said = wait(&out);
        let fds: Vec<_> =
            said.lines().filter(|l| l.contains(" -> ") && !l.contains("bin/show")).map(|l| l.rsplit(' ').next().unwrap()).collect();
        assert_eq!(fds, ["/dev/null"; 3], "{free}");
        std::fs::remove_file(&out).unwrap();
        started += 1;
    }
    assert!(started > 4 && refused > 2, "{started} {refused}");
}

#[test]
#[ignore]
fn complains_to_nobody() {
    let t = Folder::new("nobody");
    entry(&t, "one/applications/broken.desktop", "", "Exec=a");
    entry(&t, "one/applications/good.desktop", "Good", "Exec=a");
    t.file("state/apps.json", "nonsense");
    let apps = apps(&t);
    apps.opened();
    assert_eq!(titles(&apps, ""), ["Good"]);
}

/// An app with exactly this name comes before the command "web".
#[test]
fn a_whole_name_comes_before_a_command() {
    let t = Folder::new("named");
    entry(&t, "one/applications/f.desktop", "Zebra", "Exec=zebra\nGenericName=Web Browser");
    let own = launcher_core::Commands::new(launcher_core::Settings::new(vec![t.path("settings")], t.path("settings")));
    let apps = Arc::new(apps(&t));
    apps.opened();
    let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(own), apps];
    let (engine, events) = Engine::new(Config::default(), Arc::new(launcher_core::store::Memory::default()), providers);
    let best = |text: &str| {
        let search = engine.search(text);
        loop {
            if let launcher_core::Event::Results { search: s, items, whole: true } = events.recv_blocking().unwrap()
                && s == search
            {
                break items[0].id.clone();
            }
        }
    };
    let texts = ["web browser", "Web  Browser", "open web browser", "web browse", "web browsers", "web"];
    assert_eq!(texts.map(&best), ["f.desktop", "f.desktop", "f.desktop", "command:web", "command:web", "command:web"]);
}

#[test]
fn searches_the_web_last_and_only_when_asked() {
    let t = Folder::new("web");
    let out = witness(&t, "bin/browser");
    // The strictest kind of entry: it puts the address into a longer argument.
    entry(&t, "one/applications/b.desktop", "Browser", "Exec=browser --open=%u\nMimeType=x-scheme-handler/https;");
    let apps = Arc::new(apps(&t));
    apps.opened();
    let config = Config { aliases: [("gs".to_string(), "web git status".to_string())].into(), ..Config::default() };
    let (engine, events) = Engine::new(config, Arc::new(launcher_core::store::Memory::default()), vec![apps.clone()]);
    let list = |text: &str| apps.search(&Query::new(text)).into_iter().map(|i| i.id).collect::<Vec<_>>();
    assert_eq!((list("brow"), list("what's new?")), (vec!["b.desktop".to_string(), "web".into()], vec!["web".into()]));
    for none in ["", "$ ls", "open browser", "gs x", "brow | browser"] {
        assert!(!list(none).contains(&"web".into()), "{none}");
    }
    let opened = || {
        let said = wait(&out);
        std::fs::remove_file(&out).unwrap();
        said.lines().find_map(|l| l.strip_prefix("arg:--open=")).unwrap().to_string()
    };
    // Through the engine, as the window does it.
    let search = engine.search("a & $(b)");
    let items = loop {
        if let launcher_core::Event::Results { search: s, items, .. } = events.recv_blocking().unwrap()
            && s == search
        {
            break items;
        }
    };
    assert!(!out.exists()); // Typing sent nothing.
    engine.activate(items.last().unwrap(), 0, Activation { token: Some("tok".into()), ..Activation::default() });
    while !matches!(events.recv_blocking().unwrap(), launcher_core::Event::Hide) {}
    assert_eq!(opened(), "https://duckduckgo.com/?q=a%20%26%20%24%28b%29");
    // A line that nobody knows is never sent, however it gets here.
    let id = engine.submit("what's new?").unwrap();
    let end = loop {
        if let launcher_core::Event::Entry(e) = events.recv_blocking().unwrap()
            && e.id == id
            && e.state != launcher_core::State::Running
        {
            break e;
        }
    };
    assert!(end.text().contains("isn't a command or an app") && !out.exists(), "{end:?}");
    // By name, with the quotes that search engines know.
    engine.submit("web \"two words\" more");
    assert_eq!(opened(), "https://duckduckgo.com/?q=%22two%20words%22%20more");
    engine.submit("gs");
    assert_eq!(opened(), "https://duckduckgo.com/?q=git%20status");
    // The searches with a name: those that come with the launcher, and the user's own.
    let own = [("gh", "https://a.example/?q=%s"), ("wiki", "https://b.example/%s"), ("open", "https://never.example/%s")];
    let searches = own.map(|(name, address)| (name.to_string(), address.to_string())).into();
    engine.set_config(Config { searches, commands_off: vec!["apps".into()], ..Config::default() });
    let about = |name: &str| engine.commands().into_iter().find(|c| c.name == name).map(|c| c.about);
    assert_eq!((about("gh").as_deref(), about("yt"), about("apps")), (Some("Search a.example in your browser"), None, None));
    assert!(about("open").unwrap().contains("Open an app"), "a search can't take the name of a command");
    engine.submit("gh a & b");
    assert_eq!(opened(), "https://a.example/?q=a%20%26%20b");
    // Typed is not sent: no row for it while it is only typed, and nothing without words, or by somebody else than the user.
    assert!(!list("wiki cats").contains(&"web".into()));
    for (line, source, part) in [
        ("wiki", launcher_core::Source::User, "hat to search for: wiki"),
        ("wiki cats", launcher_core::Source::Timer, "not a plugin"),
        ("open https://a.example/?q=cats", launcher_core::Source::Timer, "not a plugin"),
        ("web cats", launcher_core::Source::Plugin { id: "x".into(), why: String::new() }, "not a plugin"),
    ] {
        let id = engine.submit_from(line, source).unwrap();
        let end = loop {
            if let launcher_core::Event::Entry(e) = events.recv_blocking().unwrap()
                && e.id == id
                && e.state != launcher_core::State::Running
            {
                break e;
            }
        };
        assert!(matches!(&end.state, launcher_core::State::Failed(e) if e.contains(part)) && !out.exists(), "{end:?}");
    }
    // Switched off.
    engine.set_config(Config { web_search: String::new(), ..Config::default() });
    assert_eq!(list("what's new?"), Vec::<String>::new());
    assert!(apps.activate(&json!({ "web": "a" }), &Activation::default()).unwrap_err().contains("switched off"));
}

/// The window must hear of it when icons are found, and a second start must know them at once.
#[test]
fn icons_are_there_from_the_start() {
    let t = Folder::new("icons-kept");
    entry(&t, "one/applications/a.desktop", "A", "Exec=a\nIcon=pic");
    entry(&t, "one/applications/b.desktop", "B", "Exec=a\nIcon=nowhere");
    entry(&t, "one/applications/c.desktop", "C", "Exec=a");
    let theme = |name: &str| {
        t.file(&format!("one/icons/{name}/index.theme"), "[Icon Theme]\nDirectories=64/apps\n[64/apps]\nSize=64\n");
        Icon::File(t.file(&format!("one/icons/{name}/64/apps/pic.png"), name))
    };
    let (first, second) = (theme("First"), theme("Second"));
    let choose = |name: &str| drop(t.file("config/gtk-3.0/settings.ini", &format!("[Settings]\ngtk-icon-theme-name={name}\n")));
    choose("First");
    // Every list the window gets, one after the other, without those that say the same again.
    let start = |ready: &[Icon]| {
        let apps = Arc::new(apps(&t));
        let loading = lock(&apps.0.found);
        let store = Arc::new(launcher_core::store::Memory::default());
        let (engine, events) = Engine::new(with_row(config::Apps::Used), store, vec![apps.clone()]);
        engine.search("");
        drop(loading);
        let mut lists: Vec<Vec<Icon>> = vec![];
        while lists.last().is_none_or(|l| l != ready) {
            let start = Instant::now();
            match events.try_recv() {
                Ok(launcher_core::Event::Results { items, .. }) if !items.is_empty() => {
                    lists.push(items.into_iter().map(|i| i.icon).collect())
                }
                _ => std::thread::sleep(Duration::from_millis(1)),
            }
            assert!(start.elapsed() < Duration::from_secs(5) && lists.len() < 10, "{lists:?}");
        }
        apps.0.refresh(Duration::from_secs(20)).unwrap(); // Until it has written down what it found.
        lists.dedup();
        (apps, engine, events, lists)
    };
    let (plain, later) = (|| Icon::Builtin("app".into()), || Icon::Builtin(String::new()));
    let full = |icon: &Icon| vec![icon.clone(), plain(), plain()];
    let (.., lists) = start(&full(&first));
    assert!(lists.iter().all(|l| *l == full(&first) || *l == [later(), later(), plain()]), "{lists:?}");
    let (.., lists) = start(&full(&first));
    assert_eq!(lists, [full(&first)], "known from the last time");
    // Another theme while no launcher runs: the old picture first, if its file is still there, then the new one.
    choose("Second");
    let (apps, engine, events, lists) = start(&full(&second));
    assert!(lists.iter().all(|l| *l == full(&first) || *l == full(&second)), "{lists:?}");
    // And while it runs, noticed when the window opens.
    while events.try_recv().is_ok() {}
    choose("First");
    engine.opened();
    let wait = Instant::now();
    while !matches!(events.try_recv(), Ok(launcher_core::Event::Results { items, .. }) if items[0].icon == first) {
        assert!(wait.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(apps);
    // A folder that can't be written costs only the memory for the next time.
    // The launcher from before may be saving there just now.
    let cache = t.path("cache");
    while std::fs::write(&cache, "").is_err() {
        assert!(wait.elapsed() < Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&cache);
    }
    let (.., lists) = start(&full(&first));
    assert_eq!(lists.last(), Some(&full(&first)));
}

#[test]
fn below_an_empty_prompt() {
    let t = Folder::new("row");
    ["A", "B", "C", "D"].iter().for_each(|n| entry(&t, &format!("one/applications/{n}.desktop"), n, "Exec=a"));
    let apps = apps(&t);
    apps.opened();
    apps.0.change(|m| (m.pinned = vec!["D.desktop".into(), "B.desktop".into()], m.opened("C.desktop", memory::now())).0).unwrap();
    let row = |row, hints| {
        let mut config = with_row(row);
        config.window.hints = hints;
        apps.configure(&Arc::new(config));
        assert_eq!(titles(&apps, "c"), ["C"], "what is typed finds everything");
        assert_eq!(titles(&apps, " "), titles(&apps, ""));
        titles(&apps, "").concat()
    };
    use config::Apps::*;
    assert_eq!((row(Used, false), row(Pinned, false), row(Off, false)), ("DBCA".into(), "DB".into(), String::new()));
    // One for the example, and only there.
    assert_eq!((row(Used, true), row(Pinned, true), row(Off, true)), ("DBCA".into(), "DB".into(), "D".into()));
    apps.0.change(|m| m.pinned.clear()).unwrap();
    assert_eq!((row(Used, false), row(Pinned, false), row(Off, true)), ("CABD".into(), String::new(), "C".into()));
}

#[test]
fn two_apps_with_one_name_can_be_told_apart() {
    let t = Folder::new("twins");
    entry(&t, "one/applications/org.mozilla.firefox.desktop", "Firefox", "Exec=a\nGenericName=Web Browser");
    entry(&t, "own/applications/aaa.desktop", "firefox", "Exec=a");
    entry(&t, "one/applications/other.desktop", "Other", "Exec=a\nComment=Something");
    let apps = Arc::new(apps(&t));
    apps.opened();
    let mut about: Vec<_> = apps.search(&Query::new("")).into_iter().map(|i| i.subtitle).collect();
    about.sort();
    assert_eq!(about, ["Something", "aaa.desktop", "org.mozilla.firefox.desktop · Web Browser"]);
    // A command by name doesn't choose one of them silently. By id it does.
    let list = apps.0.apps();
    let named = |text: &str| apps.0.named(&list, text, false).map(|r| r.app.id.as_str());
    assert_eq!(
        named("Firefox"),
        Err("there are several apps called Firefox. Name one by its id: aaa.desktop, org.mozilla.firefox.desktop".into())
    );
    assert_eq!(
        (named("aaa"), named("org.mozilla.firefox"), named("other")),
        (Ok("aaa.desktop"), Ok("org.mozilla.firefox.desktop"), Ok("other.desktop"))
    );
    // Once one of them is hidden, the name is clear again.
    apps.0.change(|m| assert!(m.hidden.insert("aaa.desktop".into()))).unwrap();
    let list = apps.0.apps();
    let named = |hidden: bool| apps.0.named(&list, "Firefox", hidden).map(|r| r.app.id.as_str());
    assert_eq!((named(false), named(true)), (Ok("org.mozilla.firefox.desktop"), Ok("aaa.desktop")));
}

#[test]
fn changes_from_another_session_stay() {
    let t = Folder::new("sessions");
    for id in ["a", "b"] {
        entry(&t, &format!("one/applications/{id}.desktop"), id, "Exec=a");
    }
    let (one, two) = (apps(&t), apps(&t));
    one.opened();
    two.opened();
    one.0.change(|m| m.pinned.push("b.desktop".into())).unwrap();
    two.0.change(|m| drop(m.names.insert("a.desktop".into(), "Mine".into()))).unwrap();
    one.0.change(|m| m.pinned.push("a.desktop".into())).unwrap();
    for apps in [one, apps(&t)] {
        apps.opened();
        assert_eq!(titles(&apps, ""), ["b", "Mine"]);
    }
    // A folder that can't be written: it works here, and says that it isn't kept.
    let broken = Apps::with(apps(&t).0.env.clone(), t.path("one/applications/a.desktop/apps.json"), t.path("cache/icons.json"));
    broken.configure(&Arc::new(with_row(config::Apps::Used)));
    broken.opened();
    assert!(broken.0.change(|m| m.pinned.push("b.desktop".into())).unwrap_err().contains("couldn't be saved"));
    assert_eq!(titles(&broken, "")[0], "b");
}

#[test]
fn one_strange_folder_does_not_hide_the_others() {
    let t = Folder::new("loops");
    t.file("own/applications/keep", "");
    for i in 0..10 {
        std::os::unix::fs::symlink(".", t.path(&format!("own/applications/l{i}"))).unwrap();
    }
    std::os::unix::fs::symlink("..", t.path("own/applications/up")).unwrap();
    entry(&t, "own/applications/a.desktop", "Once", "Exec=a");
    entry(&t, "own/applications/z/z/z/deep.desktop", "Deep", "Exec=a");
    for i in 0..11_000 {
        t.file(&format!("own/applications/m/{i}"), "");
    }
    entry(&t, "one/applications/firefox.desktop", "Firefox", "Exec=a");
    // Two links to the same folder, and the folder itself, each in a data folder of its own: the ids differ, so all count.
    std::fs::create_dir_all(t.path("two/applications")).unwrap();
    std::os::unix::fs::symlink(t.path("one/applications"), t.path("two/applications/other")).unwrap();
    let apps = apps(&t);
    let start = Instant::now();
    apps.opened();
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    let ids: Vec<_> = apps.search(&Query::new("")).into_iter().map(|i| i.id).collect();
    for id in ["a.desktop", "firefox.desktop", "other-firefox.desktop"] {
        assert_eq!(ids.iter().filter(|i| *i == id).count(), 1, "{id}: {ids:?}");
    }
    assert_eq!(titles(&apps, "once"), ["Once"]);
}

/// Pipes, devices and files without end in all the places we read. Each would stop or fill the launcher if it were simply read.
#[test]
fn strange_files_do_no_harm() {
    let t = Folder::new("strange");
    entry(&t, "two/applications/good.desktop", "Good", "Exec=a\nIcon=pic\nMimeType=x-scheme-handler/https;");
    t.file("two/icons/hicolor/scalable/apps/pic.svg", "x");
    t.file("own/applications/keep", "");
    t.pipe("own/applications/pipe.desktop");
    std::fs::File::create(t.path("own/applications/sparse.desktop")).unwrap().set_len(200 << 30).unwrap();
    t.file("own/icons/hicolor/scalable/apps/keep", "");
    t.pipe("own/icons/hicolor/scalable/apps/pic.svg");
    t.pipe("own/applications/mimeapps.list");
    t.file("config/gtk-4.0/keep", "");
    t.pipe("config/gtk-4.0/settings.ini");
    std::os::unix::fs::symlink("/dev/zero", t.path("config/mimeapps.list")).unwrap();
    for (i, index) in ["pipe", "sparse", "endless"].into_iter().enumerate() {
        let at = format!("one/icons/hicolor{}/index.theme", if i == 0 { "" } else { index });
        t.file(&at, "");
        std::fs::remove_file(t.path(&at)).unwrap();
        match i {
            0 => t.pipe(&at),
            1 => std::fs::File::create(t.path(&at)).unwrap().set_len(200 << 30).unwrap(),
            _ => std::os::unix::fs::symlink("/dev/zero", t.path(&at)).unwrap(),
        }
        t.file("config/gtk-3.0/settings.ini", &format!("[Settings]\ngtk-icon-theme-name=hicolor{index}\n"));
        let (apps, (tell, done)) = (apps(&t), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            apps.opened();
            let browser = url::open(&apps.0.env, &[], None, "https://a.example").unwrap_err();
            let _ = tell.send((apps.search(&Query::new("")), browser));
        });
        let (items, browser) = done.recv_timeout(Duration::from_secs(10)).expect("an answer in time");
        assert_eq!(items.len(), 1, "{index}");
        assert_eq!(items[0].icon, Icon::File(t.path("two/icons/hicolor/scalable/apps/pic.svg")), "{index}");
        assert!(browser.contains("program “a” isn't installed"), "{browser}"); // It was found, although the lists are nonsense.
    }
}

#[test]
fn starts_a_program_on_its_own() {
    let t = Folder::new("start");
    let out = witness(&t, "bin/show");
    // A systemd that takes note of whether the program was still held back. The process is a copy of ours until then.
    let (sh, readlink) = (std::fs::canonicalize("/bin/sh").unwrap(), tool("readlink"));
    t.script(
        "bin/busctl",
        &format!(
            "#!{}\nfor p; do case $last in 1) {readlink} /proc/$p/exe >> '{}' ;; esac; last=$p; done; exit 1\n",
            sh.display(),
            t.path("held").display()
        ),
    );
    entry(
        &t,
        "one/applications/show.desktop",
        "Show \"$HOME\"",
        "Icon=pic\nExec=show \"a  b\" ; $(x) %U %c %i 100%%\nActions=two;\n[Desktop Action two]\nName=Two\nExec=show two",
    );
    let apps = apps(&t);
    apps.opened();
    let item = apps.search(&Query::new("show")).remove(0);
    // Something that would be inherited if nobody took care: an open file without close-on-exec, and an ignored signal.
    let leak = std::fs::File::open("/dev/zero").unwrap();
    // SAFETY: a plain change of a flag on our own descriptor.
    unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&leak), libc::F_SETFD, 0) };
    let Action::Activate(data) = &item.action else { panic!() };
    assert_eq!(apps.activate(data, &Activation { token: Some("token-1".into()), ..Activation::default() }), Ok(After::Hide));
    let said = wait(&out);
    assert_eq!(wait(&t.path("held")).trim(), std::env::current_exe().unwrap().to_str().unwrap());
    let lines = |prefix: &str| said.lines().filter_map(|l| l.strip_prefix(prefix)).collect::<Vec<_>>();

    assert_eq!(lines("arg:")[1..], ["a  b", ";", "$(x)", "Show \"$HOME\"", "--icon", "pic", "100%"]);
    assert_eq!(lines("cwd:"), [std::fs::canonicalize(t.path("home")).unwrap().to_str().unwrap()]);
    assert!(said.contains("XDG_ACTIVATION_TOKEN=") && said.contains("token-1") && !said.contains("old"), "{said}");
    let fds: Vec<_> =
        said.lines().filter(|l| l.contains(" -> ") && !l.contains("bin/show")).map(|l| l.rsplit(' ').next().unwrap()).collect();
    assert_eq!(fds, ["/dev/null"; 3]);
    let status = |name: &str| lines("stat:").iter().find_map(|l| l.strip_prefix(name)).unwrap().trim().to_string();
    // The shell of the script ignores SIGQUIT (4) by itself.
    assert_eq!((status("SigBlk:"), status("SigIgn:").trim_end_matches('4')), ("0".repeat(16), &*"0".repeat(15)));
    // pid (name) state parent group session terminal: its own session, no terminal, and not our child.
    let after = lines("ids:")[0].rsplit_once(") ").unwrap().1;
    let numbers: Vec<i64> = after.split(' ').skip(1).take(4).map(|n| n.parse().unwrap()).collect();
    let pid: i64 = lines("ids:")[0].split(' ').next().unwrap().parse().unwrap();
    assert_eq!((numbers[1], numbers[2], numbers[3]), (pid, pid, 0));
    assert_ne!(numbers[0], std::process::id() as i64);

    std::fs::remove_file(&out).unwrap();
    let Action::Activate(data) = &item.more[0].1 else { panic!() };
    apps.activate(data, &Activation::default()).unwrap();
    let said = wait(&out);
    assert!(said.contains("arg:two") && !said.contains("TOKEN") && !said.contains("STARTUP_ID"), "{said}");

    // Used twice now, so it comes first, also after a restart.
    entry(&t, "one/applications/a.desktop", "A", "Exec=a");
    settle(&apps);
    for apps in [apps, self::apps(&t)] {
        apps.opened();
        assert_eq!(titles(&apps, ""), ["Show \"$HOME\"", "A"]);
    }
}

/// Every start has pipes that all others forked at that moment get a copy of.
#[test]
fn many_starts_at_once() {
    let t = Folder::new("many");
    let sh = std::fs::canonicalize("/bin/sh").unwrap();
    t.script("bin/busctl", &format!("#!{}\nexit 1\n", sh.display()));
    t.script("bin/one", &format!("#!{}\necho x >> '{}'\n", sh.display(), t.path("count").display()));
    entry(&t, "one/applications/one.desktop", "One", "Exec=one");
    let apps = apps(&t);
    apps.opened();
    let start = Instant::now();
    std::thread::scope(|s| {
        (0..40).for_each(|_| drop(s.spawn(|| apps.activate(&json!({ "app": "one.desktop" }), &Activation::default()).unwrap())));
    });
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    while wait(&t.path("count")).lines().count() < 40 {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(&apps);
}

#[test]
fn opens_a_terminal_and_uses_the_folder() {
    let t = Folder::new("in-terminal");
    let out = witness(&t, "bin/myterm");
    t.script("bin/top", "");
    std::fs::create_dir_all(t.path("work here")).unwrap();
    entry(&t, "one/applications/top.desktop", "Top", &format!("Exec=top -x\nTerminal=true\nPath={}", t.path("work here").display()));
    let apps = apps(&t);
    apps.configure(&Arc::new(Config { terminal: vec!["myterm".into(), "--run".into()], ..Config::default() }));
    apps.opened();
    apps.activate(&json!({ "app": "top.desktop" }), &Activation::default()).unwrap();
    let said = wait(&out);
    let args: Vec<_> = said.lines().filter_map(|l| l.strip_prefix("arg:")).skip(1).collect();
    assert_eq!(args, ["--run", t.path("bin/top").to_str().unwrap(), "-x"]);
    assert!(said.contains("work here"));
    settle(&apps);
}

#[test]
fn says_why_something_did_not_start() {
    let t = Folder::new("errors");
    t.file("bin/data", "x");
    t.script("bin/noloader", "#!/nowhere/interpreter\n");
    t.script("bin/garbage", "\u{1}\u{2}garbage");
    for (name, rest) in [
        ("missing", "Exec=not-there"),
        ("full", "Exec=/nowhere/x"),
        ("words", "Exec=\"Your keyring” is open. Type your password in the prompt, because it\""),
        ("data", "Exec=/etc/passwd"),
        ("loader", "Exec=noloader"),
        ("garbage", "Exec=garbage"),
        ("folder", "Exec=garbage\nPath=/nowhere/at all"),
        ("term", "Exec=garbage\nTerminal=true"),
    ] {
        entry(&t, &format!("one/applications/{name}.desktop"), name, rest);
    }
    let apps = apps(&t);
    apps.opened();
    for (id, said) in [
        ("missing", "missing couldn't start: the program “not-there” isn't installed"),
        ("full", "full couldn't start: the program “/nowhere/x” isn't installed"),
        ("words", "the program “Your keyring is open. Type your password in the prompt, beca…” isn't installed"),
        ("data", "data couldn't start: “/etc/passwd” isn't a program"),
        ("loader", "interpreter that isn't installed"),
        ("garbage", "isn't made for this system"),
        ("folder", "its folder “/nowhere/at all” doesn't exist"),
        ("term", "Set one with `terminal` in the settings"),
        ("../x", "no longer installed"),
    ] {
        let error = apps.activate(&json!({ "app": format!("{id}.desktop") }), &Activation::default()).unwrap_err();
        assert!(error.ends_with(said), "{id}: {error}");
    }
    for data in [
        json!(null),
        json!(3),
        json!({ "app": ["missing.desktop"] }),
        json!({ "exec": "sh" }),
        json!({ "app": "missing.desktop", "action": "x" }),
    ] {
        assert!(apps.activate(&data, &Activation::default()).is_err());
    }
    assert!(!t.path("state/apps.json").exists()); // What didn't start isn't counted.
}

#[test]
fn commands_change_what_is_shown() {
    let t = Folder::new("commands");
    let out = witness(&t, "bin/web");
    entry(&t, "one/applications/web.desktop", "Web", "Exec=web");
    entry(&t, "one/applications/odd && \"id\".desktop", "Web Two", "Exec=a");
    entry(&t, "one/applications/mail.desktop", "Mail", "Exec=a");
    let apps = Arc::new(apps(&t));
    let (engine, events) = Engine::new(with_row(config::Apps::Used), Arc::new(launcher_core::store::Memory::default()), vec![apps.clone()]);
    let say = |line: &str| {
        let id = engine.submit(line).unwrap();
        loop {
            if let launcher_core::Event::Entry(e) = events.recv_blocking().unwrap()
                && e.id == id
                && e.state != launcher_core::State::Running
            {
                return (e.state == launcher_core::State::Done, e.text());
            }
        }
    };
    let good = |line: &str| {
        let (done, text) = say(line);
        assert!(done, "{line}: {text}");
        text
    };
    let bad = |line: &str| {
        let (done, text) = say(line);
        assert!(!done, "{line}: {text}");
        text
    };
    assert_eq!(good("apps"), "Mail\nWeb\nWeb Two");
    assert_eq!(good("apps web"), "Web\nWeb Two");

    // What the action menu offers works as it is.
    let more = |text: &str, what: &str| {
        let item = apps.search(&Query::new(text)).remove(0);
        match item.more.into_iter().find(|m| m.0 == what).unwrap().1 {
            Action::Run(line) | Action::Fill(line) => line,
            other => panic!("{other:?}"),
        }
    };
    assert!(good(&more("web two", "Pin")).starts_with("Web Two stays at the top"));
    good("pin web");
    assert_eq!(titles(&apps, ""), ["Web Two", "Web", "Mail"]);
    assert_eq!(titles(&apps, "web")[0], "Web"); // A search still puts the better match first.
    good(&more("web two", "Unpin"));
    assert!(bad("unpin web two").contains("isn't pinned"));

    good(&more("web two", "Hide"));
    assert_eq!((titles(&apps, "two").len(), good("apps"), good("unhide")), (0, "Mail\nWeb".into(), "Web Two".into()));
    assert!(
        bad("pin web two").contains("is hidden")
            && bad("unhide web").contains("isn't hidden")
            && bad("hide nonsense").contains("No app fits")
    );
    assert!(good(&format!("{}Net Zwei\u{7}", more("web", "Rename…"))).contains("called Net Zwei"));
    assert_eq!((titles(&apps, "zwei"), titles(&apps, "web")), (vec!["Net Zwei".to_string()], vec!["Net Zwei".into()]));

    // The list on the screen follows without another key press. A slow round may show less first, so only the last list counts.
    let search = engine.search("mail");
    let shows = |wanted: &[&str]| {
        let start = Instant::now();
        let mut last = vec![];
        while start.elapsed() < Duration::from_secs(5) {
            match events.try_recv() {
                Ok(launcher_core::Event::Results { search: number, items, .. }) if number == search => {
                    last = items.into_iter().filter(|i| i.kind == Kind::App).map(|i| i.title).collect::<Vec<_>>();
                    if last == wanted {
                        return;
                    }
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        panic!("shows {last:?} and not {wanted:?}");
    };
    shows(&["Mail"]);
    for (line, after) in [("rename mail Post", &["Post"][..]), ("hide mail", &[]), ("unhide mail", &["Post"]), ("rename mail", &["Mail"])] {
        engine.submit(line).unwrap();
        shows(after);
    }

    // Kept after a restart, and undone.
    let again = self::apps(&t);
    again.opened();
    assert_eq!(titles(&again, ""), ["Net Zwei", "Mail"]);
    good("unhide two && rename net zwei");
    assert_eq!(titles(&apps, ""), ["Web", "Mail", "Web Two"]);
    for line in ["open", "pin", "hide", "rename"] {
        assert!(bad(line).contains("Name an app"), "{line}");
    }
    assert!(bad(&format!("rename web {}", "x".repeat(200))).contains("too long"));

    good("open web");
    assert!(wait(&out).contains("arg:"));
    settle(&apps);
    assert_eq!(apps.search(&Query::new("open we"))[0].title, "Web");
    assert!(
        bad("open mail").contains("program “a” isn't installed")
            && bad("open file:///etc/passwd").contains("Only http")
            && bad("open https://a.example").contains("no browser")
    );
}

/// A folder that really never answers, until the test wants it to: a FUSE file system whose program says nothing. Only root can mount it, so this test runs
/// itself again as root of namespaces of its own. Nobody else sees that folder.
#[test]
fn a_folder_that_does_not_answer() {
    const INSIDE: &str = "LAUNCHER_TEST_INSIDE";
    let as_root = |program: &std::ffi::OsStr| {
        let mut command = std::process::Command::new("unshare");
        command.args(["--user", "--map-root-user", "--mount"]).arg(program);
        command
    };
    if std::env::var_os(INSIDE).is_some() {
        return inside_the_namespace();
    }
    let fuse = std::fs::OpenOptions::new().read(true).write(true).open("/dev/fuse").is_ok();
    if !fuse || !as_root("true".as_ref()).status().is_ok_and(|s| s.success()) {
        println!("not tried: this computer lets nobody mount a folder in a namespace");
        return;
    }
    let me = std::env::current_exe().unwrap();
    let test = ["--exact", "tests::a_folder_that_does_not_answer", "--nocapture"];
    let out = as_root(me.as_os_str()).args(test).env(INSIDE, "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}

fn inside_the_namespace() {
    use std::os::fd::AsRawFd;
    let t = Folder::new("silent");
    let out = witness(&t, "bin/web");
    entry(&t, "one/applications/web.desktop", "Web", "Exec=web");
    let far = t.path("two/applications/far").display().to_string();
    entry(&t, "one/applications/far.desktop", "Zfar", &format!("Exec={far}"));
    let apps = Arc::new(apps(&t));
    apps.opened();
    assert_eq!(titles(&apps, ""), ["Web", "Zfar"]);

    std::fs::create_dir_all(t.path("two/applications")).unwrap();
    let fuse = std::fs::OpenOptions::new().read(true).write(true).open("/dev/fuse").unwrap();
    let options = std::ffi::CString::new(format!("fd={},rootmode=40000,user_id=0,group_id=0", fuse.as_raw_fd())).unwrap();
    let place = std::ffi::CString::new(t.path("two/applications").to_str().unwrap()).unwrap();
    // SAFETY: all four are strings that end with a zero, and the kernel only reads them.
    let done = unsafe { libc::mount(c"nas".as_ptr(), place.as_ptr(), c"fuse.sshfs".as_ptr(), 0, options.as_ptr().cast()) };
    assert_eq!(done, 0, "{}", std::io::Error::last_os_error());

    // The window opens again and again. One waits for the folder, and nobody beside it.
    let opened: Vec<_> = (0..50).map(|_| apps.clone()).map(|apps| std::thread::spawn(move || apps.opened())).collect();
    let until = |done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let waiting = || opened.iter().filter(|o| !o.is_finished()).count();
    until(&|| waiting() == 1);
    // What is known goes on working, also what writes something down, and it waits only as long as a look may take.
    apps.0.refresh(Duration::from_millis(100)).unwrap();
    apps.0.change(|m| m.pinned.push("web.desktop".into())).unwrap();
    apps.0.open(&apps.0.apps()[0], None, &Activation::default()).unwrap();
    assert!(wait(&out).contains("web"));
    entry(&t, "one/applications/new.desktop", "New", "Exec=web");
    apps.opened();
    assert_eq!((waiting(), titles(&apps, "")), (1, vec!["Web".to_string(), "Zfar".into()]));
    // Where a program is, `info` looks up for itself.
    lock(&apps.0.looking.0).since = Instant::now().checked_sub(WAITS);
    let info = std::thread::spawn({
        let apps = apps.clone();
        move || apps.details("far").unwrap().command
    });
    until(&|| info.is_finished());
    assert_eq!(info.join().unwrap(), [far]);

    // When nothing is known yet, nobody says that there is no such app.
    let first = Arc::new(self::apps(&t));
    let start = std::thread::spawn({
        let first = first.clone();
        move || first.opened()
    });
    until(&|| lock(&first.0.looking.0).since.is_some());
    assert!(first.0.refresh(Duration::from_millis(10)).unwrap_err().contains("don't answer"));

    // Now the folder answers, with an error. The one that has waited for it finds what is new meanwhile, for all the others.
    drop(fuse);
    opened.into_iter().chain([start]).for_each(|o| o.join().unwrap());
    assert_eq!((titles(&apps, ""), titles(&first, "").len()), (vec!["Web".to_string(), "New".into(), "Zfar".into()], 3));
    settle(&apps);
    // Without that the folder of this test couldn't be deleted. It doesn't wait for an answer.
    // SAFETY: a string that ends with a zero.
    assert_eq!(unsafe { libc::umount2(place.as_ptr(), libc::MNT_DETACH) }, 0);
}

/// `info` and `open` never mean different apps, and everything it shows works as it is.
#[test]
fn info_is_about_the_app_that_opens() {
    let t = Folder::new("details");
    let out = witness(&t, "bin/web");
    entry(
        &t,
        "one/applications/browser.desktop",
        "Web",
        "Exec=web --name %c %U\nGenericName=Browser\nComment=Reads pages\nStartupWMClass=Navigator\nActions=new;\n[Desktop Action new]\nName=New window\nExec=web --new",
    );
    entry(&t, "one/applications/odd && \"id\".desktop", "Web", "Exec=gone\nTerminal=true");
    entry(&t, "one/applications/mail.desktop", "Mail", "Exec=web");
    let apps = apps(&t);
    // Asked before anything is loaded.
    let web = apps.details(" web ").unwrap_err();
    assert!(web.contains("several apps called web") && web.contains("browser.desktop"), "{web}");
    let web = apps.details("browser.desktop").unwrap();
    assert_eq!((web.id.as_str(), web.title.as_str(), web.about.as_str()), ("browser.desktop", "Web", "Browser"));
    assert_eq!((web.command, web.window.as_str(), web.terminal), (["web", "--name", "Web"].map(String::from).into(), "Navigator", false));
    assert_eq!(web.file, t.path("one/applications/browser.desktop"));
    assert_eq!(web.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Web", "New window"]);
    assert!(web.items[0].id != web.items[1].id && web.items.iter().all(|i| i.provider == ID));

    // What the menu runs, for a name that isn't one word.
    let all = apps.search(&Query::new("web"));
    let odd = all.iter().find(|i| i.id.starts_with("odd")).unwrap();
    let (name, action) = odd.more.last().unwrap();
    assert_eq!((name.as_str(), action), ("Info", &Action::Run(r#"info "odd && \"id\".desktop""#.into())));
    let odd = apps.details("odd && \"id\".desktop").unwrap();
    assert_eq!((odd.command, odd.terminal, odd.about.as_str()), (vec!["gone".to_string()], true, ""));

    // Hidden ones only by their exact name, as with `open`.
    apps.0.change(|m| _ = m.hidden.insert("mail.desktop".into())).unwrap();
    assert_eq!(apps.details("mail").unwrap().id, "mail.desktop");
    assert!(apps.details("mai").unwrap_err().contains("no app fits"));
    assert!(apps.details("  ").unwrap_err().contains("name an app"));

    let Action::Activate(data) = &web.items[1].action else { panic!() };
    apps.activate(data, &Activation::default()).unwrap();
    assert!(wait(&out).contains("arg:--new"));
    settle(&apps);
}

/// Reads the real folders of this machine, changes nothing and starts nothing: `cargo test -p launcher-apps real -- --ignored --nocapture`
#[test]
#[ignore]
fn real_folders() {
    let t = Folder::new("real");
    let mut env = Env(std::env::vars_os().filter(|(n, _)| n != "XDG_CONFIG_HOME").collect());
    env.0.push(("XDG_CONFIG_HOME".into(), t.path("config").into()));
    let apps = Apps::with(env, t.path("apps.json"), t.path("cache/icons.json"));
    let time = |what: &str, f: &mut dyn FnMut()| {
        let start = Instant::now();
        f();
        println!("{what}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0);
    };
    time("load", &mut || apps.opened());
    time("look again", &mut || apps.opened());
    let all = apps.0.apps();
    println!(
        "{} files, {} apps, {} with an icon",
        lock(&apps.0.found).as_ref().unwrap().0.len(),
        all.len(),
        all.iter().filter(|r| matches!(r.icon, Icon::File(_))).count()
    );
    for r in all.iter().filter(|r| !matches!(r.icon, Icon::File(_))) {
        println!("  no icon file: {} wants {:?}", r.app.id, r.app.icon);
    }
    let path = apps.0.env.dirs("PATH", "");
    for r in all.iter() {
        let program = exec::parse(&r.app.exec).unwrap();
        if exec::find(&program, &path).is_err() {
            println!("  not installed: {} wants {program}", r.app.id);
        }
    }
    for text in ["", "f", "fire", "ff", "vsc", "term", "files", "set", "code"] {
        time(text, &mut || drop(apps.search(&Query::new(text))));
        println!("  {:?}", apps.search(&Query::new(text)).iter().take(6).map(|i| format!("{} {}", i.score, i.title)).collect::<Vec<_>>());
    }
}

/// What the user has pinned, hidden and renamed goes to another computer, and nothing in the file can do harm there.
#[test]
fn a_backup_brings_it_back() {
    let (t, other) = (Folder::new("saved"), Folder::new("saved-other"));
    for t in [&t, &other] {
        entry(t, "one/applications/a.desktop", "Alpha", "Exec=true");
        entry(t, "one/applications/b.desktop", "Beta", "Exec=true");
    }
    let (apps, new) = (apps(&t), self::apps(&other));
    [&apps, &new].iter().for_each(|a| a.0.refresh(WAITS).unwrap());
    apps.0.change(|m| m.names.extend([("b.desktop".into(), "Zulu".into())])).unwrap();
    apps.0.change(|m| (0..5).for_each(|_| m.opened("b.desktop", memory::now()))).unwrap();
    apps.0.change(|m| m.hidden.extend(["a.desktop".into()])).unwrap();
    new.0.change(|m| m.pinned.push("a.desktop".into())).unwrap();

    let folder = t.path("backup");
    std::fs::create_dir(&folder).unwrap();
    apps.save(&folder).unwrap();
    assert_eq!(
        new.look(&folder).unwrap()[0].text,
        "1 that you use, 0 pinned, 1 hidden, 1 with a name of yours\nb.desktop is called “Zulu”\na.desktop is hidden"
    );
    assert_eq!(titles(&new, "alp"), ["Alpha"], "looking changes nothing");
    let before = Memory::read(&new.0.state).unwrap();
    let (one, two) = (t.path("one"), t.path("two"));
    new.restore(&folder, &[], &Keep::new(one.clone()).unwrap()).unwrap();
    // There and back, and there again.
    let after = Memory::read(&new.0.state).unwrap();
    new.undo(&one, &Keep::new(two.clone()).unwrap()).unwrap();
    assert_eq!((Memory::read(&new.0.state).unwrap(), titles(&new, "alp")), (before, vec!["Alpha".to_string()]));
    assert_eq!(new.undo(&one, &Keep::default()).unwrap(), None, "it is as before already");
    new.undo(&two, &Keep::default()).unwrap();
    assert_eq!(Memory::read(&new.0.state).unwrap(), after);
    // Nothing can be written: nothing is different, neither on the disk nor here.
    std::fs::create_dir(new.0.state.with_extension("tmp")).unwrap();
    assert!(new.undo(&one, &Keep::default()).is_err());
    std::fs::remove_dir(new.0.state.with_extension("tmp")).unwrap();
    assert_eq!((Memory::read(&new.0.state).unwrap(), titles(&new, "zul")), (after, vec!["Zulu".to_string()]));
    assert_eq!((titles(&new, "zul"), titles(&new, "alp")), (vec!["Zulu".to_string()], vec![]));
    let m = Memory::read(&new.0.state).unwrap();
    assert!(m.use_of("b.desktop", memory::now()) > 4.9 && m.pinned.is_empty());
    assert_eq!(new.look(&folder).unwrap_err(), launcher_core::saved::SAME);

    let file = folder.join("apps.json");
    let kept = r#"{"used":{"a":1e308,"b":-5,"c\u202e":3},"pinned":["a","a",""],"names":{"a":"X\ny","b":" "},"other":1}"#;
    std::fs::write(&file, kept).unwrap();
    new.restore(&folder, &[], &Keep::default()).unwrap();
    let m = Memory::read(&new.0.state).unwrap();
    assert_eq!((m.use_of("a", memory::now()).round(), m.use_of("b", memory::now()), m.counts(memory::now()).len()), (1e6, 0., 1));
    assert_eq!((m.pinned, m.names.len()), (vec!["a".to_string()], 0));
    for bad in ["", r#"{"used":3}"#, &"[".repeat(100_000)] {
        std::fs::write(&file, bad).unwrap();
        assert!(new.look(&folder).is_err() && new.restore(&folder, &[], &Keep::default()).is_err(), "{bad:.20}");
    }
    assert_eq!(Memory::read(&new.0.state).unwrap().pinned, ["a"]);
}
