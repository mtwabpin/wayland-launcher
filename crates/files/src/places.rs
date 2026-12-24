//! Which folders to look in.
use std::fs;
use std::path::{Path, PathBuf};

pub struct Places {
    pub home: PathBuf,
    /// ~/.config
    pub config: PathBuf,
}

/// Their names in user-dirs.dirs, and what they are called when there is no such file.
const OWN: [(&str, &str); 6] = [
    ("DOCUMENTS", "Documents"), ("DOWNLOAD", "Downloads"), ("PICTURES", "Pictures"), ("MUSIC", "Music"), ("VIDEOS", "Videos"), ("DESKTOP", "Desktop"),
];

impl Places {
    pub fn current() -> Places {
        let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = dir("HOME").unwrap_or_default();
        Places { config: dir("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")), home }
    }

    /// The ones from the settings, or else the user's own.
    pub fn folders(&self, chosen: Option<&[String]>) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = match chosen {
            Some(all) => all.iter().map(|f| f.strip_prefix('~').map_or(f.into(), |rest| self.home.join(rest.trim_start_matches('/')))).collect(),
            None => self.own(),
        };
        // Relative without a home.
        out.retain(|f| f.is_absolute());
        let mut seen = vec![];
        out.retain(|f| !seen.contains(f) && { seen.push(f.clone()); true });
        out
    }

    /// From xdg-user-dirs. A folder that is switched off there points to the home folder, which is far more than anybody means by "Documents".
    fn own(&self) -> Vec<PathBuf> {
        let file = self.config.join("user-dirs.dirs");
        let text = if file.is_file() { fs::read_to_string(file).unwrap_or_default() } else { String::new() };
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
        let home = real(&self.home);
        let folder = |(key, name): &(&str, &str)| {
            let start = format!("XDG_{key}_DIR=");
            let value = text.lines().rev().find_map(|l| l.trim().strip_prefix(&start)).map(|v| v.trim().trim_matches('"').replace("\\", ""));
            match value.as_deref().map(|v| (v, v.strip_prefix("$HOME"))) {
                None => self.home.join(name),
                Some((_, Some(rest))) => self.home.join(rest.trim_start_matches('/')),
                Some((path, None)) => path.into(),
            }
        };
        OWN.iter().map(folder).filter(|f| !home.starts_with(real(f))).collect()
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
            places.folders(None).iter().map(|f| places.short(f)).collect::<Vec<_>>()
        };
        let usual = ["~/Documents", "~/Downloads", "~/Pictures", "~/Music", "~/Videos", "~/Desktop"];
        assert_eq!(places.folders(None), usual.map(|f| t.path("home").join(&f[2..])));
        assert_eq!(own("# made\nnonsense"), usual);
        std::os::unix::fs::symlink(t.path("home"), t.path("home/Self")).unwrap();
        // Switched off, a folder above the home folder, a way around, and a link: none of them brings in the whole home folder.
        let odd = "XDG_DESKTOP_DIR=\"$HOME/\"\nXDG_MUSIC_DIR=\"/\"\nXDG_VIDEOS_DIR=\"$HOME/Papers/..\"\nXDG_PICTURES_DIR=\"$HOME/Self\"\n";
        assert_eq!(own(odd), ["~/Documents", "~/Downloads"]);
        assert_eq!(
            own("XDG_DOCUMENTS_DIR=\"$HOME/Papers\"\n XDG_DOWNLOAD_DIR=\"/data/a \\$b\"\nXDG_PICTURES_DIR=\"$HOME/Papers\"\nXDG_MUSIC_DIR=\"music\"")[..3],
            ["~/Papers", "/data/a $b", "~/Videos"]
        );
        let chosen = ["~", "~/A b", "/data", "~/A b", "~//x"].map(String::from);
        assert_eq!(places.folders(Some(&chosen)), [t.path("home"), t.path("home/A b"), "/data".into(), t.path("home/x")]);
        assert_eq!(places.folders(Some(&[])), Vec::<PathBuf>::new());
        assert_eq!(places.short(&t.path("home")), "~");
        assert!(Places { home: "".into(), config: "".into() }.folders(None).is_empty());
    }
}
