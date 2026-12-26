//! What is mounted, and room on the disks. Several folders can be on one disk, and with ZFS or btrfs several file systems share the same room: each counts
//! once.
use crate::ask::Question;
use crate::look::{Look, Pulse};
use crate::world::{World, bytes};
use rustix::fs::statvfs;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(3);
/// Always full, because they are made that way.
const PICTURES: [&str; 5] = ["squashfs", "iso9660", "udf", "erofs", "cramfs"];
/// On another computer. One that doesn't answer holds up whoever asks, perhaps for ever.
#[rustfmt::skip]
const FAR: [&str; 21] = [
    "nfs", "nfs4", "cifs", "smb3", "smbfs", "ceph", "afs", "coda", "9p", "lustre", "beegfs", "gpfs", "orangefs", "davfs", "fuse.sshfs", "fuse.rclone",
    "fuse.glusterfs", "fuse.s3fs", "fuse.davfs2", "fuse.curlftpfs", "fuse.juicefs",
];
/// So many links one path may lead through, as in the kernel.
const LINKS: usize = 40;
/// A list of mounts longer than this is cut off.
const LIST: u64 = 8 << 20;

#[derive(Debug, PartialEq)]
pub struct Mount {
    /// What is shared: a disk, or a pool. None: it has no room of its own, such as what is only in memory.
    pub disk: Option<String>,
    pub place: PathBuf,
    pub kind: String,
    /// The whole file system and not only a folder of it.
    whole: bool,
}

#[derive(Debug, PartialEq)]
pub struct Disk {
    pub kind: String,
    /// The shortest first.
    pub places: Vec<PathBuf>,
    pub free: u64,
    /// None: it isn't known, as for a ZFS pool when its program doesn't answer.
    pub size: Option<u64>,
}

impl Mount {
    /// A line of mountinfo: 36 35 98:0 /root /place options … - kind source options
    fn read(line: &[u8]) -> Option<Mount> {
        let middle = line.windows(3).position(|w| w == b" - ")?;
        let mut left = line[..middle].split(|b| *b == b' ').skip(2);
        let mut right = line[middle + 3..].split(|b| *b == b' ');
        let (number, root, place) = (left.next()?, left.next()?, plain(left.next()?));
        let text = |part: &[u8]| String::from_utf8_lossy(part).into_owned();
        let (kind, source) = (text(right.next()?), plain(right.next()?).to_string_lossy().into_owned());
        let disk = match kind.as_str() {
            "zfs" => Some(source.split('/').next().unwrap_or_default().to_string()),
            // Each part of one has another number, but the same disk.
            "btrfs" => Some(source),
            k if k == "fuse" || k.starts_with("fuse.") || PICTURES.contains(&k) || FAR.contains(&k) => None,
            _ => (source.starts_with("/dev/") && !source.starts_with("/dev/loop")).then(|| text(number)),
        };
        Some(Mount { disk: disk.map(|d| format!("{kind} {d}")), place: place.into(), kind, whole: root == b"/" })
    }

    pub fn far(&self) -> bool {
        FAR.contains(&self.kind.as_str())
    }
    /// Another program stands behind it, perhaps with another computer behind that. Touching the last kind can mount something.
    pub fn slow(&self) -> bool {
        self.far() || self.kind.starts_with("fuse") || self.kind == "autofs"
    }
    /// What is in it, if that can be known without looking: a part of a btrfs only knows about all of them together.
    pub fn used(&self, look: &Look) -> Option<u64> {
        if self.disk.is_none() || !self.whole || self.kind == "btrfs" {
            return None;
        }
        let place = self.place.clone();
        let room = look.quick(&self.place, move |_| statvfs(&place).ok())??;
        Some(room.f_blocks.saturating_sub(room.f_bfree).saturating_mul(room.f_frsize))
    }
}

/// Spaces and the like are written as \040.
fn plain(text: &[u8]) -> OsString {
    let (mut out, mut rest) = (vec![], text);
    while let Some((first, after)) = rest.split_first() {
        let code = rest.get(1..4).filter(|_| *first == b'\\').and_then(|r| u8::from_str_radix(std::str::from_utf8(r).ok()?, 8).ok());
        out.push(code.unwrap_or(*first));
        rest = if code.is_some() { &rest[4..] } else { after };
    }
    OsString::from_vec(out)
}

/// Everything that is mounted. The kernel tells it without asking any of them.
pub struct Mounts {
    all: Vec<Mount>,
    /// Which one is at a place.
    at: HashMap<PathBuf, usize>,
}

