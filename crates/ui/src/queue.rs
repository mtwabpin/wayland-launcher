//! What the window hasn't read yet. Of the news for a page only the newest counts: a plugin that is quicker than the window would fill the
//! memory otherwise. The output of commands is held back by the engine, which gets to know how much waits here.
use launcher_core::Event;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct Waiting {
    /// With the time they belong to, see `wanted.rs`.
    events: Mutex<VecDeque<(u32, Event)>>,
    /// How many there are, for `Engine::unseen`.
    count: Arc<AtomicUsize>,
}

pub struct Sender(Arc<Waiting>, async_channel::Sender<()>);
pub struct Receiver(Arc<Waiting>, async_channel::Receiver<()>);

pub fn new(count: Arc<AtomicUsize>) -> (Sender, Receiver) {
    let waiting = Arc::new(Waiting { events: Mutex::default(), count });
    let (to, news) = async_channel::bounded(1);
    (Sender(waiting.clone(), to), Receiver(waiting, news))
}

impl Waiting {
    fn change<T>(&self, how: impl FnOnce(&mut VecDeque<(u32, Event)>) -> T) -> T {
        let mut events = self.events.lock().unwrap();
        let result = how(&mut events);
        // While the lock is held, or an older number could replace a newer one.
        self.count.store(events.len(), Ordering::Relaxed);
        result
    }
}

impl Sender {
    /// False when the window is gone.
    pub fn send(&self, turn: u32, event: Event) -> bool {
        self.0.change(|waiting| put(waiting, turn, event));
        let _ = self.1.try_send(()); // When it is full, the window has been told already.
        !self.1.is_closed()
    }
}

impl Receiver {
    /// None at the end.
    pub async fn next(&self) -> Option<(u32, Event)> {
        loop {
            if let Some(event) = self.now() {
                return Some(event);
            }
            if self.1.recv().await.is_err() {
                return self.now();
            }
        }
    }
    pub fn now(&self) -> Option<(u32, Event)> {
        self.0.change(VecDeque::pop_front)
    }
}

/// News take the place of what they make out of date. A card never gets before the page it belongs to, and nothing gets past the end of a page.
fn put(waiting: &mut VecDeque<(u32, Event)>, turn: u32, event: Event) {
    match event {
        Event::Card { provider, page, card } => {
            for (_, old) in waiting.iter_mut().rev() {
                match old {
                    Event::Card { provider: p, page: n, card: c } if *p == provider && *n == page && c.id == card.id => {
                        *c = card;
                        return;
                    }
                    Event::Page(p) if p.provider == provider && p.id == page => {
                        if let Some(c) = Arc::make_mut(p).cards.iter_mut().find(|c| c.id == card.id) {
                            *c = card;
                        }
                        return;
                    }
                    Event::ClosePage { provider: p, page: n } if *p == provider && *n == page => break,
                    _ => {}
                }
            }
            waiting.push_back((turn, Event::Card { provider, page, card }));
        }
        Event::Page(new) => {
            for i in (0..waiting.len()).rev() {
                match &mut waiting[i].1 {
                    Event::Card { provider, page, .. } if *provider == new.provider && *page == new.id => drop(waiting.remove(i)),
                    Event::Page(p) if p.provider == new.provider && p.id == new.id => {
                        *p = new;
                        return;
                    }
                    Event::ClosePage { provider, page } if *provider == new.provider && *page == new.id => break,
                    _ => {}
                }
            }
            waiting.push_back((turn, Event::Page(new)));
        }
        Event::Status(new) => match waiting.iter_mut().find(|e| matches!(e.1, Event::Status(_))) {
            Some(old) => old.1 = Event::Status(new),
            None => waiting.push_back((turn, Event::Status(new))),
        },
        other => waiting.push_back((turn, other)),
    }
}

#[cfg(test)]
mod tests {
    use super::put;
    use crate::icons::Icons;
    use launcher_core::page::{Body, Card, Page};
    use launcher_core::{Block, Engine, Event, Line, Source, engine::MAX_LINES, store::Memory};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    use std::{collections::VecDeque, sync::Arc};

