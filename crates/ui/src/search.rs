//! The log with only what a search has found: while "/parcel" is in the prompt, and after `log only plugins`. The log itself stays behind it as it was.
use crate::log::Log;
use crate::look::{Look, px};
use crate::panel::Panel;
use gpui_kit::{prelude::*, *};
use launcher_core::find::{Filter, is_search};
use launcher_core::{Engine, Entry, EntryId, Hits, Source};
use std::sync::Arc;

/// So many entries are looked for at once, and again as many when the end of them is near.
const SOME: usize = 40;

pub struct Search {
    pub filter: Arc<Filter>,
    /// Has `more` while there may be older ones.
    pub log: Log,
    /// Where to go on.
    before: Option<EntryId>,
    looking: bool,
}

/// The one in the prompt, and the one that a command began and that stays.
#[derive(Clone, Copy, PartialEq)]
enum Which {
    Typed,
    Kept,
}

#[derive(Default)]
pub struct Searches {
    /// What was found, for `Which::Typed` and `Which::Kept`.
    found: [Option<Search>; 2],
    /// Without its task a search doesn't go on.
    tasks: [Option<Task<()>>; 2],
    /// What the log shows still belongs to the text before.
    pub pending: bool,
}

impl Searches {
    fn end(&mut self, which: Which) {
        (self.found[which as usize], self.tasks[which as usize]) = (None, None);
        self.pending &= which != Which::Typed;
    }

    fn all(&mut self) -> impl Iterator<Item = &mut Search> {
        self.found.iter_mut().flatten()
    }

    /// Something that the user did. It has to be seen, so a filter that would hide it ends.
    fn entry(&mut self, entry: &Entry, new: bool) {
        let hidden = |s: &Search| new && entry.source == Source::User && !s.filter.fits(entry);
        if self.found[Which::Kept as usize].as_ref().is_some_and(hidden) {
            self.end(Which::Kept);
        }
        self.all().filter(|s| s.filter.fits(entry)).for_each(|s| s.log.entry(entry.clone()));
    }
}

impl Panel {
    fn which(&self) -> Which {
        if is_search(&self.text) { Which::Typed } else { Which::Kept }
    }
    /// The search that decides what the log shows.
    pub fn found(&self) -> Option<&Search> {
        self.searches.found[self.which() as usize].as_ref()
    }
    /// The log as it is on the screen: all of it, a part, or what was found.
    pub fn listed(&self) -> &Log {
        self.found().map(|s| &s.log).or(self.fold.log()).or(self.short.log()).unwrap_or(&self.log)
    }
    pub fn listed_mut(&mut self) -> &mut Log {
        let which = self.which();
        let found = self.searches.found[which as usize].as_mut().map(|s| &mut s.log);
        found.or(self.fold.log_mut()).or(self.short.log_mut()).unwrap_or(&mut self.log)
    }
    /// Every log there is, for what happens to an entry wherever it is shown.
    pub fn logs(&mut self) -> impl Iterator<Item = &mut Log> {
        let found = self.searches.found.iter_mut().flatten().map(|s| &mut s.log);
        std::iter::once(&mut self.log).chain(self.fold.log_mut()).chain(self.short.log_mut()).chain(found)
    }
    /// Whether the log takes the place of the results, because the prompt has a search in it. What can follow after "@" is a result as any other.
    pub fn searching(&self) -> bool {
        self.items.is_empty() && is_search(&self.text)
    }

    /// The text in the prompt has changed. What was found for the one before stays on the screen until there is an answer.
    pub fn search_typed(&mut self, cx: &mut Context<Self>) {
        if !is_search(&self.text) {
            return self.searches.end(Which::Typed);
        }
        self.searches.pending = true;
        let (engine, text) = (self.engine.clone(), self.text.clone());
        let filter = cx.background_executor().spawn(async move { engine.filter(&text) });
        self.look(Which::Typed, None, async move { filter.await.filter(|f| !f.is_empty()).map(Arc::new) }, cx);
    }

    /// `log only plugins`, or `log all`.
    pub fn search_kept(&mut self, filter: Option<Arc<Filter>>, cx: &mut Context<Self>) {
        (self.entry, self.pin) = (None, None);
        self.searches.end(Which::Kept);
        match filter {
            Some(filter) => self.look(Which::Kept, None, async move { Some(filter) }, cx),
            None => drop(self.show_all(cx)),
        }
    }

    /// False: there was none.
    pub fn search_end(&mut self) -> bool {
        let was = self.found().is_some();
        self.searches = Searches::default();
        was
    }

    pub fn search_entry(&mut self, entry: &Entry) {
        let new = self.log.find(entry.id).is_err();
        self.searches.entry(entry, new);
    }

    /// The end of what was found is near. False: the whole log is on the screen.
    pub fn search_on(&mut self, cx: &mut Context<Self>) -> bool {
        let which = self.which();
        let Some(search) = &mut self.searches.found[which as usize] else { return false };
        if search.log.more && !search.looking {
            search.looking = true;
            let (filter, before) = (search.filter.clone(), search.before);
            self.look(which, Some(before), async move { Some(filter) }, cx);
        }
        true
    }

