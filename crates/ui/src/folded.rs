//! A start after `keys` has ended the program because the window didn't answer. What the window showed may be the reason, and it would come back:
//! the log, the apps below the prompt, lines and pages of plugins. So the next start begins with the prompt and one line instead, and shows only what
//! the user asks for. Nothing is deleted: the Down key or a click on the line brings all of it back. All sessions of the user share the log, and so
//! they share the mark: it goes away as soon as one of them has shown everything for a while.
use crate::home;
use crate::log::Log;
use crate::look::{Look, px};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::{Entry, Line, Source, Tone, paths};
use std::fs::OpenOptions;
use std::io::{self, ErrorKind};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

/// An empty file among our own. Only the end by `keys` leaves it, no other end of the program.
const MARK: &str = "unanswered";
/// Somebody will do exactly what it says. The log has nothing that `clear` would leave there, except what still runs.
const LINE: &str = "The window hung, so log, apps and pages are folded away, not deleted: ↓ brings them back, “clear” empties the log.";
/// The disk may be as slow as the window. The keyboard mustn't wait for it any longer.
const PATIENCE: Duration = Duration::from_millis(500);
/// When the window has shown everything for so many seconds, all is well.
const WELL: u32 = 3;

pub enum Fold {
    /// As always.
    Open,
    /// What this start has to show of its own: what the user has run since.
    Folded(Box<Log>),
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
    pub fn at_start() -> Fold {
        if is_there(&paths::state()) { Fold::Folded(Box::new(Log::new(vec![], false))) } else { Fold::Open }
    }

    pub fn log(&self) -> Option<&Log> {
        if let Fold::Folded(log) = self { Some(log) } else { None }
    }
    pub fn log_mut(&mut self) -> Option<&mut Log> {
        if let Fold::Folded(log) = self { Some(log) } else { None }
    }

    /// Only what the user runs shows up meanwhile. The rest waits in the log, such as the entry of a reminder: it rings as a notification all the same.
    pub fn entry(&mut self, entry: &Entry) {
        if let Some(log) = self.log_mut().filter(|_| entry.source == Source::User) {
            log.entry(entry.clone());
        }
    }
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
        div().px(px(18.)).py(px(12.)).child(
            div()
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
                .on_click(cx.listener(|this, _, _, cx| this.unfold(cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Fold, Log, Source, is_there, put, take_away}; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::State;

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
        let entry = |id, source| Entry { id, at: 0, input: "x".into(), source, state: State::Done, blocks: vec![] };
        let mut fold = Fold::Folded(Box::new(Log::new(vec![], false)));
        fold.entry(&entry(1, Source::Timer));
        fold.entry(&entry(2, Source::Plugin { id: "p".into(), why: String::new() }));
        fold.entry(&entry(3, Source::User));
        assert_eq!(fold.log().unwrap().entries.iter().map(|e| e.id).collect::<Vec<_>>(), [3]);
        let mut open = Fold::Open;
        open.entry(&entry(4, Source::User));
        assert!(open.log().is_none());
    }
}