    fn card(id: &str, text: &str) -> Card {
        Card { id: id.into(), title: String::new(), column: 0, body: Body::Code { text: text.into(), language: String::new() } }
    }
    fn news(provider: &str, id: &str, text: &str) -> Event {
        Event::Card { provider: provider.into(), page: 1, card: card(id, text) }
    }
    fn page(texts: &[(&str, &str)]) -> Event {
        Event::Page(Arc::new(Page {
            id: 1,
            provider: "a".into(),
            cards: texts.iter().map(|(id, text)| card(id, text)).collect(),
            ..Page::default()
        }))
    }
    /// "a page x=1 y=2", "a x=1", "close", "-" for anything else.
    fn left(events: impl IntoIterator<Item = Event>) -> Vec<String> {
        let mut waiting = VecDeque::new();
        events.into_iter().for_each(|e| put(&mut waiting, 0, e));
        let one = |c: &Card| match &c.body {
            Body::Code { text, .. } => format!(" {}={text}", c.id),
            _ => unreachable!(),
        };
        let say = |e: Event| match e {
            Event::Page(p) => format!("{} page{}", p.provider, p.cards.iter().map(one).collect::<String>()),
            Event::Card { provider, card, .. } => format!("{provider}{}", one(&card)),
            Event::ClosePage { .. } => "close".into(),
            _ => "-".into(),
        };
        waiting.into_iter().map(|e| say(e.1)).collect()
    }

    #[test]
    fn only_the_newest_of_a_card_waits() {
        let many = (0..10_000).map(|i| news("a", if i % 2 == 0 { "x" } else { "y" }, &i.to_string()));
        assert_eq!(left(many), ["a x=9998", "a y=9999"]);
        assert_eq!(left((0..100).map(|i| page(&[("x", &i.to_string())]))), ["a page x=99"]);
        assert_eq!(left((0..100).map(|_| Event::Status(Arc::default()))), ["-"]);
        // Another page, and what isn't about pages, stays as it is.
        let mixed = [news("a", "x", "1"), Event::Cleared, news("b", "x", "1"), Event::Cleared, news("a", "x", "2")];
        assert_eq!(left(mixed), ["a x=2", "-", "b x=1", "-"]);
    }

    #[test]
    fn a_page_and_its_cards_keep_their_order() {
        let close = || Event::ClosePage { provider: "a".into(), page: 1 };
        assert_eq!(left([page(&[("x", "1"), ("y", "1")]), Event::Cleared, news("a", "y", "2")]), ["a page x=1 y=2", "-"]);
        assert_eq!(left([page(&[("x", "1")]), news("a", "gone", "2")]), ["a page x=1"], "a card that the page doesn't have");
        assert_eq!(left([news("a", "x", "1"), news("a", "y", "1"), page(&[("x", "2")])]), ["a page x=2"], "the page is newer");
        assert_eq!(left([news("a", "x", "1"), close(), news("a", "x", "2")]), ["a x=1", "close", "a x=2"]);
        assert_eq!(left([page(&[("x", "1")]), close(), page(&[("x", "2")])]), ["a page x=1", "close", "a page x=2"]);
    }

    /// `$ yes` while the window's thread hangs, through everything that lies between the command and the window.
    #[test]
    fn a_window_that_hangs_holds_back_fast_output() {
        let (engine, events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let queue = crate::on_time(events, engine.clone(), Arc::default(), None, async_channel::unbounded().0, Icons::new().0);
        let out = engine.entry("yes", Source::User);
        let block = out.block(Block::Output(vec![]));
        let numbered = |from: usize, to: usize| (from..to).map(|i| Line::plain(&i.to_string())).collect::<Vec<_>>();
        let (start, mut next) = (Instant::now(), 0);
        while start.elapsed() < Duration::from_secs(2) {
            out.append(block, numbered(next, next + 100));
            next += 100;
            std::thread::sleep(Duration::from_millis(1));
        }
        let waiting: Vec<Event> = std::iter::from_fn(|| Some(queue.now()?.1)).collect();
        assert!(waiting.len() < 70, "{} events wait", waiting.len());

        // It goes on, and shows the end of the output without a gap.
        let mut shown: Vec<Line> = vec![];
        let mut waiting = waiting.into_iter();
        let end = Instant::now() + Duration::from_secs(10);
        while shown.last().is_none_or(|l| l.text() != (next - 1).to_string()) {
            assert!(Instant::now() < end, "the last line doesn't come");
            match waiting.next().or_else(|| Some(queue.now()?.1)) {
                None => std::thread::sleep(Duration::from_millis(1)),
                Some(Event::Entry(e)) => shown = if let Some(Block::Output(l)) = e.blocks.first() { l.clone() } else { vec![] },
                Some(Event::Lines { lines, dropped, replaced, .. }) => {
                    shown.truncate(shown.len() - replaced);
                    shown.extend(lines);
                    shown.drain(..dropped);
                }
                Some(other) => panic!("{other:?}"),
            }
        }
        assert!(shown.len() >= MAX_LINES.min(next), "{} lines", shown.len());
        assert!(shown == numbered(next - shown.len(), next));
        assert_eq!(engine.unseen().load(Ordering::Relaxed), 0);
    }
}
