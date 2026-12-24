//! What the wallpaper process remembers between two starts, in the state folder.
use launcher_core::{config::Power, paths, theme::Theme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// As for `Gallery::find`, or "off".
    pub shader: String,
    #[serde(default)]
    pub params: BTreeMap<String, f32>,
    #[serde(default)]
    pub photo: Option<PathBuf>,
}

impl Choice {
    pub fn off(&self) -> bool {
        self.shader == "off"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// For every monitor without a choice of its own. None: the user never chose a wallpaper.
    pub all: Option<Choice>,
    /// By the monitor's name, such as "eDP-1".
    pub monitors: BTreeMap<String, Choice>,
    pub theme: Option<Theme>,
    pub power: Power,
    /// The user wants pictures that stand still.
    pub still: bool,
    /// Shaders that were started and haven't run well yet, and how often. One that takes the process down twice stays off.
    pub trying: BTreeMap<String, u32>,
}

impl Saved {
    pub fn path() -> PathBuf {
        paths::state().join("wallpaper.json")
    }

    /// Nothing saved yet and an unreadable file both give the defaults.
    pub fn load(path: &Path) -> Saved {
        std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let part = path.with_extension("part");
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
            std::fs::write(&part, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(&part, path)
        };
        write().map_err(|e| format!("Can't save the wallpaper settings in {}: {}", path.display(), crate::why(&e)))
    }

    pub fn wanted(&self, monitor: &str) -> Option<&Choice> {
        self.monitors.get(monitor).or(self.all.as_ref()).filter(|c| !c.off())
    }

    /// Whether any monitor has a wallpaper, so whether the process is needed.
    pub fn any(&self) -> bool {
        self.all.iter().chain(self.monitors.values()).any(|c| !c.off())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_restart_and_a_broken_file() {
        let path = std::env::temp_dir().join(format!("saved-{}/wallpaper.json", std::process::id()));
        let mut s = Saved::load(&path);
        assert_eq!((&s, s.any()), (&Saved::default(), false));
        s.all = Some(Choice { shader: "koi".into(), params: [("speed".into(), 0.5)].into(), photo: None });
        s.monitors.insert("DP-1".into(), Choice { shader: "off".into(), ..Choice::default() });
        s.save(&path).unwrap();
        let s = Saved::load(&path);
        assert_eq!((s.wanted("eDP-1").unwrap().params["speed"], s.wanted("DP-1"), s.any()), (0.5, None, true));
        std::fs::write(&path, "{\"all\": 5").unwrap();
        assert_eq!(Saved::load(&path), Saved::default());
        std::fs::write(&path, "{\"new\": 5}").unwrap(); // from a later version
        assert_eq!(Saved::load(&path), Saved::default());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
