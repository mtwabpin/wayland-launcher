//! Whether an app runs, and what that costs. Only the user's own processes, as /proc shows them.
use crate::look::Pulse;
use crate::world::{World, read};
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Linux counts processor time in hundredths of a second for programs, whatever it does inside.
const TICKS: u64 = 100;
/// Programs that run the code of others: which app it is says the first thing they were given.
const HOSTS: [&str; 14] =
    ["electron", "python", "python3", "node", "java", "bash", "sh", "dash", "perl", "ruby", "gjs", "gjs-console", "dotnet", "mono"];

/// How to know a process of the app.
#[derive(Clone, Debug, Default)]
pub struct Signs {
    /// Ids that desktops write into the name of a unit: "firefox", "org.mozilla.firefox".
    pub ids: Vec<String>,
    /// The program that starts, and where links to it lead.
    pub programs: Vec<PathBuf>,
    /// Folders of the Nix store that belong to this app only.
    pub packages: Vec<PathBuf>,
    /// What the program is called, when it is the app: a wrapper has the same name as the real one.
    pub name: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Running {
    pub processes: usize,
    /// What is shared between processes counts in parts, so that the sum is right.
    pub memory: u64,
    /// Since they started, on all processors together.
    pub processor: Duration,
    /// Since the first of them started.
    pub age: Duration,
    /// One of them hides which file it runs, so only its name says that it is the app.
    pub by_name: bool,
    /// Processes that say nothing at all about themselves.
    pub unknown: usize,
}

/// Whether a process is the app.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fits {
    Yes,
    No,
    ByName,
    Unknown,
}

struct Process {
    folder: PathBuf,
    unit: String,
    /// An error when it keeps that to itself, as password managers do. Everything below it says about itself.
    program: Result<PathBuf, ErrorKind>,
    /// At most 15 bytes of its name.
    called: String,
    args: Vec<String>,
    ticks: u64,
    started: u64,
}

/// None: nobody knows. A process can end at any moment, and then it just isn't one of them.
pub fn running(world: &World, signs: &Signs, pulse: &Pulse) -> Option<Running> {
    let mut units: HashMap<String, Vec<Process>> = HashMap::new();
    let me = fs::metadata(world.at("proc/self")).ok()?.uid();
    for folder in fs::read_dir(world.at("proc")).ok()?.flatten() {
        if !pulse.beat() {
            return None;
        }
        if !folder.file_name().as_encoded_bytes().first().is_some_and(u8::is_ascii_digit) {
            continue;
        }
        if folder.metadata().is_ok_and(|m| m.uid() == me)
            && let Some(process) = look(&folder.path())
        {
            units.entry(process.unit.clone()).or_default().push(process);
        }
    }
    let of_app = units.into_iter().flat_map(|(unit, mut all)| {
        all.sort_by_key(|p| p.started);
        // Desktops give each app that they start a unit. What was first in it is the app, and all the others belong to it.
        let mine = |p: &Process| matches!(signs.fit(p), Fits::Yes | Fits::ByName);
        let whole = named(&unit, &signs.ids) || (unit.starts_with("app-") && all.first().is_some_and(mine));
        all.into_iter().map(move |p| (if whole { Fits::Yes } else { signs.fit(&p) }, p)).filter(|p| p.0 != Fits::No).collect::<Vec<_>>()
    });
    let up: f64 = world.read("proc/uptime").split(' ').next()?.parse().ok()?;
    let mut sum = Running::default();
    for (fits, p) in of_app {
        if fits == Fits::Unknown {
            sum.unknown += 1;
            continue;
        }
        sum.by_name |= fits == Fits::ByName;
        sum.processes += 1;
        if !pulse.beat() {
            return None;
        }
        sum.memory = sum.memory.saturating_add(memory(&p.folder));
        sum.processor = sum.processor.saturating_add(Duration::from_millis(p.ticks.saturating_mul(1000 / TICKS)));
        sum.age = sum.age.max(Duration::try_from_secs_f64(up - p.started as f64 / TICKS as f64).unwrap_or_default());
    }
    Some(sum)
}

impl Signs {
    fn fit(&self, p: &Process) -> Fits {
        let says = p.args.first().map(String::as_str).unwrap_or_default();
        match &p.program {
            Ok(program) if self.runs(program, &p.args) => Fits::Yes,
            Ok(_) => Fits::No,
            Err(_) if self.runs(Path::new(says), &p.args) || self.called(&p.called) => Fits::ByName,
            // One that ends at this moment has no program either.
            Err(ErrorKind::PermissionDenied) if says.is_empty() => Fits::Unknown,
            // It hides its file, but it is called differently. Every session has some of these.
            Err(_) => Fits::No,
        }
    }

    /// The kernel keeps the first 15 bytes of a name.
    fn called(&self, name: &str) -> bool {
        let short = |n: &str| String::from_utf8_lossy(&n.as_bytes()[..n.len().min(15)]).into_owned();
        let is = |n: &String| !HOSTS.contains(&n.as_str()) && [short(n), short(&format!(".{n}-wrapped"))].iter().any(|n| n == name);
        self.name.as_ref().is_some_and(is)
    }

