//! Room on the disks. Several folders can be on one disk, and with ZFS or btrfs several file systems share the same room: each counts once.
use crate::world::World;
use launcher_core::Output;
use rustix::fs::statvfs;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(3);
/// Always full, because they are made that way.
const PICTURES: [&str; 5] = ["squashfs", "iso9660", "udf", "erofs", "cramfs"];
/// On another computer. One that doesn't answer would hold up whoever asks, perhaps for ever.
const FAR: [&str; 9] = ["nfs", "nfs4", "cifs", "smb3", "ceph", "afs", "9p", "fuse.sshfs", "fuse.rclone"];

#[derive(Debug, PartialEq)]
pub struct Mount {
    /// What is shared: a disk, or a pool.
    pub disk: String,
    pub place: PathBuf,
    pub kind: String,
    /// The whole file system and not only a folder of it.
    pub whole: bool,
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

/// What is mounted and has room of its own: no loops, nothing that is only in memory.
pub fn mounts(world: &World) -> Vec<Mount> {
    let text = world.read("proc/self/mountinfo");
    let mut out: Vec<Mount> = vec![];
    for line in text.lines() {
        // 36 35 98:0 /root /place options … - kind source options
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let (left, right): (Vec<&str>, Vec<&str>) = (left.split(' ').collect(), right.split(' ').collect());
        let (Some(number), Some(root), Some(place), Some(kind), Some(source)) =
            (left.get(2).copied(), left.get(3).copied(), left.get(4).copied(), right.first().copied(), right.get(1).copied())
        else {
            continue;
        };
        let place = plain(place);
        // What is mounted later over the same folder hides what was there.
        out.retain(|m| m.place != place);
        let disk = match kind {
            "zfs" => source.split('/').next().unwrap_or_default(),
            // Each part of one has another number, but the same disk.
            "btrfs" => source,
            kind if FAR.contains(&kind) => source,
            kind if source.starts_with("/dev/") && !source.starts_with("/dev/loop") && !PICTURES.contains(&kind) => number,
            _ => continue,
        };
        out.push(Mount { disk: format!("{kind} {disk}"), place, kind: kind.to_string(), whole: root == "/" });
    }
    out
}

impl Mount {
    pub fn far(&self) -> bool {
        FAR.contains(&self.kind.as_str())
    }
    /// What is in it, if that can be known without looking: a part of a btrfs only knows about all of them together.
    pub fn used(&self) -> Option<u64> {
        let room = (!self.far() && self.whole && self.kind != "btrfs").then(|| statvfs(&self.place).ok())??;
        Some(room.f_blocks.saturating_sub(room.f_bfree).saturating_mul(room.f_frsize))
    }
}

/// Spaces and the like are written as \040.
fn plain(text: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let (mut out, mut rest) = (vec![], text.as_bytes());
    while let Some((first, after)) = rest.split_first() {
        let code = rest.get(1..4).filter(|_| *first == b'\\').and_then(|r| u8::from_str_radix(std::str::from_utf8(r).ok()?, 8).ok());
        out.push(code.unwrap_or(*first));
        rest = if code.is_some() { &rest[4..] } else { after };
    }
    std::ffi::OsString::from_vec(out).into()
}

/// The disks of this computer, the one of the home folder first, then the largest.
pub fn disks(world: &World, mounts: &[Mount], out: &Output) -> Vec<Disk> {
    let mut names: Vec<&str> = mounts.iter().filter(|m| !m.far()).map(|m| m.disk.as_str()).collect();
    names.sort();
    names.dedup();
    let home = of(mounts, &world.home).map(|m| m.disk.as_str());
    let mut disks: Vec<(bool, Disk)> = names
        .into_iter()
        .filter_map(|name| {
            let mut all: Vec<&Mount> = mounts.iter().filter(|m| m.disk == name).collect();
            all.sort_by_key(|m| (m.place.as_os_str().len(), m.place.clone()));
            let room = all.iter().find_map(|m| statvfs(&m.place).ok())?;
            let kind = all[0].kind.clone();
            let free = room.f_bavail.saturating_mul(room.f_frsize);
            // A file system in a pool only knows itself and what is free.
            let (free, size) = match kind.as_str() {
                "zfs" => pool(world, name, out).map_or((free, None), |(free, size)| (free, Some(size))),
                _ => (free, Some(room.f_blocks.saturating_mul(room.f_frsize))),
            };
            Some((home == Some(name), Disk { kind, places: all.into_iter().map(|m| m.place.clone()).collect(), free, size }))
        })
        .collect();
    disks.sort_by_key(|(home, d)| (!home, std::cmp::Reverse(d.size.unwrap_or(d.free))));
    disks.into_iter().map(|d| d.1).collect()
}

/// The mount that a folder is on.
pub fn of<'a>(mounts: &'a [Mount], folder: &Path) -> Option<&'a Mount> {
    let real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    mounts.iter().filter(|m| real.starts_with(&m.place)).max_by_key(|m| m.place.as_os_str().len())
}

