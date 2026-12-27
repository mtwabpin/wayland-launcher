//! One line right below the prompt while the log isn't there as a whole: a part of the launcher has failed, or a line of the user has, out of
//! sight. Never news, and never a text of a plugin. Whoever opens the log has seen it.
use crate::folded::{RINGS, ringing};
use crate::log::Log;
use crate::look::{Look, px};
use crate::panel::Panel;
use crate::short::Short;
use gpui_kit::{prelude::*, *};
use launcher_core::{Entry, EntryId, NAME, Source, State, Status};

/// So much of a line that failed is told, so that there is room for what happened to it.
const LINE: usize = 60;
/// Nobody goes through more of them.
const MOST: usize = 50;

#[derive(Default)]
pub struct Troubles {
    /// From `Engine::trouble`, without those that the log has shown, and those.
    parts: Vec<Status>,
    before: Vec<Status>,
    /// Lines of the user, each once, the newest first.
    failed: Vec<(EntryId, String)>,
}

#[derive(Debug, PartialEq)]
struct Told {
    text: String,
    /// The entry of the log that has more about it.
    entry: Option<EntryId>,
}

impl Troubles {
    pub fn set(&mut self, all: &[Status]) {
        self.before.retain(|s| all.contains(s));
        self.parts = all.iter().filter(|s| s.trouble && !self.before.contains(s)).cloned().collect();
    }

    /// `shown`: it is on the screen.
    pub fn entry(&mut self, entry: &Entry, shown: bool) {
        if entry.source != Source::User || matches!(entry.state, State::Running | State::Stopped) {
            return;
        }
        // Run again since then, the line has a new end. An older run may also end later.
        if self.failed.iter().any(|(id, line)| *line == entry.input && *id > entry.id) {
            return;
        }
        self.failed.retain(|(_, line)| *line != entry.input);
        if matches!(entry.state, State::Failed(_)) && !shown {
            self.failed.insert(0, (entry.id, entry.input.clone()));
            self.failed.truncate(MOST);
        }
    }
    pub fn removed(&mut self, id: EntryId) {
        self.failed.retain(|f| f.0 != id);
    }
    pub fn cleared(&mut self) {
        self.failed.clear();
    }

    /// The whole log is on the screen, or was.
    pub fn read(&mut self, log: &Log) {
        self.failed.clear();
        let (seen, parts) = std::mem::take(&mut self.parts).into_iter().partition(|s| about(s, log).is_some());
        self.parts = parts;
        self.before.extend::<Vec<_>>(seen);
    }

    /// For a window that hides.
    pub fn seen(&mut self, short: &Short, log: &Log) {
        match (short, short.log()) {
            (_, Some(own)) => own.entries.iter().for_each(|e| self.removed(e.id)),
            (Short::Whole(_), _) => self.read(log),
            _ => {}
        }
    }

    fn all(&self, log: &Log, own: &Log) -> Vec<Told> {
        // It makes a noise, and a key ends it.
        let rings = ringing(log).map(|id| Told { text: RINGS.into(), entry: Some(id) });
        let parts = self.parts.iter().filter(|s| about(s, own).is_none());
        let parts = parts.map(|s| Told { text: s.line.text(), entry: about(s, log) });
        let failed = self.failed.iter().filter(|(id, _)| own.find(*id).is_err());
        let failed =
            failed.map(|(id, line)| Told { text: format!("“{}” failed", short(line)), entry: log.find(*id).ok().map(|_| *id) });
        rings.into_iter().chain(parts).chain(failed).collect()
    }
}

/// The entry that a part of the launcher has written about this.
fn about(status: &Status, log: &Log) -> Option<EntryId> {
    let ours = |e: &&Entry| e.input == status.id && matches!(&e.source, Source::Plugin { id, .. } if id == NAME);
    log.entries.iter().find(ours).map(|e| e.id)
}

fn short(line: &str) -> String {
    let line = line.lines().next().unwrap_or_default();
    if line.chars().count() <= LINE { line.into() } else { format!("{}…", line.chars().take(LINE).collect::<String>().trim_end()) }
}

