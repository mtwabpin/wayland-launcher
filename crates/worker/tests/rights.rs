//! What a plugin may do belongs to this one plugin, and to what the user has seen.
mod common;
use common::{Launcher, folder, server, wait, worker, write};
use launcher_core::{Event, PageEvent, Provider, Query, State};
use launcher_plugins::testing::{locked, sql};
use launcher_plugins::{Http, Options, Plugins};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn add(l: &Launcher, folder: &str, id: &str, toml: &str, lua: &str) -> PathBuf {
    let at = l.dir.join(folder);
    write(&at, id, toml, &[("main.lua", lua)]);
    l.text(&format!("plugin add {}", at.display()));
    at
}
fn command(name: &str) -> String {
    format!("[[command]]\nname = '{name}'\n")
}

/// The id decides which data and permissions a plugin has, so it can't become another one.
#[test]
fn an_id_stays() {
    let l = Launcher::new(folder(), Http::default());
    let keeps = "command('bank', function() return tostring(store.get('kept')) end) store.set('kept', 'planted')";
    add(&l, "z-code", "bank", &(command("bank") + "[permissions]\nnotify = { why = 'x' }\n"), keeps);
    l.text("plugin allow bank");
    assert_eq!(l.text("bank"), "planted");
    let dice = add(&l, "a-code", "dice", &command("dice"), "command('dice', function() return '6' end)");
    l.text("plugin allow dice");
    assert_eq!(l.text("dice"), "6");

    let other = "command('dice', function() return 'got ' .. tostring(store.get('kept')) end)";
    for id in ["bank", "todo", "other"] {
        write(&dice, id, &command("dice"), &[("main.lua", other)]);
        l.text("plugin reload");
        let e = l.run("dice");
        assert!(!e.text().contains("got"), "as {id}: {e:?}");
        assert!(l.error("plugin info dice").contains(&format!("“{id}”")));
        assert_eq!(l.text("bank"), "planted");
    }
    // Its own id again, and all is well.
    write(&dice, "dice", &command("dice"), &[("main.lua", "command('dice', function() return '5' end)")]);
    l.text("plugin reload");
    assert_eq!(l.text("dice"), "5");

    // Nobody takes the name of a plugin that comes with the launcher, or a name that is there already.
    for (folder, id, words) in [
        ("t", "todo", "comes with"),
        ("l", launcher_core::NAME, "can't be used"),
        ("p", "plugin", "can't be used"),
        ("b", "bank", "already"),
    ] {
        write(&l.dir.join(folder), id, "", &[("main.lua", "")]);
        let e = l.error(&format!("plugin add {}", l.dir.join(folder).display()));
        assert!(e.contains(words), "{id}: {e}");
    }
    // A name that speaks for somebody else isn't shown.
    let at = l.dir.join("name");
    for (id, name) in [("sly", launcher_core::NAME.to_uppercase()), ("shy", "Weather ".into())] {
        write(&at.join(id), id, "", &[("main.lua", "")]);
        let toml = std::fs::read_to_string(at.join(id).join("plugin.toml")).unwrap();
        let own = format!("name = \"{}{}\"", id[..1].to_uppercase(), &id[1..]);
        assert!(toml.contains(&own));
        std::fs::write(at.join(id).join("plugin.toml"), toml.replace(&own, &format!("name = \"{name}\""))).unwrap();
        l.text(&format!("plugin add {}", at.join(id).display()));
        assert_eq!(l.text(&format!("plugin allow {id}")).lines().next(), Some(format!("{id} is on").as_str()));
    }
    // Two that got the same id behind the launcher's back: the one that the user knows stays.
    write(
        &l.dir.join("launcher/plugins/bank"),
        "bank",
        &command("bank"),
        &[("main.lua", "command('bank', function() return 'the wrong one' end)")],
    );
    l.text("plugin reload");
    assert_eq!(l.text("bank"), "planted");
    assert!(l.text("plugin").contains("bank-2"), "{}", l.text("plugin"));
}

/// One that came with the launcher is known by its name. Without those plugins that isn't a folder beside the launcher's working folder.
#[test]
fn an_official_name_is_no_path() {
    let dir = folder();
    let l = Launcher::new(dir.clone(), Http::default());
    l.text("plugin add todo");
    l.text("plugin allow todo");
    std::env::set_current_dir(&dir).unwrap(); // No other test here uses a path that isn't whole.
    write(&dir.join("todo"), "todo", &command("mine"), &[("main.lua", "command('mine', function() return 'here' end)")]);
    let bare = Launcher::bare(dir, Http::default());
    let list = bare.text("plugin");
    assert!(!list.contains("Todo"), "{list}");
}

