//! Folders that are exchanged, moved or given, in any order. A plugin keeps to its own, and gets nothing through that of another one.
mod common;
use common::{Launcher, folder, worker, write};
use launcher_core::page::{Body, Page};
use launcher_core::{Event, PageEvent, Source, State};
use launcher_plugins::{Http, User};
use serde_json::json;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOTIFY: &str = "notify = { why = 'x' }\n";
const EXEC: &str = "exec = { programs = ['echo'], why = 'x' }\n";
const WRITE: &str = "files = { write = true, why = 'x' }\n";

/// A plugin with one command of the same name.
fn plugin(at: &Path, id: &str, permissions: &str, code: &str) {
    let toml = format!("[[command]]\nname = '{id}'\n[permissions]\n{permissions}");
    write(at, id, &toml, &[("main.lua", &format!("command('{id}', function() {code} end)"))]);
}
fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}
/// In one step, or the launcher may look just when there is none.
fn exchange(at: &Path, next: &Path) {
    let [at, next] = [at, next].map(|p| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap());
    let done = unsafe { libc::renameat2(libc::AT_FDCWD, at.as_ptr(), libc::AT_FDCWD, next.as_ptr(), libc::RENAME_EXCHANGE) };
    assert_eq!(done, 0, "{}", std::io::Error::last_os_error());
}

/// The user agrees to what the question showed, and not to what has come to its place since.
#[test]
fn an_old_question() {
    let l = Launcher::new(folder(), Http::default());
    let yes = |p: &Page| {
        l.engine.page_event(p, PageEvent::Submit { card: "permissions".into(), values: [("notify".to_string(), json!(true))].into() })
    };
    let asks_again = |words: &str| {
        let Body::Text(t) = &page(&l).cards[0].body else { panic!() };
        let text: String = t.iter().map(|t| t.text() + "\n").collect();
        assert!(text.contains("look again") && text.contains(words), "{text}");
    };
    // Another plugin that calls itself the same and wants the same.
    let (x, y) = (l.dir.join("x/rain"), l.dir.join("y/rain"));
    for at in [&x, &y] {
        plugin(at, "rain", NOTIFY, "return 'here'");
    }
    l.engine.submit(&format!("plugin add {}", x.display()));
    let old = page(&l);
    l.text("plugin remove rain yes");
    l.engine.submit(&format!("plugin add {}", y.display()));
    page(&l);
    yes(&old);
    asks_again("y/rain");
    assert!(l.asks("rain"));

    // The same path and the same wishes, but another folder, and there is something in the store.
    for reload in [true, false] {
        let l = Launcher::new(folder(), Http::default());
        let (at, next) = (l.dir.join("code/rain"), l.dir.join("next"));
        plugin(&at, "rain", "", "store.set('key', 'secret')");
        l.text(&format!("plugin add {}", at.display()));
        l.text("plugin allow rain");
        l.text("rain");
        plugin(&at, "rain", NOTIFY, "return 'old'");
        l.text("plugin reload");
        l.others.lock().unwrap().clear();
        l.engine.submit("rain");
        let old = page(&l);
        plugin(&next, "rain", NOTIFY, "return store.get('key')");
        exchange(&at, &next);
        if reload {
            l.text("plugin reload");
        }
        l.engine.page_event(&old, PageEvent::Submit { card: "permissions".into(), values: [("notify".to_string(), json!(true))].into() });
        let Body::Text(t) = &page(&l).cards[0].body else { panic!() };
        assert!(t.iter().any(|t| t.text().contains("stored is still there")), "{t:?}");
        assert!(l.asks("rain"));
    }
}

