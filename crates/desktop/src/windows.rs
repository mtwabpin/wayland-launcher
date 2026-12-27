//! Open windows in the search, and commands for windows and workspaces.
use crate::compositor::{Compositor, Window, Workspace};
use launcher_core::{Action, Activation, After, Block, Call, CommandInfo, Engine, Event, Icon, Item, Kind, Output, Provider, Query};
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock, Weak};
use std::time::SystemTime;

const ID: &str = "windows";
const MAX_RESULTS: usize = 20;
/// In the groups the apps use, each a little below: a window comes after the app that fits as well.
const START: i32 = 780;
const WORD: i32 = 680;
const INSIDE: i32 = 480;
/// Lifts a window above the names of commands.
const ABOVE: i32 = 2000;

/// Name and icon of the app that a window belongs to, by the window's app id.
pub type AppOf = Box<dyn Fn(&str) -> Option<(String, Icon)> + Send + Sync>;

/// The score, the letters of the title that matched, the window, and its app.
type Hit = (i32, Vec<u32>, Window, (String, Icon));

pub struct Windows {
    compositor: Arc<Compositor>,
    app_of: AppOf,
    /// Tells this run from earlier ones, whose windows may still be in the log.
    run: u64,
    engine: OnceLock<Weak<Engine>>,
}

impl Windows {
    pub fn new(app_of: AppOf) -> Windows {
        let run = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as u64;
        Windows { compositor: Arc::default(), app_of, run, engine: OnceLock::new() }
    }

    /// The windows that fit, best first. All of them for an empty text.
    fn find(&self, text: &str) -> Vec<Hit> {
        let mut out: Vec<_> = self
            .compositor
            .windows()
            .into_iter()
            .enumerate()
            .filter_map(|(place, window)| {
                let app = (self.app_of)(&window.app).unwrap_or_else(|| (last_part(&window.app), Icon::Builtin("window".into())));
                let (score, matched) = fit(text, &window.title, &[&app.0, &window.app])?;
                // The one used last is where the user comes from, so it is last among equals. The compositor may call no window active
                // while the launcher has the keyboard.
                let here = place == 0 && window.used > 0;
                Some((here, (score, matched, window, app)))
            })
            .collect();
        out.sort_by_key(|(here, (score, ..))| (-score, *here));
        out.into_iter().map(|(_, hit)| hit).collect()
    }

    fn item(&self, (score, matched, window, (app, icon)): Hit, what: &str) -> Item {
        let act = |what: &str| Action::Activate(json!({ "run": self.run, "window": window.id, "do": what }));
        let (title, subtitle) = if window.title.is_empty() { (app, String::new()) } else { (window.title.clone(), app) };
        let more = if what == "focus" { ("Close".into(), act("close")) } else { ("Bring to the front".into(), act("focus")) };
        Item {
            id: format!("window:{}", window.id),
            title,
            subtitle,
            icon,
            kind: Kind::Window,
            matched,
            score,
            action: act(what),
            more: vec![more],
            choice: Default::default(),
            provider: ID.into(),
        }
    }

    fn list(&self, text: &str, what: &str, out: &Output) {
        let items: Vec<Item> = self.find(text).into_iter().map(|hit| self.item(hit, what)).collect();
        match items.is_empty() {
            true if text.is_empty() => out.dim("No windows are open"),
            true => out.dim("No window fits this"),
            false => drop(out.block(Block::List(items))),
        }
    }