impl Panel {
    pub fn trouble_line(&self, look: &Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let own = self.short.log().filter(|_| self.shortened())?;
        let all = self.troubles.all(&self.log, own);
        let Told { text, entry } = all.first()?;
        let (text, entry, more) = (text.clone(), *entry, all.len() - 1);
        let part = |text: String| div().flex_none().text_color(look.dim).child(text);
        let line = div()
            .id("trouble")
            .role(Role::Button)
            .aria_label(text.clone())
            .flex()
            .flex_none()
            .items_baseline()
            .gap(px(10.))
            .mx(px(8.))
            .my(px(6.))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(10.))
            .text_size(px(14.))
            .cursor_pointer()
            .when(self.pointing(), |l| l.hover(|l| l.bg(look.hover)))
            .child(div().min_w_0().truncate().text_color(look.tone(launcher_core::Tone::Warn)).child(text))
            .children((more > 0).then(|| part(format!("and {more} more"))))
            .children(entry.map(|_| part("↓ shows it".into())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.show_all(cx);
                if let Some(at) = entry.and_then(|id| this.log.find(id).ok()) {
                    this.choose_entry(at, cx);
                }
                cx.notify();
            }));
        Some(line.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, EntryId, Log, NAME, Source, State, Status, Told, Troubles}; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::Line;

    fn entry(id: EntryId, input: &str, state: State) -> Entry {
        Entry { id, at: 0, input: input.into(), source: Source::User, state, blocks: vec![] }
    }
    fn failed() -> State {
        State::Failed("no".into())
    }
    fn status(id: &str, text: &str, trouble: bool) -> Status {
        let provider = if trouble { NAME } else { "plugins" };
        Status { provider: provider.into(), id: id.into(), line: Line::plain(text), action: None, trouble }
    }
    fn texts(t: &Troubles, log: &Log) -> Vec<String> {
        t.all(log, &Log::new(vec![], false)).into_iter().map(|t| t.text).collect()
    }

    #[test]
    fn a_line_that_failed_is_told_until_it_works_or_is_gone() {
        let (mut troubles, log) = (Troubles::default(), Log::new(vec![], false));
        troubles.entry(&entry(1, "$ make", failed()), true);
        assert!(texts(&troubles, &log).is_empty(), "the user has seen it");
        troubles.entry(&entry(2, "$ make", failed()), false);
        troubles.entry(&entry(3, "$ other", failed()), false);
        troubles.entry(&entry(4, "$ make", State::Running), false);
        let other = Source::Plugin { id: "rain".into(), why: String::new() };
        troubles.entry(&Entry { source: other, ..entry(5, "words of a plugin", failed()) }, false);
        assert_eq!(texts(&troubles, &log), ["“$ other” failed", "“$ make” failed"]);
        troubles.entry(&entry(4, "$ make", State::Done), false);
        troubles.entry(&entry(2, "$ other", State::Done), false);
        assert_eq!(texts(&troubles, &log), ["“$ other” failed"], "an older run has ended, not a newer one");
        troubles.removed(3);
        assert!(texts(&troubles, &log).is_empty());

        let long = format!("$ {}", "word ".repeat(40));
        troubles.entry(&entry(6, &long, failed()), false);
        let text = &texts(&troubles, &log)[0];
        assert!(text.chars().count() < 75 && text.ends_with("word…” failed"), "{text}");
        troubles.cleared();
        assert!(texts(&troubles, &log).is_empty());
    }

    #[test]
    fn what_the_log_has_shown_is_told_again_only_when_it_changes() {
        let mut troubles = Troubles::default();
        let (backup, log) = (status("backup", "The backup of today failed", true), status("log", "The log can't be saved", true));
        troubles.set(&[status("rain", "Rain from 14:00", false), backup.clone(), log.clone()]);
        let launcher = Source::Plugin { id: NAME.into(), why: String::new() };
        let mut all = Log::new(vec![Entry { source: launcher, ..entry(7, "backup", failed()) }], false);
        let nothing = Log::new(vec![], false);
        let told = [("The backup of today failed", Some(7)), ("The log can't be saved", None)];
        assert_eq!(troubles.all(&all, &nothing), told.map(|(text, entry)| Told { text: text.into(), entry }));

        troubles.read(&all);
        assert_eq!(texts(&troubles, &all), ["The log can't be saved"], "of this one the log says nothing");
        troubles.set(&[backup.clone()]);
        assert!(texts(&troubles, &all).is_empty());
        troubles.set(&[status("backup", "There was no backup for 3 days", true)]);
        assert_eq!(texts(&troubles, &all).len(), 1);
        troubles.read(&all);
        troubles.set(&[]);
        troubles.set(&[backup]);
        assert_eq!(texts(&troubles, &all).len(), 1, "it was over in between");

        // What a short log shows needs no word.
        troubles.entry(&entry(9, "$ make", failed()), false);
        all.entry(entry(9, "$ make", failed()));
        assert_eq!(troubles.all(&all, &nothing).len(), 2);
        assert_eq!(troubles.all(&all, &Log::new(vec![entry(9, "$ make", failed())], false)).len(), 1);
    }
}
