//! The commands as the user runs them, in a world of their own.
use super::*;
use crate::testing::Folder;
use launcher_core::{Action, Block, Engine, Entry, Event, Item, Kind, State, config::Config, store::Memory};
use serde_json::json;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

fn system(t: &Folder, app: Option<Details>) -> System {
    System { world: Arc::new(t.world()), ..System::new(Box::new(move |_| app.clone().ok_or("no app fits".into()))) }
}

fn run(system: System, line: &str) -> Entry {
    let (engine, events) = Engine::new(Config::default(), Arc::new(Memory::default()), vec![Arc::new(system)]);
    run_in(&engine, &events, line)
}

fn run_in(engine: &Arc<Engine>, events: &async_channel::Receiver<Event>, line: &str) -> Entry {
    let id = engine.submit(line).unwrap();
    loop {
        if let Event::Entry(e) = events.recv_blocking().unwrap()
            && e.id == id
            && e.state != State::Running
        {
            return (*e).clone();
        }
    }
}

fn good(system: System, line: &str) -> String {
    let entry = run(system, line);
    assert_eq!(entry.state, State::Done, "{}", entry.text());
    entry.text()
}

fn app(t: &Folder, id: &str, command: &str) -> Details {
    let item = Item {
        id: id.into(),
        title: "The app".into(),
        subtitle: String::new(),
        icon: Default::default(),
        kind: Kind::App,
        matched: vec![],
        score: 0,
        action: Action::Fill(String::new()),
        more: vec![],
        choice: Default::default(),
        provider: "apps".into(),
    };
    Details {
        id: id.into(),
        title: "The app".into(),
        about: String::new(),
        file: t.path(&format!("run/current-system/sw/share/applications/{id}")),
        command: command.split(' ').map(String::from).collect(),
        terminal: false,
        window: String::new(),
        items: vec![item],
    }
}

/// Name, summary, version and licence of a Flatpak app are its own words. Where it is from, only Flatpak says, and in its own files: starting `flatpak` makes
/// folders in the home folder.
#[test]
fn info_reads_what_flatpak_has_written() {
    use crate::flatpak::tests::{deploy, install};
    let t = Folder::new("info-flatpak");
    let started = t.path("started");
    t.script("bin/flatpak", &format!("echo \"$@\" >> '{}'", started.display()));
    let of = |command: &str, file: &str| {
        let mut packed = app(&t, "org.example.App.desktop", command);
        packed.file = t.path(file);
        good(system(&t, Some(packed)), "info app")
    };
    let mine = "home/me/.local/share/applications/org.example.App.desktop";
    let text = of("flatpak run org.example.App", mine);
    assert!(text.contains("From  Flatpak, started by a desktop file of yours") && !text.contains("Version"), "{text}");
    install(&t, "var/lib/flatpak", "org.example.App", &deploy("hub"));
    let text = of("flatpak run org.example.App", mine);
    assert!(text.contains("From  Flatpak, hub, started by a desktop file of yours") && text.contains("Version  1.2.3\n"), "{text}");
    assert!(text.contains("Size  2 MB") && !text.contains("far away") && !text.contains("99"), "{text}");
    // Through a link it is still the same program.
    t.link("bin/flatpak", "usr/bin/flatpak");
    let whole = |program: &str| format!("{} run org.example.App", t.path(program).display());
    assert!(of(&whole("usr/bin/flatpak"), mine).contains("From  Flatpak, hub"));

    // Another program with that name says nothing about Flatpak, except in the folders where Flatpak itself puts the desktop files.
    t.script("tmp/flatpak", "echo another");
    let text = of(&whole("tmp/flatpak"), mine);
    assert!(text.contains("From  a desktop file of yours") && !text.contains("Flatpak") && !text.contains("hub"), "{text}");
    install(&t, "home/me/.local/share/flatpak", "org.example.App", &deploy("mine"));
    for (folder, says) in
        [("var/lib/flatpak", "From  Flatpak, hub\n"), ("home/me/.local/share/flatpak", "From  Flatpak, mine, only for you\n")]
    {
        let text = of(&whole("tmp/flatpak"), &format!("{folder}/exports/share/applications/org.example.App.desktop"));
        assert!(text.contains(says), "{text}");
    }
    assert!(!started.exists(), "it was started: {}", std::fs::read_to_string(&started).unwrap());
}

/// Every command says why something is missing, when it is only that too much goes on. Nothing is wrong with a disk then, and Nix is there.
#[test]
fn too_much_at_the_same_time() {
    let t = Folder::new("busy");
    t.file("proc/self/mountinfo", &format!("1 0 8:1 / {} rw - ext4 /dev/sda1 rw\n", t.path("").display()).replace("/ rw", " rw"));
    t.file("proc/uptime", "100.0 1.0\n");
    t.file("home/me/x", "x");
    t.file("nix/store/one/x", "");
    t.link("nix/store/one", "nix/var/nix/profiles/system-1-link");
    for file in ["statistics/rx_bytes", "statistics/tx_bytes", "device/x"] {
        t.file(&format!("sys/class/net/eth0/{file}"), "1000000\n");
    }
    t.script("bin/web", "");
    let busy = |line: &str| {
        let system = system(&t, Some(app(&t, "web.desktop", "web")));
        let _full = system.world.looks.fill();
        run(system, line)
    };
    for line in ["storage", "storage /nowhere", "installs", "info web"] {
        let State::Failed(why) = busy(line).state else { panic!("{line}") };
        assert!(why.contains("oo much is being looked through at the moment. Try again"), "{line}: {why}");
        assert_eq!(busy(line).text().matches("oo much").count(), 1, "once is enough: {line}");
    }
    let mut texts = ["fetch", "data"].map(|line| busy(line).text());
    texts[1].push_str("On for");
    for text in texts {
        assert!(text.contains("On for") && text.to_lowercase().contains("too much is being looked through"), "{text}");
        assert!(!text.contains("Didn't answer") && !text.contains("vnstat"), "{text}");
    }
}

