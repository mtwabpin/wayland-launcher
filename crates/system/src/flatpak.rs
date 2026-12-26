//! What Flatpak knows about one of its apps. `flatpak info` only reads.
//!
//! It prints name, summary, version and licence as the app has written them, and in between what it knows itself. An app can write there whatever it wants,
//! line breaks too, so where it is from comes from a question whose answer has no word of the app in it.
use crate::ask::Question;
use crate::look::Look;
use crate::words::cut;
use launcher_apps::Details;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Default, PartialEq)]
pub struct Flatpak {
    /// As the app says it. Nobody else knows.
    pub version: Option<String>,
    /// "flathub"
    pub origin: Option<String>,
    pub size: Option<u64>,
}

/// The id of an app that Flatpak starts. Any program can be called "flatpak": it is the one in PATH, or Flatpak has put the desktop file there itself.
pub fn app<'a>(look: &Look, app: &'a Details) -> Option<&'a str> {
    let id = id(&app.command)?;
    let theirs = [look.world.at("var/lib/flatpak/exports"), look.world.data.join("flatpak/exports")];
    let ours = || Some(look.real(app.program.as_deref()?)? == look.program("flatpak")?);
    (theirs.iter().any(|folder| app.file.starts_with(folder)) || ours() == Some(true)).then_some(id)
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

pub fn about(look: &Look, id: &str) -> Flatpak {
    let ask = |args: &[&str]| look.ask(Question::new("flatpak", args, PATIENCE, 100_000));
    let some = |text: &str| Some(cut(text.trim(), 100)).filter(|t| !t.is_empty() && t != "-");
    // "flathub 123456". Anything else is an answer to another question.
    let known = ask(&["info", "--show-origin", "--show-size", id]).unwrap_or_default();
    let [origin, size] = known.split_whitespace().collect::<Vec<_>>()[..] else { return Flatpak::default() };
    let text = ask(&["info", id]).unwrap_or_default();
    // Before its id come the name and the summary.
    let mut lines = text.lines().skip_while(|l| l.trim().strip_prefix("ID:").is_none_or(|i| i.trim() != id));
    let version = lines.find_map(|l| l.trim().strip_prefix("Version:")).and_then(some);
    Flatpak { version, origin: some(origin), size: size.parse().ok() }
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
            "[ \"$LC_ALL $1\" = 'C info' ] || exit 1\n[ \"$2 $3 $4\" = '--show-origin --show-size org.example.App' ] && echo 'flathub 1234567' && exit\n\
             [ \"$2\" = org.example.App ] && printf '\\nExample - An app\\n\\n          ID: org.example.App\\n     Version: 1.2.3\\n      Origin: flathub\\nCollection: -\\n'",
        );
        let known = Flatpak { version: Some("1.2.3".into()), origin: Some("flathub".into()), size: Some(1_234_567) };
        assert_eq!((about(&look, "org.example.App"), about(&look, "other")), (known, Flatpak::default()));
        // It doesn't know the question and prints everything.
        t.script("bin/flatpak", "printf 'Origin: x\\n\\n ID: org.example.App\\n Version: 1\\n'");
        assert_eq!(about(&look, "org.example.App"), Flatpak::default());
    }
}
