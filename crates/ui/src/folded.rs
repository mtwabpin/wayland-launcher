//! A start after `keys` has ended the program because the window didn't answer. What the window showed may be the reason, and it would come back:
//! the log, the apps below the prompt, lines and pages of plugins. So the next start begins with the prompt and one line instead, and shows only what
//! the user asks for. Nothing is deleted: the Down key or a click on the line brings all of it back. All sessions of the user share the log, and so
//! they share the mark: it goes away as soon as one of them has shown everything for a while.
use crate::home;
use crate::log::{Log, items};
use crate::look::{Look, px};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::{Block, Entry, EntryId, Line, Source, State, Tone, paths};
use std::fs::OpenOptions;
use std::io::{self, ErrorKind};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

/// An empty file among our own. Only the end by `keys` leaves it, no other end of the program.
const MARK: &str = "unanswered";
/// Somebody will do exactly what it says. The log has nothing that `clear` would leave there, except what still runs.
const LINE: &str = "The window hung, so log, apps and pages are folded away, not deleted: ↓ brings them back, “clear” empties the log.";
/// What the user has asked to be told, perhaps where nobody shows notifications. In our words only: the names are folded away too.
pub const RINGS: &str = "An alarm rings: Ctrl+C stops it";
const WENT_OFF: &str = "A timer or a reminder went off: ↓ shows it";
/// The disk may be as slow as the window. The keyboard mustn't wait for it any longer.
const PATIENCE: Duration = Duration::from_millis(500);
/// When the window has shown everything for so many seconds, all is well.
const WELL: u32 = 3;

pub enum Fold {
    /// As always.
    Open,
    /// What this start has to show of its own: what the user has run since, and whether a timer or a reminder went off that isn't among it.
    Folded { own: Box<Log>, went_off: bool },
    /// All is back, but not yet for long enough. The task looks at that while there is a window.
    Trying(Option<Task<()>>),
}

/// For the next start. Called when the window hangs.
pub fn mark() {
    let (done, wait) = std::sync::mpsc::sync_channel(1);
    let write = move || {
        if let Err(e) = put(&paths::state()) {
            launcher_core::complain(format!("the next start can't know that the window hung: {e}"));
        }
        let _ = done.send(());
    };
    if std::thread::Builder::new().spawn(write).is_ok() {
        let _ = wait.recv_timeout(PATIENCE);
    }
}