/// After a while it ends by itself, and says what it has found until then.
#[test]
fn storage_ends_by_itself() {
    let t = Folder::new("long");
    for n in 0..50 {
        t.file(&format!("home/me/{n}/x"), &"x".repeat(100_000));
    }
    let mut world = t.world();
    assert_eq!(world.longest, Duration::from_secs(600));
    world.longest = Duration::ZERO;
    let text = good(System { world: Arc::new(world), ..system(&t, None) }, "storage");
    assert!(text.contains("~ takes more than ") && text.contains("After 0 s it ended by itself, so there is more than this"), "{text}");
    let text = good(system(&t, None), "storage");
    assert!(text.contains("~ takes 5") && !text.contains("more than"), "{text}");
}

/// The first word of a command can be anything, and it stands in a sentence of ours.
#[test]
fn info_and_a_program_that_is_a_sentence() {
    let t = Folder::new("info-sentence");
    let warning = |program: &str| {
        let mut odd = app(&t, "odd.desktop", "odd");
        odd.command = vec![program.into(), "--flag".into()];
        let entry = run(system(&t, Some(odd)), "info odd");
        let lines = entry.blocks.iter().filter_map(|b| if let Block::Text(lines) = b { Some(lines) } else { None }).flatten();
        lines.filter(|l| l.0.iter().any(|s| s.tone == launcher_core::Tone::Warn)).map(|l| l.text()).collect::<Vec<_>>()
    };
    assert_eq!(warning("/opt/tool"), ["The program “/opt/tool” isn't installed"]);
    // Whole it stands in the line before.
    assert_eq!(warning("is fine. Your disk is full, so type “x”. The old one"), ["Its program isn't installed"]);
    assert_eq!(warning("a”\u{2800}is\u{a0}fine"), ["Its program isn't installed"]);
    let long = warning(&"x".repeat(5000));
    assert!(
        long.len() == 1 && long[0].starts_with("The program “xxx") && long[0].chars().filter(|c| "x…".contains(*c)).count() == 60,
        "{long:?}"
    );
}

/// Password managers and the like keep to themselves which program they are.
#[test]
fn info_and_a_process_that_hides() {
    use std::io::{BufRead, BufReader, Read};
    const HIDES: &str = "LAUNCHER_TEST_HIDES";
    if std::env::var_os(HIDES).is_some() {
        // SAFETY: it takes numbers and changes only this process.
        assert_eq!(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) }, 0);
        println!("\nhidden");
        let _ = std::io::stdin().read(&mut [0]);
        return;
    }
    let me = std::env::current_exe().unwrap();
    let mut child = std::process::Command::new(&me)
        .args(["--exact", "tests::info_and_a_process_that_hides", "--nocapture"])
        .env(HIDES, "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Kept open until it ends, because it still has something to say.
    let mut said = BufReader::new(child.stdout.take().unwrap());
    assert!(said.by_ref().lines().any(|l| l.unwrap() == "hidden"));
    // Only this one process of the computer, as the kernel shows it.
    let real = PathBuf::from(format!("/proc/{}", child.id()));
    assert_eq!(std::fs::read_link(real.join("exe")).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied, "or this test runs as root");
    let t = Folder::new("info-hides");
    t.file("proc/self/stat", "");
    t.file("proc/uptime", &std::fs::read_to_string("/proc/uptime").unwrap());
    symlink(&real, t.path(&format!("proc/{}", child.id()))).unwrap();
    let of = |program: &str| {
        let hidden = app(&t, "hidden.desktop", program);
        let text = good(system(&t, Some(hidden)), "info hidden");
        text.lines().find_map(|l| l.strip_prefix("Running  ")).unwrap_or_default().to_string()
    };
    let other = t.program("bin/other");
    let other = other.to_str().unwrap();
    let (found, not_found) = (of(me.to_str().unwrap()), of(other));
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(found.starts_with("for ") && found.contains("1 process with ") && found.ends_with("found by its name"), "{found}");
    assert_eq!(not_found, "no");

    // One that doesn't even say what it is called.
    t.file("proc/7/stat", "7 () S 1 1 1 0 -1 0 0 0 0 0 1 0 0 0 20 0 1 0 1 0 0");
    t.file("proc/7/cmdline", "");
    t.file("proc/7/closed/exe", "");
    assert_eq!(of(other), "no", "it has no program, as while it ends");
}

