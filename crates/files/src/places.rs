//! Which folders to look in.
use rustix::fs::{AtFlags, Mode, OFlags, StatxFlags, open, statx};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Places {
    pub home: PathBuf,
    /// ~/.config
    pub config: PathBuf,
}

/// Their names in user-dirs.dirs, and what they are called when there is no such file.
const OWN: [(&str, &str); 6] = [
    ("DOCUMENTS", "Documents"),
    ("DOWNLOAD", "Downloads"),
    ("PICTURES", "Pictures"),
    ("MUSIC", "Music"),
    ("VIDEOS", "Videos"),
    ("DESKTOP", "Desktop"),
];

impl Places {
    pub fn current() -> Places {
        let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = dir("HOME").unwrap_or_default();
        Places { config: dir("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")), home }
    }

    /// The ones from the settings, or else the user's own. Only names: this looks at none of them.
    pub fn folders(&self, chosen: Option<&[String]>) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = match chosen {
            Some(all) => {
                all.iter().map(|f| f.strip_prefix('~').map_or(f.into(), |rest| self.home.join(rest.trim_start_matches('/')))).collect()
            }
            None => self.own(),
        };
        // Relative without a home.
        out.retain(|f| f.is_absolute());
        let mut seen = vec![];
        out.retain(|f| {
            !seen.contains(f) && {
                seen.push(f.clone());
                true
            }
        });
        out
    }

    /// From xdg-user-dirs. A folder that is switched off there points to the home folder, which is far more than anybody means by "Documents".
    fn own(&self) -> Vec<PathBuf> {
        let file = self.config.join("user-dirs.dirs");
        let text = if file.is_file() { fs::read_to_string(file).unwrap_or_default() } else { String::new() };
        let folder = |(key, name): &(&str, &str)| {
            let start = format!("XDG_{key}_DIR=");
            let value =
                text.lines().rev().find_map(|l| l.trim().strip_prefix(&start)).map(|v| v.trim().trim_matches('"').replace("\\", ""));
            match value.as_deref().map(|v| (v, v.strip_prefix("$HOME"))) {
                None => self.home.join(name),
                Some((_, Some(rest))) => self.home.join(rest.trim_start_matches('/')),
                Some((path, None)) => path.into(),
            }
        };
        OWN.iter().map(folder).filter(|f| !self.home.starts_with(f)).collect()
    }

    /// Which of the usual folders to read, and which are far away: nobody asked for those, so they wait until somebody writes them into the
    /// settings. One that leads to the whole home folder in some way is left out, too.
    pub fn near(&self, folders: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mounts = Mounts(fs::read_to_string("/proc/self/mountinfo").unwrap_or_default());
        let (far, near): (Vec<PathBuf>, Vec<PathBuf>) = folders.into_iter().partition(|f| mount_of(f).is_some_and(|id| mounts.is_far(id)));
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
        let home = real(&self.home);
        (near.into_iter().filter(|f| !home.starts_with(real(f))).collect(), far)
    }

    /// For the user to read: "~/Documents".
    pub fn short(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}

/// The number of the mount that this folder is on. Asks only this computer, and mounts nothing.
fn mount_of(folder: &Path) -> Option<u64> {
    let at = open(folder, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()).ok()?;
    let stat = statx(&at, "", AtFlags::EMPTY_PATH | AtFlags::STATX_DONT_SYNC, StatxFlags::MNT_ID).ok()?;
    Some(stat.stx_mnt_id)
}

/// /proc/self/mountinfo
struct Mounts(String);

/// In the network, inside another program, or mounted when somebody looks.
const FAR: [&str; 9] = ["nfs", "nfs4", "cifs", "smb3", "ceph", "afs", "9p", "autofs", "fuse"];

impl Mounts {
    /// On a network, or on a disk that comes and goes.
    fn is_far(&self, mount: u64) -> bool {
        self.0.lines().any(|line| {
            let (Some((left, right)), Some((id, _))) = (line.split_once(" - "), line.split_once(' ')) else { return false };
            let (place, kind) = (left.split(' ').nth(4).unwrap_or_default(), right.split(' ').next().unwrap_or_default());
            id.parse() == Ok(mount)
                && (FAR.contains(&kind) || kind.starts_with("fuse.") || ["/run/media/", "/media/"].iter().any(|p| place.starts_with(p)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn whose_folders() {
        let t = Folder::new("places");
        let places = Places { home: t.path("home"), config: t.path("config") };
        fs::create_dir_all(t.path("home/Papers")).unwrap();
        fs::create_dir_all(t.path("config")).unwrap();
        let own = |text: &str| {
            fs::write(t.path("config/user-dirs.dirs"), text).unwrap();
            let (near, far) = places.near(places.folders(None));
            assert!(far.is_empty());
            near.iter().map(|f| places.short(f)).collect::<Vec<_>>()
        };
        let usual = ["~/Documents", "~/Downloads", "~/Pictures", "~/Music", "~/Videos", "~/Desktop"];
        assert_eq!(places.folders(None), usual.map(|f| t.path("home").join(&f[2..])));
        assert_eq!(own("# made\nnonsense"), usual);
        std::os::unix::fs::symlink(t.path("home"), t.path("home/Self")).unwrap();
        // Switched off, a folder above the home folder, a way around, and a link: none of them brings in the whole home folder.
        let odd = "XDG_DESKTOP_DIR=\"$HOME/\"\nXDG_MUSIC_DIR=\"/\"\nXDG_VIDEOS_DIR=\"$HOME/Papers/..\"\nXDG_PICTURES_DIR=\"$HOME/Self\"\n";
        assert_eq!(own(odd), ["~/Documents", "~/Downloads"]);
        assert_eq!(
            own(
                "XDG_DOCUMENTS_DIR=\"$HOME/Papers\"\n XDG_DOWNLOAD_DIR=\"/data/a \\$b\"\nXDG_PICTURES_DIR=\"$HOME/Papers\"\nXDG_MUSIC_DIR=\"music\""
            )[..3],
            ["~/Papers", "/data/a $b", "~/Videos"]
        );
        let chosen = ["~", "~/A b", "/data", "~/A b", "~//x"].map(String::from);
        assert_eq!(places.folders(Some(&chosen)), [t.path("home"), t.path("home/A b"), "/data".into(), t.path("home/x")]);
        assert_eq!(places.folders(Some(&[])), Vec::<PathBuf>::new());
        assert_eq!(places.short(&t.path("home")), "~");
        assert!(Places { home: "".into(), config: "".into() }.folders(None).is_empty());
    }

    #[test]
    fn far_away() {
        let mounts = Mounts(
            "22 1 0:21 / / rw,relatime shared:1 - zfs pool/root rw\n31 22 0:40 / /data/a\\040b rw - nfs4 nas:/x rw\n32 22 0:41 / /data/c rw - fuse.sshfs x: rw\n\
             33 22 8:17 / /run/media/somebody/STICK rw shared:9 - vfat /dev/sdb1 rw\n34 22 0:42 / /data/d rw - autofs systemd-1 rw\n35 22 8:33 / /data/e rw - fuseblk /dev/sdc1 rw\nodd"
                .into(),
        );
        assert_eq!([22, 31, 32, 33, 34, 35, 3].map(|id| mounts.is_far(id)), [false, true, true, true, true, false, false]);
        let real = Mounts(fs::read_to_string("/proc/self/mountinfo").unwrap());
        let root = mount_of(Path::new("/proc")).unwrap();
        assert!(real.0.lines().any(|l| l.starts_with(&format!("{root} ")) && l.contains(" /proc ")), "the numbers are the same ones");
    }
}
