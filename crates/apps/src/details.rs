//! What `info` shows about an app, as far as its desktop file knows it.
use crate::{Apps, Ready, WAITS, exec};
use launcher_core::{Action, Item};
use serde_json::json;
use std::path::PathBuf;

/// The paths in here are the user's: nothing for an error text that is kept somewhere.
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    /// "firefox.desktop"
    pub id: String,
    /// The user's name for it, or its own.
    pub title: String,
    /// What it is, in a few words. May be empty.
    pub about: String,
    /// The desktop file as it was found. It may be a link.
    pub file: PathBuf,
    /// The program and its arguments, with nothing to open.
    pub command: Vec<String>,
    /// The file that would start. None: it isn't there.
    pub program: Option<PathBuf>,
    pub terminal: bool,
    /// The app id its windows have, when the desktop file names one.
    pub window: String,
    /// The app as a row, and then one row for each other thing it offers.
    pub items: Vec<Item>,
}

impl Apps {
    /// The app that `open` would start for this text. Looks for new apps first, so only a thread that may wait can ask.
    pub fn details(&self, text: &str) -> Result<Details, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("name an app: info firefox".into());
        }
        self.0.refresh(WAITS)?;
        let apps = self.0.apps();
        let ready = self.0.meant(&apps, text)?;
        let app = &ready.app;
        let fields = exec::Fields { icon: &app.icon, name: &app.name, file: &app.file.to_string_lossy(), opens: None };
        let command = exec::expand(&app.exec, &fields)?;
        Ok(Details {
            id: app.id.clone(),
            title: ready.title.clone(),
            about: if app.generic.is_empty() { &app.comment } else { &app.generic }.clone(),
            file: app.file.clone(),
            program: exec::find(&command[0], &self.0.env.dirs("PATH", "")).ok(),
            command,
            terminal: app.terminal,
            window: app.window.clone(),
            items: ready.rows(),
        })
    }
}

impl Ready {
    fn rows(&self) -> Vec<Item> {
        let whole = self.item(0, vec![]);
        let row = |action: &crate::desktop::DesktopAction| Item {
            id: format!("{}:{}", self.app.id, action.id),
            title: action.name.clone(),
            subtitle: self.title.clone(),
            action: Action::Activate(json!({ "app": self.app.id, "action": action.id })),
            more: vec![],
            ..whole.clone()
        };
        let others: Vec<Item> = self.app.actions.iter().map(row).collect();
        std::iter::once(whole).chain(others).collect()
    }
}
