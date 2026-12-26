//! What Flatpak knows about one of its apps, from the files that it keeps for each. The program `flatpak` isn't asked: wherever it starts, it makes the
//! folders for apps that only this user has, also for a mere question, and nothing here may change anything.
//!
//! Next to an app lies the file "deploy", written by Flatpak when it installs it. By its source (common/flatpak-dir.c, version 1.18) it is a GVariant of the
//! type (ssasta{sv}): where the app is from, which version of its files, and so on, and at the end a list of names with values. A string in it ends with a
//! zero byte and can't have one inside. So what an app says about itself never gets to the place where Flatpak says where it is from.
use crate::look::Look;
use crate::words::cut;
use crate::world::bytes;
use launcher_apps::Details;
use std::path::{Path, PathBuf};

/// Names and summaries in all languages are in that file too.
const DEPLOY: u64 = 1 << 20;
/// Longer than any name of a place where apps are from.
const NAME: usize = 255;

#[derive(Debug, Default, PartialEq)]
pub struct Flatpak {
    /// As the app says it. Nobody else knows.
    pub version: Option<String>,
    /// "flathub"
    pub origin: Option<String>,
    /// Where its files are.
    pub folder: Option<PathBuf>,
}

/// The id of an app that Flatpak starts. Any program can be called "flatpak": it is the one in PATH, or Flatpak has put the desktop file there itself.
pub fn app<'a>(look: &Look, app: &'a Details, program: Option<&Path>) -> Option<&'a str> {
    let id = id(&app.command)?;
    let ours = || Some(look.real(program?)? == look.real(&look.program("flatpak").ok()??)?);
    (places(look).iter().any(|place| app.file.starts_with(place.join("exports"))) || ours() == Some(true)).then_some(id)
}

/// Where Flatpak keeps apps: first what only this user has, and then what everybody has, as it looks for them itself.
fn places(look: &Look) -> [PathBuf; 2] {
    [look.world.data.join("flatpak"), look.world.at("var/lib/flatpak")]
}

/// The id in a command such as `flatpak run --branch=stable org.example.App @@u @@`.
fn id(command: &[String]) -> Option<&str> {
    let mut words = command.iter().map(String::as_str);
    let program = words.next()?;
    (program.rsplit('/').next() == Some("flatpak") && words.next() == Some("run")).then_some(())?;
    // A desktop file can say anything here, and the id becomes the name of a folder. By the rules of Flatpak it has at least two dots, and something
    // around each of them.
    let id = words.find(|w| !w.starts_with('-'))?;
    let part = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
    (id.len() <= 255 && id.split('.').count() > 2 && id.split('.').all(part)).then_some(id)
}

/// `file` is the desktop file. If Flatpak has put it there, the app is in the same place.
pub fn about(look: &Look, id: &str, file: &Path) -> Flatpak {
    let mut places = places(look);
    places.sort_by_key(|place| !file.starts_with(place));
    let find = |place: &PathBuf| {
        let folder = look.real(&place.join("app").join(id).join("current/active"))?;
        let deploy = look.real(&folder.join("deploy"))?;
        let deploy = look.at(&deploy.clone(), move |_| bytes(&deploy, DEPLOY)).filter(|d| !d.is_empty())?;
        Some(Flatpak { version: version(&deploy), origin: text(&deploy), folder: Some(folder) })
    };
    places.iter().find_map(find).unwrap_or_default()
}

/// The string that begins here.
fn text(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().take(NAME + 1).position(|b| *b == 0)?;
    let text = cut(std::str::from_utf8(&bytes[..end]).ok()?, 100);
    Some(text).filter(|t| !t.trim().is_empty() && t != "-")
}

