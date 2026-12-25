//! The default app for a link or a file: its desktop entry comes from the mimeapps.list files (MIME applications specification), and it starts like any
//! app.
use crate::desktop::{self, App, Session, data_dirs, groups, list};
use crate::env::Env;
use crate::exec::Opens;
use crate::file;
use std::collections::HashSet;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Opens an http or https address in the default browser. The error is a sentence for the user.
pub fn open_url(url: &str, token: Option<&str>) -> Result<(), String> {
    open(&Env::current(), &[], token, url)
}

pub fn open(env: &Env, terminal: &[String], token: Option<&str>, url: &str) -> Result<(), String> {
    let kind = check(url)?;
    let apps = desktop::load(&desktop::find(&data_dirs(env)), &Session::new(env));
    let browser = choose(&defaults(env), &apps, kind, |_| true).ok_or("this link can't be opened: no browser is installed")?;
    crate::start_app(env, terminal, browser, &browser.exec, Some(Opens::Link(url)), token)
        .map_err(|why| format!("{} couldn't open the link: {why}", browser.name))
}

/// Links come from plugins and from the network, so only what a browser is for goes through: no file:, no other app's scheme, no option of the browser.
/// Signs that mean something to a shell are allowed in links. `exec::expand` keeps them away from shells.
fn check(url: &str) -> Result<&'static str, String> {
    let starts = |scheme: &str| url.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme)) && url.len() > scheme.len();
    let kind = if starts("https://") {
        "x-scheme-handler/https"
    } else if starts("http://") {
        "x-scheme-handler/http"
    } else {
        return Err("only http and https links can be opened".into());
    };
    if url.len() > 16_384 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("this link is broken: it is too long, or has spaces or control characters in it".into());
    }
    Ok(kind)
}

/// "file:///data/a%20b". Every sign that could mean something to an address or a shell is encoded.
pub fn file_address(path: &Path) -> String {
    format!("file://{}", encoded(path.as_os_str().as_bytes(), true))
}

pub fn encoded(bytes: &[u8], is_path: bool) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte.into()),
            b'/' if is_path => out.push('/'),
            _ => out += &format!("%{byte:02X}"),
        }
    }
    out
}

/// What the mimeapps.list files say, the most important first.
pub fn defaults(env: &Env) -> Vec<String> {
    lists(env).into_iter().filter_map(|f| file::read(&f).ok()).collect()
}

/// The default app for a kind of file or link, or else one that says it can open it. Only among those that `may`.
pub fn choose<'a>(defaults: &[String], apps: &'a [App], kind: &str, may: impl Fn(&App) -> bool) -> Option<&'a App> {
    let named = |id: &String| apps.iter().find(|a| a.id == *id && may(a));
    let mut removed = HashSet::new();
    let mut added = vec![];
    for file in defaults {
        let groups = groups(file);
        let ids = |group: &str| groups.get(group).and_then(|g| g.get(kind)).map_or(vec![], |ids| list(ids));
        if let Some(app) = ids("Default Applications").iter().find_map(named) {
            return Some(app);
        }
        // What an earlier file adds stays, even if a later one removes it.
        added.extend(ids("Added Associations").into_iter().filter(|id| !removed.contains(id)));
        removed.extend(ids("Removed Associations"));
    }
    let added = added.iter().find_map(named);
    added.or_else(|| apps.iter().find(|a| a.types.iter().any(|m| m == kind) && !removed.contains(&a.id) && may(a)))
}

