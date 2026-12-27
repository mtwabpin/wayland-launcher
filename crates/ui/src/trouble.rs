//! One line right below the prompt while the log isn't there as a whole: a part of the launcher has failed, or a line of the user has, out of
//! sight. Never news, and never a text of a plugin. Whoever opens the log has seen it.
use crate::folded::{RINGS, ringing};
use crate::log::Log;
use crate::look::{Look, px};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::{Entry, EntryId, Line, NAME, Source, State, Status, Tone};

/// So much of a line that failed is told, so that there is room for what happened to it.
const LINE: usize = 60;
/// Nobody goes through more of them.
const MOST: usize = 50;

#[derive(Default)]
pub struct Troubles {
    /// From `Engine::trouble`, without those that the user has seen, and those.
    parts: Vec<Status>,
    before: Vec<Status>,
    /// Lines of the user, each once, the newest first.
    failed: Vec<Failed>,
}

struct Failed {
    id: EntryId,
    line: String,
    /// As much of it as is told.
    quote: String,
    /// Never on the disk: `Engine::failed_privately`.
    private: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Told {
    /// A line of the user, which stands in front of our words. It gives way when there is no room, and they don't.
    quote: Option<String>,
    text: String,
    about: About,
    /// The entry of the log that has more about it.
    entry: Option<EntryId>,
}

#[derive(Clone, Debug, PartialEq)]
enum About {
    Alarm,
    Part(Status),
    Line(EntryId),
}

impl Troubles {
    pub fn set(&mut self, all: &[Status]) {
        self.before.retain(|s| all.contains(s));
        self.parts = all.iter().filter(|s| s.trouble && !self.before.contains(s)).cloned().collect();
    }

    /// Also one that is in the log on the screen: only a layout can say whether the user has seen it.
    pub fn entry(&mut self, entry: &Entry, private: bool) {
        if entry.source != Source::User || matches!(entry.state, State::Running | State::Stopped) {
            return;
        }
        // Run again since then, the line has a new end. An older run may also end later.
        if self.failed.iter().any(|f| f.line == entry.input && f.id > entry.id) {
            return;
        }
        self.failed.retain(|f| f.line != entry.input);
        if matches!(entry.state, State::Failed(_)) {
            self.failed.insert(0, Failed { id: entry.id, line: entry.input.clone(), quote: short(&entry.input), private });
            self.failed.truncate(MOST);
        }
    }
    pub fn removed(&mut self, id: EntryId) {
        self.failed.retain(|f| f.id != id);
    }
    pub fn cleared(&mut self) {
        self.failed.clear();
    }

    /// `log` is on the screen, with these entries in sight. What they say needs no other word.
    fn drawn(&mut self, log: &Log, in_sight: impl Fn(EntryId) -> bool) {
        if self.failed.is_empty() && self.parts.is_empty() {
            return;
        }
        self.failed.retain(|f| !in_sight(f.id));
        let (seen, parts) = std::mem::take(&mut self.parts).into_iter().partition(|s| about(s, log).is_some_and(&in_sight));
        self.parts = parts;
        self.before.extend::<Vec<_>>(seen);
    }

    /// The user has read this one below the prompt and pressed the key for it, also when the log has nothing about it.
    fn answered(&mut self, about: &About) {
        match about {
            About::Part(status) => {
                self.parts.retain(|s| s != status);
                self.before.push(status.clone());
            }
            About::Line(id) => self.removed(*id),
            About::Alarm => {}
        }
    }

    /// For the next start, see `untold.rs`.
    pub fn untold(&self) -> Vec<EntryId> {
        self.failed.iter().filter(|f| !f.private).map(|f| f.id).collect()
    }
    /// From the start before this one, the newest first.
    pub fn again(&mut self, entries: Vec<Entry>) {
        for e in entries.into_iter().filter(|e| e.source == Source::User && matches!(e.state, State::Failed(_))) {
            if !self.failed.iter().any(|f| f.line == e.input) && self.failed.len() < MOST {
                self.failed.push(Failed { id: e.id, quote: short(&e.input), line: e.input, private: false });
            }
        }
    }

