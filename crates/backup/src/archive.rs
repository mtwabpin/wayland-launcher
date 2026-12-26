//! The file itself: a `.tar.gz` that every file manager opens. Only plain files and folders go in and come out, and nothing in it is believed:
//! whoever made it may want to write somewhere else, fill the disk, or never come to an end.
//!
//! There is no library for this, because the simplest form of the format ("ustar") is a header of 512 bytes before each file, and what a
//! library does besides, such as links, owners and rights, is just what must not happen here.
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use std::collections::{BTreeSet, HashSet};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

const BLOCK: usize = 512;

/// What a file may hold at most.
#[derive(Clone, Copy)]
pub struct Limits {
    /// All of it together, unpacked.
    pub bytes: u64,
    pub files: usize,
    pub folders: usize,
    /// Folders in folders.
    pub depth: usize,
}
/// The log has 100 MB at most, and a plugin some more.
pub const LIMITS: Limits = Limits { bytes: 1 << 30, files: 20_000, folders: 4_000, depth: 16 };
/// Behind the end `tar` writes zeros, up to a round number.
const PADDING: u64 = 1 << 20;

type Stop<'a> = &'a dyn Fn() -> bool;

fn go_on(stop: Stop) -> Result<(), String> {
    if stop() { Err("it was stopped".into()) } else { Ok(()) }
}

// ---------- writing ----------

/// The files below this folder as names inside it, in order. No links and nothing else that isn't a file or a folder. The second list is
/// what doesn't fit into the format.
pub fn files(folder: &Path) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let (mut fit, mut left, mut todo) = (vec![], vec![], vec![PathBuf::new()]);
    while let Some(inside) = todo.pop() {
        let fail = |e: io::Error| format!("{}: {e}", folder.join(&inside).display());
        for entry in folder.join(&inside).read_dir().map_err(fail)? {
            let entry = entry.map_err(fail)?;
            let (kind, name) = (entry.file_type().map_err(fail)?, inside.join(entry.file_name()));
            if kind.is_dir() {
                todo.push(name);
            } else if kind.is_file() {
                if split(&name).is_some() { &mut fit } else { &mut left }.push(name);
            }
        }
    }
    fit.sort();
    left.sort();
    Ok((fit, left))
}

/// The two fields that a name has room in.
fn split(name: &Path) -> Option<(&str, &str)> {
    let name = name.to_str().filter(|n| !n.chars().any(char::is_control))?;
    if name.len() <= 100 {
        return Some(("", name));
    }
    name.match_indices('/').map(|(i, _)| (&name[..i], &name[i + 1..])).find(|(a, b)| a.len() <= 155 && b.len() <= 100)
}

/// Put these files of a folder into an archive. `at`: seconds since 1970.
pub fn pack(folder: &Path, files: &[PathBuf], to: impl Write, at: u64, stop: Stop) -> Result<(), String> {
    let mut out = GzEncoder::new(BufWriter::new(to), Compression::default());
    for name in files {
        let fail = |e: io::Error| format!("{}: {e}", name.display());
        let file = OpenOptions::new().read(true).custom_flags(NOFOLLOW).open(folder.join(name)).map_err(fail)?;
        let size = file.metadata().map_err(fail)?.len();
        let (prefix, short) = split(name).ok_or_else(|| format!("{}: this name is too long", name.display()))?;
        out.write_all(&header(prefix, short, size, at)).map_err(fail)?;
        copy(&mut file.take(size), &mut out, size, stop).map_err(|e| format!("{}: {e}", name.display()))?;
        out.write_all(&[0; BLOCK][..rest(size)]).map_err(fail)?;
    }
    let end = |e: io::Error| e.to_string();
    out.write_all(&[0; 2 * BLOCK]).map_err(end)?;
    out.finish().and_then(|mut out| out.flush()).map_err(end)
}

/// O_NOFOLLOW and, so that a named pipe doesn't hold us up, O_NONBLOCK.
const NOFOLLOW: i32 = (rustix::fs::OFlags::NOFOLLOW.bits() | rustix::fs::OFlags::NONBLOCK.bits()) as i32;

