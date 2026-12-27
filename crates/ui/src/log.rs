//! The log below the prompt: newest entry first, as in the mockup. Every line of output is a row of its own, so that long output stays quick.
use gpui_kit::{ListAlignment, ListOffset, ListState, Pixels, px};
use launcher_core::{Block, Entry, EntryId, Item, Line, Source, State};
use std::ops::Range;
use std::time::{Duration, Instant};

/// What a row of the list shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row {
    Pins,
    Empty,
    /// The first row of an entry: its command, source and time.
    Head(usize),
    Body(usize, Part),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub block: usize,
    /// The line, table row or list item inside the block.
    pub at: usize,
    pub last: bool,
}

pub struct Log {
    pub entries: Vec<Entry>,
    /// The row where each entry starts.
    starts: Vec<usize>,
    pub list: ListState,
    /// The newest entry, and since when. A new entry shows from its header on. One that still runs after a moment shows its end instead,
    /// while it grows, until the user scrolls.
    pub follow: Option<(EntryId, Instant)>,
    following: bool,
    /// Where the list was when it last tried to follow, so that it doesn't try forever.
    kept: Option<(usize, Pixels, Pixels)>,
    /// The list has been scrolled to this entry, and hasn't been laid out since.
    revealed: Option<EntryId>,
    /// There may be older ones in the store.
    pub more: bool,
}

/// What ends in this time isn't followed.
const QUICK: Duration = Duration::from_millis(400);
/// Rows above the first entry.
const ABOVE: usize = 1;

impl Log {
    pub fn new(entries: Vec<Entry>, more: bool) -> Log {
        let mut log = Log { entries, starts: vec![], list: new_list(0), follow: None, following: false, kept: None, revealed: None, more };
        log.count();
        log.fresh();
        log
    }

    /// Back to the top, for a new window.
    pub fn fresh(&mut self) {
        self.list = new_list(self.rows());
        self.follow = None;
    }

    fn count(&mut self) {
        let mut at = ABOVE;
        self.starts.clear();
        for e in &self.entries {
            self.starts.push(at);
            at += height(e);
        }
        self.starts.push(at);
    }

    fn rows(&self) -> usize {
        if self.entries.is_empty() { ABOVE + 1 } else { *self.starts.last().unwrap() }
    }

    pub fn row(&self, row: usize) -> Row {
        if row < ABOVE {
            return Row::Pins;
        }
        let entry = self.starts.partition_point(|s| *s <= row) - 1;
        let Some(e) = self.entries.get(entry) else { return Row::Empty };
        let Some(mut at) = (row - self.starts[entry]).checked_sub(1) else { return Row::Head(entry) };
        for (block, b) in e.blocks.iter().enumerate() {
            let n = size(b);
            if at < n {
                return Row::Body(entry, Part { block, at, last: row + 1 == self.starts[entry + 1] });
            }
            at -= n;
        }
        Row::Empty
    }

    pub fn find(&self, id: EntryId) -> Result<usize, usize> {
        self.entries.binary_search_by(|e| id.cmp(&e.id))
    }

    /// Replaces rows of the list. An empty log has one row that says so.
    fn splice(&mut self, old: Range<usize>, new: usize, was_empty: bool) {
        self.count();
        if was_empty || self.entries.is_empty() {
            self.list.reset(self.rows());
        } else {
            self.list.splice(old, new);
        }
    }

    /// After every layout: scrolls to the end of the entry that is followed. True when another frame is needed for it, because
    /// rows have no height before they are drawn once.
    pub fn keep_up(&mut self) -> bool {
        if self.settle() {
            return true;
        }
        let Some((id, since)) = self.follow else { return false };
        let Ok(entry) = self.find(id) else { return false };
        self.following |= self.entries[entry].state == State::Running && since.elapsed() > QUICK;
        if !self.following {
            return false;
        }
        let (last, view, top) = (self.starts[entry + 1] - 1, self.list.viewport_bounds(), self.list.logical_scroll_top());
        let below = match self.list.bounds_for_item(last) {
            Some(row) => row.bottom() - view.bottom(),
            None if last >= top.item_ix => view.size.height,
            None => px(0.),
        };
        let at = (top.item_ix, top.offset_in_item, below);
        if below <= px(0.5) || self.kept == Some(at) {
            return false;
        }
        self.kept = Some(at);
        self.list.scroll_by(below);
        true
    }