    fn all(&self, log: &Log, own: &Log) -> Vec<Told> {
        // It makes a noise, and a key ends it.
        let rings = ringing(log).map(|id| Told { quote: None, text: RINGS.into(), about: About::Alarm, entry: Some(id) });
        let parts = self.parts.iter().filter(|s| about(s, own).is_none());
        let parts = parts.map(|s| Told { quote: None, text: s.line.text(), about: About::Part(s.clone()), entry: about(s, log) });
        let failed = self.failed.iter().filter(|f| own.find(f.id).is_err()).map(|f| Told {
            // It may be a password that was meant for another window. And whoever leaves the log out may do it because others see the screen.
            quote: (!f.private).then(|| f.quote.clone()),
            text: if f.private { "A line failed that isn't saved" } else { "failed" }.into(),
            about: About::Line(f.id),
            entry: log.find(f.id).ok().map(|_| f.id),
        });
        rings.into_iter().chain(parts).chain(failed).collect()
    }
}

/// The entry that a part of the launcher has written about this.
fn about(status: &Status, log: &Log) -> Option<EntryId> {
    let ours = |e: &&Entry| e.input == status.id && matches!(&e.source, Source::Plugin { id, .. } if id == NAME);
    log.entries.iter().find(ours).map(|e| e.id)
}

/// Its beginning. Without signs that nobody sees, as in all of the log: one of them could turn the direction of what stands behind it.
fn short(line: &str) -> String {
    let line: String = line.lines().next().unwrap_or_default().chars().take(LINE * 4).collect();
    let line = Line::plain(&line).text();
    if line.chars().count() <= LINE { line } else { format!("{}…", line.chars().take(LINE).collect::<String>().trim_end()) }
}

impl Told {
    fn whole(&self) -> String {
        self.quote.as_ref().map_or_else(|| self.text.clone(), |quote| format!("“{quote}” {}", self.text))
    }
}

impl Panel {
    /// What the line says, and how many more there are.
    fn trouble_told(&self) -> Option<(Told, usize)> {
        let own = self.short.log().filter(|_| self.shortened())?;
        let mut all = self.troubles.all(&self.log, own).into_iter();
        Some((all.next()?, all.len()))
    }

    /// The Down key or a click, with this line on the screen: the whole log, with the entry chosen that the line is about. False: there is no such
    /// entry, or no line. Then the line is gone all the same.
    pub fn show_told(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((told, _)) = self.trouble_told() else { return false };
        self.troubles.answered(&told.about);
        self.untold_keep(cx);
        self.show_all(cx);
        let entry = told.entry.and_then(|id| self.log.find(id).ok());
        entry.inspect(|at| self.choose_entry(*at, cx)).is_some()
    }

    /// After a layout with the log in it.
    pub fn trouble_drawn(&mut self, cx: &mut Context<Self>) {
        if self.found().is_none() && !self.folded() {
            let log = self.short.log().unwrap_or(&self.log);
            self.troubles.drawn(log, |id| log.in_sight(id));
            self.untold_keep(cx);
        }
    }

    pub fn trouble_line(&self, look: &Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (told, more) = self.trouble_told()?;
        let part = |text: String| div().flex_none().text_color(look.dim).child(text);
        // Each in a row of letters of its own: neither the length of the line nor what is in it changes our words.
        let says = div().min_w_0().flex().text_color(look.tone(Tone::Warn));
        let says = match &told.quote {
            None => says.child(div().min_w_0().truncate().child(told.text.clone())),
            Some(quote) => says
                .child(div().flex_none().child("“"))
                .child(div().min_w_0().truncate().text_color(look.fg).child(quote.clone()))
                .child(div().flex_none().child(format!("” {}", told.text))),
        };
        let line = div()
            .id("trouble")
            .role(Role::Button)
            .aria_label(told.whole())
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
            .child(says)
            .children((more > 0).then(|| part(format!("and {more} more"))))
            // The key does so in any case, see `show_told`. What isn't loaded yet counts as not there: a promise must be true.
            .child(part(if told.entry.is_some() { "↓ shows it" } else { "↓ puts it away" }.into()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_told(cx);
                cx.notify();
            }));
        Some(line.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, EntryId, Line, Log, NAME, Source, State, Status, Troubles}; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::{Engine, Event, store::Memory};
    use std::sync::Arc;

    fn entry(id: EntryId, input: &str, state: State) -> Entry {
        Entry { id, at: 0, input: input.into(), source: Source::User, state, blocks: vec![] }
    }
    fn failed() -> State {
        State::Failed("no".into())
    }
    fn status(id: &str, text: &str, trouble: bool) -> Status {
        let provider = if trouble { NAME } else { "plugins" };
        Status { provider: provider.into(), id: id.into(), line: Line::plain(text), action: None, trouble, nth: 0 }
    }
    fn texts(t: &Troubles, log: &Log) -> Vec<String> {
        t.all(log, &Log::new(vec![], false)).iter().map(|t| t.whole()).collect()
    }
    /// The Down key.
    fn answer(t: &mut Troubles, log: &Log) {
        let first = t.all(log, &Log::new(vec![], false)).remove(0);
        t.answered(&first.about);
    }