    /// Looks until there is enough to fill the window. Each call to the engine is short, and dropping the task ends the search.
    /// `on`: where to go on, if it is no new search.
    fn look(
        &mut self,
        which: Which,
        on: Option<Option<EntryId>>,
        filter: impl Future<Output = Option<Arc<Filter>>> + 'static,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine.clone();
        self.searches.tasks[which as usize] = Some(cx.spawn(async move |this, cx| {
            let Some(filter) = filter.await else {
                // Nothing to look for yet, only "/": the whole log.
                let _ = this.update(cx, |this, cx| {
                    this.searches.found[which as usize] = None;
                    this.searches.pending = false;
                    cx.notify();
                });
                return answered(&this, cx);
            };
            let (mut new, mut before, mut count) = (on.is_none(), on.flatten(), 0);
            loop {
                let hits = cx.background_executor().spawn(ask(engine.clone(), filter.clone(), before)).await;
                (before, count) = (hits.next, count + hits.entries.len());
                let looking = before.is_some() && count < SOME;
                let filter = std::mem::take(&mut new).then(|| filter.clone());
                let first = filter.is_some();
                if this.update(cx, |this, cx| this.looked(which, filter, hits, looking, cx)).is_err() {
                    return;
                }
                if first {
                    answered(&this, cx);
                }
                if !looking {
                    return;
                }
            }
        }));
    }

    /// `new`: this is the first answer of another search.
    fn looked(&mut self, which: Which, new: Option<Arc<Filter>>, hits: Hits, looking: bool, cx: &mut Context<Self>) {
        if let Some(filter) = new {
            let log = Log::new(vec![], true);
            self.watch_scrolling(&log.list, cx);
            self.searches.found[which as usize] = Some(Search { filter, log, before: None, looking });
            self.searches.pending &= which != Which::Typed;
        }
        if let Some(search) = &mut self.searches.found[which as usize] {
            (search.before, search.looking) = (hits.next, looking);
            search.log.older(hits.entries, hits.next.is_some());
        }
        cx.notify();
    }

    /// Above the log: what of it is shown.
    pub fn search_title(&self, look: &Look) -> Option<AnyElement> {
        let title = self.found()?.filter.title();
        let line = div().flex_none().px(px(18.)).pt(px(10.)).text_size(px(13.)).text_color(look.dim);
        Some(line.truncate().child(format!("Only {title}")).into_any_element())
    }

    /// In place of entries.
    pub fn search_silence(&self) -> Option<&'static str> {
        self.found().map(|s| if s.looking { "Looking …" } else { "Nothing found" })
    }
}

async fn ask(engine: Arc<Engine>, filter: Arc<Filter>, before: Option<EntryId>) -> Hits {
    engine.find(&filter, before, SOME)
}

/// Keys that have waited for what is found: Enter, or down.
fn answered(panel: &WeakEntity<Panel>, cx: &mut AsyncApp) {
    let window = panel.read_with(cx, |p, _| p.handle()).ok().flatten();
    if let Some(window) = window {
        let _ = window.update(cx, |_, window, cx| panel.update(cx, |p, cx| p.go_on(window, cx)));
    }
}

#[cfg(test)]
mod tests {
    use super::{Search, Searches, Which};
    use crate::log::Log;
    use launcher_core::{Block, Engine, Entry, EntryId, Line, Source, State, store::Memory};
    use std::sync::Arc;

    fn entry(id: EntryId, input: &str, source: Source, text: &str) -> Entry {
        Entry { id, at: 0, input: input.into(), source, state: State::Done, blocks: vec![Block::Text(vec![Line::plain(text)])] }
    }

    #[test]
    fn a_filter_never_hides_what_the_user_does() {
        let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let search = |text: &str| {
            Some(Search { filter: Arc::new(engine.filter(text).unwrap()), log: Log::new(vec![], false), before: None, looking: false })
        };
        let mut searches = Searches { found: [None, search("/@plugins")], ..Searches::default() };
        let ids =
            |s: &Searches, which: Which| s.found[which as usize].as_ref().map(|s| s.log.entries.iter().map(|e| e.id).collect::<Vec<_>>());

        let plugin = || Source::Plugin { id: "rain".into(), why: String::new() };
        searches.entry(&entry(1, "", plugin(), "one"), true);
        searches.entry(&entry(2, "", Source::Timer, "two"), true);
        // This one was there before the filter, and only goes on.
        searches.entry(&entry(3, "make", Source::User, "three"), false);
        assert_eq!(ids(&searches, Which::Kept), Some(vec![1]));
        // One that is typed at the same time has entries of its own, and also changes with them.
        searches.found[0] = search("/words");
        searches.entry(&entry(4, "", plugin(), "words"), true);
        searches.entry(&entry(4, "", plugin(), "more words"), false);
        assert_eq!((ids(&searches, Which::Typed), ids(&searches, Which::Kept)), (Some(vec![4]), Some(vec![4, 1])));
        searches.entry(&entry(5, "make", Source::User, "five"), true);
        assert_eq!((ids(&searches, Which::Typed), ids(&searches, Which::Kept)), (Some(vec![4]), None));
    }
}
