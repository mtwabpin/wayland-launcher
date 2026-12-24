//! The commands for apps: open, apps, pin, unpin, hide, unhide, rename.
use crate::{Inner, Ready, url};
use launcher_core::entry::clean;
use launcher_core::{Activation, Block, Call, CommandInfo, Event, Output};
use std::sync::{Arc, Weak};

const LONGEST_NAME: usize = 100;

pub fn list() -> Vec<CommandInfo> {
    [
        ("open", "<app or web address>", "Open an app, or a link in your browser"),
        ("apps", "[<text>]", "List the installed apps"),
        ("pin", "<app>", "Keep an app at the top of the list"),
        ("unpin", "<app>", "Undo pin"),
        ("hide", "<app>", "Leave an app out of the results"),
        ("unhide", "[<app>]", "Show a hidden app again, or list the hidden ones"),
        ("rename", "<app> [<new name>]", "Give an app another name. Without one it gets its own name back"),
    ]
    .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
    .into()
}

/// An app's id as one word of a command line.
pub fn quoted(id: &str) -> String {
    if id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return id.into();
    }
    format!("\"{}\"", id.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Inner {
    pub fn command(self: &Arc<Self>, call: &Call, out: &Output) -> Result<(), String> {
        self.refresh(); // The first command may come before the apps are loaded.
        let text = call.args.join(" ");
        let apps = self.apps();
        let missing = || format!("name an app: {} firefox", call.name);
        let app = |hidden: bool| if text.is_empty() { Err(missing()) } else { self.named(&apps, &text, hidden) };
        match call.name.as_str() {
            "open" if text.contains("://") => {
                url::open(&self.env, &self.terminal.lock().unwrap().clone(), call.activation.token.as_deref(), &text)?;
                self.hide_window();
            }
            "open" => {
                // A hidden app opens by its exact name.
                let ready = exact(&apps, &text).map_or_else(|| app(false), Ok)?;
                self.open(ready, None, &call.activation)?;
                self.hide_window();
            }
            "apps" => {
                let mut found: Vec<&Ready> = self.find(&apps, &text, false).into_iter().map(|(_, ready, _)| ready).collect();
                if text.is_empty() {
                    found.sort_by_key(|r| r.title.to_lowercase());
                }
                show(&found, if text.is_empty() { "No apps are installed" } else { "No app fits this" }, out);
            }
            "pin" => {
                let ready = app(false)?;
                self.change(|m| {
                    m.pinned.retain(|id| *id != ready.app.id);
                    m.pinned.push(ready.app.id.clone());
                })?;
                out.text(&format!("{} stays at the top now. To undo: unpin {}", ready.title, quoted(&ready.app.id)));
            }
            "unpin" => {
                let ready = app(false)?;
                if !ready.pinned {
                    return Err(format!("{} isn't pinned", ready.title));
                }
                self.change(|m| m.pinned.retain(|id| *id != ready.app.id))?;
                out.text(&format!("{} is no longer pinned", ready.title));
            }
            "hide" => {
                let ready = app(false)?;
                self.change(|m| {
                    m.hidden.insert(ready.app.id.clone());
                })?;
                out.text(&format!("{} is hidden. To undo: unhide {}", ready.title, quoted(&ready.app.id)));
            }
            "unhide" if text.is_empty() => {
                show(&apps.iter().filter(|r| r.hidden).collect::<Vec<_>>(), "No apps are hidden", out);
            }
            "unhide" => {
                let ready = app(true)?;
                self.change(|m| {
                    m.hidden.remove(&ready.app.id);
                })?;
                out.text(&format!("{} is back", ready.title));
            }
            "rename" => {
                let (ready, name) = self.rename(&apps, &call.args).ok_or_else(missing)??;
                let shown = if name.is_empty() { &ready.app.name } else { &name };
                self.change(|m| {
                    if name.is_empty() || name == ready.app.name {
                        m.names.remove(&ready.app.id);
                    } else {
                        m.names.insert(ready.app.id.clone(), name.clone());
                    }
                })?;
                out.text(&format!("{} is called {shown} now", ready.title));
            }
            other => return Err(format!("“{other}” isn't a command for apps")),
        }
        Ok(())
    }

    /// The app and its new name. Without quotes nobody knows where the app's name ends, so the longest one that exists counts.
    fn rename<'a>(&self, apps: &'a [Ready], args: &[String]) -> Option<Result<(&'a Ready, String), String>> {
        let first = args.first()?;
        let known = (1..=args.len()).rev().find_map(|n| Some((exact(apps, &args[..n].join(" "))?, n)));
        let (ready, n) = match known.map_or_else(|| self.named(apps, first, false).map(|r| (r, 1)), Ok) {
            Ok(found) => found,
            Err(e) => return Some(Err(e)),
        };
        let name = clean(args[n..].join(" ").trim());
        if name.chars().count() > LONGEST_NAME {
            return Some(Err(format!("this name is too long. {LONGEST_NAME} letters are the most")));
        }
        Some(Ok((ready, name)))
    }

    /// The app somebody means: by its id or its name, else the best one a search finds.
    fn named<'a>(&self, apps: &'a [Ready], text: &str, hidden: bool) -> Result<&'a Ready, String> {
        if let Some(ready) = exact(apps, text) {
            return match (hidden, ready.hidden) {
                (true, false) => Err(format!("{} isn't hidden", ready.title)),
                (false, true) => Err(format!("{} is hidden. To show it again: unhide {}", ready.title, quoted(&ready.app.id))),
                _ => Ok(ready),
            };
        }
        let what = if hidden { "hidden app" } else { "app" };
        self.find(apps, text, hidden).first().map(|hit| hit.1).ok_or_else(|| format!("no {what} fits “{text}”"))
    }

    fn hide_window(&self) {
        if let Some(engine) = self.engine.get().and_then(Weak::upgrade) {
            engine.send(Event::Hide);
        }
    }
}

fn exact<'a>(apps: &'a [Ready], text: &str) -> Option<&'a Ready> {
    let small = text.trim().to_lowercase();
    let is_id = |r: &&Ready| r.app.id == text || r.app.id.strip_suffix(".desktop") == Some(text);
    let is_name = |r: &&Ready| r.title.to_lowercase() == small || r.app.name.to_lowercase() == small;
    apps.iter().find(is_id).or_else(|| apps.iter().find(is_name))
}

fn show(apps: &[&Ready], none: &str, out: &Output) {
    if apps.is_empty() {
        return out.dim(none);
    }
    out.block(Block::List(apps.iter().map(|r| r.item(0, vec![])).collect()));
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_one_word() {
        assert_eq!(super::quoted("org.a_b-c.desktop"), "org.a_b-c.desktop");
        assert_eq!(super::quoted(r#"a | "b" && \c"#), r#""a | \"b\" && \\c""#);
    }
}