/// A path that is followed through its links.
pub struct Way {
    /// So far there are no more links.
    done: PathBuf,
    /// The last part comes first.
    rest: Vec<OsString>,
    links: usize,
}

impl Way {
    pub fn new(path: &Path) -> Way {
        Way { done: "/".into(), rest: parts(path), links: 0 }
    }
    /// What is left stays as it is written.
    pub fn end(self) -> PathBuf {
        self.rest.iter().rev().fold(self.done, |path, part| path.join(part))
    }
}

fn parts(path: &Path) -> Vec<OsString> {
    path.components().rev().map(|c| c.as_os_str().to_owned()).collect()
}

impl Mounts {
    pub fn read(world: &World) -> Mounts {
        let text = bytes(&world.at("proc/self/mountinfo"), LIST);
        let mut out = Mounts { all: vec![], at: HashMap::new() };
        for mount in text.split(|b| *b == b'\n').filter_map(Mount::read) {
            // What is mounted later over the same folder hides what was there.
            match out.at.get(&mount.place) {
                Some(at) => out.all[*at] = mount,
                None => {
                    out.at.insert(mount.place.clone(), out.all.len());
                    out.all.push(mount);
                }
            }
        }
        out
    }

    /// The mount that something is on, by its path alone.
    pub fn of(&self, path: &Path) -> Option<&Mount> {
        path.ancestors().find_map(|p| self.at(p))
    }
    /// Where that one is.
    pub fn place(&self, path: &Path) -> &Path {
        self.of(path).map_or(Path::new("/"), |m| &m.place)
    }
    pub fn at(&self, place: &Path) -> Option<&Mount> {
        Some(&self.all[*self.at.get(place)?])
    }
    pub fn far(&self) -> impl Iterator<Item = &Mount> {
        self.all.iter().filter(|m| m.far())
    }
    /// Mounts somewhere below this folder, by their way from there.
    pub fn below(&self, folder: &Path) -> Vec<PathBuf> {
        let way = |m: &Mount| m.place.strip_prefix(folder).ok().filter(|w| !w.as_os_str().is_empty()).map(Path::to_path_buf);
        self.all.iter().filter_map(way).collect()
    }

    /// Follows a path through its links. The kernel would do it in one step, and with it ask a computer that may not answer. Here nothing on another
    /// computer is touched: from there on, the path stays as it is written. Gives the place of a mount that has to be asked next and that `may` refuses,
    /// or None at the end.
    pub fn follow(&self, way: &mut Way, may: &dyn Fn(&Path) -> bool, pulse: &Pulse) -> Option<PathBuf> {
        while let Some(part) = way.rest.pop() {
            match Path::new(&part).components().next() {
                Some(Component::ParentDir) => drop(way.done.pop()),
                Some(Component::RootDir) => way.done = "/".into(),
                Some(Component::Normal(_)) => {
                    way.done.push(&part);
                    // Where something is mounted there is no link, and to look would mean to touch it.
                    if self.at(&way.done).is_some() || self.of(&way.done).is_some_and(Mount::slow) || way.links >= LINKS || !pulse.beat() {
                        continue;
                    }
                    if !may(self.place(&way.done)) {
                        let place = self.place(&way.done).into();
                        way.done.pop();
                        way.rest.push(part);
                        return Some(place);
                    }
                    if let Ok(to) = std::fs::read_link(&way.done) {
                        way.links += 1;
                        way.done.pop();
                        way.rest.extend(parts(&to));
                    }
                }
                _ => {}
            }
        }
        None
    }
    /// Where a path leads, or None when that is a place that may not answer. For a thread that looks already.
    pub fn near(&self, path: &Path, pulse: &Pulse) -> Option<PathBuf> {
        let mut way = Way::new(path);
        self.follow(&mut way, &|_| true, pulse);
        Some(way.end()).filter(|real| !self.of(real).is_some_and(Mount::slow))
    }

    /// The disks of this computer, the one of the home folder first, then the largest.
    pub fn disks(&self, look: &Look) -> Vec<Disk> {
        let mut names: Vec<&String> = self.all.iter().filter_map(|m| m.disk.as_ref()).collect();
        names.sort();
        names.dedup();
        let home = self.home(look);
        let mut disks: Vec<(bool, Disk)> =
            names.into_iter().filter_map(|name| Some((home == Some(name), self.disk(name, look)?))).collect();
        disks.sort_by_key(|(home, d)| (!home, std::cmp::Reverse(d.size.unwrap_or(d.free))));
        disks.into_iter().map(|d| d.1).collect()
    }
    /// The one that the home folder is on.
    pub fn home(&self, look: &Look) -> Option<&String> {
        self.of(&look.real(&look.world.home)?)?.disk.as_ref()
    }

