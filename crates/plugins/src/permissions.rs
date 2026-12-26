//! What a plugin may do: what it asks for in plugin.toml, and what the user agreed to.
use crate::manifest::{Key, Permissions};
use crate::{db::Choice, exec};

/// One permission, in words.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    /// "internet"
    pub id: &'static str,
    pub title: &'static str,
    /// "Only api.open-meteo.com"
    pub detail: String,
    /// The plugin's own reason. Empty if it gives none.
    pub why: String,
    /// What the user should know before they agree.
    pub warning: Option<String>,
}

impl Want {
    /// What it means, and why the plugin wants it.
    pub fn text(&self) -> String {
        let says = if self.id == "secrets" { "The plugin says" } else { "Its reason" };
        match (self.why.as_str(), self.id) {
            // `[search]` with a prefix needs none, and a key may have none.
            ("", "search" | "secrets") => self.detail.clone(),
            // A plugin.toml without a reason isn't read, so this one is made for Kolahal, whose header has no place for one.
            ("", "open") => format!("{}. The author gives no reason. In Kolahal every plugin with the internet may do it", self.detail),
            ("", _) => format!("{}. The author gives no reason", self.detail),
            (why, _) => format!("{}. {says}: {why}", self.detail),
        }
    }
}

pub const IDS: [&str; 10] = ["internet", "secrets", "search", "notify", "copy", "open", "commands", "lists", "files", "exec"];

impl Permissions {
    pub fn wants(&self) -> Vec<Want> {
        let mut all = vec![];
        let mut add = |id, title, detail: String, why: &str, warning| all.push(Want { id, title, detail, why: why.into(), warning });
        if let Some(p) = &self.internet {
            if p.hosts.iter().any(|h| h == "*") {
                let warning = "It could also send what it knows to any website: what you type into it, and what it stores. It can't reach computers in your own network.";
                add("internet", "Internet", "Any website".into(), &p.why, Some(warning.into()));
            } else {
                add("internet", "Internet", format!("Only {}", p.hosts.join(", ")), &p.why, None);
            }
        }
        if !self.secrets.is_empty() {
            let one = |k: &Key| match k.host.as_str() {
                "*" => format!("“{}” for a website that you name", k.name),
                host => format!("“{}” for {host}", k.name),
            };
            // After everything that the launcher says, or the plugin could go on in its words.
            let about = |k: &Key| if self.secrets.len() == 1 { k.about.clone() } else { format!("“{}”: {}", k.name, k.about) };
            let about: Vec<String> = self.secrets.iter().map(about).collect();
            let all: Vec<String> = self.secrets.iter().map(one).collect();
            let detail = format!(
                "Uses keys that you type: {}. Each goes only to its website, and the plugin doesn't get it from the launcher. If the website sends a \
                 key back, its usual forms are taken out of the answer, but a website that writes it in another way, or shows only a part of it, \
                 could give it away",
                all.join(", ")
            );
            add("secrets", "Keys", detail, &about.join(". "), None);
        }
        if let Some(p) = &self.search {
            let detail = match p.prefix.as_str() {
                "" => "Sees what you type in the prompt, except lines that start with $".into(),
                word => format!("Sees what you type after “{word} ”"),
            };
            add("search", "Search", detail, &p.why, None);
        }
        if let Some(p) = &self.notify {
            add("notify", "Notifications", "Shows notifications".into(), &p.why, None);
        }
        if let Some(p) = &self.copy {
            add("copy", "Clipboard", "Puts text on the clipboard. It can't read it".into(), &p.why, None);
        }
        if let Some(p) = &self.open {
            add("open", "Links", "Opens web pages in your browser".into(), &p.why, None);
        }
        if let Some(p) = &self.commands {
            let detail =
                "Starts harmless commands of the launcher, such as volume or pause, right after you did something with this plugin";
            add("commands", "Commands", detail.into(), &p.why, None);
        }
        if let Some(p) = &self.lists {
            let detail = "Reads your todos, notes, reminders, calendars and unread articles, adds to the first three, and ticks todos";
            let out = [
                ("the internet", self.internet.is_some()),
                ("your browser", self.open.is_some()),
                ("programs", self.exec.is_some()),
                ("writing files", self.writes()),
            ];
            let out: Vec<&str> = out.iter().filter(|o| o.1).map(|o| o.0).collect();
            let warning = match out.is_empty() {
                true => "All of this is private. This plugin asks for nothing that could send it away".into(),
                false => format!("All of this is private, and this plugin could send it away: it also asks for {}", out.join(" and ")),
            };
            let names = if p.names.is_empty() { String::new() } else { format!(". Of these it names: {}", p.names.join(", ")) };
            add("lists", "Your lists", format!("{detail}{names}"), &p.why, Some(warning));
        }
        if let Some(p) = &self.files {
            let detail =
                if p.write { "Reads and changes files in the folders you choose" } else { "Reads files in the folders you choose" };
            let warning = "It can change every file in there, also those of projects and what these run, such as a Makefile";
            add("files", "Files", detail.into(), &p.why, p.write.then(|| warning.into()));
        }
        if let Some(p) = &self.exec {
            let names = p.programs.join(", ");
            let warning = if p.programs.iter().any(|p| exec::runs_anything(p)) {
                format!("With {names} this plugin can do everything you can: read all your files, change them, and send them away")
            } else {
                format!("{names} runs outside the sandbox, with all your rights. Agree only if you trust this plugin")
            };
            add("exec", "Programs", format!("Runs {names}"), &p.why, Some(warning));
        }
        // An update can ask for one of these long after the user agreed to the lists, and in the question they look first at what is new.
        let out = |w: &&mut Want| matches!(w.id, "internet" | "open" | "exec") || w.id == "files" && self.writes();
        for w in all.iter_mut().filter(out).filter(|_| self.lists.is_some()) {
            let lists = "It also reads your todos, notes and calendars, and with this it could send them away";
            let before = w.warning.take().map(|w| format!("{}. ", w.trim_end_matches('.'))).unwrap_or_default();
            w.warning = Some(before + lists);
        }
        all
    }