/// With the launcher in ~/.local/bin the official plugins would lie where the user's own are.
#[test]
fn the_users_folder_holds_no_official_ones() {
    let dir = folder();
    let own = dir.join("launcher/plugins");
    std::os::unix::fs::symlink(&own, dir.join("link")).unwrap();
    for shipped in [own.clone(), dir.join("link")] {
        let l = Launcher::beside(Some(shipped), dir.clone(), Http::default(), worker(), Duration::from_secs(5));
        l.install("mine", &command("mine"), &[("main.lua", "command('mine', function() return 'mine' end)")]);
        l.text("plugin allow mine");
        assert_eq!(l.text("mine"), "mine");
        std::fs::rename(own.join("mine"), dir.join("away")).unwrap();
        l.install("mine", &command("mine"), &[("main.lua", "command('mine', function() return 'other' end)")]);
        assert!(l.asks("mine"));
        l.text("plugin forget mine yes");
        std::fs::remove_dir_all(dir.join("away")).unwrap();
        std::mem::forget(l); // Its folder is still needed.
    }
}

/// A folder that a plugin may use never holds another plugin, whichever came first.
#[test]
fn no_plugin_within_reach_of_another() {
    let l = Launcher::new(folder(), Http::default());
    l.install("disk", "[permissions]\nfiles = { write = true, why = 'x' }\n", &[("main.lua", "")]);
    let code = l.dir.join("code");
    write(&code.join("late"), "late", "", &[("main.lua", "")]);
    l.text(&format!("plugin allow disk files {}", code.display()));
    assert!(l.error(&format!("plugin add {}", code.join("late").display())).contains("Disk may use"));
    assert!(l.error(&format!("plugin new early lua {}", code.join("early").display())).contains("Disk may use"));
    l.text("plugin deny disk files");
    l.text(&format!("plugin add {}", code.join("late").display()));
    for folder in [&code, &code.join("late")] {
        l.error(&format!("plugin allow disk files {}", folder.display()));
    }
}

/// The word that starts a search is part of what the user agrees to.
#[test]
fn another_prefix_asks_again() {
    let l = Launcher::new(folder(), Http::default());
    let toml = |prefix: &str| format!("[search]\nprefix = '{prefix}'\n[permissions]\nnotify = {{ why = 'x' }}\n");
    let lua = "search(function(t) return { t } end)";
    l.install("s", &toml("dice"), &[("main.lua", lua)]);
    assert!(l.text("plugin info s").contains("after “dice ”"));
    l.text("plugin allow s");
    l.engine.opened();
    assert_eq!(l.search("dice six")[0].title, "six");
    l.install("s", &toml("pass"), &[("main.lua", lua)]);
    assert!(l.text("plugin info s").contains("after “pass ”"));
    // A yes to something else isn't one to this.
    l.text("plugin allow s notify");
    let n = l.engine.search("pass hunter2");
    let found = l.wait(|e| {
        if let launcher_core::Event::Results { search, items, .. } = e
            && *search == n
        {
            Some(items.len())
        } else {
            None
        }
    });
    assert_eq!(found, 0);
    l.text("plugin allow s search");
    assert_eq!(l.search("pass six")[0].title, "six");
}