/// Exactly `size` bytes.
fn copy(from: &mut impl Read, to: &mut impl Write, size: u64, stop: Stop) -> Result<(), String> {
    let (mut buffer, mut left) = (vec![0; 64 << 10], size);
    while left > 0 {
        go_on(stop)?;
        let n = (buffer.len() as u64).min(left) as usize;
        from.read_exact(&mut buffer[..n]).map_err(broken)?;
        to.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        left -= n as u64;
    }
    Ok(())
}

/// From the end of a file to the next header.
fn rest(size: u64) -> usize {
    (BLOCK - (size % BLOCK as u64) as usize) % BLOCK
}

fn header(prefix: &str, name: &str, size: u64, at: u64) -> [u8; BLOCK] {
    let mut h = [0; BLOCK];
    let mut put = |at: usize, text: &str| h[at..at + text.len()].copy_from_slice(text.as_bytes());
    put(0, name);
    put(100, "0000600");
    put(108, "0000000");
    put(116, "0000000");
    put(124, &format!("{size:011o}"));
    put(136, &format!("{:011o}", at.min((1 << 33) - 1)));
    put(148, "        ");
    put(156, "0");
    put(257, "ustar\x0000");
    put(345, prefix);
    let sum = format!("{:06o}\0 ", sum(&h));
    h[148..156].copy_from_slice(sum.as_bytes());
    h
}

/// All bytes of a header, with spaces where the sum itself is.
fn sum(h: &[u8; BLOCK]) -> u32 {
    h.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u32::from(*b) }).sum()
}

// ---------- reading ----------

fn broken(e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::UnexpectedEof => "the file ends in the middle".into(),
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => format!("the file is damaged, or isn't a .tar.gz ({e})"),
        _ => e.to_string(),
    }
}

struct Head {
    name: PathBuf,
    folder: bool,
    size: u64,
}

/// A name that stays below the folder it is unpacked into, whatever it says.
fn inside(name: &str, depth: usize) -> Option<PathBuf> {
    let path: PathBuf = Path::new(name)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let fits = !name.chars().any(char::is_control) && path.components().count() <= depth && path.iter().all(|n| n.len() <= 255);
    fits.then_some(path)
}

/// The next header, or None at the end.
fn next(from: &mut impl Read, limits: &Limits) -> Result<Option<Head>, String> {
    let mut h = [0; BLOCK];
    from.read_exact(&mut h).map_err(broken)?;
    if h == [0; BLOCK] {
        return Ok(None);
    }
    let text = |at: usize, len: usize| h[at..at + len].split(|b| *b == 0).next().unwrap_or_default();
    let number = |at: usize, len: usize| {
        let digits = std::str::from_utf8(text(at, len)).ok()?.trim();
        u64::from_str_radix(digits, 8).ok().filter(|_| !digits.starts_with('+'))
    };
    if number(148, 8) != Some(u64::from(sum(&h))) || &h[257..262] != b"ustar" {
        return Err("the file is damaged, or isn't a backup".into());
    }
    let name = [text(345, 155), text(0, 100)].map(|part| std::str::from_utf8(part).ok());
    let name = match name {
        [Some(""), Some(name)] => name.to_string(),
        [Some(prefix), Some(name)] => format!("{prefix}/{name}"),
        _ => return Err("the name of a file in it isn't UTF-8 text".into()),
    };
    let shown = || launcher_core::entry::clean(&name).chars().take(80).collect::<String>();
    let folder = match h[156] {
        b'0' | 0 => false,
        b'5' => true,
        b'1' | b'2' => return Err(format!("“{}” in it is a link, and a backup has none", shown())),
        _ => {
            return Err("it holds something else than plain files. If you packed it yourself, use “tar --format=ustar”".into());
        }
    };
    let size = number(124, 12).ok_or("the file is damaged: a size in it makes no sense")?;
    let name = inside(&name, limits.depth).ok_or_else(|| format!("“{}” in it is no name that a backup would have", shown()))?;
    Ok(Some(Head { name, folder, size: if folder { 0 } else { size } }))
}

