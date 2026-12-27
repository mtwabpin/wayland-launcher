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
    failed: Vec<Failed>,
}

struct Failed {
    id: EntryId,
    line: String,
    /// Never on the disk: `Engine::failed_privately`.
    private: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Told {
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

    /// Also one that is on the screen: only a frame can say that the user has seen it.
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
            self.failed.insert(0, Failed { id: entry.id, line: entry.input.clone(), private });
            self.failed.truncate(MOST);
        }
    }
    pub fn removed(&mut self, id: EntryId) {
        self.failed.retain(|f| f.id != id);
    }
    pub fn cleared(&mut self) {
        self.failed.clear();
    }

    /// A frame has the log in it, or this part of it.
    pub fn drawn(&mut self, short: &Short, log: &Log) {
        if !matches!(short, Short::Closed) {
            self.read(short.log().unwrap_or(log));
        }
    }

    /// What these entries say needs no other word.
    fn read(&mut self, log: &Log) {
        if self.failed.is_empty() && self.parts.is_empty() {
            return;
        }
        self.failed.retain(|f| log.find(f.id).is_err());
        let (seen, parts) = std::mem::take(&mut self.parts).into_iter().partition(|s| about(s, log).is_some());
        self.parts = parts;
        self.before.extend::<Vec<_>>(seen);
    }

    /// The user has asked for the whole log. The one that was on the screen is answered with that, also when the log has nothing about it.
    pub fn answered(&mut self, log: &Log, own: &Log) {
        match self.all(log, own).into_iter().next().map(|told| told.about) {
            Some(About::Part(status)) => {
                self.parts.retain(|s| *s != status);
                self.before.push(status);
            }
            Some(About::Line(id)) => self.removed(id),
            Some(About::Alarm) | None => {}
        }
        self.read(log);
    }

    fn all(&self, log: &Log, own: &Log) -> Vec<Told> {
        // It makes a noise, and a key ends it.
        let rings = ringing(log).map(|id| Told { text: RINGS.into(), about: About::Alarm, entry: Some(id) });
        let parts = self.parts.iter().filter(|s| about(s, own).is_none());
        let parts = parts.map(|s| Told { text: s.line.text(), about: About::Part(s.clone()), entry: about(s, log) });
        let failed = self.failed.iter().filter(|f| own.find(f.id).is_err()).map(|f| Told {
            // It may be a password that was meant for another window. And whoever leaves the log out may do it because others see the screen.
            text: if f.private { "A line failed that isn't saved".into() } else { format!("“{}” failed", short(&f.line)) },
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

fn short(line: &str) -> String {
    let line = line.lines().next().unwrap_or_default();
    if line.chars().count() <= LINE { line.into() } else { format!("{}…", line.chars().take(LINE).collect::<String>().trim_end()) }
}

impl Panel {
    /// There is such a line, if the prompt is empty.
    pub fn troubled(&self) -> bool {
        self.short.log().filter(|_| self.shortened()).is_some_and(|own| !self.troubles.all(&self.log, own).is_empty())
    }

    /// This frame shows what belongs to an empty prompt.
    pub fn trouble_drawn(&mut self) {
        if self.found().is_none() && !self.folded() {
            self.troubles.drawn(&self.short, &self.log);
        }
    }

    pub fn trouble_line(&self, look: &Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let own = self.short.log().filter(|_| self.shortened())?;
        let all = self.troubles.all(&self.log, own);
        let (Told { text, entry, .. }, more) = (all.first()?.clone(), all.len() - 1);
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
            // The key does so in any case, see `answered`.
            .child(part(if entry.is_some() { "↓ shows it" } else { "↓ puts it away" }.into()))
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
    use super::{Entry, EntryId, Log, NAME, Short, Source, State, Status, Troubles}; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::{Line, config::Shown};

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
        let now: Vec<_> = troubles.all(&all, &nothing).into_iter().map(|t| (t.text, t.entry)).collect();
        assert_eq!(now, told.map(|(text, entry)| (text.to_string(), entry)));

        troubles.answered(&all, &nothing);
        assert_eq!(texts(&troubles, &all), ["The log can't be saved"], "it was behind “and 1 more”, and the log says nothing about it");
        troubles.answered(&all, &nothing);
        assert!(texts(&troubles, &all).is_empty(), "now the user has read it");
        troubles.set(&[backup.clone(), log.clone()]);
        assert!(texts(&troubles, &all).is_empty(), "both are as they were");
        troubles.set(&[backup.clone()]);
        assert!(texts(&troubles, &all).is_empty());
        troubles.set(&[status("backup", "There was no backup for 3 days", true)]);
        assert_eq!(texts(&troubles, &all).len(), 1);
        troubles.answered(&all, &nothing);
        troubles.set(&[]);
        troubles.set(&[backup]);
        assert_eq!(texts(&troubles, &all).len(), 1, "it was over in between");

        // What a short log shows needs no word.
        troubles.entry(&entry(9, "$ make", failed()), false);
        all.entry(entry(9, "$ make", failed()));
        assert_eq!(troubles.all(&all, &nothing).len(), 2);
        assert_eq!(troubles.all(&all, &Log::new(vec![entry(9, "$ make", failed())], false)).len(), 1);
    }

    #[test]
    fn a_failure_is_seen_only_in_a_frame_with_the_log() {
        let (mut troubles, mut all, mut short) = (Troubles::default(), Log::new(vec![], false), Short::default());
        short.begin(Shown::Off, &all);
        let mut fails = |troubles: &mut Troubles, short: &mut Short, id| {
            let entry = entry(id, "$ make", failed());
            short.entry(&entry);
            all.entry(entry.clone());
            troubles.entry(&entry, false);
            texts(troubles, &all).len()
        };
        // A page is open, or something is typed: there is no such frame before the window hides.
        assert_eq!(fails(&mut troubles, &mut short, 1), 1);
        troubles.drawn(&Short::default(), &Log::new(vec![], false));
        assert_eq!(fails(&mut troubles, &mut short, 2), 1);
        troubles.drawn(&short, &Log::new(vec![], false));
        assert!(troubles.failed.is_empty(), "the short log has it");

        let mut whole = Short::default();
        whole.begin(Shown::Whole, &Log::new(vec![], false));
        fails(&mut troubles, &mut whole, 3);
        troubles.drawn(&whole, &Log::new(vec![], false));
        assert_eq!(troubles.failed.len(), 1, "the log hasn't come that far");
        troubles.drawn(&whole, &Log::new(vec![entry(3, "$ make", failed())], false));
        assert!(troubles.failed.is_empty());
    }

    #[test]
    fn what_isnt_saved_isnt_repeated() {
        let (mut troubles, log) = (Troubles::default(), Log::new(vec![], false));
        troubles.entry(&entry(1, "hunter2", failed()), true);
        assert_eq!(texts(&troubles, &log), ["A line failed that isn't saved"]);
        troubles.entry(&entry(2, "$ make", failed()), false);
        assert_eq!(texts(&troubles, &log), ["“$ make” failed", "A line failed that isn't saved"]);
    }

    #[test]
    fn a_trouble_whose_entry_was_on_the_screen_isnt_told_again() {
        let (mut troubles, settings) = (Troubles::default(), status("settings", "Something is wrong in config.toml", true));
        let launcher = Source::Plugin { id: NAME.into(), why: String::new() };
        let all = Log::new(vec![Entry { source: launcher, ..entry(7, "settings", State::Done) }], false);
        let mut short = Short::default();
        short.begin(Shown::Last, &Log::new(vec![], false));
        troubles.set(std::slice::from_ref(&settings));
        troubles.drawn(&short, &all);
        assert_eq!(texts(&troubles, &all).len(), 1, "it came while the window was there, so the short log leaves it out");
        short = Short::default();
        short.begin(Shown::Last, &all);
        troubles.drawn(&short, &all);
        troubles.set(&[settings]);
        assert!(texts(&troubles, &all).is_empty(), "the next window has begun with it");
    }
}