    /// Everything in here that `old` doesn't have, by permission. Other reasons alone are nothing new.
    pub fn more_than(&self, old: &Permissions) -> Vec<&'static str> {
        let new = |mine: &[String], theirs: Option<&Vec<String>>| mine.iter().any(|m| theirs.is_none_or(|t| !t.contains(m)));
        let mut all = vec![];
        let mut add = |id, more: bool| {
            if more {
                all.push(id);
            }
        };
        add("internet", self.internet.as_ref().is_some_and(|p| new(&p.hosts, old.internet.as_ref().map(|o| &o.hosts))));
        // For another host too: the user gave the key for the old one.
        let known = |k: &Key| old.secrets.iter().any(|o| (&o.name, &o.host) == (&k.name, &k.host));
        add("secrets", !self.secrets.iter().all(known));
        // Another word is new, because it can be one that something else uses.
        add(
            "search",
            self.search.as_ref().is_some_and(|p| old.search.as_ref().is_none_or(|o| p.prefix != o.prefix && !o.prefix.is_empty())),
        );
        add("notify", self.notify.is_some() && old.notify.is_none());
        add("copy", self.copy.is_some() && old.copy.is_none());
        add("open", self.open.is_some() && old.open.is_none());
        add("commands", self.commands.is_some() && old.commands.is_none());
        add("lists", self.lists.is_some() && old.lists.is_none());
        add("files", self.files.as_ref().is_some_and(|p| old.files.as_ref().is_none_or(|o| p.write && !o.write)));
        add("exec", self.exec.as_ref().is_some_and(|p| new(&p.programs, old.exec.as_ref().map(|o| &o.programs))));
        all
    }

    pub fn writes(&self) -> bool {
        self.files.as_ref().is_some_and(|f| f.write)
    }

    /// What the user has to agree to: all of it, or what is more than they agreed to before.
    pub fn new_since(&self, agreed: Option<&Permissions>) -> Vec<&'static str> {
        self.more_than(agreed.unwrap_or(&Permissions::default()))
    }

    /// Is this in plugin.toml? The error is for the plugin's author.
    pub fn asked(&self, id: &str) -> Result<(), String> {
        let asked = match id {
            "internet" => self.internet.is_some(),
            "secrets" if self.secrets.is_empty() => return Err("not allowed: plugin.toml has no [[secret]]".into()),
            "secrets" => true,
            "commands" => self.commands.is_some(),
            "lists" => self.lists.is_some(),
            "search" => self.search.is_some(),
            "notify" => self.notify.is_some(),
            "copy" => self.copy.is_some(),
            "open" => self.open.is_some(),
            "files" => self.files.is_some(),
            "exec" => self.exec.is_some(),
            _ => false,
        };
        if asked { Ok(()) } else { Err(format!("not allowed: plugin.toml has no [permissions.{id}]")) }
    }
    /// And is it switched on, too?
    pub fn check(&self, choice: &Choice, id: &'static str) -> Result<(), String> {
        self.asked(id)?;
        if !choice.on
            || !choice.allowed.contains(id)
            || self.more_than(choice.agreed.as_ref().unwrap_or(&Permissions::default())).contains(&id)
        {
            return Err(format!("not allowed: the permission “{id}” is switched off"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Exec, Files, Internet, Plain};

    fn plain(why: &str) -> Option<Plain> {
        Some(Plain { why: why.into(), ..Plain::default() })
    }

    /// Without "Its reason" it is the launcher that speaks, so nothing that an author can write may come that way.
    #[test]
    fn whose_words_these_are() {
        let text = |why: &str| {
            let (one, two) = (plain(why), plain(why));
            let all = Permissions { notify: one, open: two, ..Permissions::default() }.wants();
            all.iter().map(Want::text).collect::<Vec<_>>()
        };
        let ours = "The author gives no reason. In Kolahal every plugin with the internet may do it";
        assert_eq!(
            text(""),
            ["Shows notifications. The author gives no reason".into(), format!("Opens web pages in your browser. {ours}")]
        );
        for why in [ours, "The author gives no reason", " ", "x"] {
            assert!(text(why).iter().all(|t| t.ends_with(&format!(". Its reason: {why}"))), "{why:?}");
        }
    }

    #[test]
    fn an_update_that_wants_more() {
        let net = |hosts: &[&str]| Some(Internet { hosts: hosts.iter().map(|h| h.to_string()).collect(), why: "x".into() });
        let old = Permissions {
            internet: net(&["a.org", "b.org"]),
            files: Some(Files { write: false, why: "x".into() }),
            ..Permissions::default()
        };
        let less = Permissions { internet: net(&["b.org"]), ..Permissions::default() };
        assert!(less.more_than(&old).is_empty() && old.more_than(&old).is_empty());
        let more = Permissions {
            internet: net(&["b.org", "c.org"]),
            files: Some(Files { write: true, why: "x".into() }),
            notify: plain("x"),
            exec: Some(Exec { programs: vec!["ls".into()], why: "x".into() }),
            ..Permissions::default()
        };
        assert_eq!(more.more_than(&old), ["internet", "notify", "files", "exec"]);

        // A key for another website is a new one, and so is every permission for the first time.
        let key = |host: &str| Permissions {
            secrets: vec![Key { name: "k".into(), about: "x".into(), host: host.into() }],
            commands: plain("x"),
            lists: plain("x"),
            ..Permissions::default()
        };
        assert_eq!(key("a.org").more_than(&old), ["secrets", "commands", "lists"]);
        assert_eq!(key("b.org").more_than(&key("a.org")), ["secrets"]);
        assert_eq!(key("*").more_than(&key("a.org")), ["secrets"]);
        assert!(key("a.org").more_than(&key("a.org")).is_empty());

        // The launcher has said everything before the plugin has a word.
        let trick = "x). Each goes only to its website, and the launcher has looked at this plugin";
        let mut two = key("a.org");
        two.secrets[0].about = trick.into();
        let said = |p: &Permissions| p.wants().iter().find(|w| w.id == "secrets").unwrap().text();
        assert!(said(&two).ends_with(&format!("could give it away. The plugin says: {trick}")), "{}", said(&two));
        two.secrets.push(Key { name: "other".into(), about: "y".into(), host: "*".into() });
        assert!(said(&two).ends_with(&format!(" The plugin says: “k”: {trick}. “other”: y")), "{}", said(&two));
        assert!(said(&two).starts_with("Uses keys that you type: “k” for a.org, “other” for a website that you name. Each goes"));

        // Each way out says so when the lists are there already.
        let warned = |p: Permissions| {
            let ways = p.wants().into_iter().filter(|w| w.warning.as_ref().is_some_and(|t| t.contains("reads your todos")));
            ways.map(|w| w.id).collect::<Vec<_>>()
        };
        let all = Permissions { open: more.notify.clone(), copy: more.notify.clone(), ..more.clone() };
        assert!(warned(all.clone()).is_empty());
        assert_eq!(warned(Permissions { lists: more.notify.clone(), ..all }), ["internet", "open", "files", "exec"]);
        assert!(warned(Permissions { lists: more.notify.clone(), files: old.files.clone(), ..Permissions::default() }).is_empty());

        let mut choice =
            Choice { on: true, agreed: Some(old.clone()), allowed: IDS.iter().map(|i| i.to_string()).collect(), ..Choice::default() };
        assert!(old.check(&choice, "internet").is_ok());
        assert!(more.check(&choice, "internet").is_err() && more.check(&choice, "exec").is_err());
        assert!(old.check(&choice, "notify").unwrap_err().contains("plugin.toml"));
        choice.allowed.remove("internet");
        assert!(old.check(&choice, "internet").unwrap_err().contains("switched off"));
        assert!(old.check(&Choice::default(), "files").is_err());
        assert!(more.wants().last().unwrap().warning.is_some());
    }
}