/// The most important first. A file for one desktop comes before the common one in each folder.
fn lists(env: &Env) -> Vec<PathBuf> {
    let mut dirs = vec![env.dir("XDG_CONFIG_HOME", ".config")];
    dirs.extend(env.dirs("XDG_CONFIG_DIRS", "/etc/xdg"));
    dirs.extend(data_dirs(env).into_iter().map(|d| d.join("applications")));
    let desktops = env.text("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    let names: Vec<String> =
        desktops.split(':').filter(|d| !d.is_empty() && !d.contains('/')).map(|d| format!("{d}-mimeapps.list")).collect();
    dirs.iter().flat_map(|dir| names.iter().map(String::as_str).chain(["mimeapps.list"]).map(|name| dir.join(name))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::fs;

    #[test]
    fn only_web_addresses() {
        assert_eq!(check("https://example.org/?q=ü&x=%20#a"), Ok("x-scheme-handler/https"));
        assert_eq!(check("HTTP://example.org"), Ok("x-scheme-handler/http"));
        for bad in [
            "", "http", "https://", "file:///etc/passwd", "javascript:x", "--help", " https://a", "https://a b", "https://a\nb",
            "https://a\u{1b}", "ünicode", "-https://a", "steam://run", "httpsx://a",
        ] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
        assert!(check(&format!("https://{}", "a".repeat(20_000))).is_err());
    }

    /// Entries that put the address into a line for a shell.
    #[test]
    fn an_address_runs_no_commands() {
        let t = Folder::new("url-shell");
        let sh = fs::canonicalize("/bin/sh").unwrap();
        fs::create_dir_all(t.path("bin")).unwrap();
        std::os::unix::fs::symlink(&sh, t.path("bin/sh")).unwrap();
        let env = Env(vec![
            ("HOME".into(), t.path("").into()),
            ("XDG_DATA_HOME".into(), t.path("own").into()),
            ("XDG_DATA_DIRS".into(), t.path("none").into()),
            ("XDG_CONFIG_HOME".into(), t.path("none").into()),
            ("XDG_CONFIG_DIRS".into(), t.path("none").into()),
            ("PATH".into(), t.path("bin").into()),
            ("OUT".into(), t.path("out").into()),
        ]);
        let url = format!("https://a.example/?q=$(echo${{IFS}}owned>{})", t.path("owned").display());
        for (exec, refused) in [
            ("sh -c \"echo browser %u >> $OUT\"", true),
            ("sh -c 'echo browser %u >> $OUT'", true),
            ("sh -c \"echo browser '%u' >> $OUT\"", true),
            ("sh -c 'echo browser \"$1\" >> $OUT' sh %u", false),
        ] {
            t.file("own/applications/b.desktop", &format!("[Desktop Entry]\nName=Web\nExec={exec}\nMimeType=x-scheme-handler/https;\n"));
            let result = open(&env, &[], None, &url);
            assert_eq!(result.is_err(), refused, "{exec}: {result:?}");
            assert!(!refused || result.unwrap_err().contains("could do harm"));
        }
        let start = std::time::Instant::now();
        while !t.path("out").exists() && start.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(fs::read_to_string(t.path("out")).unwrap(), format!("browser {url}\n")); // Only the safe form ran, and got it untouched.
        assert!(!t.path("owned").exists());
    }

    #[test]
    fn finds_the_default_browser() {
        let t = Folder::new("url");
        let env = Env(vec![
            ("HOME".into(), t.path("home").into()),
            ("XDG_CONFIG_HOME".into(), t.path("config").into()),
            ("XDG_DATA_HOME".into(), t.path("own").into()),
            ("XDG_DATA_DIRS".into(), t.path("data").into()),
            ("XDG_CONFIG_DIRS".into(), t.path("etc").into()),
            ("PATH".into(), t.path("bin").into()),
            ("XDG_CURRENT_DESKTOP".into(), "Umbriel:wlroots".into()),
        ]);
        let url = "https://example.org/a?b=1&c='$(x)'";
        assert!(open(&env, &[], None, url).unwrap_err().contains("no browser"));
        let sh = fs::canonicalize("/bin/sh").unwrap().display().to_string();
        for (name, extra) in [("a", ""), ("b", "NoDisplay=true\n"), ("c", ""), ("d", "Hidden=true\n")] {
            t.script(
                &format!("bin/{name}"),
                &format!(
                    "#!{sh}\nprintf '%s\\n' {name} \"$@\" > '{0}.tmp'\n{1} '{0}.tmp' '{0}'\n",
                    t.path("out").display(),
                    crate::exec::find("mv", &Env::current().dirs("PATH", "")).unwrap().display()
                ),
            );
            t.file(
                &format!("data/applications/{name}.desktop"),
                &format!("[Desktop Entry]\nName={name}\nExec={name} %u\nMimeType=x-scheme-handler/https;\n{extra}"),
            );
        }
        let opens = |env: &Env| {
            let _ = fs::remove_file(t.path("out"));
            open(env, &[], None, url).unwrap();
            for _ in 0..1000 {
                if let Ok(said) = fs::read_to_string(t.path("out")) {
                    let (name, args) = said.split_once('\n').unwrap();
                    assert_eq!(args, format!("{url}\n"));
                    return name.to_string();
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("no browser started");
        };
        let list = |file: &str, group: &str, ids: &str| t.file(file, &format!("[{group}]\nx-scheme-handler/https={ids}\n"));
        assert_eq!(opens(&env), "a"); // Nobody chose one.
        list("own/applications/mimeapps.list", "Removed Associations", "a.desktop;");
        assert_eq!(opens(&env), "b");
        list("etc/mimeapps.list", "Added Associations", "c.desktop;");
        assert_eq!(opens(&env), "c");
        list("config/mimeapps.list", "Default Applications", "gone.desktop;d.desktop;a.desktop;c.desktop");
        assert_eq!(opens(&env), "a");
        list("config/umbriel-mimeapps.list", "Default Applications", "b.desktop");
        assert_eq!(opens(&env), "b");
    }
}
