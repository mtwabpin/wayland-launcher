//! What the window hasn't read yet. Of the news for a page only the newest counts: a plugin that is quicker than the window would fill the
//! memory otherwise.
use launcher_core::Event;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

type Waiting = Arc<Mutex<VecDeque<Event>>>;

pub struct Sender(Waiting, async_channel::Sender<()>);
pub struct Receiver(Waiting, async_channel::Receiver<()>);

pub fn new() -> (Sender, Receiver) {
    let waiting = Waiting::default();
    let (to, news) = async_channel::bounded(1);
    (Sender(waiting.clone(), to), Receiver(waiting, news))
}

impl Sender {
    /// False when the window is gone.
    pub fn send(&self, event: Event) -> bool {
        put(&mut self.0.lock().unwrap(), event);
        let _ = self.1.try_send(()); // When it is full, the window has been told already.
        !self.1.is_closed()
    }
}

impl Receiver {
    /// None at the end.
    pub async fn next(&self) -> Option<Event> {
        loop {
            if let Some(event) = self.now() {
                return Some(event);
            }
            if self.1.recv().await.is_err() {
                return self.now();
            }
        }
    }
    pub fn now(&self) -> Option<Event> {
        self.0.lock().unwrap().pop_front()
    }
}

/// News take the place of what they make out of date. A card never gets before the page it belongs to, and nothing gets past the end of a page.
fn put(waiting: &mut VecDeque<Event>, event: Event) {
    match event {
        Event::Card { provider, page, card } => {
            for old in waiting.iter_mut().rev() {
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
            waiting.push_back(Event::Card { provider, page, card });
        }
        Event::Page(new) => {
            for i in (0..waiting.len()).rev() {
                match &mut waiting[i] {
                    Event::Card { provider, page, .. } if *provider == new.provider && *page == new.id => drop(waiting.remove(i)),
                    Event::Page(p) if p.provider == new.provider && p.id == new.id => {
                        *p = new;
                        return;
                    }
                    Event::ClosePage { provider, page } if *provider == new.provider && *page == new.id => break,
                    _ => {}
                }
            }
            waiting.push_back(Event::Page(new));
        }
        other => waiting.push_back(other),
    }
}

#[cfg(test)]
mod tests {
    use super::put;
    use launcher_core::Event;
    use launcher_core::page::{Body, Card, Page};
    use std::{collections::VecDeque, sync::Arc};

    fn card(id: &str, text: &str) -> Card {
        Card { id: id.into(), title: String::new(), column: 0, body: Body::Code { text: text.into(), language: String::new() } }
    }
    fn news(provider: &str, id: &str, text: &str) -> Event {
        Event::Card { provider: provider.into(), page: 1, card: card(id, text) }
    }
    fn page(texts: &[(&str, &str)]) -> Event {
        Event::Page(Arc::new(Page { id: 1, provider: "a".into(), cards: texts.iter().map(|(id, text)| card(id, text)).collect(), ..Page::default() }))
    }
    /// "a page x=1 y=2", "a x=1", "close", "-" for anything else.
    fn left(events: impl IntoIterator<Item = Event>) -> Vec<String> {
        let mut waiting = VecDeque::new();
        events.into_iter().for_each(|e| put(&mut waiting, e));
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
        waiting.into_iter().map(say).collect()
    }

    #[test]
    fn only_the_newest_of_a_card_waits() {
        let many = (0..10_000).map(|i| news("a", if i % 2 == 0 { "x" } else { "y" }, &i.to_string()));
        assert_eq!(left(many), ["a x=9998", "a y=9999"]);
        assert_eq!(left((0..100).map(|i| page(&[("x", &i.to_string())]))), ["a page x=99"]);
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
}
