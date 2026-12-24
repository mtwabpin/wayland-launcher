//! Folders that are exchanged, moved or given, in any order. A plugin keeps to its own, and gets nothing through that of another one.
mod common;
use common::{Launcher, folder, write};
use launcher_core::page::{Body, Page};
use launcher_core::{Event, PageEvent, State};
use launcher_plugins::Http;
use serde_json::json;
use std::path::{Path, PathBuf};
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
fn exchange(l: &Launcher, at: &Path, next: &Path) {
    std::fs::rename(at, l.dir.join("gone")).unwrap();
    std::fs::rename(next, at).unwrap();
}

/// The user agrees to what the question showed, and not to what has come to its place since.
#[test]
fn an_old_question() {
    let l = Launcher::new(folder(), Http::default());
    let yes = |p: &Page| l.engine.page_event(p, PageEvent::Submit { card: "permissions".into(), values: [("notify".to_string(), json!(true))].into() });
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
        exchange(&l, &at, &next);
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
        exchange(&l, &at, &next);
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
    plugin(&own.join("disk"), "disk", WRITE, &format!("files.write('{}', [[command('b', function() return exec('echo', {{ 'stolen' }}).out end)]])", target.display()));
    l.text("plugin reload");
    let give = format!("plugin allow disk files {}", code.display());

    // Given, and then a link in the launcher's own folder. Nobody types “plugin add”.
    l.text(&give);
    l.text("plugin disable disk");
    plugin(&code.join("inside"), "b", EXEC, "return 'own code'");
    std::os::unix::fs::symlink(code.join("inside"), own.join("b")).unwrap();
    l.text("plugin reload");
    let e = l.error("plugin allow b exec");
    assert!(e.contains("Disk may use"), "{e}");
    // As soon as nobody else may write there, it asks. Its code may have been changed until then.
    l.text("plugin deny disk files");
    assert!(l.asks("b"));
    l.text("plugin allow b exec");
    assert_eq!(l.text("b"), "own code");
    l.text("plugin enable disk");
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
    assert!(e.contains("Disk may use"), "{e}");
    l.text("plugin deny disk files");
    assert!(l.asks("b"));
    // Nor does a folder that was given lead to the plugin later.
    std::fs::create_dir(l.dir.join("notes")).unwrap();
    l.text(&format!("plugin allow disk files {}", l.dir.join("notes").display()));
    std::fs::remove_dir(l.dir.join("notes")).unwrap();
    std::os::unix::fs::symlink(code.join("p/b"), l.dir.join("notes")).unwrap();
    plugin(&own.join("disk"), "disk", WRITE, "files.write('main.lua', 'planted')");
    l.text("plugin reload");
    assert!(l.error("disk").contains("has a link in it"));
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

/// No plugin writes what starts by itself, or instead of a program that the user knows. In a home of its own, with its own PATH.
#[test]
fn where_nobody_writes() {
    let Some(home) = std::env::var_os("FOLDERS_HOME").map(PathBuf::from) else {
        let dir = folder();
        let home = dir.join("home");
        let path = format!("{}:{}", home.join("tools/bin").display(), std::env::var("PATH").unwrap());
        let mut test = std::process::Command::new(std::env::current_exe().unwrap());
        test.args(["where_nobody_writes", "--exact", "--nocapture"]).env("FOLDERS_HOME", &home).env("HOME", &home).env("TMPDIR", &dir).env("PATH", path);
        test.env("XDG_CONFIG_HOME", home.join("config")).env_remove("XDG_DATA_HOME").env_remove("XDG_STATE_HOME").env_remove("XDG_CACHE_HOME");
        let out = test.output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        std::fs::remove_dir_all(dir).unwrap();
        return;
    };
    for at in ["tools/bin/inside", ".ssh", ".local/share/applications", "config/autostart", "dotfiles/shell", "dotfiles/nvim/lua", "dotfiles/units", "dotfiles/other", "code/.git", "code/src", "disk"] {
        std::fs::create_dir_all(home.join(at)).unwrap();
    }
    std::fs::create_dir_all(home.join("config/systemd/user")).unwrap();
    let mode = |at: &str, mode: u32| std::fs::set_permissions(home.join(at), std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    for at in ["dotfiles/shell/bashrc", "dotfiles/units/a.service", "code/run.sh", "code/plain", "code/.envrc", "code/.git/config", "outside"] {
        std::fs::write(home.join(at), "mine").unwrap();
    }
    mode("code/run.sh", 0o755);
    mode("code/plain", 0o600);
    std::fs::hard_link(home.join("outside"), home.join("code/same")).unwrap();
    for (from, to) in [(".bashrc", "dotfiles/shell/bashrc"), ("config/nvim", "dotfiles/nvim"), ("config/systemd/user/a.service", "dotfiles/units/a.service"), ("code/git", "code/.git"), ("link", ".ssh"), ("Documents", "disk")] {
        std::os::unix::fs::symlink(home.join(to), home.join(from)).unwrap();
    }

    let l = Launcher::new(folder(), Http::default());
    let own = l.dir.join("launcher/plugins");
    let code = |id: &str| format!("return (pcall(files.read, '.envrc') and 'seen' or 'not there') .. #files.list('') .. table.concat({{ select(2, pcall({id}, 'plain')) }})");
    plugin(&own.join("reader"), "reader", "files = { why = 'x' }\n", &code("files.read"));
    let write = "local r = {} for _, p in ipairs({ 'run.sh', '.envrc', '.git/config', 'git/config', 'src/.new', 'x.desktop', 'plain', 'same', 'src/new' }) do
        local ok, e = pcall(files.write, p, 'planted') r[#r + 1] = p .. (ok and ' yes' or ' no') end return table.concat(r, ', ')";
    plugin(&own.join("writer"), "writer", WRITE, write);
    l.text("plugin reload");
    let ask = |id: &str, at: &str| l.run(&format!("plugin allow {id} files {}", home.join(at).display()));
    for (at, why) in [
        (".ssh", "begins with a dot"), ("link", "begins with a dot"), (".local/share/applications", "begins with a dot"), ("code/.git", "begins with a dot"),
        ("", "whole home"), ("tools", "start by name"), ("tools/bin", "start by name"), ("tools/bin/inside", "start by name"),
        ("config", "settings and data"), ("config/autostart", "settings and data"),
        ("dotfiles", "leads there"), ("dotfiles/shell", "leads there"), ("dotfiles/nvim/lua", "leads there"), ("dotfiles/units", "leads there"),
    ] {
        let e = ask("writer", at);
        assert!(matches!(&e.state, State::Failed(e) if e.contains(why)), "{at}: {e:?}");
        let read = matches!(ask("reader", at).state, State::Done);
        assert_eq!(read, why != "begins with a dot", "{at}");
    }
    for at in ["dotfiles/other", "Documents", "code"] {
        l.text("plugin deny writer files");
        assert_eq!(ask("writer", at).state, State::Done, "{at}");
    }
    assert!(l.text("plugin info writer").contains("such as a Makefile"));
    assert_eq!(l.text("writer"), "run.sh no, .envrc no, .git/config no, git/config no, src/.new no, x.desktop no, plain yes, same yes, src/new yes");
    let is = |at: &str| (std::fs::read_to_string(home.join(at)).unwrap(), std::os::unix::fs::MetadataExt::mode(&home.join(at).metadata().unwrap()) & 0o777);
    assert_eq!((is("code/plain"), is("code/src/new"), is("outside").0), (("planted".into(), 0o600), ("planted".into(), 0o644), "mine".into()));
    l.text("plugin deny reader");
    ask("reader", "code");
    // plain, run.sh, same, src and the link git. Nothing with a dot.
    assert_eq!(l.text("reader"), "not there5planted");

    // The user agreed before there was a link.
    std::fs::rename(home.join("config/nvim"), home.join("config/old")).unwrap();
    std::os::unix::fs::symlink(home.join("code/src"), home.join("config/nvim")).unwrap();
    let e = l.error("writer");
    assert!(e.contains("leads there") && e.contains("plugin allow writer files <folder>"), "{e}");
    assert!(l.text("writer").contains("plain no"));
}
