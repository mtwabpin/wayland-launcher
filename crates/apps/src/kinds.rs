//! What kind of file something is, by its name: "text/x-rust". From the tables of the shared MIME-info database.
use crate::env::Env;
use crate::{desktop, file};
use std::path::Path;

#[derive(Default)]
pub struct Kinds {
    /// Weight, kind, pattern, and whether capitals count.
    patterns: Vec<(u32, String, String, bool)>,
    /// A kind and a more general one: "text/x-rust text/plain".
    parents: Vec<(String, String)>,
    /// Another name of a kind, and the usual one.
    aliases: Vec<(String, String)>,
}

pub const FOLDER: &str = "inode/directory";
pub const TEXT: &str = "text/plain";
const UNKNOWN: &str = "application/octet-stream";

/// Kinds that run when their app opens them. The tables put most scripts and programs under the first one.
const RUNS: [&str; 23] = [
    "application/x-executable", "application/x-pie-executable", "application/x-sharedlib", "application/x-desktop",
    "application/x-shellscript", "application/x-sh", "application/vnd.appimage", "application/x-iso9660-appimage",
    "application/java-archive", "application/x-java-archive", "application/x-java-jnlp-file", "application/x-msdownload",
    "application/x-ms-dos-executable", "application/x-dosexec", "application/vnd.microsoft.portable-executable", "application/x-msi",
    "application/x-bat", "application/x-ms-shortcut", "application/x-mswinurl", "application/x-powershell", "application/hta",
    "text/vbscript", "text/x-ms-regedit",
];
/// The same by the end of the name, for those that the tables don't know, or call something of their own.
const ENDS: [&str; 26] = [
    "desktop", "sh", "run", "appimage", "jar", "jnlp", "exe", "com", "scr", "pif", "cpl", "msi", "msp", "bat", "cmd", "lnk", "url", "ps1",
    "vbs", "vbe", "jse", "wsf", "wsh", "hta", "reg", "gadget",
];

impl Kinds {
    pub fn read(env: &Env) -> Kinds {
        let mut out = Kinds::default();
        for dir in desktop::data_dirs(env) {
            let table = |name: &str| file::read(&dir.join("mime").join(name)).unwrap_or_default();
            let pair = |line: &str| line.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string()));
            // "50:text/x-c++src:*.C:cs"
            out.patterns.extend(table("globs2").lines().filter_map(|line| {
                let mut parts = line.splitn(4, ':');
                let (weight, kind, pattern) = (parts.next()?.parse().ok()?, parts.next()?.into(), parts.next()?);
                let cased = parts.next().is_some_and(|flags| flags.split(',').any(|f| f == "cs"));
                Some((weight, kind, if cased { pattern.into() } else { pattern.to_lowercase() }, cased))
            }));
            out.parents.extend(table("subclasses").lines().filter_map(pair));
            out.aliases.extend(table("aliases").lines().filter_map(pair));
        }
        out
    }

    /// The kind of an ordinary file.
    pub fn of(&self, path: &Path) -> String {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let small = name.to_lowercase();
        let fitting = self
            .patterns
            .iter()
            .filter(|(_, _, pattern, cased)| fits(pattern.as_bytes(), if *cased { name.as_bytes() } else { small.as_bytes() }));
        // The first of the best: the user's own folder comes before the system's.
        let best = fitting.rev().max_by_key(|(weight, _, pattern, cased)| (*weight, pattern.len(), *cased));
        best.map(|b| b.1.clone()).unwrap_or_else(|| if looks_like_text(path) { TEXT.into() } else { UNKNOWN.into() })
    }

    /// This kind and the more general ones, the nearest first, under all their names.
    pub fn family(&self, kind: &str) -> Vec<String> {
        let mut out = vec![kind.to_string()];
        let mut i = 0;
        while let Some(kind) = out.get(i).cloned() {
            let others = self.aliases.iter().filter(|(_, usual)| *usual == kind).map(|(other, _)| other);
            for more in others.chain(self.parents.iter().filter(|(child, _)| *child == kind).map(|(_, parent)| parent)) {
                // What only has bytes in common says nothing about who can open it.
                if !out.contains(more) && more != UNKNOWN {
                    out.push(more.clone());
                }
            }
            i += 1;
        }
        if kind.starts_with("text/") && !out.iter().any(|k| k == TEXT) {
            out.push(TEXT.into());
        }
        out
    }
}

/// Whether this could start something. `family` is what `Kinds::family` says, `marked` whether the file may be run.
pub fn is_program(path: &Path, family: &[String], marked: bool) -> bool {
    let end = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let unknown = [UNKNOWN, TEXT].contains(&family[0].as_str());
    let looks = || file::start(path, 4).is_ok_and(|b| b.starts_with(b"\x7fELF") || b.starts_with(b"MZ") || b.starts_with(b"#!"));
    // On some disks every file may be run, a photo too, so that alone only counts when nothing else is known.
    ENDS.contains(&end.as_str()) || family.iter().any(|k| RUNS.contains(&k.as_str())) || (unknown && (marked || looks()))
}