    /// A new list doesn't know its height before it is laid out once, and takes itself for higher. Then the end of the log lies below its edge.
    fn settle(&mut self) -> bool {
        let Some(entry) = self.revealed.take().and_then(|id| self.find(id).ok()) else { return false };
        let (view, last) = (self.list.viewport_bounds(), self.list.bounds_for_item(self.starts[entry + 1] - 1));
        let Some(head) = self.list.bounds_for_item(self.starts[entry]) else { return false };
        // All of the entry, or as much of it as there is room for.
        let below = (last.unwrap_or(head).bottom() - view.bottom()).min(head.top() - view.top());
        if below > px(0.5) {
            self.list.scroll_by(below);
        }
        below > px(0.5)
    }

    /// Whether this entry begins in sight, after the last layout. The list also draws what is beyond its edges.
    pub fn in_sight(&self, id: EntryId) -> bool {
        self.find(id).is_ok_and(|entry| self.row_in_sight(self.starts[entry]))
    }
    fn row_in_sight(&self, row: usize) -> bool {
        let view = self.list.viewport_bounds();
        self.list.bounds_for_item(row).is_some_and(|r| r.top() >= view.top() && r.bottom() <= view.bottom())
    }

    /// Scrolls no further than needed to show the start of an entry, or one of its items.
    pub fn reveal(&mut self, entry: usize, item: Option<usize>) {
        self.follow = None;
        let mut row = self.starts[entry];
        if let Some(n) = item {
            let is_item =
                |row: &usize| matches!(self.row(*row), Row::Body(e, part) if matches!(self.entries[e].blocks[part.block], Block::List(_)));
            row = (row..self.starts[entry + 1]).filter(is_item).nth(n).unwrap_or(row);
        }
        if (entry, item) == (0, None) {
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        } else if !self.row_in_sight(row) {
            self.revealed = item.is_none().then(|| self.entries[entry].id);
            self.list.scroll_to(ListOffset { item_ix: row, offset_in_item: px(0.) });
        }
    }

    pub fn entry(&mut self, entry: Entry) {
        let (id, new, was_empty) = (entry.id, height(&entry), self.entries.is_empty());
        match self.find(id) {
            Ok(i) => {
                let old = self.starts[i]..self.starts[i + 1];
                self.entries[i] = entry;
                self.splice(old, new, was_empty);
            }
            Err(i) => {
                let mine = entry.source == Source::User;
                let at = self.starts.get(i).copied().unwrap_or(ABOVE);
                self.entries.insert(i, entry);
                self.splice(at..at, new, was_empty);
                if mine && i == 0 {
                    (self.follow, self.following) = (Some((id, Instant::now())), false);
                    self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
                }
            }
        }
    }

    pub fn lines(&mut self, id: EntryId, block: usize, lines: Vec<Line>, dropped: usize, replaced: usize) {
        let Ok(i) = self.find(id) else { return };
        let before: usize = self.entries[i].blocks.iter().take(block).map(size).sum();
        let Some(Block::Text(all) | Block::Output(all)) = self.entries[i].blocks.get_mut(block) else { return };
        let (old, start) = (all.len(), self.starts[i] + 1 + before);
        let kept = old - replaced.min(old);
        all.truncate(kept);
        all.extend(lines);
        let grown = all.len();
        let dropped = dropped.min(grown);
        all.drain(..dropped);
        // The end first: it doesn't move the rows before it, which keep their measured heights.
        self.list.splice(start + kept..start + old, grown - kept);
        self.list.splice(start..start + dropped, 0);
        self.count();
    }