/// Unpack what somebody `wants` of it into an empty folder that only we can reach, or fail. Then the caller deletes what is there. Returns the
/// folders of what nobody wants, by the first two names.
pub fn unpack(from: File, into: &Path, limits: Limits, wants: &dyn Fn(&Path) -> bool, stop: Stop) -> Result<BTreeSet<PathBuf>, String> {
    let mut from = GzDecoder::new(BufReader::new(from));
    let (mut bytes, mut count, mut other) = (0u64, 0, BTreeSet::new());
    // A name of a few letters can have many folders in it, and each takes far longer to make and to delete than to read.
    let mut folders = HashSet::from([into.to_path_buf()]);
    let mut folder = |path: &Path| {
        let new: Vec<&Path> = path.ancestors().take_while(|p| !folders.contains(*p)).collect();
        if folders.len() + new.len() > limits.folders + 1 {
            return Err(format!("it holds more than {} folders, which no backup does", limits.folders));
        }
        for path in new.into_iter().rev() {
            DirBuilder::new().mode(0o700).create(path).map_err(|e| e.to_string())?;
            folders.insert(path.into());
        }
        Ok(())
    };
    while let Some(head) = next(&mut from, &limits)? {
        go_on(stop)?;
        (bytes, count) = (bytes.saturating_add(head.size), count + 1);
        if bytes > limits.bytes {
            return Err(format!("it holds more than {} MB, which no backup does", limits.bytes >> 20));
        }
        if count > limits.files {
            return Err(format!("it holds more than {} files, which no backup does", limits.files));
        }
        // Those for the files are made with them, and an empty one says nothing.
        if head.folder {
            continue;
        }
        if wants(&head.name) {
            let to = into.join(&head.name);
            folder(to.parent().unwrap_or(into))?;
            // A name that comes twice fails here. Links can't be there, because only this function writes into the folder.
            let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&to);
            let mut file = file.map_err(|e| format!("“{}”: {e}", head.name.display()))?;
            copy(&mut from, &mut file, head.size, stop)?;
        } else {
            let place: PathBuf = head.name.parent().unwrap_or(Path::new("")).components().take(2).collect();
            if other.len() < 100 {
                other.insert(place);
            }
            copy(&mut from, &mut io::sink(), head.size, stop)?;
        }
        from.read_exact(&mut [0; BLOCK][..rest(head.size)]).map_err(broken)?;
    }
    // Read on to the end, where the checksum of the whole file is.
    let (mut left, mut buffer) = (PADDING, [0; 4096]);
    loop {
        let n = from.read(&mut buffer).map_err(broken)?;
        if n == 0 {
            return Ok(other);
        }
        left = left.checked_sub(n as u64).filter(|_| buffer[..n].iter().all(|b| *b == 0)).ok_or("there is something behind its end")?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::fs;

    const GO: Stop = &|| false;
    const ALL: &dyn Fn(&Path) -> bool = &|_| true;

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut out = GzEncoder::new(vec![], Compression::fast());
        out.write_all(data).unwrap();
        out.finish().unwrap()
    }
    /// An archive with one header, changed by hand and with a sum that fits again.
    fn odd(name: &str, data: &[u8], change: impl Fn(&mut [u8; BLOCK])) -> Vec<u8> {
        let mut h = header("", name, data.len() as u64, 0);
        change(&mut h);
        let new = format!("{:06o}\0 ", sum(&h));
        h[148..156].copy_from_slice(new.as_bytes());
        [&h, data, &vec![0; rest(data.len() as u64)]].concat()
    }
    fn open(t: &Folder, tar: &[u8], limits: Limits) -> Result<PathBuf, String> {
        let into = t.path("into");
        let _ = fs::remove_dir_all(&into);
        fs::create_dir(&into).unwrap();
        fs::write(t.path("x.tar.gz"), gz(tar)).unwrap();
        unpack(File::open(t.path("x.tar.gz")).unwrap(), &into, limits, ALL, GO).map(|_| into)
    }

    #[test]
    fn what_goes_in_comes_out() {
        let t = Folder::new("archive");
        let deep = format!("top/{}/{}", "d".repeat(90), "f".repeat(90));
        let all = [
            ("top/about.json", "{}".to_string()),
            (&deep, "x".repeat(BLOCK)),
            ("top/empty", String::new()),
            ("top/ä ö", "y".repeat(100_000)),
        ];
        for (name, text) in &all {
            t.file(&format!("from/{name}"), text);
        }
        t.file(&format!("from/top/{}", "z".repeat(150)), "too long");
        std::os::unix::fs::symlink("/etc/passwd", t.path("from/top/link")).unwrap();
        let (files, left) = files(&t.path("from")).unwrap();
        assert_eq!((files.len(), left.len(), files[0].to_str()), (4, 1, Some("top/about.json")));
        pack(&t.path("from"), &files, File::create(t.path("a.tar.gz")).unwrap(), 1_800_000_000, GO).unwrap();
        fs::create_dir(t.path("to")).unwrap();
        unpack(File::open(t.path("a.tar.gz")).unwrap(), &t.path("to"), LIMITS, ALL, GO).unwrap();
        for (name, text) in &all {
            assert_eq!(&fs::read_to_string(t.path("to").join(name)).unwrap(), text);
        }
        assert_eq!(super::files(&t.path("to")).unwrap().0, files);
        // Cut off, with one wrong byte, or stopped.
        let whole = fs::read(t.path("a.tar.gz")).unwrap();
        for at in [0, 5, whole.len() / 2, whole.len() - 1] {
            fs::write(t.path("cut"), &whole[..at]).unwrap();
            fs::create_dir(t.path("cut to")).unwrap();
            unpack(File::open(t.path("cut")).unwrap(), &t.path("cut to"), LIMITS, ALL, GO).unwrap_err();
            fs::remove_dir_all(t.path("cut to")).unwrap();
        }
        let mut wrong = whole.clone();
        *wrong.last_mut().unwrap() ^= 1;
        wrong[whole.len() - 6] ^= 1;
        fs::write(t.path("wrong"), &wrong).unwrap();
        fs::create_dir(t.path("wrong to")).unwrap();
        assert!(unpack(File::open(t.path("wrong")).unwrap(), &t.path("wrong to"), LIMITS, ALL, GO).unwrap_err().contains("damaged"));
        assert!(pack(&t.path("from"), &files, io::sink(), 0, &|| true).unwrap_err().contains("stopped"));
    }

    /// `tar` itself is the judge of whether others can read it.
    #[test]
    fn tar_reads_it_and_is_read() {
        let t = Folder::new("archive-tar");
        t.file("from/top/about.json", "{}");
        t.file("from/top/core/themes/mine.toml", "light = true");
        pack(&t.path("from"), &files(&t.path("from")).unwrap().0, File::create(t.path("a.tar.gz")).unwrap(), 1, GO).unwrap();
        let tar = |args: &[&str]| std::process::Command::new("tar").current_dir(t.path("")).args(args).output();
        let Ok(list) = tar(&["-tzf", "a.tar.gz"]) else { return };
        assert_eq!(String::from_utf8(list.stdout).unwrap(), "top/about.json\ntop/core/themes/mine.toml\n");
        assert!(tar(&["--format=ustar", "-C", "from", "-czf", "b.tar.gz", "."]).unwrap().status.success());
        fs::create_dir(t.path("to")).unwrap();
        unpack(File::open(t.path("b.tar.gz")).unwrap(), &t.path("to"), LIMITS, ALL, GO).unwrap();
        assert_eq!(fs::read_to_string(t.path("to/top/core/themes/mine.toml")).unwrap(), "light = true");
    }

    #[test]
    fn nothing_gets_out_of_its_folder() {
        let t = Folder::new("archive-hostile");
        let end = [0; 2 * BLOCK];
        let plain = |name: &str| [odd(name, b"evil", |_| {}), end.to_vec()].concat();
        assert!(open(&t, &plain("a/b"), LIMITS).unwrap().join("a/b").is_file());
        assert!(open(&t, &plain("./a//b"), LIMITS).unwrap().join("a/b").is_file());
        for name in ["../x", "a/../../x", "/tmp/x", "a/..", "..", "", ".", "a\nb", "a\x1b[31m"] {
            let e = open(&t, &plain(name), LIMITS).unwrap_err();
            assert!(!e.chars().any(char::is_control), "{e}");
        }
        assert!(!t.path("x").exists());
        // A prefix that begins the path anew, links, devices, pipes, long names of GNU, and a folder that is a file.
        let prefix = |h: &mut [u8; BLOCK]| h[345..350].copy_from_slice(b"/tmp\0");
        assert!(open(&t, &[odd("x", b"", prefix), end.to_vec()].concat(), LIMITS).is_err());
        for kind in *b"1234567LKxgS" {
            if kind != b'5' {
                let e = open(&t, &[odd("x", b"", |h| h[156] = kind), end.to_vec()].concat(), LIMITS).unwrap_err();
                assert!(e.contains("link") || e.contains("plain files"), "{e}");
            }
        }
        assert!(open(&t, &[odd("a", b"1", |_| {}), plain("a/b")].concat(), LIMITS).is_err());
        assert!(open(&t, &[odd("a", b"1", |_| {}), plain("a")].concat(), LIMITS).is_err(), "twice");
        // Numbers that lie.
        for size in ["77777777777", "-0000000001", "+0000000001", "           ", "1x         "] {
            let lies = |h: &mut [u8; BLOCK]| h[124..135].copy_from_slice(size.as_bytes());
            assert!(open(&t, &[odd("a", b"1", lies), end.to_vec()].concat(), LIMITS).is_err(), "{size}");
        }
        let big = |h: &mut [u8; BLOCK]| h[124..136].copy_from_slice(&[0xff; 12]);
        assert!(open(&t, &[odd("a", b"1", big), end.to_vec()].concat(), LIMITS).is_err());
        // Nothing there, no end, or more behind it.
        assert!(open(&t, &[], LIMITS).is_err() && open(&t, &odd("a", b"1", |_| {}), LIMITS).is_err());
        assert!(open(&t, &[plain("a"), b"more".to_vec()].concat(), LIMITS).unwrap_err().contains("behind"));
        assert!(open(&t, &[plain("a"), vec![0; 2 << 20]].concat(), LIMITS).unwrap_err().contains("behind"));
    }

    #[test]
    fn a_small_file_does_not_become_a_large_one() {
        let t = Folder::new("archive-bomb");
        let small = Limits { bytes: 1 << 20, files: 50, folders: 50, depth: 4 };
        let bomb = [odd("a", &vec![0; 2 << 20], |_| {}), vec![0; 1024]].concat();
        assert!(open(&t, &bomb, small).unwrap_err().contains("MB"));
        assert_eq!(fs::read_dir(t.path("into")).unwrap().count(), 0, "nothing of it was written");
        let many: Vec<u8> = (0..60).flat_map(|i| odd(&i.to_string(), b"", |_| {})).collect();
        assert!(open(&t, &many, small).unwrap_err().contains("files"));
        assert!(open(&t, &[odd("a/b/c/d/e", b"", |_| {}), vec![0; 1024]].concat(), small).is_err());
    }

    /// Folders cost more than anything else: a file of 44 KB took two minutes.
    #[test]
    fn a_few_names_do_not_become_many_folders() {
        let t = Folder::new("archive-folders");
        let few = Limits { folders: 20, ..LIMITS };
        let deep = |n: usize| (0..n).flat_map(|i| odd(&format!("{i}/a/b/c/x"), b"", |_| {})).chain([0; 2 * BLOCK]).collect::<Vec<_>>();
        assert!(open(&t, &deep(5), few).is_ok(), "20 of them");
        assert!(open(&t, &deep(6), few).unwrap_err().contains("more than 20 folders"));
        let inside = |at: &Path| fs::read_dir(at).unwrap().count();
        assert_eq!(inside(&t.path("into")), 5);
        // Folders without anything in them aren't made, and neither is what nobody asked for.
        let empty: Vec<u8> = (0..60).flat_map(|i| odd(&format!("{i}/"), b"", |h| h[156] = b'5')).chain([0; 2 * BLOCK]).collect();
        assert_eq!(inside(&open(&t, &empty, few).unwrap()), 0);
        fs::write(t.path("x.tar.gz"), gz(&deep(6))).unwrap();
        let wants = |p: &Path| p.starts_with("3");
        let other = unpack(File::open(t.path("x.tar.gz")).unwrap(), &t.path("into"), few, &wants, GO).unwrap();
        assert_eq!((inside(&t.path("into")), other.len(), other.contains(Path::new("5/a"))), (1, 5, true));
    }
}
