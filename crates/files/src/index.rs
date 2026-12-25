//! The names of all files and folders in some folders. Only in memory.
use launcher_core::entry::clean;
use nucleo_matcher::chars::{normalize, to_lower_case};
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{AtFlags, Dir, DirEntry, FileType, Mode, OFlags, ResolveFlags, StatxFlags, open, openat, openat2, statat, statx};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Limits {
    pub names: usize,
    pub bytes: usize,
}
/// While the folders are read again there are two of them, so together they stay below 50 MB.
pub const LIMITS: Limits = Limits { names: 200_000, bytes: 20 << 20 };

/// Folders have numbers: first come `roots`, then the entries that are folders, in their order. So a folder always has a higher number than the
/// one it is in.
#[derive(Default)]
pub struct Index {
    pub roots: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    /// Which entries are folders.
    folders: Vec<u32>,
    /// The names, each as it is on the disk, and then as a search sees it if that is different.
    text: Vec<u8>,
    /// There are more names than fit.
    pub full: bool,
    /// Folders that couldn't be read.
    pub closed: usize,
    /// Usual folders that were left out, see `places::Mounts`.
    pub far: Vec<PathBuf>,
}

pub struct Entry {
    /// The number of the folder it is in.
    pub folder: u32,
    start: u32,
    name: u16,
    /// Bytes for the search, 0 when they are the same.
    seen: u16,
    pub is_folder: bool,
}

/// The name as people read it. Names can hold anything but a slash and a zero.
pub fn title(name: &[u8]) -> String {
    if plain(name) {
        return String::from_utf8_lossy(name).into_owned();
    }
    let title = clean(&String::from_utf8_lossy(name));
    if title.trim().is_empty() { name.escape_ascii().to_string() } else { title }
}

fn plain(name: &[u8]) -> bool {
    name.iter().all(|b| (b' '..=b'~').contains(b)) && name.iter().any(|b| *b != b' ')
}

/// Small letters without accents, the way `launcher_core::matching` compares them.
pub fn folded(text: &str) -> String {
    text.chars().map(|c| to_lower_case(normalize(c))).collect()
}

/// Which file or folder this is, whatever its path: the file system and the number in it.
type Id = (u64, u64);

impl Index {
    /// Without any names yet.
    pub fn of(roots: Vec<PathBuf>) -> Index {
        Index { roots, ..Index::default() }
    }

    /// Reads the folders, those near the top first, so that what doesn't fit is what lies deepest. Links aren't followed, except when a chosen
    /// folder is one. Hidden names are left out, and so are other file systems below a chosen folder.
    pub fn read(roots: Vec<PathBuf>, limits: &Limits, stop: &AtomicBool) -> Index {
        let mut index = Index::of(vec![]);
        let mut open: Vec<(Id, OwnedFd)> = vec![];
        for root in roots {
            // The same one under two names is read once.
            match enter_chosen(&root).and_then(|dir| Ok((id(&dir)?, dir))) {
                Ok((id, _)) if open.iter().any(|o| o.0 == id) => {}
                Ok(root_dir) => {
                    open.push(root_dir);
                    index.roots.push(root);
                }
                Err(rustix::io::Errno::NOENT) => {}
                Err(_) => index.closed += 1,
            }
        }
        let mut number = 0;
        while number < index.roots.len() + index.folders.len() && !index.full && !stop.load(Ordering::Relaxed) {
            index.read_folder(number, &open, limits, stop);
            number += 1;
        }
        index.text.shrink_to_fit();
        index.entries.shrink_to_fit();
        index
    }