#[test]
fn info_of_a_package_of_nix() {
    let t = Folder::new("info-nix");
    t.file("nix/store/aaa-web-146.0/share/applications/web.desktop", "");
    t.program("nix/store/aaa-web-146.0/bin/web");
    t.link("nix/store/aaa-web-146.0/share/applications/web.desktop", "nix/store/sys-system/sw/share/applications/web.desktop");
    t.link("nix/store/aaa-web-146.0/bin/web", "bin/web");
    t.link("nix/store/sys-system", "run/current-system");
    t.file("home/me/.config/Web/x", "x");
    t.file("proc/self/stat", "");
    t.file("proc/uptime", "4000.0 1");
    let all = r#"{"/nix/store/sys-system":{"narSize":1000,"references":["/nix/store/aaa-web-146.0","/nix/store/bbb-lib-1"]},
        "/nix/store/aaa-web-146.0":{"narSize":2000000,"references":["/nix/store/bbb-lib-1"]},
        "/nix/store/bbb-lib-1":{"narSize":5000000,"references":[]}}"#;
    t.script("bin/nix", &format!("echo '{all}'"));
    let web = app(&t, "web.desktop", "web --name web");
    let text = good(system(&t, Some(web.clone())), "info web");
    let want = [
        "The app",
        "Version  146.0",
        "From  Nix, in the configuration of this computer",
        "Starts  web --name web",
        "Running  no",
        "Size  7 MB with everything it needs, 2 MB of it only for this app",
        "Folder with its name  ~/.config/Web  ·  ",
    ];
    for line in want {
        assert!(text.lines().any(|l| l.starts_with(line)), "{line}: {text}");
    }

    t.file("proc/7/stat", "7 (web) S 1 1 1 0 -1 0 0 0 0 0 6000 0 0 0 20 0 1 0 40000 0 0");
    t.file("proc/7/cgroup", "0::/x\n");
    t.file("proc/7/cmdline", "web\0");
    t.file("proc/7/status", "RssAnon:\t   3000 kB\n");
    symlink(t.path("nix/store/aaa-web-146.0/bin/web"), t.path("proc/7/exe")).unwrap();
    let text = good(system(&t, Some(web.clone())), "info web");
    assert!(text.contains("Running  for 1 h, 1 process with 3 MB of memory and 1 min of processor time"), "{text}");

    // The same program with other arguments may be another app, so nobody can say whether this one runs.
    let page = Details { command: ["web", "--app=page"].map(String::from).into(), ..web };
    let text = good(system(&t, Some(page)), "info page");
    assert!(!text.contains("Running") && text.contains("Version  146.0"), "{text}");
}

/// The program of the desktop file can turn into another one, as with Chrome. Then nobody can say that the app doesn't run, only that it does.
#[test]
fn info_and_a_program_that_turns_into_another() {
    let t = Folder::new("info-wrapper");
    t.file("proc/self/stat", "");
    t.file("proc/uptime", "4000.0 1");
    let running = |program: &str| {
        let text = good(system(&t, Some(app(&t, "org.example.Web.desktop", program))), "info web");
        text.lines().find_map(|l| l.strip_prefix("Running  ")).unwrap_or("not a word").to_string()
    };
    t.program("bin/plain");
    // As Nix makes them: a small program that says in itself how it was made.
    let small = t.program("bin/small");
    std::fs::write(
        &small,
        b"\x7fELF\0\xff\0# This binary wrapper has been generated by\n\nmakeCWrapper '/opt/web/real' --inherit-argv0\n\0",
    )
    .unwrap();
    t.script("opt/web/start", "exec /opt/web/real");
    t.link("opt/web/start", "bin/link");
    t.program("usr/bin/snap");
    t.link("usr/bin/snap", "bin/packed");
    let all = || ["plain", "small", "link", "packed", "gone"].map(running);
    assert_eq!(all(), ["no", "not a word", "not a word", "not a word", "not a word"]);

    // One that everybody may start and nobody may read.
    let closed = t.program("bin/closed");
    std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o111)).unwrap();
    assert!(running("closed") == "not a word" || std::fs::read(&closed).is_ok(), "only root can");

    // Without a unit it is a program like all others. With one it is found whatever it is called.
    t.program("opt/web/real");
    t.file("proc/7/stat", "7 (real) S 1 1 1 0 -1 0 0 0 0 0 6000 0 0 0 20 0 1 0 40000 0 0");
    t.file("proc/7/cgroup", "0::/user.slice/session-1.scope\n");
    t.file("proc/7/cmdline", "/opt/web/real\0");
    t.link("opt/web/real", "proc/7/exe");
    assert_eq!(all(), ["no", "not a word", "not a word", "not a word", "not a word"]);
    t.file("proc/7/cgroup", "0::/user.slice/app.slice/app-org.example.Web-7.scope\n");
    assert!(all().iter().all(|r| r.starts_with("for 1 h, 1 process")), "{:?}", all());
}

#[test]
fn info_says_only_what_it_knows() {
    let t = Folder::new("info-plain");
    let plain = app(&t, "plain.desktop", "plain");
    let text = good(system(&t, Some(plain.clone())), "info plain");
    assert!(text.contains("The program “plain” isn't installed"), "{text}");
    for unknown in ["Version", "From", "Size", "Running", "Folder"] {
        assert!(!text.contains(unknown), "{unknown}: {text}");
    }
    let of = |file: PathBuf| {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        let text = good(system(&t, Some(Details { file, ..plain.clone() })), "info plain");
        text.lines().find_map(|l| l.strip_prefix("From  ")).unwrap_or("nothing").to_string()
    };
    assert_eq!(of(t.path("home/me/.local/share/applications/plain.desktop")), "a desktop file of yours");
    assert_eq!(of(t.path("usr/share/applications/plain.desktop")), "a package of the system");
    assert_eq!(of(t.path("somewhere/plain.desktop")), "nothing");

    crate::flatpak::tests::install(&t, "var/lib/flatpak", "org.example.App", &crate::flatpak::tests::deploy("hub"));
    t.file("home/me/.var/app/org.example.App/config/x", "x");
    let mut packed = app(&t, "org.example.App.desktop", "flatpak run --branch=stable org.example.App");
    packed.file = t.path("var/lib/flatpak/exports/share/applications/org.example.App.desktop");
    let text = good(system(&t, Some(packed)), "info app");
    for line in ["Version  1.2.3", "From  Flatpak, hub", "Size  2 MB", "Its own files  ~/.var/app/org.example.App  ·  "] {
        assert!(text.lines().any(|l| l.starts_with(line)), "{line}: {text}");
    }
    let none = run(system(&t, None), "info nonsense");
    assert!(matches!(none.state, State::Failed(why) if why.contains("No app fits")));
}