    #[test]
    fn a_line_that_failed_is_told_until_it_works_or_is_gone() {
        let (mut troubles, log) = (Troubles::default(), Log::new(vec![], false));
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
        assert!(text.chars().count() < 75 && text.ends_with("…” failed"), "{text}");
        troubles.entry(&entry(7, "$ exit 3 # a\u{202e}b\u{200b}c\nand more", failed()), false);
        assert_eq!(texts(&troubles, &log)[0], "“$ exit 3 # abc” failed", "nothing in it turns the words behind it around");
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
        let now: Vec<_> = troubles.all(&all, &nothing).into_iter().map(|t| (t.whole(), t.entry)).collect();
        assert_eq!(now, told.map(|(text, entry)| (text.to_string(), entry)));

        answer(&mut troubles, &all);
        assert_eq!(texts(&troubles, &all), ["The log can't be saved"], "it was behind “and 1 more”");
        answer(&mut troubles, &all);
        assert!(texts(&troubles, &all).is_empty(), "now the user has read it");
        troubles.set(&[backup.clone(), log.clone()]);
        assert!(texts(&troubles, &all).is_empty(), "both are as they were");
        troubles.set(&[backup.clone()]);
        assert!(texts(&troubles, &all).is_empty());
        troubles.set(&[status("backup", "There was no backup for 3 days", true)]);
        assert_eq!(texts(&troubles, &all).len(), 1);
        answer(&mut troubles, &all);
        troubles.set(&[]);
        troubles.set(&[backup]);
        assert_eq!(texts(&troubles, &all).len(), 1, "it was over in between");

        // What a short log shows needs no word.
        troubles.entry(&entry(9, "$ make", failed()), false);
        all.entry(entry(9, "$ make", failed()));
        assert_eq!(troubles.all(&all, &nothing).len(), 2);
        assert_eq!(troubles.all(&all, &Log::new(vec![entry(9, "$ make", failed())], false)).len(), 1);
    }

    /// Another mistake in the settings in place of the one that was seen. Of all that waits the window gets only the newest, see `queue.rs`.
    #[test]
    fn another_trouble_with_the_same_words_is_news() {
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let newest =
            || std::iter::from_fn(|| events.try_recv().ok()).filter_map(|e| if let Event::Status(s) = e { Some(s) } else { None }).last();
        let says = || engine.trouble("settings", Some(Line::plain("There is a mistake")));
        let (mut troubles, log) = (Troubles::default(), Log::new(vec![], false));
        says();
        troubles.set(&newest().unwrap());
        answer(&mut troubles, &log);
        says();
        assert!(newest().is_none(), "the same one");
        engine.trouble("settings", None);
        says();
        troubles.set(&newest().unwrap());
        assert_eq!(texts(&troubles, &log), ["There is a mistake"]);
    }

    #[test]
    fn only_what_was_in_sight_was_seen() {
        let mut troubles = Troubles::default();
        let launcher = Source::Plugin { id: NAME.into(), why: String::new() };
        let settings = Entry { source: launcher, ..entry(3, "settings", State::Done) };
        let log = Log::new(vec![settings, entry(2, "$ make", failed()), entry(1, "$ other", failed())], false);
        troubles.set(&[status("settings", "Something is wrong in config.toml", true), status("disk", "The disk is full", true)]);
        troubles.entry(&entry(1, "$ other", failed()), false);
        troubles.entry(&entry(2, "$ make", failed()), false);
        troubles.drawn(&log, |_| false);
        assert_eq!(texts(&troubles, &log).len(), 4);
        troubles.drawn(&log, |id| id > 1);
        assert_eq!(texts(&troubles, &log), ["The disk is full", "“$ other” failed"]);
        answer(&mut troubles, &log);
        assert_eq!(texts(&troubles, &log), ["“$ other” failed"], "the rest is told one after the other");
        assert!(!log.in_sight(1), "without a layout nothing is");
    }

    #[test]
    fn the_next_start_tells_of_them_again() {
        let mut troubles = Troubles::default();
        troubles.entry(&entry(7, "$ make", failed()), false);
        troubles.entry(&entry(8, "hunter2", failed()), true);
        assert_eq!(troubles.untold(), [7], "the other one is in no log then");
        troubles.entry(&entry(9, "$ make", failed()), false);
        let other = Source::Timer;
        let before = vec![entry(6, "$ make", failed()), entry(5, "$ other", failed()), entry(4, "$ good", State::Done)];
        troubles.again(before.into_iter().chain([Entry { source: other, ..entry(3, "x", failed()) }]).collect());
        assert_eq!(troubles.untold(), [9, 5]);
    }

    #[test]
    fn what_isnt_saved_isnt_repeated() {
        let (mut troubles, log) = (Troubles::default(), Log::new(vec![], false));
        troubles.entry(&entry(1, "hunter2", failed()), true);
        assert_eq!(texts(&troubles, &log), ["A line failed that isn't saved"]);
        troubles.entry(&entry(2, "$ make", failed()), false);
        assert_eq!(texts(&troubles, &log), ["“$ make” failed", "A line failed that isn't saved"]);
    }
}
