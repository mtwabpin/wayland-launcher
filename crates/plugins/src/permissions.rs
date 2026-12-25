//! What a plugin may do: what it asks for in plugin.toml, and what the user agreed to.
use crate::manifest::Permissions;
use crate::{db::Choice, exec};

/// One permission, in words.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    /// "internet"
    pub id: &'static str,
    pub title: &'static str,
    /// "Only api.open-meteo.com"
    pub detail: String,
    /// The plugin's own reason.
    pub why: String,
    /// What the user should know before they agree.
    pub warning: Option<String>,
}

impl Want {
    /// What it means, and why the plugin wants it.
    pub fn text(&self) -> String {
        if self.why.is_empty() { self.detail.clone() } else { format!("{}. Its reason: {}", self.detail, self.why) }
    }
}

pub const IDS: [&str; 7] = ["internet", "search", "notify", "copy", "open", "files", "exec"];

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
        // Another word is new, because it can be one that something else uses.
        add(
            "search",
            self.search.as_ref().is_some_and(|p| old.search.as_ref().is_none_or(|o| p.prefix != o.prefix && !o.prefix.is_empty())),
        );
        add("notify", self.notify.is_some() && old.notify.is_none());
        add("copy", self.copy.is_some() && old.copy.is_none());
        add("open", self.open.is_some() && old.open.is_none());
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
            notify: Some(Plain { why: "x".into() }),
            exec: Some(Exec { programs: vec!["ls".into()], why: "x".into() }),
            ..Permissions::default()
        };
        assert_eq!(more.more_than(&old), ["internet", "notify", "files", "exec"]);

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
