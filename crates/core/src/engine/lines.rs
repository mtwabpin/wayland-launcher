//! From a typed line to running commands: whether it may be saved, its entry in the log, then its aliases, pipes and `&&`, one command after
//! the other. How a text is cut into commands is in `parse.rs`, and what a command writes while it runs in `running.rs`.
use super::{Engine, guard, thread};
use crate::entry::{EntryId, Source};
use crate::parse;
use crate::provider::{Activation, Call, Output};
use std::collections::BTreeMap;
use std::sync::Arc;

impl Engine {
    /// Whether a line belongs in the history. Pass it on as it was typed: with a space in front, it is meant to leave no trace.
    pub fn keeps(&self, line: &str) -> bool {
        !self.private(line) && self.providers.iter().all(|p| guard(|| Ok(p.keeps(line.trim()))).unwrap_or(true))
    }

    /// Whether a line must never reach the disk: it begins with a space, or one of its commands is private.
    fn private(&self, line: &str) -> bool {
        line.starts_with(' ') || self.any_private(line, &self.config().aliases, &mut MAX_COMMANDS.clone())
    }

    /// Whether one of the commands of this line is private, such as `codes add …`. No plugin and no search in the web may get it.
    pub fn secret(&self, line: &str) -> bool {
        self.any_private(line.trim(), &self.config().aliases, &mut MAX_COMMANDS.clone())
    }

    /// The same for a line that somebody is still typing, which may have only the first half of a password. Whether it is kept in the end is for `keeps`.
    pub fn secret_so_far(&self, line: &str) -> bool {
        crate::secrets::may_become_key(line) || self.secret(line)
    }

    /// Whether nobody runs one of the commands of a line, by the rules of `run_text`. Such a line may be a password that was meant for another
    /// window, so it never reaches the disk. The same goes for one that can't be read to its end. `keeps` doesn't count it: until the program
    /// ends the window has it, so that a typo can be corrected.
    fn unknown(&self, text: &str, aliases: &Aliases, left: &mut usize) -> bool {
        let named = |word: &str| self.shared.commands.lock().unwrap().by_name.contains_key(word);
        let accepted = |text: &str| self.providers.iter().any(|p| p.accepts(text));
        let word = parse::first_word(text).0;
        let whole = is_raw(text) || (!aliases.contains_key(word) && !named(word) && accepted(text));
        let commands: Vec<&str> = match parse::pipes(text) {
            _ if whole => vec![text],
            Ok(all) => all.into_iter().flatten().collect(),
            Err(_) => return true,
        };
        commands.into_iter().any(|command| {
            let (word, rest) = parse::first_word(command);
            if let Some(line) = aliases.get(word).filter(|_| !whole) {
                let mut others = aliases.clone();
                others.remove(word);
                return self.unknown(format!("{line} {rest}").trim(), &others, left);
            }
            if *left == 0 {
                return true;
            }
            *left -= 1;
            let known = (named(word) && !command.starts_with('$')) || accepted(command);
            // With a hint somebody knows what it was meant for: “weather tokyo” without the plugin for it.
            !known && !self.providers.iter().any(|p| p.hint(command).is_some())
        })
    }

    /// Whether there is a key in this line, or an address with one. That is less than being private: `find tax` is a fine alias.
    pub(crate) fn has_key(&self, line: &str) -> bool {
        self.reveals(line.trim(), &self.config().aliases, &mut MAX_COMMANDS.clone())
    }

    fn reveals(&self, line: &str, aliases: &Aliases, left: &mut usize) -> bool {
        crate::secrets::line_holds_key(line) || (crate::secrets::could_hold_key(line) && self.any_private(line, aliases, left))
    }

    /// Goes through the commands as `run_text` does. A line that is broken, or that runs too many of them, only fails, but it would be saved too.
    fn any_private(&self, text: &str, aliases: &Aliases, left: &mut usize) -> bool {
        if crate::secrets::names_key(text) {
            return true;
        }
        let commands: Vec<&str> = match parse::pipes(text) {
            _ if is_raw(text) => vec![text],
            Ok(all) => all.into_iter().flatten().collect(),
            Err(_) => text.split(['|', '&']).collect(),
        };
        commands.into_iter().any(|command| {
            if *left == 0 {
                return true;
            }
            *left -= 1;
            let (word, rest) = parse::first_word(command);
            if word == "alias" && rest.split_once('=').is_some_and(|(_, line)| self.reveals(line.trim(), aliases, left)) {
                return true;
            }
            let behind = |line: &String| {
                let mut others = aliases.clone();
                others.remove(word);
                self.any_private(&format!("{line} {rest}"), &others, left)
            };
            self.providers.iter().any(|p| guard(|| Ok(p.private(command.trim()))).unwrap_or(true)) || aliases.get(word).is_some_and(behind)
        })
    }

    /// Run a line and get the id of its log entry. None for an empty line. A space in front keeps it out of the history and off the disk, and a
    /// line with a command that nobody knows stays off the disk by itself.
    pub fn submit(self: &Arc<Self>, line: &str) -> Option<EntryId> {
        self.submit_from(line, Source::User)
    }
    /// The same with a token, so that what the line opens gets the focus.
    pub fn submit_with(self: &Arc<Self>, line: &str, activation: Activation) -> Option<EntryId> {
        self.launch(line, Source::User, activation).map(|out| out.0.id)
    }
    pub fn submit_from(self: &Arc<Self>, line: &str, source: Source) -> Option<EntryId> {
        self.launch(line, source, Activation::default()).map(|out| out.0.id)
    }