    fn runs(&self, program: &Path, args: &[String]) -> bool {
        let name = program.file_name().unwrap_or_default().to_string_lossy();
        let own = |path: &Path| self.programs.iter().any(|q| q == path) || self.packages.iter().any(|q| path.starts_with(q));
        // "python3.13"
        let host = HOSTS.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')) || HOSTS.contains(&&*name);
        // Nix hides the real program as ".app-wrapped" beside a small one that starts it.
        let bare = name.strip_prefix('.').and_then(|n| n.strip_suffix("-wrapped")).unwrap_or(&name);
        (!host && (own(program) || self.name.as_deref() == Some(bare)))
            || (host && args.iter().skip(1).find(|a| !a.starts_with('-')).is_some_and(|a| own(Path::new(a))))
    }
}

fn look(folder: &Path) -> Option<Process> {
    let stat = read(&folder.join("stat"));
    // The name comes in brackets and may have any signs in it, brackets too.
    let (before, after) = stat.rsplit_once(") ")?;
    let after: Vec<&str> = after.split_whitespace().collect();
    if after.first() == Some(&"Z") {
        return None; // It has ended.
    }
    let number = |at: usize| after.get(at).and_then(|n| n.parse::<u64>().ok());
    Some(Process {
        unit: read(&folder.join("cgroup")).lines().find_map(|l| l.strip_prefix("0::")).map(unit).unwrap_or_default(),
        program: fs::read_link(folder.join("exe")).map(program).map_err(|e| e.kind()),
        called: before.split_once('(').map(|b| b.1.to_string()).unwrap_or_default(),
        args: read(&folder.join("cmdline")).split('\0').take(20).map(String::from).collect(),
        ticks: number(11)?.saturating_add(number(12)?),
        started: number(19)?,
        folder: folder.into(),
    })
}

/// After an update the file that runs is gone, and the kernel adds a word to its name.
fn program(path: PathBuf) -> PathBuf {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    match path.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
        Some(before) => std::ffi::OsString::from_vec(before.to_vec()).into(),
        None => path,
    }
}

/// "…/app.slice/app-gnome-firefox-123.scope/sub" is in "app-gnome-firefox-123.scope". Without a unit of an app, the whole path.
fn unit(path: &str) -> String {
    let app = |part: &&str| part.starts_with("app-") && (part.ends_with(".scope") || part.ends_with(".service"));
    path.split('/').rfind(app).unwrap_or(path).into()
}

/// Whether a unit is for an app with one of these ids. As systemd wants it: app[-<desktop>]-<id>-<number>.scope or
/// app[-<desktop>]-<id>[@<number>].service, where a dash in the id is \x2d.
fn named(unit: &str, ids: &[String]) -> bool {
    let id = match unit.strip_suffix(".scope") {
        Some(rest) => rest.rsplit_once('-').map(|r| r.0),
        None => unit.strip_suffix(".service").map(|rest| rest.split_once('@').map_or(rest, |r| r.0)),
    };
    let Some(id) = id.filter(|id| id.starts_with("app-")).and_then(|id| id.rsplit('-').next()) else { return false };
    let id = unescaped(id);
    ids.contains(&id)
}

