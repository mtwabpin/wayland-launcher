//! The environment the launcher was started with. Passed around, so that tests can bring their own.
use std::env::split_paths;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

#[derive(Clone, Default)]
pub struct Env(pub Vec<(OsString, OsString)>);

impl Env {
    pub fn current() -> Env {
        Env(std::env::vars_os().collect())
    }
    /// None when it isn't set, and when it is empty: the freedesktop specifications want both treated alike.
    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_os_str()).filter(|v| !v.is_empty())
    }
    pub fn text(&self, name: &str) -> Option<String> {
        self.get(name).map(|v| v.to_string_lossy().into_owned())
    }
    /// The folders in a list such as PATH. Relative ones would mean the folder the launcher happens to be in.
    pub fn dirs(&self, name: &str, default: &str) -> Vec<PathBuf> {
        split_paths(self.get(name).unwrap_or(OsStr::new(default))).filter(|p| p.is_absolute()).collect()
    }
    pub fn dir(&self, name: &str, below_home: &str) -> PathBuf {
        self.get(name).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| self.home().join(below_home))
    }
    pub fn home(&self) -> PathBuf {
        self.get("HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| "/".into())
    }
}