    /// The same, for those who want to wait for the end: `Running::wait`.
    pub(crate) fn launch(self: &Arc<Self>, line: &str, source: Source, activation: Activation) -> Option<Output> {
        // Cleaned first, or a sign that nobody sees would hide a private command.
        let line: String = line.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        let (private, keep, line) = (self.private(&line), self.keeps(&line), line.trim().to_string());
        if line.is_empty() {
            return None;
        }
        // Before anything is saved: what is deleted again can still be found in the files for a while.
        let unknown = guard(|| Ok(self.unknown(&line, &self.config().aliases, &mut MAX_COMMANDS.clone()))).unwrap_or(true);
        if source == Source::User && keep && !unknown {
            self.shared.store.typed(&line);
        }
        let out = self.begin(&line, source, private || unknown);
        let (me, mine) = (self.clone(), out.clone());
        let run = move || {
            let result = guard(|| me.run_line(&line, activation, &mine));
            me.finish(&mine, result);
        };
        if let Err(e) = thread(run) {
            self.finish(&out, Err(e));
        }
        Some(out)
    }

    /// Aliases, pipes and `&&` are explained in parse.rs.
    fn run_line(&self, line: &str, activation: Activation, out: &Output) -> Result<(), String> {
        let mut run = LineRun { activation, left: MAX_COMMANDS };
        self.run_text(line, None, out, &self.config().aliases, &mut run)
    }

    /// Run all commands of a text. `aliases` are those that may still be used, so that none contains itself.
    fn run_text(&self, text: &str, mut input: Option<String>, out: &Output, aliases: &Aliases, run: &mut LineRun) -> Result<(), String> {
        let word = parse::first_word(text).0;
        let known = aliases.contains_key(word) || self.shared.commands.lock().unwrap().by_name.contains_key(word);
        // Shell lines and sums belong to their provider as they are: a "|" in them isn't ours. The same goes for what an alias stands for.
        if is_raw(text) || (!known && self.providers.iter().any(|p| p.accepts(text))) {
            return self.run_command(text, input, out, run);
        }
        for pipe in parse::pipes(text)? {
            for (i, command) in pipe.iter().enumerate() {
                let last = i + 1 == pipe.len();
                let scratch = if last { out.clone() } else { out.scratch() };
                let (word, rest) = parse::first_word(command);
                match aliases.get(word) {
                    Some(line) => {
                        let mut others = aliases.clone();
                        others.remove(word);
                        self.run_text(format!("{line} {rest}").trim(), input.take(), &scratch, &others, run)?;
                    }
                    None => self.run_command(command, input.take(), &scratch, run)?,
                }
                if out.stopped() {
                    return Ok(());
                }
                if !last {
                    input = Some(scratch.0.entry().text());
                }
            }
        }
        Ok(())
    }

    fn run_command(&self, text: &str, input: Option<String>, out: &Output, run: &mut LineRun) -> Result<(), String> {
        run.left = run.left.checked_sub(1).ok_or_else(|| format!("this line runs more than {MAX_COMMANDS} commands"))?;
        let (word, rest) = parse::first_word(text);
        let activation = run.activation.clone();
        let mut call = Call { line: text.into(), rest: rest.into(), input, activation, ..Call::default() };
        let provider = self.shared.commands.lock().unwrap().by_name.get(word).copied();
        if let Some(i) = provider.filter(|_| !text.starts_with('$')) {
            call.name = word.into();
            call.args = if is_raw(text) { vec![] } else { parse::words(rest)? };
            let p = &self.providers[i];
            return p.run(&call, &out.of(p.id()));
        }
        match self.providers.iter().find(|p| p.accepts(text)) {
            Some(p) => p.run(&call, &out.of(p.id())),
            None if word.contains(['|', '&']) => {
                Err(format!("“{word}” isn't a command or an app. “|” and “&&” need a space on both sides"))
            }
            None => {
                let (commands, config) = (self.commands(), self.config());
                let names = commands.iter().map(|c| &c.name).chain(config.aliases.keys()).map(String::as_str);
                let hint = parse::closest(word, names).map(|c| format!(". Did you mean “{c}”?")).unwrap_or_default();
                let short: String = if text.chars().count() > 80 { text.chars().take(79).chain(['…']).collect() } else { text.into() };
                let help = self.providers.iter().find_map(|p| guard(|| Ok(p.hint(text))).ok().flatten());
                Err(help.unwrap_or_else(|| format!("“{short}” isn't a command or an app{hint}")))
            }
        }
    }
}

/// The rest of the line has its own rules for quotes and signs.
fn is_raw(text: &str) -> bool {
    text.starts_with('$') || parse::first_word(text).0 == "alias"
}

/// One run of a line: what its commands share, also those that an alias stands for.
struct LineRun {
    activation: Activation,
    /// How many commands may still run.
    left: usize,
}

type Aliases = BTreeMap<String, String>;

/// How many commands one line may run, so that a few aliases can't add up to millions.
const MAX_COMMANDS: usize = 100;