/// The value of this name in the list at the end. A name of 15 letters and its zero byte are 16 bytes, and values begin at a multiple of eight.
fn version(deploy: &[u8]) -> Option<String> {
    const LABEL: &[u8] = b"appdata-version\0";
    // An app can be called like this label. Then it is a value, and another zero byte comes behind it.
    deploy.windows(LABEL.len()).enumerate().filter(|(_, part)| *part == LABEL).find_map(|(at, _)| text(&deploy[at + LABEL.len()..]))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testing::{Folder, output};
    use std::sync::Arc;

    /// What Flatpak 1.18.6 has written for a made-up app, whose name is "Origin: far away" and whose summary is "Version: 99". Only the number of its files is
    /// another one.
    pub fn deploy(origin: &str) -> Vec<u8> {
        let mut all = origin.as_bytes().to_vec();
        all.push(0);
        all.extend([b'0'; 64]);
        all.extend(
            b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x06\0appdata-name\0\0\0\0Origin: far away\0\0s\r\0\0\0\0appdata-version\x001.2.3\0\0s\x10\0\0\0\0\0\0\0\
              deploy-version\0\0\x04\0\0\0\0i\x0f\0appdata-license\0MIT\0\0s\x10\0runtime\0org.example.Platform/x86_64/1\0\0s\x08\0\0\0\0\0\0\0\
              appdata-summary\0Version: 99\0\0s\x10\0timestamp\0\0\0\0\0\0\0T\xe8/k\0\0\0\0\0t\n$A_w\xa1\xc7\xe3I\0I\0\x08\0",
        );
        all
    }

    /// As Flatpak installs it: "current" and "active" are links.
    pub fn install(t: &Folder, place: &str, id: &str, deploy: &[u8]) {
        let app = format!("{place}/app/{id}");
        t.file(&format!("{app}/x86_64/stable/000/files/bin/app"), &"x".repeat(2_000_000));
        std::fs::write(t.path(&format!("{app}/x86_64/stable/000/deploy")), deploy).unwrap();
        t.link(&format!("{app}/x86_64/stable/000"), &format!("{app}/x86_64/stable/active"));
        t.link(&format!("{app}/x86_64/stable"), &format!("{app}/current"));
    }

    #[test]
    fn commands_of_flatpak() {
        let words = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let full = words("/usr/bin/flatpak run --branch=stable --command=app org.example.App @@u @@");
        assert_eq!(id(&full), Some("org.example.App"));
        for other in [
            "flatpak update", "flatpak run", "app run org.example.App", "flatpak run --x a;b", "", "flatpak run ..", "flatpak run ...",
            "flatpak run a.b", "flatpak run ../../x.y.z", "flatpak run org.example.App/x86_64/stable",
        ] {
            assert_eq!(id(&words(other)), None, "{other}");
        }
    }

    #[test]
    fn what_flatpak_has_written() {
        let t = Folder::new("flatpak");
        let (world, out) = (Arc::new(t.world()), output());
        let look = Look::new(&world, &out);
        let about = |file: &str| {
            let known = about(&look, "org.example.App", &t.path(file));
            (known.origin.unwrap_or_default(), known.version.unwrap_or_default(), known.folder.is_some())
        };
        let (all, own) = ("var/lib/flatpak", "home/me/.local/share/flatpak");
        assert_eq!(about("x.desktop"), ("".into(), "".into(), false));
        install(&t, all, "org.example.App", &deploy("hub"));
        assert_eq!(about("x.desktop"), ("hub".into(), "1.2.3".into(), true));
        install(&t, own, "org.example.App", &deploy("mine"));
        assert_eq!(about("x.desktop").0, "mine");
        assert_eq!(about(&format!("{all}/exports/share/applications/x.desktop")).0, "hub");
        assert_eq!(std::fs::read_dir(t.path("home/me")).unwrap().count(), 1, "nothing new in the home folder");

        let write = |bytes: &[u8]| std::fs::write(t.path(&format!("{own}/app/org.example.App/current/active/deploy")), bytes).unwrap();
        for (bytes, origin, version) in [
            (&b"mine"[..], "", ""),
            (b"\0", "", ""),
            (b"-\0", "", ""),
            (b"\xff\xfe\0", "", ""),
            (b"a\x1b[2Jb\n\xe2\x80\xaec\0", "a[2Jbc", ""),
            (b"mine\0appdata-version\0\0sappdata-version\x007\0", "mine", "7"),
            (b"mine\0appdata-version\x007", "mine", ""),
            (&[b'x'; 5000], "", ""),
            (&[&[b'x'; 300][..], b"\0"].concat(), "", ""),
        ] {
            write(bytes);
            assert_eq!(about("x.desktop"), (origin.into(), version.into(), true), "{}", String::from_utf8_lossy(bytes));
        }
        write(b"");
        assert_eq!(about("x.desktop").0, "hub", "an empty one is none");
    }
}
