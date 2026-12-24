//! Opens files and folders with their default app, and a terminal in a folder.
use crate::desktop::{self, Session, data_dirs};
use crate::env::Env;
use crate::exec::Opens;
use crate::kinds::{FOLDER, Kinds};
use crate::{exec, explain, scope, start, start_app, url};
use std::io::ErrorKind;
use std::path::Path;

/// Opens a file or a folder with the default app for its kind. It is never run itself, whatever it is. `terminal` is the setting, for apps that
/// need one. The error is a sentence for the user.
pub fn open_file(path: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String> {
    open(&Env::current(), path, terminal, token)
}

/// Opens a terminal with the user's shell in a folder.
pub fn open_terminal(folder: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String> {
    shell(&Env::current(), folder, terminal, token)
}

fn open(env: &Env, path: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String> {
    let what = path.metadata().map_err(|e| match e.kind() {
        ErrorKind::NotFound => "it is no longer there".into(),
        _ => format!("it can't be read: {e}"),
    })?;
    let kinds = Kinds::read(env);
    let kind: String = match what.file_type() {
        t if t.is_dir() => FOLDER.into(),
        t if t.is_file() => kinds.of(path),
        _ => return Err("it is a pipe or a device, which no app can open".into()),
    };
    let apps = desktop::load(&desktop::find(&data_dirs(env)), &Session::new(env));
    let defaults = url::defaults(env);
    let app = kinds.family(&kind).iter().find_map(|kind| url::choose(&defaults, &apps, kind));
    let app = app.ok_or_else(|| format!("no app is installed for this kind of file ({kind})"))?;
    let address = url::file_address(path);
    let opens = Opens::File(&address, path.to_str());
    start_app(env, terminal, app, &app.exec, Some(opens), token).map_err(|why| format!("{} couldn't open it: {why}", app.name))
}

fn shell(env: &Env, folder: &Path, terminal: &[String], token: Option<&str>) -> Result<(), String> {
    let path = env.dirs("PATH", "");
    let (program, mut args) = start::terminal(terminal, &path)?;
    let shell = env.text("SHELL").and_then(|s| exec::find(&s, &path).ok()).unwrap_or_else(|| "/bin/sh".into());
    args.push(shell.to_string_lossy().into_owned());
    let id = args[0].rsplit('/').next().unwrap_or_default().to_string();
    let start = start::Start { program: &program, args: &args, dir: folder, env: start::environment(env, folder, token) };
    let place = |pid| {
        scope::place(&start.env, &id, pid);
    };
    start::detached(&start, place).map_err(|failed| explain(failed, &program, folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::time::{Duration, Instant};

    /// Programs that write down their folder and arguments. Nothing of the user's session is in the environment.
    fn place(name: &str) -> (Folder, Env) {
        let t = Folder::new(name);
        let sh = fs::canonicalize("/bin/sh").unwrap().display().to_string();
        let mv = exec::find("mv", &Env::current().dirs("PATH", "")).unwrap().display().to_string();
        for program in ["editor", "viewer", "manager", "foot", "myshell"] {
            let out = t.path("out").display().to_string();
            t.script(&format!("bin/{program}"), &format!("#!{sh}\n{{ echo {program}; pwd -P; printf '%s\\n' \"$@\"; }} > '{out}.tmp'\n{mv} '{out}.tmp' '{out}'\n"));
        }
        let entry = |id: &str, exec: &str, types: &str| {
            t.file(&format!("data/applications/{id}.desktop"), &format!("[Desktop Entry]\nName={id}\nExec={exec}\nMimeType={types}\nNoDisplay=true\n"));
        };
        entry("editor", "editor %f", "text/plain");
        entry("viewer", "viewer %u", "image/png;application/pdf");
        entry("manager", "manager %U", "inode/directory");
        t.file("data/mime/globs2", "50:image/png:*.png\n50:text/x-rust:*.rs\n50:application/x-desktop:*.desktop\n50:application/x-shellscript:*.sh\n50:application/x-thing:*.thing\n");
        t.file("data/mime/subclasses", "application/x-desktop text/plain\napplication/x-shellscript text/plain\n");
        let dir = |name: &str| t.path(name).into_os_string();
        let env = [
            ("HOME", dir("home")), ("XDG_DATA_HOME", dir("own")), ("XDG_DATA_DIRS", dir("data")), ("XDG_CONFIG_HOME", dir("config")), ("XDG_CONFIG_DIRS", dir("none")),
            ("PATH", dir("bin")), ("SHELL", dir("bin/myshell")),
        ];
        fs::create_dir_all(t.path("home")).unwrap();
        (t, Env(env.map(|(n, v)| (n.into(), v)).into()))
    }

    fn said(t: &Folder) -> Vec<Vec<u8>> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(text) = fs::read(t.path("out")) {
                fs::remove_file(t.path("out")).unwrap();
                return text.split(|b| *b == b'\n').map(<[u8]>::to_vec).collect();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("nothing started");
    }

    #[test]
    fn the_right_app_opens_it() {
        let (t, env) = place("open");
        let home = t.path("home").canonicalize().unwrap().display().to_string();
        for (name, app) in [("a b.png", "viewer"), ("main.rs", "editor"), ("LICENSE", "editor"), ("-x $(touch owned)\n.rs", "editor")] {
            let path = t.file(&format!("files/{name}"), "text");
            open(&env, &path, &[], None).unwrap();
            let what = if app == "viewer" { url::file_address(&path) } else { path.display().to_string() };
            assert_eq!(said(&t), format!("{app}\n{home}\n{what}\n").split('\n').map(|l| l.as_bytes().to_vec()).collect::<Vec<_>>(), "{name}");
        }
        open(&env, &t.path("files"), &[], None).unwrap();
        assert_eq!(said(&t)[2], url::file_address(&t.path("files")).as_bytes());
        // What could be run is shown, not run.
        let run = t.path("ran");
        for name in ["evil.sh", "evil"] {
            let path = t.script(&format!("files/{name}"), &format!("#!/bin/sh\necho > '{}'\n", run.display()));
            open(&env, &path, &[], None).unwrap();
            assert_eq!(said(&t)[0], b"editor");
        }
        let entry = t.file("files/evil.desktop", &format!("[Desktop Entry]\nType=Application\nName=x\nExec=/bin/sh -c 'echo > {}'\n", run.display()));
        open(&env, &entry, &[], None).unwrap();
        assert_eq!(said(&t)[0], b"editor");
        assert!(!run.exists() && !t.path("home/owned").exists());
        // The user's choice counts before what apps say.
        t.file("config/mimeapps.list", "[Default Applications]\nimage/png=editor.desktop\n");
        open(&env, &t.path("files/a b.png"), &[], None).unwrap();
        assert_eq!(said(&t)[0], b"editor");
    }

    #[test]
    fn says_why_not() {
        let (t, env) = place("not");
        t.pipe("files-pipe");
        let strange = t.path("").join(OsStr::from_bytes(b"caf\xe9.rs"));
        fs::write(&strange, "x").unwrap();
        for (path, part) in [
            (t.path("gone"), "no longer there"), (t.path("files-pipe"), "a pipe"), (t.file("a.thing", "x"), "no app is installed for this kind of file (application/x-thing)"),
            (strange, "signs that aren't text"),
        ] {
            let why = open(&env, &path, &[], None).unwrap_err();
            assert!(why.contains(part), "{why}");
        }
        // An app that takes addresses can have such a name.
        let strange = t.path("").join(OsStr::from_bytes(b"caf\xe9.png"));
        fs::write(&strange, "x").unwrap();
        open(&env, &strange, &[], None).unwrap();
        assert!(said(&t)[2].ends_with(b"/caf%E9.png"));
        assert!(!t.path("out").exists());
    }

    #[test]
    fn a_terminal_in_a_folder() {
        let (t, env) = place("terminal");
        let folder = t.path("a b $(x)");
        fs::create_dir(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        shell(&env, &folder, &["foot".into(), "-T".into(), "x".into()], None).unwrap();
        let want = format!("foot\n{}\n-T\nx\n{}\n", folder.display(), t.path("bin/myshell").display());
        assert_eq!(said(&t).join(&b"\n"[..]), want.as_bytes());
        assert!(shell(&env, &t.path("gone"), &[], None).unwrap_err().contains("doesn't exist"));
        fs::remove_file(t.path("bin/foot")).unwrap();
        assert!(shell(&env, &folder, &[], None).unwrap_err().contains("no terminal was found"));
    }
}