fn unescaped(text: &str) -> String {
    let mut out = vec![];
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code =
            rest.strip_prefix(b"\\x").and_then(|r| r.get(..2)).and_then(|r| u8::from_str_radix(std::str::from_utf8(r).ok()?, 16).ok());
        out.push(code.unwrap_or(*first));
        rest = if code.is_some() { &rest[4..] } else { after };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn memory(process: &Path) -> u64 {
    let of = |file: &str, key: &str| {
        let text = read(&process.join(file));
        text.lines().find_map(|l| l.strip_prefix(key)?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok())
    };
    // Some programs keep the exact numbers to themselves. What is only theirs everybody may see.
    of("smaps_rollup", "Pss:").or_else(|| of("status", "RssAnon:")).unwrap_or_default().saturating_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    struct Fake<'a>(&'a Folder);
    impl Fake<'_> {
        /// `unit` is where it runs, `args` start with the program.
        fn process(&self, pid: u32, unit: &str, program: &str, args: &[&str], started: u64) {
            let file = |name: &str, text: &str| self.0.file(&format!("proc/{pid}/{name}"), text);
            file("stat", &format!("{pid} (a) b (c) S 1 1 1 0 -1 4194304 1 2 3 4 150 50 7 7 20 0 1 0 {started} 5 6\n"));
            file("cgroup", &format!("0::/user.slice/app.slice/{unit}\n"));
            file("cmdline", &(args.join("\0") + "\0"));
            file("smaps_rollup", "Rss:  900 kB\nPss:                 100 kB\nPss_Dirty:  1 kB\n");
            std::os::unix::fs::symlink(program, self.0.path(&format!("proc/{pid}/exe"))).unwrap();
        }
    }

    fn found(t: &Folder, signs: &Signs) -> usize {
        running(&t.world(), signs, &Pulse::default()).unwrap().processes
    }

    #[test]
    fn which_are_the_app() {
        let t = Folder::new("processes");
        t.file("proc/self/stat", "");
        t.file("proc/uptime", "100.50 7.0\n");
        let fake = Fake(&t);
        let web = Signs {
            ids: vec!["org.example.web-app".into()],
            programs: vec!["/usr/bin/web".into()],
            packages: vec!["/nix/store/aaa-web-1".into()],
            name: Some("web".into()),
        };
        assert_eq!(found(&t, &web), 0);
        // A unit with its name: all of it. One of another app: only its own process, even though that app started it.
        fake.process(11, r"app-gnome-org.example.web\x2dapp-11.scope", "/bin/x", &["x"], 3000);
        fake.process(12, r"app-gnome-org.example.web\x2dapp-11.scope/sub", "/bin/y", &["y"], 4000);
        fake.process(13, "app-gnome-term-13.scope", "/usr/bin/term", &["term"], 100);
        assert_eq!(found(&t, &web), 2);
        fake.process(14, "app-gnome-term-13.scope", "/nix/store/bbb-web-unwrapped-1/lib/.web-wrapped", &["web"], 5000);
        assert_eq!(found(&t, &web), 3);
        // A unit without a name whose first process is the app.
        fake.process(15, "app-desk-900-1.scope", "/usr/bin/web (deleted)", &["web"], 5000);
        fake.process(16, "app-desk-900-1.scope", "/usr/bin/helper", &["helper"], 6000);
        assert_eq!(found(&t, &web), 5);
        // A program that runs the code of the app, and one that only looks at a file of it.
        fake.process(
            17,
            "session.slice",
            "/nix/store/ccc-electron-9/bin/electron",
            &["electron", "--flag", "/nix/store/aaa-web-1/app.asar"],
            6000,
        );
        fake.process(18, "session.slice", "/usr/bin/editor", &["editor", "/nix/store/aaa-web-1/app.asar"], 6000);
        fake.process(19, "session.slice", "/usr/bin/python3.13", &["python3", "/usr/bin/other", "/usr/bin/web"], 6000);
        let all = running(&t.world(), &web, &Pulse::default()).unwrap();
        let (processor, age) = (Duration::from_secs(12), Duration::from_millis(70_500));
        let want = Running { processes: 6, memory: 6 * 102_400, processor, age, by_name: false, unknown: 0 };
        assert_eq!(all, want);
        // One that has ended and one that ends right now.
        t.file("proc/11/stat", "11 (x) Z 1 1 1 0 -1 0 0 0 0 0 1 1 0 0 20 0 1 0 1 0 0");
        t.file("proc/12/stat", "12 (x");
        assert_eq!(found(&t, &web), 4);
    }

    #[test]
    fn what_a_hidden_process_says_about_itself() {
        let signs = Signs {
            programs: vec!["/opt/keys/password-keeper".into()],
            packages: vec!["/nix/store/aaa-keys-1".into()],
            name: Some("password-keeper".into()),
            ..Signs::default()
        };
        let fit = |error: ErrorKind, called: &str, args: &[&str]| {
            let args = args.iter().map(|a| a.to_string()).collect();
            let (program, called) = (Err(error), called.to_string());
            signs.fit(&Process { folder: PathBuf::new(), unit: String::new(), program, called, args, ticks: 0, started: 0 })
        };
        let hides = ErrorKind::PermissionDenied;
        for (called, args) in [
            ("password-keepe", &["/opt/keys/password-keeper"][..]),
            ("x", &["password-keeper", "--quiet"]),
            ("password-keeper", &["something else"]),
            (".password-keepe", &[""]),
            ("electron", &["/nix/store/bbb-electron-9/bin/electron", "--flag", "/nix/store/aaa-keys-1/app.asar"]),
        ] {
            assert_eq!(fit(hides, called, args), Fits::ByName, "{called} {args:?}");
        }
        assert_eq!(fit(hides, "ssh-agent", &["ssh-agent"]), Fits::No);
        assert_eq!(fit(hides, "electron", &["electron", "/nix/store/ccc-chat-1/app.asar"]), Fits::No);
        assert_eq!(fit(hides, "", &[""]), Fits::Unknown);
        assert_eq!(fit(ErrorKind::NotFound, "", &[""]), Fits::No, "it ends");
    }

    #[test]
    fn units_have_names() {
        let ids = ["a-b".to_string(), "org.x.Y".into()];
        for (unit, is) in [
            (r"app-a\x2db-1.scope", true),
            (r"app-desk-a\x2db-1.scope", true),
            ("app-a-b-1.scope", false),
            (&format!("app-org.x.Y{}autostart.service", '@'), true),
            ("app-desk-org.x.Y.service", true),
            ("app-org.x.Yes-1.scope", false),
            ("org.x.Y-1.scope", false),
            ("app-1.scope", false),
            (r"app-a\x2-1.scope", false),
            (r"app-\xff\xf-1.scope", false),
            ("", false),
        ] {
            assert_eq!(named(unit, &ids), is, "{unit}");
        }
    }
}
