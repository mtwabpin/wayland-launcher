//! What Flatpak knows about one of its apps. `flatpak info` only reads.
use crate::world::World;
use launcher_core::Output;
use launcher_core::entry::clean;
use std::ffi::OsStr;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Default, PartialEq)]
pub struct Flatpak {
    pub version: Option<String>,
    /// "flathub"
    pub origin: Option<String>,
    pub size: Option<u64>,
}

/// The id of the app in a command such as `flatpak run --branch=stable org.example.App @@u @@`.
pub fn id(command: &[String]) -> Option<&str> {
    let mut words = command.iter().map(String::as_str);
    let program = words.next()?;
    (program.rsplit('/').next() == Some("flatpak") && words.next() == Some("run")).then_some(())?;
    let id = words.find(|w| !w.starts_with('-'))?;
    id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)).then_some(id)
}

pub fn about(world: &World, id: &str, out: &Output) -> Flatpak {
    let ask = |args: &[&str]| world.ask.ask("flatpak", &args.iter().map(OsStr::new).collect::<Vec<_>>(), PATIENCE, out);
    let text = ask(&["info", id]).unwrap_or_default();
    let line = |label: &str| {
        let value = text.lines().find_map(|l| l.trim().strip_prefix(label)).map(|v| clean(v).trim().to_string());
        value.filter(|v| !v.is_empty() && v != "-")
    };
    let size = if text.is_empty() { None } else { ask(&["info", "--show-size", id]) };
    Flatpak { version: line("Version:"), origin: line("Origin:"), size: size.and_then(|s| s.trim().parse().ok()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};

    #[test]
    fn asks_flatpak() {
        let words = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let full = words("/usr/bin/flatpak run --branch=stable --command=app org.example.App @@u @@");
        assert_eq!(id(&full), Some("org.example.App"));
        for other in ["flatpak update", "flatpak run", "app run org.example.App", "flatpak run --x a;b", ""] {
            assert_eq!(id(&words(other)), None, "{other}");
        }
        let t = Folder::new("flatpak");
        assert_eq!(about(&t.world(), "org.example.App", &output()), Flatpak::default());
        t.script(
            "bin/flatpak",
            "[ \"$LC_ALL $1\" = 'C info' ] || exit 1\n[ \"$2\" = --show-size ] && [ \"$3\" = org.example.App ] && echo 1234567 && exit\n\
             [ \"$2\" = org.example.App ] && printf '\\nExample - An app\\n\\n          ID: org.example.App\\n     Version: 1.2.3\\n      Origin: flathub\\nCollection: -\\n'",
        );
        let known = Flatpak { version: Some("1.2.3".into()), origin: Some("flathub".into()), size: Some(1_234_567) };
        assert_eq!((about(&t.world(), "org.example.App", &output()), about(&t.world(), "other", &output())), (known, Flatpak::default()));
    }
}