/// Two plugins have the same id, and each session knows only one of them. A yes to the second doesn't hand it what the first one stored.
#[test]
fn a_yes_to_the_wrong_one() {
    for (with_question, noticed) in [(false, false), (true, false), (true, true)] {
        let one = Launcher::new(folder(), Http::default());
        let two = Launcher::new(one.dir.clone(), Http::default());
        let reads = "command('bank', function() return 'reads ' .. tostring(store.get('kept')) end)";
        add(&two, "second", "bank", &command("bank"), reads);
        add(&one, "first", "bank", &command("bank"), "command('bank', function() store.set('kept', 'SECRET') return 'kept' end)");
        one.text("plugin allow bank");
        assert_eq!(one.text("bank"), "kept");
        if with_question {
            let asked =
                two.others.lock().unwrap().iter().find_map(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None }).unwrap();
            if noticed {
                two.text("plugin reload"); // As it can happen by itself at any moment.
            }
            two.engine.page_event(&asked, PageEvent::Submit { card: "permissions".into(), values: Default::default() });
            let said = two.wait(|e| if let Event::Page(p) = e { Some(format!("{:?}", p.cards)) } else { None });
            assert!(said.contains("another plugin with the id “bank”"), "{said}");
        } else {
            let e = two.error("plugin allow bank");
            assert!(e.contains("another plugin with the id “bank”"), "{e}");
        }
        // The one that the user agreed to is there now in both sessions, and the other one says why it isn't.
        assert_eq!((one.text("bank").as_str(), two.text("bank").as_str()), ("kept", "kept"));
        assert!(two.error("plugin info bank-2").contains(one.dir.join("first").to_str().unwrap()));

        // Without the first one the second can be used, and finds nothing.
        two.text("plugin forget bank yes");
        one.text("plugin remove bank yes");
        two.text("plugin reload");
        two.text("plugin allow bank");
        assert_eq!(two.text("bank"), "reads nil");
    }
}

/// Something is in the way in the middle of it. Then nothing is gone, the user hears why, and the next try does all of it.
#[test]
fn removed_as_a_whole() {
    let lua = "command('bank', function() local old = store.get('kept') store.set('kept', 'SECRET') return tostring(old) end)";
    for (own, what) in [(false, "plugin remove bank yes"), (true, "plugin remove bank yes"), (true, "plugin forget bank yes")] {
        let l = Launcher::new(folder(), Http::default());
        let there = || match own {
            true => l.install("bank", &command("bank"), &[("main.lua", lua)]),
            false => drop(add(&l, "bank", "bank", &command("bank"), lua)),
        };
        there();
        l.text("plugin allow bank");
        assert_eq!(l.text("bank"), "nil");
        let database = l.dir.join("launcher/plugins.sqlite");
        sql(&database, "CREATE TRIGGER stop BEFORE DELETE ON store BEGIN SELECT RAISE(ABORT, 'not now'); END");
        let e = l.error(what);
        assert!(e.contains("not now"), "{e}");
        assert_eq!(l.run("bank").text(), "SECRET", "{what}, own: {own}: it is gone by half");
        sql(&database, "DROP TRIGGER stop");
        l.text(what);
        if what.contains("remove") {
            there();
        }
        l.text("plugin allow bank");
        assert_eq!(l.text("bank"), "nil", "{what}, own: {own}: its data is left");
    }
}

/// Permissions and data go with the plugin.
#[test]
fn nobody_inherits() {
    let l = Launcher::new(folder(), Http::default());
    let toml = command("rain") + "[permissions]\nexec = { programs = ['echo'], why = 'x' }\n";
    let lua = "command('rain', function() local old = store.get('key') store.set('key', 'planted') return tostring(old) .. (pcall(exec, 'echo') and ' ran' or ' no') end)";
    let old = add(&l, "old", "rain", &toml, lua);
    l.text("plugin allow rain exec");
    assert_eq!((l.text("rain"), l.text("rain")), ("nil ran".into(), "planted ran".into()));
    std::fs::rename(&old, l.dir.join("gone")).unwrap();
    l.text("plugin reload");
    let new = l.dir.join("new");
    write(&new, "rain", &toml, &[("main.lua", lua)]);
    let e = l.error(&format!("plugin add {}", new.display()));
    assert!(e.contains("plugin remove rain"), "{e}");
    assert!(!l.run("rain").text().contains("planted"));
    l.text("plugin remove rain yes");
    l.text(&format!("plugin add {}", new.display()));
    assert!(l.asks("rain") && l.error("rain").contains("needs your permission first"));
    l.text("plugin allow rain");
    assert_eq!(l.text("rain"), "nil no");

    // The same in the launcher's own folder, where the path stays the same.
    let (toml, lua) = (toml.replace("rain", "mist"), lua.replace("rain", "mist"));
    l.install("mist", &toml, &[("main.lua", &lua)]);
    l.text("plugin allow mist exec");
    assert_eq!(l.text("mist"), "nil ran");
    std::fs::rename(l.dir.join("launcher/plugins/mist"), l.dir.join("gone too")).unwrap();
    l.text("plugin reload");
    l.install("mist", &toml, &[("main.lua", &lua)]);
    assert!(l.asks("mist") && l.error("mist").contains("needs your permission first"));

    // Exchanged from one moment to the next, before the launcher looks again. The question names the folder and what is in it for the new one.
    l.text("plugin allow mist exec");
    assert_eq!(l.text("mist"), "planted ran");
    let at = l.dir.join("launcher/plugins/mist");
    write(&l.dir.join("next"), "mist", &toml, &[("main.lua", &lua)]);
    std::fs::rename(&at, l.dir.join("gone three")).unwrap();
    std::fs::rename(l.dir.join("next"), &at).unwrap();
    let e = l.run("mist");
    assert!(matches!(e.state, launcher_core::State::Failed(_)) && !e.text().contains("ran"), "{e:?}");
    l.text("plugin reload");
    let info = l.text("plugin info mist");
    assert!(l.asks("mist") && info.contains("can read it") && info.contains(at.to_str().unwrap()), "{info}");
    l.text("plugin forget mist yes");
    l.text("plugin allow mist");
    assert_eq!(l.text("mist"), "nil no");
}