    pub fn remove(&mut self, id: EntryId) {
        if let Ok(i) = self.find(id) {
            self.entries.remove(i);
            self.splice(self.starts[i]..self.starts[i + 1], 0, false);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.more = false;
        self.splice(0..0, 0, true);
    }

    pub fn older(&mut self, entries: Vec<Entry>, more: bool) {
        self.more = more;
        let newest = self.entries.last().map_or(EntryId::MAX, |e| e.id);
        let was_empty = self.entries.is_empty();
        let end = *self.starts.last().unwrap();
        self.entries.extend(entries.into_iter().filter(|e| e.id < newest));
        self.count();
        let new = *self.starts.last().unwrap() - end;
        self.splice(end..end, new, was_empty);
    }

    pub fn running(&self) -> Option<EntryId> {
        self.entries.iter().find(|e| e.state == State::Running).map(|e| e.id)
    }
}

fn new_list(rows: usize) -> ListState {
    ListState::new(rows, ListAlignment::Top, px(700.))
}

/// What can be opened in an entry.
pub fn items(entry: &Entry) -> impl Iterator<Item = &Item> {
    entry.blocks.iter().flat_map(|b| if let Block::List(items) = b { items.as_slice() } else { &[] })
}

fn size(block: &Block) -> usize {
    match block {
        Block::Text(l) | Block::Output(l) => l.len(),
        Block::Table { head, rows } => rows.len() + !head.is_empty() as usize,
        Block::List(items) => items.len(),
        Block::Big(_) | Block::Progress { .. } | Block::Image(_) => 1,
    }
}

fn height(entry: &Entry) -> usize {
    1 + entry.blocks.iter().map(size).sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: EntryId, lines: usize) -> Entry {
        let text = (0..lines).map(|i| Line::plain(&i.to_string())).collect();
        let blocks = vec![Block::Big("7".into()), Block::Output(text)];
        Entry { id, at: 0, input: format!("line {id}"), source: Source::User, state: State::Running, blocks }
    }

    /// Every row of the list as text, and proof that the list has as many.
    fn rows(log: &Log) -> String {
        assert_eq!(log.list.item_count(), log.rows());
        let row = |r| match log.row(r) {
            Row::Pins => "pins".to_string(),
            Row::Empty => "empty".into(),
            Row::Head(e) => format!("#{}", log.entries[e].id),
            Row::Body(e, p) => {
                let end = if p.last { "." } else { "" };
                match &log.entries[e].blocks[p.block] {
                    Block::Output(l) => format!("{}{end}", l[p.at].text()),
                    _ => format!("big{end}"),
                }
            }
        };
        (0..log.rows()).map(row).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn rows_follow_every_change() {
        let mut log = Log::new(vec![], false);
        assert_eq!(rows(&log), "pins empty");
        log.entry(entry(5, 1));
        log.entry(entry(7, 0));
        assert_eq!(rows(&log), "pins #7 big. #5 big 0.");
        log.entry(entry(6, 2));
        assert_eq!(rows(&log), "pins #7 big. #6 big 0 1. #5 big 0.");
        assert_eq!(log.follow.map(|f| f.0), Some(7), "the newest one, not one that comes late");

        let new = |t: &str| vec![Line::plain(t)];
        log.lines(6, 1, [new("a"), new("b")].concat(), 1, 1);
        assert_eq!(rows(&log), "pins #7 big. #6 big a b. #5 big 0.");
        log.lines(7, 1, new("x"), 0, 9);
        log.lines(7, 0, new("not a block with lines"), 0, 0);
        log.lines(9, 1, new("no such entry"), 0, 0);
        assert_eq!(rows(&log), "pins #7 big x. #6 big a b. #5 big 0.");
        log.lines(6, 1, vec![], 9, 0);
        assert_eq!(rows(&log), "pins #7 big x. #6 big. #5 big 0.");

        log.older(vec![entry(5, 1), entry(3, 0)], false);
        log.remove(6);
        log.entry(Entry { blocks: vec![], ..entry(5, 0) });
        assert_eq!(rows(&log), "pins #7 big x. #5 #3 big.");
        log.clear();
        assert_eq!(rows(&log), "pins empty");
        log.older(vec![entry(2, 0)], false);
        assert_eq!(rows(&log), "pins #2 big.");
    }
}
