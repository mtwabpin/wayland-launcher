//! What Flatpak knows about one of its apps. `flatpak info` only reads.
use crate::ask::Question;
use crate::look::Look;
use crate::words::cut;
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
    // A desktop file can say anything here, and the id becomes the name of a folder. By the rules of Flatpak it has at least two dots, and something
    // around each of them.
    let id = words.find(|w| !w.starts_with('-'))?;
    let part = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
    (id.len() <= 255 && id.split('.').count() > 2 && id.split('.').all(part)).then_some(id)
}

pub fn about(look: &Look, id: &str) -> Flatpak {
    let ask = |args: &[&str]| look.ask(Question::new("flatpak", args, PATIENCE, 100_000));
    let text = ask(&["info", id]).unwrap_or_default();
    let line = |label: &str| {
        let value = text.lines().find_map(|l| l.trim().strip_prefix(label)).map(|v| cut(v.trim(), 100));
        value.filter(|v| !v.is_empty() && v != "-")
    };
    let size = if text.is_empty() { None } else { ask(&["info", "--show-size", id]) };
    Flatpak { version: line("Version:"), origin: line("Origin:"), size: size.and_then(|s| s.trim().parse().ok()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};
    use std::sync::Arc;

    #[test]
    fn asks_flatpak() {
        let words = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let full = words("/usr/bin/flatpak run --branch=stable --command=app org.example.App @@u @@");
        assert_eq!(id(&full), Some("org.example.App"));
        for other in [
            "flatpak update", "flatpak run", "app run org.example.App", "flatpak run --x a;b", "", "flatpak run ..", "flatpak run ...",
            "flatpak run a.b", "flatpak run ../../x.y.z", "flatpak run org.example.App/x86_64/stable",
        ] {
            assert_eq!(id(&words(other)), None, "{other}");
        }
        let t = Folder::new("flatpak");
        let (world, out) = (Arc::new(t.world()), output());
        let look = Look::new(&world, &out);
        assert_eq!(about(&look, "org.example.App"), Flatpak::default());
        t.script(
            "bin/flatpak",
            "[ \"$LC_ALL $1\" = 'C info' ] || exit 1\n[ \"$2\" = --show-size ] && [ \"$3\" = org.example.App ] && echo 1234567 && exit\n\
             [ \"$2\" = org.example.App ] && printf '\\nExample - An app\\n\\n          ID: org.example.App\\n     Version: 1.2.3\\n      Origin: flathub\\nCollection: -\\n'",
        );
        let known = Flatpak { version: Some("1.2.3".into()), origin: Some("flathub".into()), size: Some(1_234_567) };
        assert_eq!((about(&look, "org.example.App"), about(&look, "other")), (known, Flatpak::default()));
    }
}