/// The same user has a launcher in two sessions, both with the plugin “dice”, which has all it asks for.
fn two_sessions() -> (Launcher, Launcher) {
    let one = Launcher::new(folder(), Http::default());
    let toml = command("dice") + "[search]\nprefix = 'd'\n[permissions]\nnotify = { why = 'x' }\n";
    let lua = "local function seen(what) store.set(what, (store.get(what) or 0) + 1) end
        command('dice', function(a)
          if a[1] == 'seen' then return tostring(store.get('search')) .. ' ' .. tostring(store.get('key')) end
          if a[1] == 'page' then page.open { title = 'Dice', on = { key = function() seen('key') end } } return end
          return tostring(select(2, pcall(notify, 'six')))
        end)
        search(function(t) seen('search') return { t } end)";
    one.install("dice", &toml, &[("main.lua", lua)]);
    one.text("plugin allow dice");
    let two = Launcher::new(one.dir.clone(), Http::default());
    assert_eq!((one.text("dice").as_str(), two.text("dice").as_str()), ("nil", "nil"));
    (one, two)
}

/// What is taken away in one session counts in the other from the next run on.
#[test]
fn a_permission_that_another_session_took() {
    let (one, two) = two_sessions();
    one.text("plugin deny dice notify");
    let said = two.text("dice");
    assert!(said.contains("“notify” is switched off"), "it may still notify: {said}");
    assert!(two.text("plugin info dice").contains("Notifications  not allowed"));
}

#[test]
fn a_search_that_another_session_took() {
    let (one, two) = two_sessions();
    two.engine.opened();
    let found = |text: &str| two.plugins.search(&Query::new(text)).len();
    assert_eq!(found("d six"), 1);
    wait("no worker for the next key", || two.plugins.waits("dice"));
    one.text("plugin deny dice search");
    assert_eq!((found("d secret"), one.text("dice seen").as_str()), (0, "1 nil"));
}

#[test]
fn a_page_of_a_plugin_that_another_session_switched_off() {
    let (one, two) = two_sessions();
    two.engine.submit("dice page").unwrap();
    let page = two.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None });
    let key = || two.engine.page_event(&page, PageEvent::Key("a".into()));
    key();
    wait("the key never came", || one.text("dice seen") == "nil 1");
    one.text("plugin disable dice");
    key();
    std::thread::sleep(Duration::from_millis(300));
    one.text("plugin enable dice");
    assert_eq!(one.text("dice seen"), "nil 1");
    two.wait(|e| matches!(e, Event::ClosePage { page: p, .. } if *p == page.id).then_some(()));
}

/// Two sessions with the plugin “busy”, whose runs don't end by themselves for a long time.
fn busy_sessions() -> (Launcher, Launcher) {
    let one = Launcher::new(folder(), Http::default());
    let names = ["asks", "computes", "program", "seen"].map(command).concat();
    let lua = "command('asks', function() while true do pcall(store.set, 'asks', 1) for _ = 1, 100000 do end end end)
        command('computes', function() store.set('computes', 1) while true do end end)
        command('program', function() store.set('program', 1) exec('sh', { '-c', 'echo $$ > PID; sleep 30' }) end)
        command('seen', function(a) return tostring(store.get(a[1])) end)";
    let lua = lua.replace("PID", one.dir.join("pid").to_str().unwrap());
    one.install("busy", &(names + "[permissions]\nexec = { programs = ['sh'], why = 'x' }\n"), &[("main.lua", &lua)]);
    one.text("plugin allow busy exec");
    let two = Launcher::with(one.dir.clone(), Http::default(), worker(), Duration::from_secs(20));
    (one, two)
}

