//! The commands as the user runs them, in a world of their own.
use super::*;
use crate::testing::Folder;
use launcher_core::{Action, Block, Engine, Entry, Event, Item, Kind, State, config::Config, store::Memory};
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;

fn system(t: &Folder, app: Option<Details>) -> System {
    let root = t.path("");
    System { app_of: Box::new(move |_| app.clone().ok_or("no app fits".into())), world: Box::new(move || World::of(root.clone())) }
}

fn run(system: System, line: &str) -> Entry {
    let (engine, events) = Engine::new(Config::default(), Arc::new(Memory::default()), vec![Arc::new(system)]);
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

fn app(t: &Folder, id: &str, command: &str, program: Option<&str>) -> Details {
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
        program: program.map(|p| t.path(p)),
        terminal: false,
        window: String::new(),
        items: vec![item],
    }
}

#[test]
fn info_of_a_package_of_nix() {
    let t = Folder::new("info-nix");
    t.file("nix/store/aaa-web-146.0/share/applications/web.desktop", "");
    t.file("nix/store/aaa-web-146.0/bin/web", "");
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
    let web = app(&t, "web.desktop", "web --name web", Some("bin/web"));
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

#[test]
fn info_says_only_what_it_knows() {
    let t = Folder::new("info-plain");
    let plain = app(&t, "plain.desktop", "plain", None);
    let text = good(system(&t, Some(plain.clone())), "info plain");
    assert!(text.contains("The program plain isn't installed"), "{text}");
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

    t.script("bin/flatpak", "[ \"$2\" = --show-size ] && echo 2000000 || printf 'Version: 3\\nOrigin: hub\\n'");
    t.file("home/me/.var/app/org.example.App/config/x", "x");
    let mut packed = app(&t, "org.example.App.desktop", "/usr/bin/flatpak run --branch=stable org.example.App", Some("bin/flatpak"));
    packed.file = t.path("var/lib/flatpak/exports/share/applications/org.example.App.desktop");
    let text = good(system(&t, Some(packed)), "info app");
    for line in ["Version  3", "From  Flatpak, hub", "Size  2 MB", "Its own files  ~/.var/app/org.example.App  ·  "] {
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
    for wrong in ["storage ~/none", "storage note"] {
        let State::Failed(why) = run(system(&t, None), wrong).state else { panic!("{wrong}") };
        assert!(why.contains("no such folder") && !why.contains("note"), "{why}");
    }
}

#[test]
fn storage_stops() {
    let t = Folder::new("stop");
    for n in 0..600 {
        t.file(&format!("home/me/{n}"), "");
    }
    let mut rounds = 0;
    let room = folders::room_quietly(&t.path("home/me"), &mut |_, _| {
        rounds += 1;
        rounds < 2
    });
    let room = room.unwrap();
    assert_eq!((room.files, room.whole, rounds), (512, false, 2));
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
    assert!(matches!(run(system(&t, None), "data week").state, State::Failed(_)));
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
fn plugins_hear_only_what_they_may() {
    let t = Folder::new("answer");
    t.file("sys/class/power_supply/BAT0/type", "Battery\n");
    t.file("sys/class/power_supply/BAT0/capacity", "50\n");
    let system = system(&t, None);
    let ask = |what: &str| system.answer(what, &Value::Null).map(|a| a.unwrap().to_string());
    assert_eq!(ask("device.battery").as_deref(), Some(r#"{"charging":false,"level":50}"#));
    assert_eq!(ask("device.network").as_deref(), Some(r#"{"metered":null,"online":false}"#));
    assert_eq!(ask("reminders"), None);
}

/// Looks at the computer it runs on, changes nothing and prints no names: `cargo test -p launcher-system real -- --ignored --nocapture`
#[test]
#[ignore]
fn real_computer() {
    let start = std::time::Instant::now();
    let known = [device::battery(&World::current()), device::network(&World::current())].iter().filter(|v| !v.is_null()).count();
    println!("{known} of 2 about the device in {:?}", start.elapsed());
    for line in ["data", "installs", "fetch"] {
        let system = System { app_of: Box::new(|_| Err("no".into())), world: Box::new(World::current) };
        let start = std::time::Instant::now();
        let entry = run(system, line);
        println!("{line}: {} lines in {:?}", entry.text().lines().count(), start.elapsed());
    }
    let (start, world) = (std::time::Instant::now(), World::current());
    let mounts = disks::mounts(&world);
    let disks = disks::disks(&world, &mounts, &crate::testing::output());
    let known = disks.iter().filter(|d| d.size.is_some()).count();
    println!("{} mounts on {} disks, size known of {known}, in {:?}", mounts.len(), disks.len(), start.elapsed());
}