/// Whether an editor can show it.
pub fn is_text(path: &Path, family: &[String]) -> bool {
    family.iter().any(|k| k == TEXT) || looks_like_text(path)
}

/// `*`, `?` and `[0-9]`, as in a shell.
fn fits(pattern: &[u8], name: &[u8]) -> bool {
    match pattern {
        [] => name.is_empty(),
        [b'*', rest @ ..] if !rest.iter().any(|b| b"*?[".contains(b)) => name.ends_with(rest),
        [b'*', rest @ ..] => (0..=name.len()).any(|i| fits(rest, &name[i..])),
        [b'?', rest @ ..] => !name.is_empty() && fits(rest, &name[1..]),
        [b'[', rest @ ..] if rest.contains(&b']') => {
            let (set, rest) = rest.split_at(rest.iter().position(|b| *b == b']').unwrap_or_default());
            let Some((first, name)) = name.split_first() else { return false };
            let range = set.windows(3).any(|w| w[1] == b'-' && (w[0]..=w[2]).contains(first));
            (range || set.contains(first)) && fits(&rest[1..], name)
        }
        [same, rest @ ..] => name.first() == Some(same) && fits(rest, &name[1..]),
    }
}

/// A name that says nothing, such as LICENSE. An empty file is text too.
fn looks_like_text(path: &Path) -> bool {
    file::start(path, 4096).is_ok_and(|bytes| !bytes.contains(&0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    #[rustfmt::skip]
    fn patterns() {
        for (pattern, name, want) in [
            ("*.rs", "a.rs", true), ("*.rs", ".rs", true), ("*.rs", "rs", false), ("*.rs", "a.rs~", false), ("makefile.*", "makefile.am", true),
            ("makefile.*", "makefile", false), ("*.so.[0-9]*", "a.so.1.2", true), ("*.so.[0-9]*", "a.so.x", false), ("*.[1-9]", "a.3", true),
            ("*.[1-9]", "a.0", false), ("*.anim[1-9j]", "x.animj", true), ("a?c", "abc", true), ("a?c", "ac", false), ("[", "[", true), ("*", "", true),
            ("readme*", "readme", true), ("", "a", false),
        ] {
            assert_eq!(fits(pattern.as_bytes(), name.as_bytes()), want, "{pattern} {name}");
        }
    }

    #[test]
    fn names_and_their_kinds() {
        let t = Folder::new("kinds");
        t.file("own/mime/globs2", "60:text/x-mine:*.rs\nnonsense\nx:y\n:::\n");
        t.file("data/mime/globs2", "# made\n50:text/x-rust:*.rs\n50:text/x-csrc:*.c\n50:text/x-c++src:*.C:cs\n50:application/gzip:*.gz\n50:application/x-tar-gz:*.tar.gz\n\
            50:text/x-makefile:makefile\n40:text/x-other:makefile\n");
        t.file(
            "data/mime/subclasses",
            "text/x-c++src text/x-csrc\ntext/x-csrc text/x-loop\ntext/x-loop text/x-csrc\nimage/a application/octet-stream\n",
        );
        t.file("data/mime/aliases", "text/x-c text/x-csrc\n");
        let kinds =
            Kinds::read(&Env(vec![("XDG_DATA_HOME".into(), t.path("own").into()), ("XDG_DATA_DIRS".into(), t.path("data").into())]));
        let of = |name: &str| kinds.of(&t.file(&format!("files/{name}"), "text"));
        for (name, want) in [
            ("a.rs", "text/x-mine"),
            ("A.RS", "text/x-mine"),
            ("a.c", "text/x-csrc"),
            ("a.C", "text/x-c++src"),
            ("a.tar.gz", "application/x-tar-gz"),
            ("Makefile", "text/x-makefile"),
            ("LICENSE", TEXT),
        ] {
            assert_eq!(of(name), want, "{name}");
        }
        std::fs::write(t.path("files/program"), b"\x7fELF\0\0").unwrap();
        t.pipe("files/pipe");
        assert_eq!([kinds.of(&t.path("files/program")), kinds.of(&t.path("files/pipe")), kinds.of(&t.path("files/none"))], [UNKNOWN; 3]);
        assert_eq!(kinds.family("text/x-c++src"), ["text/x-c++src", "text/x-csrc", "text/x-c", "text/x-loop", TEXT]);
        assert_eq!(kinds.family("image/a"), ["image/a"]);
        assert_eq!(Kinds::default().of(&t.path("files/LICENSE")), TEXT);
    }
}
