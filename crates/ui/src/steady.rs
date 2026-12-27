//! A line that is run empties the prompt at once, and its page or its answer comes a moment later. In between there is next to nothing below the
//! prompt, or the whole log, so the window would be low or high for a frame or two. It stays as high as it was instead.
use crate::panel::Panel;
use gpui_kit::{Context, Pixels, Task, px};
use launcher_core::{Block, Entry, EntryId, State};
use std::time::Duration;

/// What takes longer than this is no flicker.
const MOMENT: Duration = Duration::from_millis(80);

pub struct Steady {
    high: Pixels,
    /// The newest entry of the log when the line was run.
    before: EntryId,
    _end: Task<()>,
}

impl Steady {
    fn waits_for(&self, id: EntryId) -> bool {
        id > self.before
    }
}

/// Whether there is something of it to see below its line. A command that runs begins with a block for lines that aren't there yet.
fn says(entry: &Entry) -> bool {
    let empty = |block: &Block| matches!(block, Block::Text(lines) | Block::Output(lines) if lines.is_empty());
    entry.state != State::Running || !entry.blocks.iter().all(empty)
}

impl Panel {
    /// A line was run.
    pub fn steady(&mut self, cx: &mut Context<Self>) {
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MOMENT).await;
            let _ = this.update(cx, |this, cx| {
                this.steady = None;
                cx.notify();
            });
        });
        let before = self.log.entries.first().map_or(0, |e| e.id);
        self.steady = Some(Steady { high: self.high.get(), before, _end: end });
    }

    /// That a line runs isn't enough: its page or its first words may be on the way.
    pub fn steady_until(&mut self, entry: &Entry) {
        if says(entry) {
            self.steady_over(entry.id);
        }
    }

    /// This entry has something to show now.
    pub fn steady_over(&mut self, id: EntryId) {
        self.steady.take_if(|s| s.waits_for(id));
    }

    /// The panel is as high as this, whatever is in it. None: as high as what is in it.
    pub fn held(&self) -> Option<Pixels> {
        self.steady.as_ref().map(|s| s.high).filter(|high| *high > px(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, Entry, State, says};
    use launcher_core::{Line, Source};

    #[test]
    fn an_empty_block_says_nothing() {
        let mut entry = Entry { id: 1, at: 0, input: "$ seq 9".into(), source: Source::User, state: State::Running, blocks: vec![] };
        assert!(!says(&entry));
        entry.blocks = vec![Block::Output(vec![]), Block::Text(vec![])];
        assert!(!says(&entry));
        entry.blocks = vec![Block::Output(vec![Line::plain("1")])];
        assert!(says(&entry));
        // One that ended without a word has nothing more to wait for.
        (entry.state, entry.blocks) = (State::Done, vec![]);
        assert!(says(&entry));
    }
}