    pub fn disk(&self, name: &String, look: &Look) -> Option<Disk> {
        let mut all: Vec<&Mount> = self.all.iter().filter(|m| m.disk.as_ref() == Some(name)).collect();
        all.sort_by_key(|m| (m.place.as_os_str().len(), &m.place));
        let first = all.first()?;
        let places: Vec<PathBuf> = all.iter().map(|m| m.place.clone()).collect();
        let try_all = places.clone();
        let room = look.quick(&first.place, move |pulse| try_all.iter().find_map(|p| statvfs(p).ok().filter(|_| pulse.beat())))??;
        let free = room.f_bavail.saturating_mul(room.f_frsize);
        // A file system in a pool only knows itself and what is free.
        let (free, size) = match first.kind.as_str() {
            "zfs" => pool(look, name).map_or((free, None), |(free, size)| (free, Some(size))),
            _ => (free, Some(room.f_blocks.saturating_mul(room.f_frsize))),
        };
        Some(Disk { kind: first.kind.clone(), places, free, size })
    }
}

/// Free and altogether. `zfs list` only reads.
fn pool(look: &Look, disk: &str) -> Option<(u64, u64)> {
    let name = disk.strip_prefix("zfs ").filter(|n| n.starts_with(|c: char| c.is_ascii_alphabetic()))?;
    let text = look.ask(Question::new("zfs", &["list", "-H", "-p", "-d", "0", "-o", "used,available", name], PATIENCE, 10_000))?;
    let (used, free) = text.trim().split_once('\t')?;
    let (used, free): (u64, u64) = (used.parse().ok()?, free.parse().ok()?);
    Some((free, used.checked_add(free)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};
    use std::sync::Arc;

    /// Lines of mountinfo for folders that are really there.
    fn world(t: &Folder, lines: &[(&str, &str, &str, &str, &str)]) -> Arc<World> {
        let line = |(number, root, place, kind, source): &(&str, &str, &str, &str, &str)| {
            let place = t.path(place);
            std::fs::create_dir_all(&place).unwrap();
            let place = place.display().to_string().replace(' ', "\\040");
            format!("36 35 {number} {root} {place} rw,noatime shared:1 - {kind} {source} rw\n")
        };
        t.file("proc/self/mountinfo", &(lines.iter().map(line).collect::<String>() + "odd line\n - \n1 2 3 4 - ext4 /dev/x\n"));
        Arc::new(t.world())
    }

    #[test]
    fn what_shares_its_room_counts_once() {
        let t = Folder::new("disks");
        let world = world(
            &t,
            &[
                ("0:1", "/", "", "zfs", "pool/root"),
                ("0:2", "/", "home", "zfs", "pool/home/all"),
                ("8:1", "/", "boot", "vfat", "/dev/sda1"),
                ("8:1", "/sub", "bound here", "vfat", "/dev/sda1"),
                ("0:3", "/@a", "a", "btrfs", "/dev/sdb1"),
                ("0:4", "/@b", "b", "btrfs", "/dev/sdb1"),
                ("0:5", "/", "tmp", "tmpfs", "tmpfs"),
                ("7:0", "/", "loop", "ext4", "/dev/loop0"),
                ("11:0", "/", "disc", "iso9660", "/dev/sr0"),
                ("0:6", "/", "far", "nfs4", "nas:/x"),
                // It says that it is a disk, but another program stands behind it.
                ("0:9", "/", "liar", "fuse.liar", "/dev/sdd1"),
                ("0:7", "/", "auto", "autofs", "systemd-1"),
                ("8:9", "/", "covered", "ext4", "/dev/sdc1"),
                ("0:8", "/", "covered", "tmpfs", "tmpfs"),
            ],
        );
        let out = output();
        let look = Look::new(&world, &out);
        let names = |d: &Disk| d.places.iter().map(|p| p.strip_prefix(t.path("")).unwrap().display().to_string()).collect::<Vec<_>>();
        let known = |out: &[Disk]| out.iter().map(|d| (d.kind.clone(), names(d), d.size.is_some())).collect::<Vec<_>>();
        let strings = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // The one with the home folder comes first. Without the program nobody knows how large the pool is.
        let mut found = known(&look.mounts.disks(&look));
        assert_eq!(found.remove(0), ("zfs".into(), strings(&["", "home"]), false));
        found.sort();
        assert_eq!(found, [("btrfs".into(), strings(&["a", "b"]), true), ("vfat".into(), strings(&["boot", "bound here"]), true)]);
        assert_eq!(look.mounts.far().map(|m| m.place.clone()).collect::<Vec<_>>(), [t.path("far")]);
        assert_eq!(look.mounts.of(&t.path("home/me/none")).unwrap().place, t.path("home"));
        let used = |place: &str| look.mounts.at(&t.path(place)).unwrap().used(&look).is_some();
        assert_eq!(["home", "boot", "bound here", "a", "far", "liar", "auto"].map(used), [true, true, false, false, false, false, false]);

        t.script("bin/zfs", "[ \"$*\" = 'list -H -p -d 0 -o used,available pool' ] && printf '300\\t700\\n'");
        let pool = look.mounts.disks(&look).remove(0);
        assert_eq!((pool.free, pool.size), (700, Some(1000)));
        t.script("bin/zfs", "echo '-\t-'");
        assert_eq!(look.mounts.disks(&look).remove(0).size, None);
    }

    fn root(t: &Folder) -> PathBuf {
        t.path("").components().collect()
    }

    #[test]
    fn a_path_leads_nowhere_near_another_computer() {
        let t = Folder::new("real");
        let world = world(&t, &[("8:1", "/", "", "ext4", "/dev/sda1"), ("0:6", "/", "far", "nfs4", "nas:/x")]);
        let mounts = Mounts::read(&world);
        let real = |path: &str| {
            let mut way = Way::new(&t.path(path));
            assert_eq!(mounts.follow(&mut way, &|_| true, &Pulse::default()), None);
            let real = way.end();
            real.strip_prefix(t.path("")).map(|p| p.display().to_string()).unwrap_or_else(|_| real.display().to_string())
        };
        t.file("a/b/file", "");
        t.link("a/b", "way");
        std::os::unix::fs::symlink("../way/./file", t.path("a/again")).unwrap();
        t.link("circle", "circle");
        // These two are there for this test. With a real one, looking at them could take for ever.
        t.link("a", "far/link");
        t.link("far/link", "to-far");
        assert_eq!(real("way/file"), "a/b/file");
        assert_eq!((real("a/again"), real("a/../way/../none/x")), ("a/b/file".into(), "a/none/x".into()));
        assert_eq!((real("to-far/b"), real("far/../a")), ("far/link/b".into(), "a".into()));
        assert!(real("circle").ends_with("circle"));
        assert_eq!(mounts.below(&t.path("")), [PathBuf::from("far")]);
        let near = |path: &str| mounts.near(&t.path(path), &Pulse::default()).is_some();
        assert_eq!(["way/file", "to-far/b", "far", "none"].map(near), [true, false, false, true]);
        // It stops before a mount that nobody has allowed, and goes on from there.
        let mut way = Way::new(&t.path("way/file"));
        assert_eq!(mounts.follow(&mut way, &|_| false, &Pulse::default()), Some("/".into()));
        assert_eq!(mounts.follow(&mut way, &|p| p == Path::new("/"), &Pulse::default()), Some(root(&t)));
        assert_eq!(mounts.follow(&mut way, &|_| true, &Pulse::default()), None);
        assert_eq!(way.end(), t.path("a/b/file"));
        assert!(mounts.of(&t.path("far/x")).unwrap().slow() && !mounts.of(&t.path("farther")).unwrap().slow());
    }

    #[test]
    fn odd_signs_in_a_name() {
        assert_eq!(plain(br"/a\040b\011c\\0\9"), "/a b\tc\\\\0\\9");
        let mount = Mount::read(b"1 2 0:5 / /a\xff\\012b rw - fuse.x  rw").unwrap();
        assert_eq!((mount.place.as_os_str().as_encoded_bytes(), mount.slow(), mount.disk), (&b"/a\xff\nb"[..], true, None));
        for odd in [&b""[..], b" - ", b"1 2 3 4 5", b"1 2 3 4 5 6 - ", b"1 2 3 4 - ext4 x"] {
            assert_eq!(Mount::read(odd).filter(|m| m.place.as_os_str().is_empty()), None, "{odd:?}");
        }
    }
}