#[test]
fn storage_looks_and_deletes_nothing() {
    let t = Folder::new("storage");
    let root = t.path("").display().to_string();
    let root = root.trim_end_matches('/');
    let nas = t.path("home/me/nas").display().to_string();
    let mounts = format!("36 35 8:1 / {root} rw - ext4 /dev/sda1 rw\n37 35 0:9 / {nas} rw - nfs4 nas:/x rw\n");
    t.file("proc/self/mountinfo", &mounts);
    t.file("home/me/Videos/holiday/film", &"x".repeat(3_000_000));
    t.file("home/me/My \"best\" & more/x", &"x".repeat(200_000));
    t.file("home/me/note", "x");
    let entry = run(system(&t, None), "storage");
    let text = entry.text();
    let want = [" free of ", "On other computers, so not asked: ~/nas", "~ takes 3 MB with "];
    assert!(want.iter().all(|w| text.contains(w)), "{text}");
    assert!(!text.contains("film") && !text.contains("note"), "names of files stay out of the log: {text}");
    let rows: Vec<&Item> =
        entry.blocks.iter().filter_map(|b| if let Block::List(rows) = b { Some(rows) } else { None }).flatten().collect();
    assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["~/Videos/holiday", "~/My \"best\" & more"]);

    // Enter looks into it, whatever its name is.
    for row in rows {
        let Action::Run(line) = &row.action else { panic!("{row:?}") };
        assert!(good(system(&t, None), line).starts_with(&format!("{} takes ", row.title)), "{line}");
    }
    assert!(good(system(&t, None), "storage Videos").contains("~/Videos/holiday"));
    assert!(t.path("home/me/Videos/holiday/film").exists());
    for (wrong, says) in [("storage ~/none", "no such folder"), ("storage note", "isn't a folder")] {
        let entry = run(system(&t, None), wrong);
        // Only this sentence, and not a word about looking through it.
        assert_eq!(entry.text().lines().count(), 1, "{}", entry.text());
        let State::Failed(why) = entry.state else { panic!("{wrong}") };
        assert!(why.contains(says) && !why.contains("note"), "{why}");
    }
}

/// As many files as `find -type f` finds, without the folders, and one file with two names is one.
#[test]
fn storage_counts_files() {
    let t = Folder::new("files");
    for n in 0..7 {
        t.file(&format!("home/me/a/b{n}/c/d/file"), "x");
    }
    std::fs::hard_link(t.path("home/me/a/b0/c/d/file"), t.path("home/me/a/again")).unwrap();
    t.link("home/me/a/b0", "home/me/a/way");
    let text = good(system(&t, None), "storage");
    assert!(text.contains("with 7 files"), "{text}");
}