fn put(folder: &Path) -> io::Result<()> {
    paths::private(folder)?;
    match OpenOptions::new().write(true).create_new(true).mode(0o600).open(folder.join(MARK)) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

fn is_there(folder: &Path) -> bool {
    folder.join(MARK).symlink_metadata().is_ok()
}

fn take_away(folder: &Path) {
    if let Err(e) = std::fs::remove_file(folder.join(MARK))
        && e.kind() != ErrorKind::NotFound
    {
        launcher_core::complain(format!("the next start will be an empty one again: {e}"));
    }
}

impl Fold {
    fn folded() -> Fold {
        Fold::Folded { own: Box::new(Log::new(vec![], false)), went_off: false }
    }
    pub fn at_start() -> Fold {
        if is_there(&paths::state()) { Fold::folded() } else { Fold::Open }
    }

    pub fn log(&self) -> Option<&Log> {
        if let Fold::Folded { own, .. } = self { Some(own) } else { None }
    }
    pub fn log_mut(&mut self) -> Option<&mut Log> {
        if let Fold::Folded { own, .. } = self { Some(own) } else { None }
    }

    /// Only what the user runs shows up meanwhile. The rest waits in the log, which has the entry as it was before this.
    pub fn entry(&mut self, entry: &Entry, log: &Log) {
        let Fold::Folded { own, went_off } = self else { return };
        if entry.source == Source::User {
            own.entry(entry.clone());
        }
        // An alarm had its line while it rang.
        *went_off |= is_over(entry) && !log.find(entry.id).is_ok_and(|i| rings(&log.entries[i]));
    }

    /// What Ctrl+C stops. Of all that is folded away, only an alarm that rings.
    pub fn running(&self, log: &Log) -> Option<EntryId> {
        self.log().map_or_else(|| log.running(), |own| ringing(log).or_else(|| own.running()))
    }
}

pub fn ringing(log: &Log) -> Option<EntryId> {
    log.entries.iter().find(|e| rings(e)).map(|e| e.id)
}

/// An alarm goes on until somebody stops it, with a row for that. A timer that still counts goes on too, but has none.
fn rings(e: &Entry) -> bool {
    e.source == Source::Timer && e.state == State::Running && items(e).any(|i| i.id.starts_with("stop:"))
}

/// Its time has come. One that the user has stopped is done too, but begins with another tone.
fn is_over(e: &Entry) -> bool {
    let good = |b: &Block| matches!(b, Block::Text(lines) if lines.first().and_then(|l| l.0.first()).is_some_and(|s| s.tone == Tone::Good));
    e.source == Source::Timer && e.state == State::Done && e.blocks.first().is_some_and(good)
}

impl Panel {
    pub fn folded(&self) -> bool {
        self.fold.log().is_some()
    }

    /// Everything is there again.
    pub fn unfold(&mut self, cx: &mut Context<Self>) {
        if !self.folded() {
            return;
        }
        self.fold = Fold::Trying(None);
        (self.entry, self.pin) = (None, None);
        self.short.open();
        self.log.fresh();
        self.watch_scrolling(&self.log.list, cx);
        self.load_older(cx);
        self.fold_try(cx);
        cx.notify();
    }

    /// Counts the seconds on the window's own thread, so they only pass while it works.
    pub fn fold_try(&mut self, cx: &mut Context<Self>) {
        let Fold::Trying(task) = &mut self.fold else { return };
        *task = Some(cx.spawn(async move |this, cx| {
            let mut well = 0;
            while well < WELL {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                match this.update(cx, |this, _| (this.window_there(), this.loading)) {
                    Ok((true, loading)) => well = if loading { 0 } else { well + 1 },
                    _ => return, // The next window begins again.
                }
            }
            cx.background_executor().spawn(async { take_away(&paths::state()) }).await;
            let _ = this.update(cx, |this, _| this.fold = Fold::Open);
        }));
    }

    pub fn fold_line(&self, look: &Look, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let more = [
            ringing(&self.log).map(|_| Line::toned(RINGS, Tone::Accent)),
            matches!(self.fold, Fold::Folded { went_off: true, .. }).then(|| Line::toned(WENT_OFF, Tone::Accent)),
        ];
        let more = more.into_iter().flatten().map(|line| div().pt(px(4.)).child(home::text(&line, look)));
        let line = div()
            .id("unfold")
            .role(Role::Button)
            .aria_label(LINE)
            .mx(px(-10.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(10.))
            .cursor_pointer()
            .when(self.pointing(), |l| l.hover(|l| l.bg(look.hover)))
            .child(home::text(&Line::toned(LINE, Tone::Warn), look))
            .on_click(cx.listener(|this, _, _, cx| this.unfold(cx)));
        div().px(px(18.)).py(px(12.)).child(line).children(more)
    }
}

#[cfg(test)]
mod tests {
    // Not everything: the toolkit has a `test` of its own.
    use super::{Block, Entry, Fold, Line, Log, Source, State, Tone, is_there, put, ringing, take_away};

    fn entry(id: i64, source: Source, state: State) -> Entry {
        Entry { id, at: 0, input: "x".into(), source, state, blocks: vec![] }
    }

    #[test]
    fn the_mark_comes_and_goes() {
        let folder = std::env::temp_dir().join(format!("folded-{}", std::process::id()));
        assert!(!is_there(&folder), "no folder, no mark");
        put(&folder).unwrap();
        put(&folder).unwrap(); // Hung again before it went away.
        assert!(is_there(&folder));
        take_away(&folder);
        take_away(&folder);
        assert!(!is_there(&folder));

        // Whatever lies in its place, nothing is written into it.
        let other = folder.join("other");
        std::fs::write(&other, "text").unwrap();
        std::os::unix::fs::symlink(&other, folder.join(super::MARK)).unwrap();
        put(&folder).unwrap();
        assert!(is_there(&folder) && std::fs::read_to_string(&other).unwrap() == "text");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn folded_shows_only_what_the_user_runs() {
        let (mut fold, mut all) = (Fold::folded(), Log::new(vec![], false));
        fold.entry(&entry(1, Source::Timer, State::Done), &all);
        fold.entry(&entry(2, Source::Plugin { id: "p".into(), why: String::new() }, State::Done), &all);
        fold.entry(&entry(3, Source::User, State::Done), &all);
        assert_eq!(fold.log().unwrap().entries.iter().map(|e| e.id).collect::<Vec<_>>(), [3]);
        let mut open = Fold::Open;
        open.entry(&entry(4, Source::User, State::Done), &all);
        assert!(open.log().is_none());

        // Ctrl+C stops nothing that nobody can see: another job, or a timer that still counts.
        all.entry(entry(5, Source::User, State::Running));
        all.entry(Entry { blocks: vec![Block::Big("9:59".into())], ..entry(6, Source::Timer, State::Running) });
        assert_eq!((fold.running(&all), ringing(&all)), (None, None));
        fold.entry(&entry(7, Source::User, State::Running), &all);
        assert_eq!((fold.running(&all), Fold::Open.running(&all)), (Some(7), all.running()));
    }

    /// As the timers send it.
    fn told(id: i64, state: State, title: Tone, row: &str) -> Entry {
        let row = serde_json::json!({ "id": row, "title": "", "kind": "event", "score": 0, "action": { "run": "x" } });
        let row = serde_json::from_value(row).unwrap();
        Entry { blocks: vec![Block::Text(vec![Line::toned("Tea", title)]), Block::List(vec![row])], ..entry(id, Source::Timer, state) }
    }

    #[test]
    fn an_alarm_that_rings_can_be_stopped_and_another_one_that_went_off_is_told() {
        let (mut fold, mut all) = (Fold::folded(), Log::new(vec![], false));
        let mut comes = |fold: &mut Fold, entry: Entry| {
            fold.entry(&entry, &all);
            all.entry(entry);
            (fold.running(&all), matches!(fold, Fold::Folded { went_off: true, .. }))
        };
        assert_eq!(comes(&mut fold, entry(1, Source::User, State::Running)), (Some(1), false));
        assert_eq!(comes(&mut fold, entry(2, Source::Timer, State::Running)), (Some(1), false), "nobody knows yet what it is");
        assert_eq!(comes(&mut fold, told(2, State::Running, Tone::Good, "stop:4")), (Some(2), false), "first the alarm");
        assert_eq!(comes(&mut fold, told(2, State::Done, Tone::Good, "again:4")), (Some(1), false), "its line was there while it rang");
        assert_eq!(comes(&mut fold, told(3, State::Done, Tone::Normal, "again:5")), (Some(1), false), "a timer that the user has stopped");
        assert_eq!(comes(&mut fold, entry(4, Source::Timer, State::Running)), (Some(1), false));
        assert_eq!(comes(&mut fold, told(4, State::Done, Tone::Good, "again:6")), (Some(1), true), "a reminder");
    }
}