    fn workspace(&self, name: &str, out: &Output) -> Result<(), String> {
        self.compositor.can_list_workspaces()?;
        let all = self.compositor.workspaces();
        if name.is_empty() {
            let item = |w: &Workspace| Item {
                id: format!("workspace:{}", w.id),
                title: w.name.clone(),
                subtitle: if w.active {
                    "shown"
                } else if w.urgent {
                    "wants attention"
                } else {
                    ""
                }
                .into(),
                icon: Icon::Builtin("window".into()),
                kind: Kind::Window,
                matched: vec![],
                score: 0,
                action: Action::Activate(json!({ "run": self.run, "workspace": w.id })),
                more: vec![],
                choice: Default::default(),
                provider: ID.into(),
            };
            out.block(Block::List(all.iter().map(item).collect()));
            return Ok(());
        }
        let small = name.to_lowercase();
        let found = all.iter().find(|w| w.name == name).or_else(|| all.iter().find(|w| w.name.to_lowercase().starts_with(&small)));
        self.compositor.switch(found.ok_or_else(|| format!("There is no workspace “{name}”. “workspace” lists them"))?.id)?;
        self.hide_launcher();
        Ok(())
    }

    fn hide_launcher(&self) {
        if let Some(engine) = self.engine.get().and_then(Weak::upgrade) {
            engine.send(Event::Hide);
        }
    }
}

/// "org.gnome.Nautilus" is Nautilus.
fn last_part(id: &str) -> String {
    let last = id.rsplit('.').next().unwrap_or(id);
    let mut letters = last.chars();
    letters.next().map_or_else(|| "Window".into(), |first| first.to_uppercase().chain(letters).collect())
}

/// Every word has to start a word of the title or of the other texts, or have at least three letters and be somewhere in them.
fn fit(text: &str, title: &str, others: &[&str]) -> Option<(i32, Vec<u32>)> {
    // Letter by letter, so that positions stay right: "İ" would become two.
    let small = |t: &str| t.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect::<Vec<char>>();
    let title = small(title);
    let others: Vec<Vec<char>> = others.iter().map(|t| small(t)).collect();
    let whole = small(text.trim());
    if whole.is_empty() {
        return Some((0, vec![]));
    }
    let place = |text: &[char], word: &[char], start: bool| {
        let fits = |&at: &usize| text[at..].starts_with(word) && (!start || at == 0 || !text[at - 1].is_alphanumeric());
        (0..text.len()).find(fits)
    };
    let mut score = if title.starts_with(&whole) || others.iter().any(|t| t.starts_with(&whole)) { START } else { WORD };
    let mut matched = vec![];
    for word in whole.split(|c| c.is_whitespace()).filter(|w| !w.is_empty()) {
        let found = [true, false].into_iter().filter(|start| *start || word.len() > 2).find_map(|start| {
            let at = place(&title, word, start);
            (at.is_some() || others.iter().any(|t| place(t, word, start).is_some())).then_some((at, start))
        });
        let (at, start) = found?;
        if !start {
            score = INSIDE;
        }
        matched.extend(at.into_iter().flat_map(|at| at as u32..(at + word.len()) as u32));
    }
    matched.sort();
    matched.dedup();
    Some((score, matched))
}