    fn read_folder(&mut self, number: usize, roots: &[(Id, OwnedFd)], limits: &Limits, stop: &AtomicBool) {
        let (root, path) = self.place(number as u32);
        let entered = if number < self.roots.len() {
            openat(&roots[root].1, ".", FOLDER, Mode::empty())
        } else {
            match below(&roots[root].1, path.strip_prefix(&self.roots[root]).unwrap_or(&path)) {
                // Something else is mounted there, or it is a chosen folder that has its own turn. Found out without looking into it, which could
                // wait for a computer in the network, or mount a disk that is only there on demand.
                Ok((id, _)) if id.0 != roots[root].0.0 || roots.iter().any(|r| r.0 == id) => return,
                Ok((_, at)) => openat(&at, ".", FOLDER, Mode::empty()),
                Err(e) => Err(e),
            }
        };
        let Ok(mut dir) = entered.and_then(Dir::new) else {
            self.closed += 1;
            return;
        };
        while let Some(entry) = dir.read() {
            let Ok(entry) = entry else {
                self.closed += 1;
                return;
            };
            let name = entry.file_name().to_bytes();
            if name.starts_with(b".") {
                continue;
            }
            if stop.load(Ordering::Relaxed) || !self.add(number as u32, name, is_folder(&dir, &entry), limits) {
                return;
            }
        }
    }

    /// False when there is no room.
    pub fn add(&mut self, folder: u32, name: &[u8], is_folder: bool, limits: &Limits) -> bool {
        let seen = if plain(name) { name.to_ascii_lowercase() } else { folded(&title(name)).into_bytes() };
        let seen = if seen == name { vec![] } else { seen };
        if self.entries.len() >= limits.names || self.text.len() + name.len() + seen.len() > limits.bytes {
            self.full = true;
            return false;
        }
        if is_folder {
            self.folders.push(self.entries.len() as u32);
        }
        // The system allows 255 bytes for a name, and no letter grows to more than a few.
        let entry = Entry { folder, start: self.text.len() as u32, name: name.len() as u16, seen: seen.len() as u16, is_folder };
        self.entries.push(entry);
        self.text.extend_from_slice(name);
        self.text.extend(seen);
        true
    }

    /// Its chosen folder and its path.
    fn place(&self, folder: u32) -> (usize, PathBuf) {
        let (mut names, mut at) = (vec![], folder as usize);
        while at >= self.roots.len() {
            let entry = &self.entries[self.folders[at - self.roots.len()] as usize];
            names.push(OsStr::from_bytes(self.name(entry)));
            at = entry.folder as usize;
        }
        let mut path = self.roots[at].clone();
        path.extend(names.iter().rev());
        (at, path)
    }

    pub fn name(&self, entry: &Entry) -> &[u8] {
        &self.text[entry.start as usize..][..entry.name as usize]
    }
    /// The name as a search sees it.
    pub fn seen(&self, entry: &Entry) -> &[u8] {
        if entry.seen == 0 { self.name(entry) } else { &self.text[entry.start as usize + entry.name as usize..][..entry.seen as usize] }
    }
    /// The path of the folder it is in.
    pub fn folder(&self, entry: &Entry) -> PathBuf {
        self.place(entry.folder).1
    }
    /// The names of the folders it is in, up to the chosen one.
    pub fn above(&self, entry: &Entry) -> Vec<String> {
        let (mut names, mut at) = (vec![], entry.folder as usize);
        while at >= self.roots.len() {
            let folder = &self.entries[self.folders[at - self.roots.len()] as usize];
            names.push(title(self.name(folder)));
            at = folder.folder as usize;
        }
        names.push(root_name(&self.roots[at]));
        names
    }
}

pub fn root_name(root: &Path) -> String {
    title(root.file_name().unwrap_or_default().as_bytes())
}

const FOLDER: OFlags = OFlags::DIRECTORY.union(OFlags::CLOEXEC).union(OFlags::NONBLOCK);

/// A chosen folder may be a link, and may be on any disk.
fn enter_chosen(path: &Path) -> rustix::io::Result<OwnedFd> {
    open(path, FOLDER, Mode::empty())
}

/// A folder somewhere below a chosen one. No part of the way may be a link, not even one that has just been put there.
fn below(root: &OwnedFd, rest: &Path) -> rustix::io::Result<(Id, OwnedFd)> {
    let at = openat2(
        root,
        rest,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )?;
    Ok((id(&at)?, at))
}

