//! A line that is run empties the prompt at once, and its page or its answer comes a moment later. In between there is next to nothing below the
//! prompt, so the window would be low for a frame or two and then high again. It stays as high as it was instead.
use crate::panel::Panel;
use gpui_kit::{Context, Pixels, Task, px};
use launcher_core::EntryId;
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

    /// This entry has something to show now. That a line runs isn't enough: its page may be on the way.
    pub fn steady_until(&mut self, id: EntryId) {
        self.steady.take_if(|s| s.waits_for(id));
    }

    /// The panel is at least so high.
    pub fn least(&self) -> Pixels {
        self.steady.as_ref().map_or(px(0.), |s| s.high)
    }
}