impl Provider for Windows {
    fn id(&self) -> &str {
        ID
    }
    fn finds(&self) -> &'static [&'static str] {
        &["windows"]
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.engine.set(engine);
        self.compositor.follow();
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [
            ("windows", "[<text>]", "The open windows. Enter brings one to the front"),
            ("focus", "<window>", "Bring a window to the front"),
            ("close", "<window>", "Close a window"),
            ("workspace", "[<name>]", "Go to a workspace, or list them"),
        ]
        .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
        .into()
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        let text = query.text.trim();
        let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
        // "close fire" shows what it would close.
        let (text, what) = match word {
            "windows" | "focus" => (rest, "focus"),
            "close" => (rest, "close"),
            "" => return vec![],
            _ => (text, "focus"),
        };
        // After "focus" and Enter the prompt waits for a name: then the windows come before the command. "close" stays careful.
        let more = if word == "focus" && rest.is_empty() { ABOVE } else { 0 };
        let raised = |item: Item| Item { score: item.score + more, ..item };
        self.find(text).into_iter().take(MAX_RESULTS).map(|hit| raised(self.item(hit, what))).collect()
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let text = call.args.join(" ");
        if call.name == "workspace" {
            return self.workspace(&text, out);
        }
        self.compositor.can_list_windows()?;
        if call.name == "windows" {
            self.list(&text, "focus", out);
            return Ok(());
        }
        if text.is_empty() {
            return Err(format!("Name a window: {} firefox. “windows” lists them", call.name));
        }
        let found = self.find(&text);
        let none = || format!("No open window fits “{text}”");
        match call.name.as_str() {
            "focus" => {
                self.compositor.focus(found.first().ok_or_else(none)?.2.id)?;
                self.hide_launcher();
                Ok(())
            }
            "close" if found.len() > 1 => {
                out.text(&format!("{} windows fit “{text}”. Which one should close?", found.len()));
                self.list(&text, "close", out);
                Ok(())
            }
            "close" => {
                let (.., window, (app, _)) = found.first().ok_or_else(none)?;
                self.compositor.close(window.id)?;
                out.text(&format!("Asked {app} to close “{}”", window.title));
                Ok(())
            }
            other => Err(format!("“{other}” isn't a command for windows")),
        }
    }

    fn activate(&self, data: &Value, _activation: &Activation) -> Result<After, String> {
        let known = |what: &str| data[what].as_u64().filter(|_| data["run"] == self.run);
        match (known("window"), known("workspace"), data["do"].as_str()) {
            (_, Some(id), _) => self.compositor.switch(id)?,
            (Some(id), _, Some("close")) => self.compositor.close(id)?,
            (Some(id), ..) => self.compositor.focus(id)?,
            _ => return Err("This was open before the launcher started again. “windows” shows what is open now".into()),
        }
        Ok(After::Hide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_fits() {
        let marks = |text: &str, title: &str, app: &str| {
            let (score, matched) = fit(text, title, &[app])?;
            Some((score, title.chars().enumerate().map(|(i, c)| if matched.contains(&(i as u32)) { c } else { '.' }).collect::<String>()))
        };
        let is = |score, marked: &str| Some((score, marked.to_string()));
        assert_eq!(marks("inbox", "Inbox (3) - Mail", "Thunderbird"), is(START, "Inbox..........."));
        assert_eq!(marks("MAIL inb", "Inbox (3) - Mail", "Thunderbird"), is(WORD, "Inb.........Mail"));
        assert_eq!(marks("thunder", "Inbox", "Thunderbird"), is(START, "....."));
        assert_eq!(marks("mail thunder", "Inbox Mail", "Thunderbird"), is(WORD, "......Mail"));
        assert_eq!(marks("box", "Inbox", "Thunderbird"), is(INSIDE, "..box"));
        assert_eq!(marks("ox", "Inbox", "Thunderbird"), None);
        assert_eq!(marks("inbox zzz", "Inbox", "Thunderbird"), None);
        assert_eq!(marks("x", "İİ x", "ß"), is(WORD, "...x"));
        assert_eq!(marks("x", "", ""), None);
        assert_eq!(
            (last_part("org.gnome.nautilus"), last_part(""), last_part("a.")),
            ("Nautilus".into(), "Window".into(), "Window".into())
        );
    }

    #[test]
    fn without_a_compositor() {
        let windows = Windows::new(Box::new(|_| None));
        windows.compositor.gone("This works only in a Wayland session");
        assert_eq!(windows.search(&Query::new("fire")), []);
        let say = |name: &str| {
            let call = Call { name: name.into(), args: vec!["x".into()], ..Call::default() };
            let (engine, _events) = Engine::new(Default::default(), Arc::new(launcher_core::store::Memory::default()), vec![]);
            windows.run(&call, &engine.entry("", launcher_core::Source::User)).unwrap_err()
        };
        for name in ["windows", "focus", "close", "workspace"] {
            assert_eq!(say(name), "This works only in a Wayland session");
        }
        assert!(windows.activate(&json!({ "run": 1, "window": 1 }), &Activation::default()).is_err());
    }
}