/// Without asking a computer in the network.
fn id(at: &impl AsFd) -> rustix::io::Result<Id> {
    let stat = statx(at, "", AtFlags::EMPTY_PATH | AtFlags::STATX_DONT_SYNC, StatxFlags::BASIC_STATS)?;
    Ok(((stat.stx_dev_major as u64) << 32 | stat.stx_dev_minor as u64, stat.stx_ino))
}

fn is_folder(dir: &Dir, entry: &DirEntry) -> bool {
    match entry.file_type() {
        // Not every file system says it.
        FileType::Unknown => {
            let stat = dir.fd().and_then(|fd| statat(fd, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW));
            stat.is_ok_and(|s| FileType::from_raw_mode(s.st_mode) == FileType::Directory)
        }
        kind => kind == FileType::Directory,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// Everything in it, as paths below `t`.
    fn all(t: &Folder, index: &Index) -> Vec<String> {
        let path = |e: &Entry| index.folder(e).join(OsStr::from_bytes(index.name(e)));
        let mut out: Vec<String> = index
            .entries
            .iter()
            .map(|e| path(e).strip_prefix(t.path("")).unwrap().as_os_str().as_bytes().escape_ascii().to_string())
            .collect();
        out.sort();
        out
    }
    fn read(roots: Vec<PathBuf>) -> Index {
        Index::read(roots, &LIMITS, &AtomicBool::new(false))
    }

    #[test]
    fn what_is_in_it() {
        let t = Folder::new("index");
        for file in [
            "docs/a b.txt", "docs/line\nbreak", "docs/sub/deep/x.PDF", "docs/.hidden", "docs/.git/config", "secret/key",
            "docs/closed/inside",
        ] {
            t.file(file);
        }
        fs::write(t.path("docs").join(OsStr::from_bytes(b"caf\xe9")), "").unwrap();
        // Out of the folder, in a circle, to nowhere.
        symlink(t.path("secret"), t.path("docs/out")).unwrap();
        symlink("..", t.path("docs/sub/up")).unwrap();
        symlink("loop", t.path("docs/loop")).unwrap();
        fs::set_permissions(t.path("docs/closed"), fs::Permissions::from_mode(0o000)).unwrap();
        let index = read(vec![t.path("docs"), t.path("none")]);
        fs::set_permissions(t.path("docs/closed"), fs::Permissions::from_mode(0o700)).unwrap();
        let want = [
            "docs/a b.txt", "docs/caf\\xe9", "docs/closed", "docs/line\\nbreak", "docs/loop", "docs/out", "docs/sub", "docs/sub/deep",
            "docs/sub/deep/x.PDF", "docs/sub/up",
        ];
        assert_eq!(all(&t, &index), want);
        assert_eq!((index.full, index.closed, index.roots.len()), (false, 1, 1));
        let titles: Vec<String> = index.entries.iter().map(|e| title(index.name(e))).collect();
        assert!(["linebreak", "caf\u{fffd}"].iter().all(|t| titles.iter().any(|o| o == t)), "{titles:?}");
        let deep = index.entries.iter().find(|e| index.name(e) == b"x.PDF").unwrap();
        assert_eq!((index.seen(deep), index.above(deep)), (&b"x.pdf"[..], vec!["deep".to_string(), "sub".into(), "docs".into()]));
    }

    #[test]
    fn chosen_folders_that_overlap() {
        let t = Folder::new("overlap");
        t.file("docs/work/plan");
        t.file("other/file");
        symlink(t.path("other"), t.path("link")).unwrap();
        // Work is in Docs, the link leads to Other: each name counts once.
        let index = read(["link", "docs", "docs/work", "other", "docs"].map(|f| t.path(f)).into());
        assert_eq!(all(&t, &index), ["docs/work", "docs/work/plan", "link/file"]);
        assert_eq!(index.roots.len(), 3);
    }

    /// In a namespace of its own, where this test may mount something. Nobody else sees it.
    #[test]
    fn stays_on_its_file_system() {
        let t = Folder::new("mount");
        t.file("docs/other/covered");
        t.file("docs/file");
        let script = format!(
            "mount -t tmpfs none '{0}/other' && touch '{0}/other/elsewhere' && exec \"$0\" index::tests::beside_a_mount --exact --ignored",
            t.path("docs").display()
        );
        let mut inside = std::process::Command::new("unshare");
        inside
            .args(["--user", "--map-root-user", "--mount", "sh", "-c", &script])
            .arg(std::env::current_exe().unwrap())
            .env("DOCS", t.path("docs"));
        let out = inside.output().expect("this test needs the program unshare");
        assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"), "{out:?}");
    }

    #[test]
    #[ignore]
    fn beside_a_mount() {
        let docs = PathBuf::from(std::env::var_os("DOCS").unwrap());
        assert!(docs.join("other/elsewhere").exists());
        let names = |root: PathBuf| {
            let index = read(vec![root]);
            let mut names: Vec<String> = index.entries.iter().map(|e| title(index.name(e))).collect();
            names.sort();
            names
        };
        assert_eq!(
            (names(docs.clone()), names(docs.join("other"))),
            (vec!["file".to_string(), "other".into()], vec!["elsewhere".to_string()])
        );
    }

    /// A folder that is exchanged for a link while the names are being read.
    #[test]
    fn no_link_on_the_way() {
        let t = Folder::new("way");
        t.file("docs/real/sub/a");
        t.file("elsewhere/sub/b");
        std::os::unix::fs::symlink(t.path("elsewhere"), t.path("docs/link")).unwrap();
        let docs = enter_chosen(&t.path("docs")).unwrap();
        assert!(below(&docs, Path::new("real/sub")).is_ok());
        for way in ["link/sub", "real/../link/sub", "../elsewhere/sub", "/"] {
            assert!(below(&docs, Path::new(way)).is_err(), "{way}");
        }
        let link = below(&docs, Path::new("link")).unwrap().1;
        assert!(openat(&link, ".", FOLDER, Mode::empty()).is_err(), "only the link itself, which nobody can look into");
    }

    #[test]
    fn has_a_limit() {
        let t = Folder::new("limit");
        for i in 0..30 {
            t.file(&format!("docs/{i:02}"));
        }
        t.file("docs/sub/deep");
        let with = |names, bytes| Index::read(vec![t.path("docs")], &Limits { names, bytes }, &AtomicBool::new(false));
        // 30 files, a folder and a file in it. What fits exactly is no reason to complain.
        assert_eq!([(32, 1000), (31, 1000)].map(|(n, b)| (with(n, b).entries.len(), with(n, b).full)), [(32, false), (31, true)]);
        let short = with(1000, 20);
        assert!(short.full && short.text.len() <= 20 && short.entries.len() >= 9);
        assert!(!all(&t, &with(31, 1000)).contains(&"docs/sub/deep".to_string()), "the deepest one goes first");
        assert!(Index::read(vec![t.path("docs")], &LIMITS, &AtomicBool::new(true)).entries.is_empty());
    }

    #[test]
    fn strange_names() {
        for (name, shown) in [
            (&b"a\tb"[..], "a    b"),
            (b"\n", "\\n"),
            (b"  ", "  "),
            ("\u{202e}fdp.exe".as_bytes(), "fdp.exe"),
            (b"\xff\xfe", "\u{fffd}\u{fffd}"),
        ] {
            assert_eq!(title(name), shown);
        }
        let mut index = Index::of(vec!["/r".into()]);
        assert!(index.add(0, "Größe.TXT".as_bytes(), false, &LIMITS) && index.add(0, "İ".repeat(127).as_bytes(), false, &LIMITS));
        assert_eq!((index.name(&index.entries[0]), index.seen(&index.entries[0])), ("Größe.TXT".as_bytes(), &b"grose.txt"[..]));
    }
}
