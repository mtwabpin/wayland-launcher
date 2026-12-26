//! The commands for apps: open, web, apps, pin, unpin, hide, unhide, rename.
use crate::{Inner, Ready, lock, url};
use launcher_core::entry::clean;
use launcher_core::{Block, Call, CommandInfo, Event, Output, Source};
use std::sync::{Arc, Weak};

const LONGEST_NAME: usize = 100;

/// Without the searches that the user has in the settings.
pub fn list() -> Vec<CommandInfo> {
    [
        ("open", "<app or web address>", "Open an app, or a link in your browser"),
        ("web", "<text>", "Search the web in your browser"),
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

/// For what the browser sends somewhere: a plugin could give anything away with it.
fn only_the_user(out: &Output) -> Result<(), String> {
    match out.source() {
        Source::User => Ok(()),
        _ => Err("only you can open the browser, not a plugin or a timer".into()),
    }
}

impl Inner {
    pub fn command(self: &Arc<Self>, call: &Call, out: &Output) -> Result<(), String> {
        let search = lock(&self.searches).get(&call.name).cloned().filter(|_| list().iter().all(|c| c.name != call.name));
        if call.name == "web" || search.is_some() {
            // Only Enter sends something, never a line that a plugin or a timer runs.
            only_the_user(out)?;
            // As it was typed: quotes mean something to search engines.
            let address = search.unwrap_or_else(|| lock(&self.web).clone());
            self.search_web(&call.name, &address, &call.rest, &call.activation)?;
            self.hide_window();
            return Ok(());
        }
        self.refresh(crate::WAITS)?; // The first command may come before the apps are loaded.
        let text = call.args.join(" ");
        let apps = self.apps();
        let missing = || format!("name an app: {} firefox", call.name);
        let app = |hidden: bool| if text.is_empty() { Err(missing()) } else { self.named(&apps, &text, hidden) };
        match call.name.as_str() {
            "open" if text.contains("://") => {
                only_the_user(out)?;
                url::open(&self.env, &lock(&self.terminal).clone(), call.activation.token.as_deref(), &text)?;
                self.hide_window();
            }
            "open" => {
                if text.is_empty() {
                    return Err(missing());
                }
                let ready = self.meant(&apps, &text)?;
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
                if text.is_empty() {
                    return Err(missing());
                }
                let (ready, name) = self.renamed(&apps, &call.args)?;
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

    /// The app and its new name, for one argument or more. Without quotes nobody knows where the app's name ends, so the longest one that exists counts.
    fn renamed<'a>(&self, apps: &'a [Ready], args: &[String]) -> Result<(&'a Ready, String), String> {
        let mut found = None;
        for n in (1..=args.len()).rev() {
            found = exact(apps, &args[..n].join(" "), false)?.map(|ready| (ready, n));
            if found.is_some() {
                break;
            }
        }
        let (ready, n) = found.map_or_else(|| self.named(apps, &args[0], false).map(|r| (r, 1)), Ok)?;
        let name = clean(args[n..].join(" ").trim());
        if name.chars().count() > LONGEST_NAME {
            return Err(format!("this name is too long. {LONGEST_NAME} letters are the most"));
        }
        Ok((ready, name))
    }

    /// The app that `open` starts and `info` is about. A hidden one only by its exact name.
    pub fn meant<'a>(&self, apps: &'a [Ready], text: &str) -> Result<&'a Ready, String> {
        exact(apps, text, false)?.map_or_else(|| self.named(apps, text, false), Ok)
    }

    /// The app somebody means: by its id or its name, else the best one a search finds.
    pub fn named<'a>(&self, apps: &'a [Ready], text: &str, hidden: bool) -> Result<&'a Ready, String> {
        if let Some(ready) = exact(apps, text, hidden)? {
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

/// By id or by the whole name. When several have this name, only the hidden or only the shown ones count, whichever are wanted.
fn exact<'a>(apps: &'a [Ready], text: &str, hidden: bool) -> Result<Option<&'a Ready>, String> {
    if let Some(ready) = apps.iter().find(|r| r.app.id == text || r.app.id.strip_suffix(".desktop") == Some(text)) {
        return Ok(Some(ready));
    }
    let small = text.trim().to_lowercase();
    let mut fits: Vec<&Ready> = apps.iter().filter(|r| r.title.to_lowercase() == small || r.app.name.to_lowercase() == small).collect();
    if fits.len() > 1 && fits.iter().any(|r| r.hidden == hidden) {
        fits.retain(|r| r.hidden == hidden);
    }
    if fits.len() > 1 {
        let ids: Vec<&str> = fits.iter().map(|r| r.app.id.as_str()).collect();
        return Err(format!("there are several apps called {}. Name one by its id: {}", text.trim(), ids.join(", ")));
    }
    Ok(fits.pop())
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