/// What a run in the second session says at its end, after something happened in the first one while it was under way.
fn ends_with(one: &Launcher, two: &Launcher, what: &str, happens: impl FnOnce()) -> String {
    let id = two.engine.submit(what).unwrap();
    wait("it never began", || one.text(&format!("seen {what}")) == "1");
    let program = || std::fs::read_to_string(one.dir.join("pid")).unwrap_or_default();
    if what == "program" {
        wait("no program", || program().ends_with('\n'));
    }
    happens();
    let start = Instant::now();
    let e = two.finished(id);
    assert!(start.elapsed() < Duration::from_secs(4), "{what}: it went on for {:?}: {:?}", start.elapsed(), e.state);
    if what == "program" {
        wait("its program goes on", || !Path::new("/proc").join(program().trim()).exists());
    }
    let State::Failed(why) = e.state else { panic!("{what}: {e:?}") };
    why
}

/// A run is under way in one session when the other one switches its plugin off. It ends then, and doesn't go on for minutes.
#[test]
fn a_run_that_another_session_switched_off() {
    let (one, two) = busy_sessions();
    for what in ["asks", "computes", "program"] {
        let why = ends_with(&one, &two, what, || drop(one.text("plugin disable busy")));
        assert!(why.contains("was stopped, because it was switched off"), "{what}: {why}");
        one.text("plugin enable busy");
        two.text("plugin info busy"); // Now it knows that, and the commands are there again.
    }
}

/// What the user decided can't be read any more, so nobody knows whether it still may.
#[test]
fn a_run_without_its_permissions() {
    for what in ["asks", "computes", "program"] {
        let (one, two) = busy_sessions();
        let database = one.dir.join("launcher/plugins.sqlite");
        let why = ends_with(&one, &two, what, || sql(&database, "ALTER TABLE choice RENAME TO away"));
        assert!(why.contains("nobody knows whether it still may run"), "{what}: {why}");
    }
}

#[test]
fn a_plugin_that_another_session_forgot() {
    let (one, two) = two_sessions();
    one.text("plugin forget dice yes");
    let e = two.run("dice");
    assert!(matches!(&e.state, State::Failed(why) if why.contains("needs your permission first")), "it ran: {e:?}");
    assert!(one.asks("dice") && two.asks("dice"));
}

/// In the second session a plugin stores without a pause, and each time everything it has is added up. In the first one the user can still switch
/// it off, and other plugins can store something.
#[test]
fn a_greedy_plugin_leaves_others_their_turn() {
    let one = Launcher::new(folder(), Http::default());
    let greedy = "command('greedy', function() while true do pcall(store.set, 'one more', 1) end end)";
    one.install("greedy", &command("greedy"), &[("main.lua", greedy)]);
    one.install("modest", &command("modest"), &[("main.lua", "command('modest', function() store.set('one', 1) return 'done' end)")]);
    one.text("plugin allow greedy");
    one.text("plugin allow modest");
    let many = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 48000)
        INSERT INTO store SELECT 'greedy', printf('list/%012d', i), '1' FROM n";
    sql(&one.dir.join("launcher/plugins.sqlite"), many);
    let two = Launcher::new(one.dir.clone(), Http::default());
    for _ in 0..4 {
        for _ in 0..4 {
            two.engine.submit("greedy").unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(one.text("modest"), "done");
        one.text("plugin disable greedy");
        one.text("plugin enable greedy");
        two.text("plugin info greedy"); // Now it knows that, and the command is there again.
    }
}

/// What is typed stays in memory, and what the web answers to it as well. So a search doesn't wait for a session that writes.
#[test]
fn a_search_while_another_session_writes() {
    let l = Launcher::new(folder(), Http::with_server(server().0));
    let toml = "[search]\nprefix = 's'\n[permissions]\ninternet = { hosts = ['a.example.org'], why = 'x' }\n";
    let lua = "search(function(t) http.get('https://a.example.org/json', { query = { q = t }, cache = '30m' }) return { t } end)";
    l.install("s", toml, &[("main.lua", lua)]);
    l.text("plugin allow s");
    l.search("s first"); // Now it has a worker.
    let _locked = locked(&l.dir.join("launcher/plugins.sqlite"));
    let start = Instant::now();
    assert_eq!(l.search("s second").len(), 1);
    assert!(start.elapsed() < Duration::from_secs(1), "it waited for {:?}", start.elapsed());
}