/// Free and altogether. `zfs list` only reads.
fn pool(world: &World, disk: &str, out: &Output) -> Option<(u64, u64)> {
    let args = ["list", "-H", "-p", "-d", "0", "-o", "used,available", disk.strip_prefix("zfs ")?].map(OsStr::new);
    let text = world.ask.ask("zfs", &args, PATIENCE, out)?;
    let (used, free) = text.trim().split_once('\t')?;
    let (used, free): (u64, u64) = (used.parse().ok()?, free.parse().ok()?);
    Some((free, used.checked_add(free)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};

    /// Lines of mountinfo for folders that are really there.
    fn world(t: &Folder, lines: &[(&str, &str, &str, &str, &str)]) -> World {
        let line = |(number, root, place, kind, source): &(&str, &str, &str, &str, &str)| {
            let place = t.path(place);
            std::fs::create_dir_all(&place).unwrap();
            let place = place.display().to_string().replace(' ', "\\040");
            format!("36 35 {number} {root} {place} rw,noatime shared:1 - {kind} {source} rw\n")
        };
        t.file("proc/self/mountinfo", &(lines.iter().map(line).collect::<String>() + "odd line\n - \n"));
        t.world()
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
                ("0:7", "/", "auto", "autofs", "systemd-1"),
                ("8:9", "/", "covered", "ext4", "/dev/sdc1"),
                ("0:8", "/", "covered", "tmpfs", "tmpfs"),
            ],
        );
        let all = mounts(&world);
        let names = |d: &Disk| d.places.iter().map(|p| p.strip_prefix(t.path("")).unwrap().display().to_string()).collect::<Vec<_>>();
        let known = |out: &[Disk]| out.iter().map(|d| (d.kind.clone(), names(d), d.size.is_some())).collect::<Vec<_>>();
        let strings = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // The one with the home folder comes first. Without the program nobody knows how large the pool is.
        let mut found = known(&disks(&world, &all, &output()));
        assert_eq!(found.remove(0), ("zfs".into(), strings(&["", "home"]), false));
        found.sort();
        assert_eq!(found, [("btrfs".into(), strings(&["a", "b"]), true), ("vfat".into(), strings(&["boot", "bound here"]), true)]);
        assert_eq!(all.iter().filter(|m| m.far()).map(|m| m.disk.as_str()).collect::<Vec<_>>(), ["nfs4 nas:/x"]);
        assert_eq!(of(&all, &t.path("home/me/none")).unwrap().place, t.path("home"));
        let used = |place: &str| all.iter().find(|m| m.place == t.path(place)).unwrap().used().is_some();
        assert_eq!(["home", "boot", "bound here", "a", "far"].map(used), [true, true, false, false, false]);

        t.script("bin/zfs", "[ \"$*\" = 'list -H -p -d 0 -o used,available pool' ] && printf '300\\t700\\n'");
        let pool = disks(&world, &all, &output()).remove(0);
        assert_eq!((pool.free, pool.size), (700, Some(1000)));
        t.script("bin/zfs", "echo '-\t-'");
        assert_eq!(disks(&world, &all, &output()).remove(0).size, None);
    }

    #[test]
    fn odd_signs_in_a_name() {
        assert_eq!(plain(r"/a\040b\011c\\0\9"), PathBuf::from("/a b\tc\\\\0\\9"));
    }
}