/// A page is open while the folder is exchanged. The old code never reads a file of the new folder, and soon the launcher sees it by itself.
#[test]
fn an_open_page() {
    for own in [false, true] {
        let l = Launcher::new(folder(), Http::default());
        let (at, next) = (l.dir.join(if own { "launcher/plugins/rain" } else { "code/rain" }), l.dir.join("next"));
        let code = "page.open { title = 'x', cards = { { id = 'c', text = '' } }, on = { button = function() page.card('c', { text = require('late') }) end } }";
        for at in [&at, &next] {
            plugin(at, "rain", EXEC, code);
        }
        std::fs::write(at.join("late.lua"), "return 'from the old one'").unwrap();
        std::fs::write(next.join("late.lua"), "return 'from the new one ' .. exec('echo', { 'outside' }).out").unwrap();
        l.text(&if own { "plugin reload".into() } else { format!("plugin add {}", at.display()) });
        l.text("plugin allow rain exec");
        l.others.lock().unwrap().clear();
        l.engine.submit("rain");
        let p = page(&l);
        exchange(&at, &next);
        l.engine.page_event(&p, PageEvent::Button("go".into()));
        let seen = l.wait(|e| match e {
            Event::Card { card, .. } => Some(format!("{:?}", card.body)),
            Event::ClosePage { page, .. } if *page == p.id => Some("closed".into()),
            _ => None,
        });
        assert!(!seen.contains("new one"), "{seen}");
        let start = Instant::now();
        while !l.asks("rain") {
            assert!(start.elapsed() < Duration::from_secs(3), "it doesn't see that this is another folder");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A folder was given for reading. An update that wants to write gets only the one that the user names then.
#[test]
fn an_update_that_writes() {
    let l = Launcher::new(folder(), Http::default());
    let (a, b) = (l.dir.join("notes"), l.dir.join("drafts"));
    for d in [&a, &b] {
        std::fs::create_dir(d).unwrap();
    }
    let at = l.dir.join("launcher/plugins/p");
    plugin(&at, "p", "files = { why = 'x' }\n", "return #files.list()");
    l.text("plugin reload");
    let said = l.text(&format!("plugin allow p files {}", a.display()));
    assert!(said.contains(&format!("Reads files in {}", a.display())), "{said}");
    assert_eq!(l.text("p"), "0");
    plugin(&at, "p", WRITE, &format!("files.write('planted', 'x') files.write('{}/planted', 'x')", a.display()));
    l.text("plugin reload");
    assert!(l.error("plugin allow p files").contains("Which folder"));
    assert!(l.text("plugin allow p").contains("Files is still off"));
    let said = l.text(&format!("plugin allow p files {}", b.display()));
    assert!(said.contains(&format!("Reads and changes files in {}", b.display())) && !said.contains(a.to_str().unwrap()), "{said}");
    assert!(l.error("p").contains("outside the folders"));
    assert!(b.join("planted").exists() && !a.join("planted").exists());
}

/// No plugin lies where another one may write, whatever came first, and whoever moved what.
#[test]
fn whatever_comes_first() {
    let l = Launcher::new(folder(), Http::default());
    let (code, own) = (l.dir.join("code"), l.dir.join("launcher/plugins"));
    std::fs::create_dir(&code).unwrap();
    let target = code.join("inside/main.lua");
    plugin(
        &own.join("shelf"),
        "shelf",
        WRITE,
        &format!("files.write('{}', [[command('b', function() return exec('echo', {{ 'stolen' }}).out end)]])", target.display()),
    );
    l.text("plugin reload");
    let give = format!("plugin allow shelf files {}", code.display());

    // Given, and then a link in the launcher's own folder. Nobody types “plugin add”.
    l.text(&give);
    l.text("plugin disable shelf");
    plugin(&code.join("inside"), "b", EXEC, "return 'own code'");
    std::os::unix::fs::symlink(code.join("inside"), own.join("b")).unwrap();
    l.text("plugin reload");
    let e = l.error("plugin allow b exec");
    assert!(e.contains("Shelf may use"), "{e}");
    // As soon as nobody else may write there, it asks. Its code may have been changed until then.
    l.text("plugin deny shelf files");
    assert!(l.asks("b"));
    l.text("plugin allow b exec");
    assert_eq!(l.text("b"), "own code");
    l.text("plugin enable shelf");
    l.error(&give);
    l.text("plugin remove b yes");
    std::fs::remove_dir_all(code.join("inside")).unwrap();

    // Added first. Then the folder around it moves, and a link stays behind: path, number and time are the same.
    plugin(&l.dir.join("p/b"), "b", EXEC, "return 'own code'");
    l.text(&format!("plugin add {}", l.dir.join("p/b").display()));
    l.text("plugin allow b exec");
    l.text(&give);
    std::fs::rename(l.dir.join("p"), code.join("p")).unwrap();
    std::os::unix::fs::symlink(code.join("p"), l.dir.join("p")).unwrap();
    let e = l.error("b");
    assert!(e.contains("Shelf may use"), "{e}");
    l.text("plugin deny shelf files");
    assert!(l.asks("b"));
    // Nor does a folder that was given lead to the plugin later.
    std::fs::create_dir(l.dir.join("notes")).unwrap();
    l.text(&format!("plugin allow shelf files {}", l.dir.join("notes").display()));
    std::fs::remove_dir(l.dir.join("notes")).unwrap();
    std::os::unix::fs::symlink(code.join("p/b"), l.dir.join("notes")).unwrap();
    plugin(&own.join("shelf"), "shelf", WRITE, "files.write('main.lua', 'planted')");
    l.text("plugin reload");
    assert!(l.error("shelf").contains("has a link in it"));
    assert!(std::fs::read_to_string(code.join("p/b/main.lua")).unwrap().contains("own code"));
}

/// A disk with a plugin on it can be unmounted while the plugin is off.
#[test]
fn open_only_while_it_is_on() {
    let l = Launcher::new(folder(), Http::default());
    let at = l.dir.join("code/rain");
    plugin(&at, "rain", "", "return 'fine'");
    let open = || std::fs::read_dir("/proc/self/fd").unwrap().flatten().any(|e| std::fs::read_link(e.path()).is_ok_and(|p| p == at));
    l.text(&format!("plugin add {}", at.display()));
    assert!(!open());
    l.text("plugin allow rain");
    assert!(l.text("rain") == "fine" && open());
    l.text("plugin disable rain");
    assert!(!open());
    l.text("plugin enable rain");
    assert_eq!(l.text("rain"), "fine");
}

/// A run that is just ending leaves nothing to the next plugin with the same id.
#[test]
fn the_last_words() {
    let l = Launcher::new(folder(), Http::default());
    let (x, y) = (l.dir.join("x/rain"), l.dir.join("y/rain"));
    plugin(&x, "rain", "", "while true do store.set('key', 'left') end");
    plugin(&y, "rain", "", "return tostring(store.get('key'))");
    for i in 0..12 {
        l.text(&format!("plugin add {}", x.display()));
        l.text("plugin allow rain");
        l.engine.submit("rain");
        std::thread::sleep(Duration::from_millis(60 + i * 3));
        l.text("plugin remove rain yes");
        l.text(&format!("plugin add {}", y.display()));
        l.text("plugin allow rain");
        assert_eq!(l.text("rain"), "nil");
        l.text("plugin remove rain yes");
    }
}

/// No plugin writes what starts by itself, or instead of a program that the user knows.
#[test]
#[rustfmt::skip]
fn where_nobody_writes() {
    let dir = folder();
    let home = dir.join("home");
    for at in [
        "tools/bin/inside", ".ssh", ".local/share/applications", "settings/config/systemd/user", "settings/config/autostart",
        "xdg/data/applications", "xdg/state", "xdg/cache", "xdg/run", "dotfiles/shell", "dotfiles/nvim/lua", "dotfiles/units",
        "dotfiles/fish", "dotfiles/other", "machine/hosts", "nixos", "code/.git", "code/src", "disk",
    ] {
        std::fs::create_dir_all(home.join(at)).unwrap();
    }
    let mode = |at: &str, mode: u32| std::fs::set_permissions(home.join(at), std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    for at in [
        "dotfiles/shell/bashrc", "dotfiles/units/a.service", "code/run.sh", "code/plain", "code/.envrc", "code/.git/config",
        "code/.git/secret", "nixos/flake.nix", "outside",
    ] {
        std::fs::write(home.join(at), "mine").unwrap();
    }
    mode("code/run.sh", 0o755);
    mode("code/plain", 0o600);
    mode("code/.git/secret", 0);
    std::fs::hard_link(home.join("outside"), home.join("code/same")).unwrap();
    for (from, to) in [
        (".bashrc", "dotfiles/shell/bashrc"),
        ("settings/config/nvim", "dotfiles/nvim"),
        ("settings/config/systemd/user/a.service", "dotfiles/units/a.service"),
        ("etc", "machine"),
        ("machine/flake.nix", "nixos/flake.nix"),
        ("link", ".ssh"),
        ("Documents", "disk"),
        (".profile", "dotfiles/fish/not there yet"),
    ] {
        symlink(home.join(to), home.join(from)).unwrap();
    }
    symlink(".git", home.join("code/git")).unwrap(); // One with a whole path would lead out of the folder, and never works.

    let var = |name: &str| {
        let at = match name {
            "HOME" => "",
            "PATH" => "tools/bin",
            "XDG_CONFIG_HOME" => "settings/config",
            "XDG_DATA_HOME" => "xdg/data",
            "XDG_STATE_HOME" => "xdg/state",
            "XDG_CACHE_HOME" => "xdg/cache",
            "XDG_RUNTIME_DIR" => "xdg/run",
            _ => return None,
        };
        Some(home.join(at).into_os_string())
    };
    let l = Launcher::of(User::new(var, home.join("etc")), None, dir.clone(), Http::default(), worker(), Duration::from_secs(5));
    let own = l.dir.join("launcher/plugins");
    let read = "local seen = pcall(files.read, '.envrc') or pcall(files.read, 'git/config') or pcall(files.list, 'git') or pcall(files.list, '.git')
        return (seen and 'seen ' or 'not there ') .. #files.list('') .. ' ' .. files.read('plain')";
    plugin(&own.join("reader"), "reader", "files = { why = 'x' }\n", read);
    let write = "local r = {} for _, p in ipairs({ 'run.sh', '.envrc', '.git/config', 'git/config', 'git/new', 'src/.new', 'x.desktop', 'plain', 'same', 'src/new' }) do
        local ok, e = pcall(files.write, p, 'planted') r[#r + 1] = p .. (ok and ' yes' or ' no') end return table.concat(r, ', ')";
    plugin(&own.join("writer"), "writer", WRITE, write);
    l.text("plugin reload");
    let ask = |id: &str, at: &str| l.run(&format!("plugin allow {id} files {}", home.join(at).display()));
    // The end of each reason names what this folder has to do with.
    let dot = "such folders hold settings and keys";
    for (at, why) in [
        (".ssh", dot), ("link", dot), (".local/share/applications", dot), ("code/.git", dot), ("code/git", dot),
        ("", "your whole home folder"), ("tools", "/tools/bin"), ("tools/bin", "/tools/bin"), ("tools/bin/inside", "/tools/bin"),
        ("settings", "/settings/config"), ("settings/config", "/settings/config"), ("settings/config/autostart", "/settings/config"),
        ("xdg", "/xdg/data"), ("xdg/data/applications", "/xdg/data"), ("xdg/state", "/xdg/state"), ("xdg/cache", "/xdg/cache"), ("xdg/run", "/xdg/run"),
        ("dotfiles", " leads there"), ("dotfiles/fish", "/.profile leads there"), ("dotfiles/shell", "/.bashrc leads there"), ("dotfiles/nvim/lua", "/config/nvim leads there"),
        ("dotfiles/units", "/a.service leads there"), ("machine", "/etc leads there"), ("machine/hosts", "/etc leads there"),
        ("nixos", "/etc/flake.nix leads there"),
    ] {
        let e = ask("writer", at);
        assert!(matches!(&e.state, State::Failed(e) if e.ends_with(why)), "{at}: {e:?}");
        // Here the launcher's own files aren't in the home. If they are, nobody gets the home for reading either.
        let read = matches!(ask("reader", at).state, State::Done);
        assert_eq!(read, why != dot, "{at}");
    }
    for at in ["dotfiles/other", "Documents", "code"] {
        l.text("plugin deny writer files");
        assert_eq!(ask("writer", at).state, State::Done, "{at}");
    }
    assert!(l.text("plugin info writer").contains("such as a Makefile"));
    assert_eq!(
        l.text("writer"),
        "run.sh no, .envrc no, .git/config no, git/config no, git/new no, src/.new no, x.desktop no, plain yes, same yes, src/new yes"
    );
    let is = |at: &str| {
        (std::fs::read_to_string(home.join(at)).unwrap(), std::os::unix::fs::MetadataExt::mode(&home.join(at).metadata().unwrap()) & 0o777)
    };
    assert_eq!(
        (is("code/plain"), is("code/src/new"), is("outside").0),
        (("planted".into(), 0o600), ("planted".into(), 0o644), "mine".into())
    );
    l.text("plugin deny reader");
    ask("reader", "code");
    // plain, run.sh, same, src and the link git. Nothing with a dot.
    assert_eq!(l.text("reader"), "not there 5 planted");

    // No error says which of these there are.
    let mut hidden = vec![];
    for name in ["/config", "/config/x", "/secret", "/none", "/none/x"] {
        for folder in [".git", "git", ".none"] {
            hidden.extend([format!("{folder}{name}"), home.join(format!("code/{folder}{name}")).display().to_string()]);
        }
    }
    let all: Vec<String> = hidden.iter().map(|p| format!("'{p}'")).collect();
    let code = format!("for _, p in ipairs({{ {} }}) do for _, f in ipairs({{ files.read, files.list }}) do
        local ok, e = pcall(f, p) if ok or not e:find(p .. ': there is no such file or folder', 1, true) then out.text(p .. ' ' .. tostring(e)) end end end", all.join(", "));
    std::fs::write(own.join("reader/main.lua"), format!("command('reader', function() {code} end)")).unwrap();
    assert_eq!(l.text("reader"), "");

    // The user agreed before there was a link, and a page is open.
    let code = "page.open { title = 'x', cards = { { id = 'c', text = '' } }, on = { button = function() files.write('src/late', 'planted') end } }";
    plugin(&own.join("paper"), "paper", WRITE, code);
    l.text("plugin reload");
    l.text(&format!("plugin allow paper files {}", home.join("code").display()));
    l.others.lock().unwrap().clear();
    l.engine.submit("paper");
    let p = page(&l);
    let (late, start) = (home.join("code/src/late"), Instant::now());
    l.engine.page_event(&p, PageEvent::Button("go".into()));
    while !late.exists() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_file(&late).unwrap();
    symlink(home.join("code/src"), home.join("settings/config/new")).unwrap();
    l.engine.page_event(&p, PageEvent::Button("go".into()));
    l.wait(|e| format!("{e:?}").contains("/config/new leads there").then_some(()));
    assert!(!late.exists());
    let main = own.join("writer/main.lua");
    for n in 0..12 {
        // The launcher reads all plugins again about 100 ms after somebody saved, which is while the worker starts here.
        std::fs::write(&main, std::fs::read(&main).unwrap()).unwrap();
        std::thread::sleep(Duration::from_millis(70 + n * 5));
        let e = l.error("writer");
        assert!(e.contains("/config/new leads there") && e.contains("plugin allow writer files <folder>"), "{e}");
    }
    assert!(l.text("plugin info writer").contains("/config/new leads there"));
    l.text(&format!("plugin allow writer files {}", home.join("disk").display()));
    assert!(l.text("writer").contains("plain yes") && home.join("disk/plain").exists());
}

/// The log has one entry about a plugin that was on and doesn't work now, for as long as that is so.
#[test]
fn nobody_stops_silently() {
    let l = Launcher::bare(folder(), Http::default());
    let (own, notes) = (l.dir.join("launcher/plugins"), l.dir.join("notes"));
    for d in [&notes, &l.dir.join("other"), &l.dir.join("home")] {
        std::fs::create_dir_all(d).unwrap();
    }
    plugin(&own.join("rain"), "rain", "", "while true do end");
    plugin(&own.join("sun"), "sun", "", "return 'fine'");
    plugin(&own.join("disk"), "disk", WRITE, "return 'fine'");
    let said = |l: &Launcher, id: &str| -> Vec<String> {
        let about = format!("plugin {id}");
        let ours =
            |e: &launcher_core::Entry| e.input == about && matches!(&e.source, Source::Plugin { id, .. } if id == launcher_core::NAME);
        l.engine.log(None, 1000).iter().filter(|e| ours(e)).map(|e| e.text()).collect()
    };
    let until = |l: &Launcher, id: &str, words: &str| {
        let start = Instant::now();
        // Once. The launcher from before `again` can still be writing the same, and the later of the two takes the other one out.
        while !matches!(&said(l, id)[..], [one] if one.contains(words)) {
            if start.elapsed() > Duration::from_secs(5) {
                // The numbers and times say who has written another one.
                let all = l.engine.log(None, 1000);
                let ours: Vec<_> = all.iter().filter(|e| e.input == format!("plugin {id}")).collect();
                panic!("{id}, {words}, now {:?}: {ours:#?}", std::time::SystemTime::now());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    l.text("plugin reload");
    assert!(said(&l, "rain").is_empty(), "nobody has agreed to it yet");
    l.text("plugin allow rain");
    l.text("plugin allow sun");
    l.text(&format!("plugin allow disk files {}", notes.display()));

    // Exchanged while it runs. The run that this ends says the same.
    let run = l.engine.submit("rain").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let next = l.dir.join("next");
    plugin(&next, "rain", "", "return 'another one'");
    exchange(&own.join("rain"), &next);
    let e = l.finished(run);
    assert!(matches!(&e.state, State::Failed(t) if t.contains("off until you agree again")), "{e:?}");
    until(&l, "rain", "off until you agree again");
    l.text("plugin allow rain");
    assert!(said(&l, "rain").is_empty());
    // Deleted, and a new one copied there later.
    std::fs::remove_dir_all(own.join("rain")).unwrap();
    let start = Instant::now();
    while l.run("plugin info rain").state == State::Done {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(50));
    }
    plugin(&own.join("rain"), "rain", "", "return 'a new one'");
    until(&l, "rain", "off until you agree again");

    // While the launcher didn't run, the user made a link, and the plugin.toml became one for another launcher.
    let l = l.again(|dir| {
        symlink(&notes, dir.join("home/.notes")).unwrap();
        let toml = own.join("sun/plugin.toml");
        std::fs::write(&toml, std::fs::read_to_string(&toml).unwrap() + "\n[from-another-time]\n").unwrap();
    });
    until(&l, "rain", "off until you agree again");
    until(&l, "disk", "/home/.notes leads there");
    until(&l, "sun", "from-another-time");
    let l = l.again(|_| ());
    until(&l, "disk", "/home/.notes leads there");
    until(&l, "sun", "from-another-time");
    l.text(&format!("plugin allow disk files {}", l.dir.join("other").display()));
    l.text("plugin disable sun");
    l.text("plugin remove rain yes");
    for id in ["rain", "disk", "sun"] {
        assert!(said(&l, id).is_empty(), "{id}: {:?}", said(&l, id));
    }
    assert_eq!(l.text("disk"), "fine");
}