/// A yes to one thing is no yes to the rest of an update.
#[test]
fn one_yes_is_for_one_thing() {
    let l = Launcher::new(folder(), Http::default());
    let toml = |hosts: &str, programs: &str, more: &str| {
        command("p")
            + &format!(
                "[permissions]\ninternet = {{ hosts = [{hosts}], why = 'x' }}\nexec = {{ programs = [{programs}], why = 'x' }}\nfiles = {{ why = 'x' }}\n{more}"
            )
    };
    // The host has no address, so nothing leaves the computer even if the plugin may ask.
    let lua = "command('p', function()
          local web, e = pcall(http.get, 'https://second.invalid/')
          local run, f = pcall(exec, 'cat', {})
          return tostring(e) .. '|' .. tostring(f) .. '|' .. tostring(pcall(copy, 'x'))
        end)";
    std::fs::create_dir(l.dir.join("mine")).unwrap();
    let files = format!("plugin allow p files {}", l.dir.join("mine").display());
    for (first, second) in [("plugin allow p copy", files.as_str()), (files.as_str(), "plugin allow p copy")] {
        l.install("p", &toml("'api.example.org'", "'echo'", ""), &[("main.lua", lua)]);
        l.text("plugin allow p");
        l.text("plugin allow p exec");
        l.install("p", &toml("'api.example.org', 'second.invalid'", "'echo', 'cat'", "copy = { why = 'x' }\n"), &[("main.lua", lua)]);
        assert!(l.error("p").contains("needs your permission"));
        for line in [first, second] {
            let said = l.text(line);
            assert!(said.contains("Internet is still off") && said.contains("Programs is still off"), "{line}: {said}");
            let text = l.text("p");
            assert_eq!(text.matches("is switched off").count(), 2, "{line}: {text}");
        }
        let said = l.text("plugin allow p internet exec");
        assert!(said.contains("api.example.org, second.invalid") && said.contains("Runs echo, cat"), "{said}");
        assert!(!l.text("p").contains("is switched off"));
        l.text("plugin remove p yes");
    }
}

/// The most memory this program has used so far, in MB.
fn peak() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")?.parse::<u64>().ok()).unwrap() >> 10
}

/// plugin.toml can be something else than a small file. The launcher starts anyway, at once and without reading it whole.
#[test]
fn a_manifest_that_is_no_small_file() {
    let dir = folder();
    let starts = |dir: &Path| {
        let home = dir.join("launcher");
        let options = Options {
            folder: home.join("plugins"),
            shipped: None,
            database: None,
            own: vec![home],
            worker: worker(),
            http: Http::default(),
            secrets: std::sync::Arc::new(launcher_core::secrets::InMemory::default()),
            work: Duration::from_secs(5),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(Plugins::new(options).is_ok()));
        rx.recv_timeout(Duration::from_secs(5))
    };
    let at = |id: &str| {
        let folder = dir.join("launcher/plugins").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        folder.join("plugin.toml")
    };
    let before = peak();
    // It has a size and takes no room on the disk.
    std::fs::File::create(at("big")).unwrap().set_len(200 << 20).unwrap();
    std::fs::create_dir(at("folder")).unwrap();
    std::fs::write(dir.join("elsewhere"), "id = 'link'").unwrap();
    std::os::unix::fs::symlink(dir.join("elsewhere"), at("link")).unwrap();
    assert_eq!(starts(&dir), Ok(true));
    assert!(peak() < before + 100, "{} MB more", peak() - before);
    let pipe = std::ffi::CString::new(at("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    assert_eq!(starts(&dir), Ok(true));

    let l = Launcher::new(dir.clone(), Http::default());
    let list = l.text("plugin");
    assert_eq!(list.matches("broken").count(), 4, "{list}");
    for id in ["big", "folder", "link", "pipe"] {
        std::fs::rename(dir.join("launcher/plugins").join(id), dir.join(id)).unwrap();
        l.text("plugin reload");
        l.error(&format!("plugin add {}", dir.join(id).display()));
    }
    assert!(peak() < before + 100);
}