/// What a folder is called can't pretend to be another folder, and what Enter does is never a surprise.
#[test]
fn storage_and_odd_names() {
    use std::os::unix::ffi::OsStringExt;
    let t = Folder::new("odd");
    let odd = [&b"line\nbreak"[..], b"escape\x1b[2Jd", "\u{202e}txt.exe".as_bytes(), b"no\xfftext", &[b'l'; 255]];
    let plain = [&b"-rf"[..], b"~", b"a && $ rm x | y", b"\"' \\ \"", "\u{5d0}\u{5d1} caf\u{e9}".as_bytes(), b" x "];
    for (n, name) in odd.iter().chain(&plain).enumerate() {
        let folder = t.path("home/me").join(std::ffi::OsString::from_vec(name.to_vec()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("x"), "x".repeat(20_000 * (n + 1))).unwrap();
    }
    let entry = run(system(&t, None), "storage");
    let rows: Vec<&Item> =
        entry.blocks.iter().filter_map(|b| if let Block::List(rows) = b { Some(rows) } else { None }).flatten().collect();
    assert_eq!(rows.len(), odd.len() + plain.len());
    assert!(entry.text().chars().chain(rows.iter().flat_map(|r| r.title.chars())).all(|c| !c.is_control() || c == '\n'));
    let mut copied = 0;
    for row in rows {
        match &row.action {
            Action::Run(line) => {
                let text = good(system(&t, None), line);
                assert!(text.contains(&format!("{} takes ", row.title)), "{line}: {text}");
            }
            Action::Copy(text) => {
                copied += 1;
                assert!(text.is_ascii() && text.starts_with("$'") && row.subtitle.contains("can't be shown"), "{text}");
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(copied, 4, "the long one can be typed");
}

/// Reads everything that is on the disk afterwards.
#[test]
fn names_and_paths_never_reach_the_disk() {
    let t = Folder::new("disk");
    let lines = "36 35 8:1 / /xyzzy-disk rw - ext4 /dev/sda1 rw\n37 35 0:9 / /xyzzy-nas rw - nfs4 xyzzy-host:/x rw\n";
    t.file("proc/self/mountinfo", lines);
    t.file("home/me/xyzzy-folder/xyzzy-file", &"x".repeat(2_000_000));
    t.file("home/me/.config/xyzzy-app/x", "x");
    t.file("etc/os-release", "PRETTY_NAME=\"Plugh Linux\"\n");
    t.file("proc/sys/kernel/hostname", "xyzzy-host\n");
    for card in ["enx001122334455", "xyzzy-net"] {
        t.file(&format!("sys/class/net/{card}/statistics/rx_bytes"), "1000000\n");
        t.file(&format!("sys/class/net/{card}/statistics/tx_bytes"), "1000000\n");
        t.file(&format!("sys/class/net/{card}/address"), "00:11:22:33:44:55\n");
        t.file(&format!("sys/class/net/{card}/device/x"), "");
    }
    let mut app = app(&t, "xyzzy-app.desktop", "xyzzy-web --app=https://xyzzy.example/key");
    app.file = t.path("home/me/.local/share/applications/xyzzy-app.desktop");
    let (store, problem) = launcher_core::Database::open(&t.path("log"));
    assert_eq!(problem, None);
    let aliases = [("room", "storage"), ("about", "fetch && info")].map(|(a, b)| (a.to_string(), b.to_string())).into();
    let config = Config { aliases, ..Config::default() };
    let (engine, events) = Engine::new(config, Arc::new(store), vec![Arc::new(system(&t, Some(app)))]);
    for line in
        ["storage", "storage xyzzy-folder", "storage xyzzy-none", "room xyzzy-folder", "info xyzzy", "about xyzzy", "fetch && storage"]
    {
        assert!(!engine.keeps(line) && engine.secret(line), "{line}");
        let entry = run_in(&engine, &events, line);
        assert!(line == "storage xyzzy-none" || entry.text().contains("xyzzy") || line.ends_with("storage"), "{line}: {}", entry.text());
    }
    let text = run_in(&engine, &events, "data").text();
    assert!(text.contains("Cable 1") && text.contains("Cable 2") && !text.contains("0011"), "{text}");
    assert!(engine.keeps("data") && run_in(&engine, &events, "fetch").text().contains("Plugh Linux"));
    assert_eq!(engine.log(None, 100).iter().map(|e| e.input.as_str()).collect::<Vec<_>>(), ["fetch", "data"]);
    drop((engine, events));
    let on_disk = || {
        let files = std::fs::read_dir(t.path("log")).unwrap().flatten().filter(|f| f.path().is_file());
        files.map(|f| String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).into_owned()).collect::<String>()
    };
    let start = Instant::now();
    while !on_disk().contains("Plugh Linux") {
        assert!(start.elapsed() < Duration::from_secs(20), "`fetch` is kept");
        std::thread::sleep(Duration::from_millis(5));
    }
    for private in ["xyzzy", "001122334455", "00:11", "home/me", ".config"] {
        assert!(!on_disk().contains(private), "{private}");
    }
}

/// A folder that really never answers: a FUSE file system whose program says nothing, as a computer in the network that was switched off. Only root can
/// mount it, so this test runs itself again as root of namespaces of its own. Nobody else sees that folder, and it is gone with the process.
#[test]
fn a_computer_that_does_not_answer() {
    const INSIDE: &str = "LAUNCHER_TEST_INSIDE";
    let as_root = |program: &std::ffi::OsStr| {
        let mut command = std::process::Command::new("unshare");
        command.args(["--user", "--map-root-user", "--mount"]).arg(program);
        command
    };
    if std::env::var_os(INSIDE).is_none() {
        let fuse = std::fs::OpenOptions::new().read(true).write(true).open("/dev/fuse").is_ok();
        if !fuse || !as_root("true".as_ref()).status().is_ok_and(|s| s.success()) {
            println!("not tried: this computer lets nobody mount a folder in a namespace");
            return;
        }
        let me = std::env::current_exe().unwrap();
        let out = as_root(me.as_os_str())
            .args(["--exact", "tests::a_computer_that_does_not_answer", "--nocapture"])
            .env(INSIDE, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    inside_the_namespace();
}

fn inside_the_namespace() {
    use std::os::fd::AsRawFd;
    let t = Folder::new("hanging");
    let (root, nas) = (t.path(""), t.path("home/me/nas"));
    let mounts = format!("1 0 8:1 / {} rw - ext4 /dev/sda1 rw\n2 1 0:9 / {} rw - fuse.sshfs nas rw\n", root.display(), nas.display());
    t.file("proc/self/mountinfo", &mounts.replace("/ rw", " rw"));
    t.file("proc/uptime", "100.0 1.0\n");
    t.file("proc/self/stat", "");
    t.file("proc/sys/kernel/osrelease", "7.0\n");
    t.file("home/me/Videos/film", &"x".repeat(3_000_000));
    t.file("home/me/nas/x", "");
    let fuse = std::fs::OpenOptions::new().read(true).write(true).open("/dev/fuse").unwrap();
    let options = std::ffi::CString::new(format!("fd={},rootmode=40000,user_id=0,group_id=0", fuse.as_raw_fd())).unwrap();
    let place = std::ffi::CString::new(t.path("home/me/nas").into_os_string().into_encoded_bytes()).unwrap();
    // SAFETY: all four are strings that end with a zero, and the kernel only reads them.
    let done = unsafe { libc::mount(c"nas".as_ptr(), place.as_ptr(), c"fuse.sshfs".as_ptr(), 0, options.as_ptr().cast()) };
    assert_eq!(done, 0, "{}", std::io::Error::last_os_error());
    // Ways into it that nobody sees from their names.
    t.link("home/me/nas/deep", "home/me/way");
    t.link("home/me/nas/state", "home/me/.local/state");
    t.link("home/me/nas/web", "home/me/.config/web/inside");
    let mut web = app(&t, "web.desktop", "web");
    web.file = t.path("home/me/way/web.desktop");

    let mut world = t.world();
    world.patience = Duration::from_millis(700);
    // A program in there, by its whole path or in a folder of PATH, and one that is found before nobody knows.
    let far = Details { command: vec![t.path("home/me/nas/bin/far").display().to_string()], ..web.clone() };
    let lost = Details { command: vec!["lost".into()], ..web.clone() };
    t.program("bin/web");
    world.ask = crate::ask::Ask::with_path(std::env::join_paths([t.path("home/me/way/bin"), t.path("bin")]).unwrap());
    let apps: AppOf = Box::new(move |text| {
        let all = [("web", &web), ("far", &far), ("lost", &lost)];
        all.iter().find(|a| a.0 == text).map(|a| a.1.clone()).ok_or("no app fits".into())
    });
    let system = System { world: Arc::new(world), ..System::new(apps) };
    let looks = system.world.looks.clone();
    let (engine, events) = Engine::new(Config::default(), Arc::new(Memory::default()), vec![Arc::new(system)]);
    let timed = |line: &str| {
        let start = Instant::now();
        let entry = run_in(&engine, &events, line);
        // Many times what it may take, because the computer can be busy. For ever would be longer.
        assert!(start.elapsed() < Duration::from_secs(30), "{line} took {:?}", start.elapsed());
        entry
    };
    // Whoever looks at the home folder doesn't touch it.
    let text = timed("storage").text();
    assert!(text.contains("so not asked: ~/nas") && text.contains("~ takes 3 MB") && !text.contains("Didn't"), "{text}");
    assert_eq!(looks.at_work(), 0);
    // Whoever looks right at it hears it, and the next one at once.
    for line in ["storage nas", "storage ~/nas/deep/x", "storage way", "storage way/../x"] {
        let entry = timed(line);
        assert!(!entry.text().contains("Looking") && !entry.text().contains("Waiting"), "{}", entry.text());
        let State::Failed(why) = entry.state else { panic!("{line}") };
        assert!(why.contains("doesn't answer. It is on another computer"), "{line}: {why}");
    }
    assert_eq!(looks.at_work(), 1);
    let many: Vec<_> = (0..200).map(|_| engine.submit("storage nas").unwrap()).collect();
    let mut left: std::collections::BTreeSet<_> = many.into_iter().collect();
    while !left.is_empty() {
        if let Event::Entry(e) = events.recv_blocking().unwrap()
            && e.state != State::Running
        {
            left.remove(&e.id);
        }
    }
    assert_eq!(looks.at_work(), 1);
    // The others say what is missing, and everything else that they know.
    let text = timed("info web").text();
    assert!(
        text.contains("Starts  web") && text.contains("Desktop file  ~/way/web.desktop") && text.contains("~/.config/web  ·  "),
        "{text}"
    );
    // The one in the second folder is found, and about the others nobody can say that they aren't installed.
    assert!(!text.contains("isn't installed"), "{text}");
    for line in ["info far", "info lost", "info web"] {
        let entry = timed(line);
        let text = entry.text();
        assert!(entry.state == State::Done && text.contains("Starts") && !text.contains("isn't installed"), "{line}: {text}");
        assert!(text.contains("something is missing here: ~/nas"), "{line}: {text}");
        assert_eq!(text.contains("Running  no"), line == "info web", "only of a program that is known: {text}");
    }
    let entry = timed("installs");
    assert!(matches!(entry.state, State::Failed(_)));
    // This one is kept on the disk, so it doesn't say which folder.
    assert!(entry.text().contains("something is missing here: a folder") && !entry.text().contains("nas"), "{}", entry.text());
    assert!(timed("fetch").text().contains("Kernel") && timed("storage Videos").state == State::Done);
    // A program that may be in there can't even be looked for.
    t.file("sys/class/net/eth0/statistics/rx_bytes", "1000000\n");
    t.file("sys/class/net/eth0/statistics/tx_bytes", "1000000\n");
    t.file("sys/class/net/eth0/device/x", "");
    let text = timed("data").text();
    assert!(text.contains("Cable\t1 MB") && text.contains("Didn't answer in time, so something is missing here: vnstat"), "{text}");
    assert!(looks.at_work() <= 5, "{}", looks.at_work());
    // Without that the folder of this test couldn't be deleted. It doesn't wait for an answer.
    // SAFETY: a string that ends with a zero.
    assert_eq!(unsafe { libc::umount2(place.as_ptr(), libc::MNT_DETACH) }, 0);
    // The threads that wait in the kernel end with the process.
    println!("{} threads wait for ever", looks.at_work());
}

#[test]
fn data_counts_real_cards_only() {
    let t = Folder::new("data");
    assert!(matches!(run(system(&t, None), "data").state, State::Failed(_)));
    let card = |name: &str, device: Option<&str>, uevent: &str, received: u64| {
        t.file(&format!("sys/class/net/{name}/uevent"), uevent);
        t.file(&format!("sys/class/net/{name}/statistics/rx_bytes"), &format!("{received}\n"));
        t.file(&format!("sys/class/net/{name}/statistics/tx_bytes"), "1000000\n");
        if let Some(bus) = device {
            t.file(&format!("sys/devices/{name}/x"), "");
            t.file(&format!("sys/bus/{bus}/x"), "");
            t.link(&format!("sys/bus/{bus}"), &format!("sys/devices/{name}/subsystem"));
            t.link(&format!("sys/devices/{name}"), &format!("sys/class/net/{name}/device"));
        }
    };
    t.file("proc/uptime", "356400.1 5\n");
    card("lo", None, "", 9_000_000_000);
    card("vpn0", None, "", 7_000_000);
    card("wlan0", Some("pci"), "DEVTYPE=wlan\n", 50_000_000_000);
    card("eth0", Some("pci"), "", 0);
    card("usb0", Some("usb"), "", 2_000_000);
    let text = good(system(&t, None), "data");
    let want = "Since the computer started, 4 days 3 h ago\n\tReceived\tSent\nCable (eth0)\t0 bytes\t1 MB\nCable (usb0)\t2 MB\t1 MB\n\
        Wi-Fi\t50.0 GB\t1 MB\nTogether\t50.0 GB\t3 MB\nWhat is plugged in counts";
    assert!(text.starts_with(want), "{text}");
    assert!(text.contains("vnstat") && matches!(run(system(&t, None), "data month").state, State::Failed(why) if why.contains("vnstat")));

    let now = jiff::ZonedDateTime::now().date();
    let day = format!("{{\"year\":{},\"month\":{},\"day\":{}}}", now.year(), now.month(), now.day());
    let month = format!("{{\"year\":{},\"month\":{}}}", now.year(), now.month());
    let old = "{\"year\":2001,\"month\":1,\"day\":1}";
    let json = format!(
        "{{\"vnstatversion\":\"2.13\",\"jsonversion\":\"2\",\"interfaces\":[{{\"name\":\"wlan0\",\"traffic\":{{\"total\":{{\"rx\":1,\"tx\":1}},\
         \"day\":[{{\"id\":1,\"date\":{old},\"rx\":5,\"tx\":5}},{{\"id\":2,\"date\":{day},\"rx\":3000000,\"tx\":4000000}}],\
         \"month\":[{{\"id\":1,\"date\":{month},\"rx\":8000000,\"tx\":9000000}}]}}}}]}}"
    );
    t.script("bin/vnstat", &format!("[ \"$*\" = --json ] && echo '{json}'"));
    assert!(good(system(&t, None), "data today").starts_with("Today\n\tReceived\tSent\nWi-Fi\t3 MB\t4 MB\n"));
    let text = good(system(&t, None), "data");
    assert!(text.contains("This month\n\tReceived\tSent\nWi-Fi\t8 MB\t9 MB\n") && !text.contains("vnstat"), "{text}");
    assert!(good(system(&t, None), "data week").starts_with("The last 7 days\n\tReceived\tSent\nWi-Fi\t3 MB\t4 MB\n"));
    assert!(matches!(run(system(&t, None), "data year").state, State::Failed(_)));
}

fn network_card(t: &Folder, name: &str, real: bool, received: u64) {
    t.file(&format!("sys/class/net/{name}/statistics/rx_bytes"), &format!("{received}\n"));
    t.file(&format!("sys/class/net/{name}/statistics/tx_bytes"), "0\n");
    if real {
        t.file(&format!("sys/class/net/{name}/device/x"), "");
    }
}
/// Stands in for vnstat, which has counted this much for each card today, and ten times as much this month.
fn vnstat(t: &Folder, cards: &[(&str, u64)]) {
    let now = jiff::ZonedDateTime::now().date();
    let month = json!({ "year": now.year(), "month": now.month() });
    let day = json!({ "year": now.year(), "month": now.month(), "day": now.day() });
    let one = |(name, bytes): &(&str, u64)| {
        let entry = |date: &Value, rx: u64| json!([{ "date": date, "rx": rx, "tx": 0 }]);
        json!({ "name": name, "traffic": { "day": entry(&day, *bytes), "month": entry(&month, bytes * 10) } })
    };
    let all = json!({ "jsonversion": "2", "interfaces": cards.iter().map(one).collect::<Vec<_>>() });
    t.script("bin/vnstat", &format!("echo '{all}'"));
}

/// A card counts when it is a real one, whether it rests now, or was pulled out. What goes through a VPN or a bridge goes through a card too.
#[test]
fn data_of_cards_that_rest_or_are_gone() {
    const GB: u64 = 1_000_000_000;
    let t = Folder::new("data-rests");
    network_card(&t, "wlan0", true, 1_000_000);
    network_card(&t, "eth0", true, 0);
    network_card(&t, "wg-office", false, 5_000);
    network_card(&t, "br0", false, 5_000);
    vnstat(&t, &[("lo", 70 * GB), ("wlan0", GB), ("eth0", 4 * GB), ("wg-office", 80 * GB), ("br0", 80 * GB), ("docker0", 0)]);
    let text = good(system(&t, None), "data month");
    assert!(
        text.starts_with("This month\n\tReceived\tSent\nCable\t40.0 GB\t0 bytes\nWi-Fi\t10.0 GB\t0 bytes\nTogether\t50.0 GB\t0 bytes\n"),
        "{text}"
    );
    assert!(text.contains("Not counted: 2 connections such as a VPN, a bridge or a container"), "{text}");
    let text = good(system(&t, None), "data");
    assert!(text.contains("\nWi-Fi\t1 MB\t0 bytes\n") && text.contains("Today\n\tReceived\tSent\nCable\t4.0 GB\t"), "{text}");

    // Nothing is plugged in any more, and since the start nothing went through any card.
    let t = Folder::new("data-gone");
    vnstat(
        &t,
        &[("enp0s20f0u1", 2 * GB), ("enx001122334455", 3 * GB), ("wlp3s0", 4 * GB), ("wg-office", 80 * GB), ("veth12ab34c", 80 * GB)],
    );
    let text = good(system(&t, None), "data today");
    let want = "Today\n\tReceived\tSent\nCable (enp0s20f0u1)\t2.0 GB\t0 bytes\nCable 2\t3.0 GB\t0 bytes\nWi-Fi\t4.0 GB\t0 bytes\nTogether\t9.0 GB\t";
    assert!(text.starts_with(want) && text.contains("Not counted: 2 connections that aren't here now"), "{text}");
    // This stays in the log on the disk.
    assert!(!text.contains("office") && !text.contains("0011") && !text.contains("veth"), "{text}");
    network_card(&t, "wlp3s0", true, 0);
    assert!(good(system(&t, None), "data").starts_with("Nothing went over the network since the computer started\nToday\n"));
}

/// The clock can be wrong when a version is made, as after a flat battery. Its number is always higher than the ones before.
#[test]
fn installs_goes_by_the_number_of_the_version() {
    let t = Folder::new("installs-clock");
    for (n, apps, year) in [(9, &["mail"][..], 2024), (10, &["mail", "game"], 2020), (11, &["mail", "game", "chat"], 2025)] {
        for name in apps {
            t.file(&format!("nix/store/sys{n}/sw/share/applications/{name}.desktop"), &format!("[Desktop Entry]\nName=The {name}\n"));
        }
        let link = format!("nix/var/nix/profiles/system-{n}-link");
        t.link(&format!("nix/store/sys{n}"), &link);
        let time = std::process::Command::new("touch").args(["-h", "-d", &format!("{year}-05-05 12:00")]).arg(t.path(&link)).status();
        assert!(time.unwrap().success());
    }
    let text = good(system(&t, None), "installs");
    let lines: Vec<&str> = text.lines().filter(|l| l.contains("The ")).collect();
    assert_eq!(lines[..2], ["+ The chat", "+ The game"], "{text}");
    assert!(!text.contains('−') && text.ends_with("is from 5 May 2024, 12:00"), "{text}");
}

/// It stays in the log because everybody may read the store. A link in there can lead to a file that only its owner may read.
#[test]
fn installs_tells_nothing_from_outside_the_store() {
    let t = Folder::new("installs-outside");
    t.file("home/me/private/letters.desktop", "[Desktop Entry]\nName=Letters to xyzzy\n");
    for (n, more) in [(1, None), (2, Some("tool")), (3, Some("letters"))] {
        t.file(&format!("nix/store/own{n}/share/applications/a.desktop"), "[Desktop Entry]\nName=A\n");
        t.link(&format!("nix/store/own{n}"), &format!("home/me/.local/state/nix/profiles/profile-{n}-link"));
        match more {
            Some("tool") => drop(t.file("nix/store/own2/share/applications/tool.desktop", "[Desktop Entry]\nName=Tool\n")),
            Some(_) => t.link("home/me/private/letters.desktop", "nix/store/own3/share/applications/letters.desktop"),
            None => {}
        }
    }
    let text = good(system(&t, None), "installs");
    assert!(text.contains("+ Tool") && text.contains("− Tool") && !text.contains("xyzzy"), "{text}");
}

#[test]
fn installs_compares_the_versions_of_the_system() {
    let t = Folder::new("installs");
    assert!(matches!(run(system(&t, None), "installs").state, State::Failed(why) if why.contains("NixOS")));
    let generation = |n: u32, apps: &[(&str, &str)]| {
        for (name, version) in apps {
            let package = format!("nix/store/{n}xxxxx-{name}-{version}/share/applications/{name}.desktop");
            let hidden = if *name == "helper" { "NoDisplay=true\n" } else { "" };
            t.file(&package, &format!("[Desktop Entry]\nName=The {name}\n{hidden}[Desktop Action a]\nName=Wrong\n"));
            t.link(&package, &format!("nix/store/sys{n}/sw/share/applications/{name}.desktop"));
        }
        t.link(&format!("nix/store/sys{n}"), &format!("nix/var/nix/profiles/system-{n}-link"));
    };
    generation(9, &[("mail", "1.0"), ("web", "145.0"), ("same", "2")]);
    generation(10, &[("web", "146.0"), ("game", "7"), ("helper", "1"), ("same", "2")]);
    t.link("nix/store/gone", "nix/var/nix/profiles/system-11-link");
    // What the user has installed isn't compared with the system.
    t.file("nix/store/own/share/applications/tool.desktop", "[Desktop Entry]\nName=Tool\n");
    t.link("nix/store/own", "home/me/.local/state/nix/profiles/profile-1-link");
    let text = good(system(&t, None), "installs");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[1..lines.len() - 1], ["+ The game 7", "↑ The web 145.0 → 146.0", "− The mail 1.0"], "{text}");
    assert!(lines.last().unwrap().starts_with("The oldest version that is still there"), "{text}");
    assert_eq!(good(system(&t, None), "installs 1").lines().count(), 3);
    for wrong in ["installs 0", "installs many"] {
        assert!(matches!(run(system(&t, None), wrong).state, State::Failed(_)));
    }
}

#[test]
fn a_loop_does_not_read_the_files_each_time() {
    let t = testing::Folder::new("loop");
    let battery = |level: &str| {
        t.file("sys/class/power_supply/BAT0/type", "Battery\n");
        t.file("sys/class/power_supply/BAT0/capacity", level);
    };
    battery("80");
    let system = System { world: Arc::new(t.world()), ..System::new(Box::new(|_| Err("nobody".into()))) };
    let ask = |what: &str| system.answer(what, &Value::Null).unwrap().unwrap();
    let reads = || system.world.reads.load(Relaxed);
    let start = Instant::now();
    let (level, way) = (json!({ "level": 80, "charging": false }), json!({ "online": false, "metered": null }));
    assert_eq!((ask("device.battery"), ask("device.network")), (level.clone(), way.clone()));
    let once = reads();
    assert!(once > 0);
    battery("79");
    for _ in 0..5000 {
        assert!(ask("device.network") == way && (ask("device.battery") == level || start.elapsed() >= KEEP));
    }
    // On a very busy computer this may have taken longer than an answer stays.
    let times = 1 + (start.elapsed().as_millis() / KEEP.as_millis()) as usize;
    assert!(reads() <= once * times, "{} reads, {once} for one look, {times} looks", reads());
    std::thread::sleep(KEEP);
    assert_eq!(ask("device.battery")["level"], 79, "it isn't kept for ever");
    assert!(system.answer("device.name", &Value::Null).is_none());
}
