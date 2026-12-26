//! A theme with the colours of the wallpaper: when they are looked for, and by whom. How they are made is in `colours.rs`.
//!
//! They are worked out once for each wallpaper, by the program that can draw it, and remembered: at the next start of the launcher nothing is drawn.
//! That can take long, so a thread of its own waits for it, one at a time, and only while there is something to look for.
use super::{Job, Shared, current};
use crate::colours::{self, Colours};
use crate::{Choice, client};
use launcher_core::config::Config;
use launcher_core::ipc::Wallpaper;
use launcher_core::{Engine, lock, watch};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(super) struct Search {
    /// The `colours::key` of the wallpaper that the theme belongs to, or soon will. One that can't be drawn isn't tried again and again.
    of: Option<String>,
    /// It isn't known yet which colours that has.
    unknown: bool,
    /// The theme has the colours of this one now.
    shown: Option<Choice>,
    /// What the thread has to look for next, and whether there is a thread.
    next: Option<(Choice, String)>,
    busy: bool,
    /// Where the file of the shader is that is on, and the folders that have a thread waiting for changes. More than one only until something
    /// changes in the others.
    folder: Option<PathBuf>,
    watched: BTreeSet<PathBuf>,
}

impl Shared {
    /// Brings the theme in line with the wallpaper, if it has its colours. Those that aren't known yet come later.
    pub(super) fn colours(self: &Arc<Shared>, config: &Config) {
        if !config.theme.follows.wallpaper {
            lock(&self.search).folder = None;
            return;
        }
        let saved = self.saved();
        // One that took the wallpaper down isn't drawn here either.
        let choice = current(&saved, None).ok().filter(|c| !saved.trying.refuses(&c.shader));
        self.watch_file(choice);
        let of = choice.map(|c| colours::key(&self.gallery, c));
        // Locked until the theme has them, or the thread could bring older ones after them.
        let mut search = lock(&self.search);
        if of.is_some() && search.of == of {
            return;
        }
        search.of.clone_from(&of);
        (search.next, search.unknown) = (None, false);
        let Some((choice, of)) = choice.zip(of) else {
            search.shown = None;
            return self.surround(None);
        };
        if let Some(made) = colours::remembered(&of) {
            search.shown = Some(choice.clone());
            return self.surround(Some(made));
        }
        (search.next, search.unknown) = (Some((choice.clone(), of)), true);
        if !std::mem::replace(&mut search.busy, true) {
            let shared = self.clone();
            search.busy = std::thread::Builder::new().name("colours".into()).spawn(move || shared.look_for_colours()).is_ok();
            // Without a thread nobody will ever know them.
            search.unknown = search.busy;
        }
    }

    /// Until there is nothing more to look for.
    fn look_for_colours(&self) {
        loop {
            let (choice, of) = {
                let mut search = lock(&self.search);
                let Some(next) = search.next.take() else {
                    search.busy = false;
                    return;
                };
                next
            };
            // When another wallpaper is on meanwhile, nobody needs these.
            let made = colours::request(&choice, || self.engine().is_some() && lock(&self.search).of.as_ref() == Some(&of));
            let mut search = lock(&self.search);
            if search.of.as_ref() != Some(&of) {
                continue;
            }
            search.unknown = false;
            match made {
                Ok(made) => {
                    colours::remember(&of, &made);
                    search.shown = Some(choice);
                    self.surround(Some(made));
                }
                // Its file has a mistake now. The wallpaper shows what it was before, and so does the theme.
                Err(_) if search.shown.as_ref() == Some(&choice) => {}
                Err(_) => {
                    search.shown = None;
                    self.surround(None);
                }
            }
            drop(search);
            // The wallpaper may still wait for the theme, also when that stays the same.
            self.look_again();
        }
    }

    /// Tells the wallpaper which theme there is, as soon as it is clear which colours that has: the desktop may not have said yet whether it wants
    /// light ones, and those of a wallpaper may have to be found. Until then it keeps those from before, or it would change twice in a moment.
    pub(super) fn tell_theme(&self) {
        let Some(engine) = self.engine() else { return };
        // In this order: when they are found, the settings have them before anybody else gets the lock.
        let unknown = lock(&self.search).unknown;
        // Locked until it is said, or an older one could come after it.
        let mut told = lock(&self.told);
        let theme = engine.config().theme.clone();
        let unclear = theme.follows.guess || theme.follows.wallpaper && unknown;
        self.owed.store(unclear, Relaxed);
        if !unclear {
            let heard = client::ask(&Wallpaper::Theme { theme: theme.clone() }).is_ok();
            *told = heard.then_some(theme);
        }
    }

    /// Another wallpaper is on, and the theme in use may have its colours.
    pub(super) fn other_colours(&self, engine: &Engine) {
        if engine.config().theme.follows.wallpaper {
            self.look_again();
        }
    }

    fn look_again(&self) {
        if let Some(jobs) = self.jobs.get().and_then(Weak::upgrade) {
            let _ = jobs.send(Job::Colours);
        }
    }

    fn surround(&self, colours: Option<Colours>) {
        if let Some(engine) = self.engine() {
            engine.surround(|around| around.wallpaper = colours.map(|c| c.0));
        }
    }

    /// The wallpaper shows a changed shader file at once, so the theme needs to know of it too.
    fn watch_file(self: &Arc<Shared>, choice: Option<&Choice>) {
        let source = choice.map(|c| self.gallery.find(&c.shader));
        let mut search = lock(&self.search);
        search.folder = match source {
            // Some programs remove a file before they write the new one.
            Some(Err(_)) => search.folder.take(),
            Some(Ok(source)) => source.path.and_then(|p| Some(p.parent()?.to_path_buf())),
            None => None,
        };
        let Some(folder) = search.folder.clone().filter(|f| !search.watched.contains(f)) else { return };
        let (shared, of) = (Arc::downgrade(self), folder.clone());
        let changed = move || shared.upgrade().is_some_and(|s| s.file_changed(&of));
        let folders = vec![folder.clone()];
        if watch::folders("wallpaper-file", move || folders.clone(), changed).is_ok() {
            search.watched.insert(folder);
        }
    }

    /// False: nobody needs to know any more what happens in this folder.
    fn file_changed(&self, folder: &Path) -> bool {
        let mut search = lock(&self.search);
        let wanted = search.folder.as_deref() == Some(folder) && self.engine().is_some();
        if !wanted {
            search.watched.remove(folder);
        }
        drop(search);
        if wanted {
            self.look_again();
        }
        wanted
    }
}
