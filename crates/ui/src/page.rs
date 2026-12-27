//! A plugin's page, which takes the place of the prompt and the log until it is closed. state.rs knows what is on it and what the keys do,
//! view.rs draws it, and here is what connects them with the window and the engine.
mod chart;
mod fit;
mod form;
mod graphic;
mod grid;
mod picture;
mod press;
mod same;
mod shader;
mod sight;
mod state;
mod view;

use crate::look;
use crate::panel::Panel;
use ashpd::desktop::file_chooser::{FileChooserProxy, SelectedFiles};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{prelude::*, *};
use launcher_core::page::{Input, Page, PageEvent};
use launcher_core::{Activation, Event};
use picture::Pictures;
use shader::Shaders;
use sight::{Around, Room, Side, Spot, Whole};
use state::{Came, Did, Had, Name, State, Stop};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// Text is reported to the plugin when nothing was typed for this long.
const PAUSE: Duration = Duration::from_millis(300);

pub struct Open {
    state: State,
    /// Has the keyboard when no text field has it.
    focus: FocusHandle,
    /// The cards, and the buttons of the page below them, which scroll only when there are far too many.
    cards: Room,
    bar: Room,
    /// The row of tabs, and the one that was brought into view last.
    tabs: (ScrollHandle, Option<usize>),
    /// Lists and tables that are long enough to scroll by themselves, by the id of their card.
    lists: HashMap<String, Long>,
    texts: HashMap<Name, Text>,
    /// Text the plugin doesn't know yet.
    unsent: HashMap<Name, Task<()>>,
    pictures: Pictures,
    shaders: Shaders,
    /// Bring what has the focus into view, as soon as it is laid out.
    reveal: bool,
    /// What has the focus comes into sight only with the next picture. Until that is on the screen, nobody can mean it.
    unseen: bool,
    /// How often that was said. A picture that was on its way before doesn't count.
    news: u64,
    /// What the user did last (`Page::press`), and how far the page was scrolled then, or since then by us. With what they have done after it.
    press: u64,
    at: Pixels,
    touched: bool,
    /// The slider or chart that follows the pointer, and where it was when that began. It may be the slider for the width of this window: the place where
    /// it is now would then change with every step, and the window would tremble.
    drag: Option<(Stop, Bounds<Pixels>)>,
    /// What the button of the mouse went down on, for the click that ends when it comes up.
    down: Option<Had>,
    /// The user did something with the mouse last. What they click is in sight, and it must stay below the mouse for the next click. So nothing scrolls
    /// to what has the focus until a key comes.
    mouse: bool,
    /// Of the launcher's question: where everything is.
    layout: Option<Whole>,
    /// There was a pause before the button of the mouse went down.
    still: bool,
    /// Counts this pause, while a question waits for one.
    waits: Option<Task<()>>,
    /// It isn't the answer to what the user did last: the prompt keeps the keyboard until the user takes the page with a key or a click.
    asleep: bool,
    /// The user has run something else since, so it no longer takes the room of the log.
    pub aside: bool,
}

/// A list with so many rows that GPUI makes elements only for those that can be seen. So all rows have the same height.
struct Long {
    handle: UniformListScrollHandle,
    high: f32,
}

/// A text field of the Kit. It belongs to one window, so there are new ones each time the launcher is shown.
struct Text {
    input: Field,
    /// It shows dots, and the Kit neither copies nor cuts what is in it.
    secret: bool,
    _events: Subscription,
}
enum Field {
    One(Entity<InputState>),
    Many(Entity<TextareaState>),
}

/// The same for both kinds.
macro_rules! each {
    ($field:expr, $input:ident => $act:expr) => {
        match $field {
            Field::One($input) => $act,
            Field::Many($input) => $act,
        }
    };
}
impl Field {
    fn value(&self, cx: &App) -> SharedString {
        each!(self, i => i.read(cx).value())
    }
    fn composing(&self, cx: &App) -> bool {
        each!(self, i => i.read(cx).is_composing())
    }
    fn set(&self, text: String, window: &mut Window, cx: &mut App) {
        each!(self, i => i.update(cx, |i, cx| i.set_value(text, window, cx)))
    }
    fn insert(&self, text: String, window: &mut Window, cx: &mut App) {
        each!(self, i => i.update(cx, |i, cx| i.insert(text, window, cx)))
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        each!(self, i => i.update(cx, |i, cx| i.focus(window, cx)))
    }
}

impl Open {
    fn is(&self, provider: &str, page: u64) -> bool {
        self.state.page.provider == provider && self.state.page.id == page
    }
    /// The launcher asks something here.
    pub fn asks(&self) -> bool {
        self.state.page.by == state::PERMISSIONS
    }

    /// The text field with the focus.
    fn text(&self) -> Option<&Text> {
        self.texts.get(&self.state.name(self.state.focus?)?)
    }

    fn room(&self, stop: Stop) -> &Room {
        if let Stop::Button(_) = stop { &self.bar } else { &self.cards }
    }
    /// A row of a long list, which scrolls by itself: the list, where that is, and the row from the start of the list. It doesn't matter whether there is
    /// an element for this row.
    fn in_long(&self, stop: Stop) -> Option<(ScrollHandle, Bounds<Pixels>, (Pixels, Pixels))> {
        let (c, at) = self.state.position(stop)?;
        let list = self.lists.get(&self.state.page.cards.get(c)?.id)?;
        let (handle, high) = (list.handle.0.borrow().base_handle.clone(), look::px(list.high));
        Some((handle, self.cards.place(Spot::Rows(c))?, (high * at as f32, high * (at + 1) as f32)))
    }
    /// From the start of the cards or of the buttons. None: it isn't laid out.
    fn place(&self, stop: Stop) -> Option<Bounds<Pixels>> {
        let measured = self.room(stop).place(Spot::Of(stop));
        let Some((handle, all, (top, bottom))) = self.in_long(stop) else { return measured };
        let row = Bounds { origin: point(all.left(), all.top() + top + handle.offset().y), size: size(all.size.width, bottom - top) };
        match stop {
            // Where it lies in its row, since the list may have been scrolled after that was measured.
            Stop::RowButton(c, r, _) => {
                let (button, was) = (measured?, self.cards.place(Spot::Of(Stop::Row(c, r)))?);
                Some(Bounds { origin: row.origin + (button.origin - was.origin), size: button.size })
                    .filter(|b| b.bottom() <= row.bottom() + px(1.))
            }
            _ => Some(row),
        }
    }
    /// Where something is for the user right now. What isn't laid out hasn't been reached yet.
    fn side(&self, stop: Stop) -> Side {
        let Some(place) = self.place(stop) else {
            // The button of a row that nobody sees.
            let row = if let Stop::RowButton(c, r, _) = stop { self.side(Stop::Row(c, r)) } else { Side::Below };
            return if row == Side::Here { Side::Below } else { row };
        };
        if let Some((_, list, _)) = self.in_long(stop) {
            let side = sight::side((place.top(), place.bottom()), (list.top(), list.bottom()));
            if side != Side::Here {
                return side;
            }
        }
        self.room(stop).side(place)
    }
    fn in_sight(&self) -> bool {
        self.state.focus.is_some_and(|stop| self.side(stop) == Side::Here)
    }

    /// Scrolls until what has the focus can be seen, first its list and then the page. True if anything moves.
    fn show(&self) -> bool {
        let Some(stop) = self.state.focus else { return false };
        let mut moves = false;
        if let Some((handle, list, row)) = self.in_long(stop) {
            let from = -handle.offset().y;
            let start = list.top() - from;
            let thing = self.place(stop).map_or(row, |p| (p.top() - start, p.bottom() - start));
            let to = if thing.0 < from { thing.0 } else { from.max(thing.1 - list.size.height).min(thing.0) };
            if to != from {
                handle.set_offset(point(px(0.), -to));
                moves = true;
            }
        }
        // All of a field or a search if there is room for it, and in any case the part of it that the keys act on.
        let room = self.room(stop);
        for place in [room.place(Spot::With(stop)), self.place(stop)].into_iter().flatten() {
            moves |= room.show(place);
        }
        moves
    }

    /// On the launcher's question: something has come to another place since the last time, whatever the reason is. Something else may be below the mouse
    /// now, so the pause begins again, and a button of the mouse that is still down is for nothing.
    fn has_moved(&mut self, around: Option<Around>) -> bool {
        let Some(around) = around else { return false };
        let new = Whole::new(&self.cards, &self.bar, around);
        let moved = !self.layout.as_ref().is_some_and(|old| old.same(&new));
        if moved {
            (self.layout, self.down) = (Some(new), None);
            self.state.stir();
        }
        moved
    }

    fn not_seen_yet(&mut self) {
        (self.unseen, self.news) = (true, self.news + 1);
    }

    /// The user has done something since the last press.
    fn touched(&self) -> bool {
        self.touched || (self.cards.scroll.offset().y - self.at).abs() > px(1.)
    }

    /// A new version of the page. `asked`: the user has opened it again.
    fn renew(&mut self, page: Page, asked: bool) {
        let answer = asked || page.press != 0 && page.press == self.press && !self.touched();
        let to = match self.state.replace(page, answer) {
            Came::Same if asked => px(0.),
            Came::Same => return,
            Came::Next => px(0.),
            Came::Back(scrolled) => px(scrolled),
        };
        self.reveal = self.state.focus.is_some() && !self.state.fresh;
        self.cards.to(to);
        self.lists.clear();
        self.down = None; // Nothing on it has been clicked.
        self.at = -to;
        self.not_seen_yet();
        self.state.fresh |= asked;
    }
}

impl Panel {
    /// `Event::Page`, `Event::Card` and `Event::ClosePage`.
    pub fn page_changed(&mut self, event: Event, mut window: Option<&mut Window>, cx: &mut Context<Self>) {
        let before = self.page_place();
        let seen = self.page.as_ref().is_some_and(Open::in_sight);
        let of = |open: &Option<Open>, provider: &str, page| open.as_ref().is_some_and(|o| o.is(provider, page));
        match event {
            Event::Page(page) => {
                let page = Arc::unwrap_or_clone(page);
                // It is open without the keyboard, and the user has asked for it again.
                let asleep = self.page.as_ref().is_some_and(|o| o.asleep && o.is(&page.provider, page.id));
                let again = window.is_some() && asleep && self.engine.takes(page.press);
                match self.page_of(&page.provider, page.id) {
                    Some(open) => open.renew(page, again),
                    None => self.page_new(page, window.is_some(), cx),
                }
                if again && let Some(window) = window.as_deref_mut() {
                    self.page_wake(window, cx);
                }
            }
            Event::Card { provider, page, card } => match self.page_of(&provider, page) {
                Some(open) => open.state.card(card, !open.touched()),
                None => return,
            },
            Event::ClosePage { provider, page } if of(&self.page, &provider, page) => return self.page_close(false, window, cx),
            Event::ClosePage { provider, page } if of(&self.behind, &provider, page) => {
                self.behind = None;
                return cx.notify();
            }
            _ => return,
        }
        self.page_pictures(cx);
        if let Some(window) = window {
            self.page_sync(window, cx);
        }
        // News from a plugin may come every second. It must not take back what the user has scrolled, so the page follows the focus only if that was
        // in sight before.
        if self.page_place() != before
            && let Some(open) = &mut self.page
        {
            open.reveal |= seen;
            open.not_seen_yet();
        }
    }

    fn page_of(&mut self, provider: &str, page: u64) -> Option<&mut Open> {
        [&mut self.page, &mut self.behind].into_iter().flatten().find(|o| o.is(provider, page))
    }

    fn page_new(&mut self, page: Page, window: bool, cx: &mut Context<Self>) {
        let takes = window && self.engine.takes(page.press); // Without a window, `page_focus` decides.
        let mut open = Open {
            press: page.press,
            state: State::new(page),
            focus: cx.focus_handle(),
            cards: Room::default(),
            bar: Room::default(),
            tabs: (ScrollHandle::new(), None),
            lists: HashMap::new(),
            texts: HashMap::new(),
            unsent: HashMap::new(),
            pictures: Pictures::default(),
            shaders: Shaders::default(),
            reveal: false,
            unseen: true,
            news: 0,
            at: px(0.),
            touched: false,
            drag: None,
            down: None,
            mouse: false,
            layout: None,
            still: false,
            waits: None,
            asleep: !takes,
            aside: false,
        };
        if open.asleep {
            open.state.focus = None;
        }
        let wanted = self.awake() || self.folded() && self.page.is_some() && !self.page_folded();
        if !takes && wanted {
            // The user is busy with another page, or has asked for one that waits, which this one mustn't take away.
            if let Some(old) = self.behind.replace(open) {
                self.engine.page_event(&old.state.page, PageEvent::Closed);
            }
            return;
        }
        self.page_end(true, cx);
        self.page = Some(open);
    }

    /// The window goes, and the text fields belong to it.
    pub fn page_without_window(&mut self) {
        for open in [&mut self.page, &mut self.behind].into_iter().flatten() {
            open.not_seen_yet();
            open.texts.clear();
            open.tabs.1 = None; // The next window may be narrower.
            (open.layout, open.waits) = (None, None);
        }
    }
    /// It hides. A password isn't for whoever shows the next one.
    pub fn page_hidden(&mut self) {
        self.page_left_once = false;
        for open in [&mut self.page, &mut self.behind].into_iter().flatten() {
            open.state.forget_secrets();
        }
    }

    /// There is a page, and it has the keyboard.
    pub fn awake(&self) -> bool {
        self.page.as_ref().is_some_and(|p| !p.asleep)
    }

    /// It came by itself, and after a window that hung nothing does that until the user has asked for everything. One that somebody has asked for since
    /// then is there as always.
    pub fn page_folded(&self) -> bool {
        self.folded() && self.page.as_ref().is_some_and(|p| p.asleep && p.press == 0 && p.state.page.press == 0)
    }

    /// The page is there without the keyboard, and the empty prompt leaves it the room.
    pub fn page_below(&self) -> bool {
        !self.page_folded()
            && self.page.as_ref().is_some_and(|p| p.asleep && !p.aside)
            && self.text.trim().is_empty()
            && (self.menu.is_none() && self.entry.is_none() && self.pin.is_none())
    }

    /// Keys for a page without the keyboard. All others are for the prompt.
    pub fn page_late_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let below = self.page_below();
        match (key.modifiers.control, key.modifiers.shift, key.key.as_str()) {
            _ if self.page.is_none() || self.page_folded() => return false,
            (true, false, "o") => self.page_wake(window, cx),
            (false, false, "tab" | "down") if below => self.page_wake(window, cx),
            (false, false, "escape") if below => self.page_close(true, Some(window), cx),
            _ => return false,
        }
        true
    }

    /// The user takes the page.
    pub fn page_wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.page else { return };
        (open.asleep, open.drag, open.layout) = (false, None, None);
        open.not_seen_yet();
        self.engine.typed(); // What was started before must not take this page away again.
        open.state.reopened();
        self.page_sync(window, cx);
    }

    /// The page and what has the focus on it.
    fn page_place(&self) -> Option<(String, u64, impl PartialEq + use<>)> {
        let state = &self.page.as_ref()?.state;
        Some((state.page.provider.clone(), state.page.id, state.whereabouts()))
    }

    /// Where the window is, for a question of the launcher.
    fn around(&self, window: &Window) -> Option<Around> {
        self.page.as_ref().filter(|open| open.asks())?;
        Some(Around { scale: window.scale_factor(), window: window.viewport_size(), screens: self.screens() })
    }

    /// Counts how long nothing has happened on the launcher's question, until its buttons can be pressed. This is a timer on the thread of the window, so
    /// that it stands still together with it. There is none for other pages, nor when the pause is over.
    pub fn page_rests(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.page.as_mut().filter(|o| !o.asleep && o.waits.is_none() && !o.state.rested()) else { return };
        cx.notify(); // Its buttons get paler, also after a key that does nothing else.
        open.waits = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(state::TICK).await;
                if !this.update(cx, |this, cx| this.page_ticks(cx)).unwrap_or(false) {
                    break;
                }
            }
        }));
    }
    /// True as long as more of them are needed.
    fn page_ticks(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(open) = &mut self.page else { return false };
        open.state.tick();
        if open.state.rested() {
            open.waits = None;
            cx.notify();
        }
        !open.state.rested()
    }

    /// Scroll to what has the focus.
    fn page_reveal(&mut self) {
        self.page.iter_mut().for_each(|open| open.reveal = true);
    }

    /// The page has been laid out, and only now it is known what can be seen. This runs before the window is painted, so that a letter that is on its
    /// way already finds the field that gets the focus.
    fn page_drawn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let around = self.around(window);
        let Some(open) = self.page.as_mut().filter(|o| !o.asleep) else { return };
        let moved = open.has_moved(around);
        let mut again = moved; // Its buttons look different while they wait.
        if open.state.fresh {
            let sides: HashMap<Stop, Side> = open.state.stops().map(|s| (s, open.side(s))).collect();
            again = open.state.choose(&|s| sides[&s]);
            open.reveal = false;
            open.not_seen_yet();
            match open.text() {
                Some(t) => t.input.focus(window, cx),
                None => open.focus.focus(window, cx),
            }
        }
        if std::mem::take(&mut open.reveal) && !open.mouse {
            let (seen, touched) = (open.in_sight(), open.touched());
            let known = open.state.focus.is_none_or(|s| open.place(s).is_some());
            if open.show() {
                again = true;
                open.reveal = !known; // The button of a row that has an element only now.
                if !seen {
                    open.not_seen_yet();
                }
                if !touched {
                    open.at = open.cards.scroll.offset().y;
                }
            }
        }
        if again || open.unseen {
            let (me, news) = (cx.weak_entity(), open.news);
            window.on_next_frame(move |_, cx| {
                let _ = me.update(cx, |this, cx| {
                    this.page.iter_mut().for_each(|open| open.unseen &= open.news != news);
                    if moved {
                        this.page.iter_mut().for_each(|open| _ = open.state.stir()); // Only now it is on the screen.
                    }
                    if again {
                        cx.notify();
                    }
                });
            });
        }
    }

    /// In a new window: make its text fields, and give the page the keyboard if it had it.
    pub fn page_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The window may be opening for a page that has come already, and that may wait behind an older one.
        if let Some(mut new) = self.behind.take_if(|b| self.engine.takes(b.state.page.press)) {
            new.asleep = false;
            self.page_end(true, cx);
            self.page = Some(new);
            self.page_pictures(cx);
        }
        if let Some(open) = &mut self.page {
            open.asleep = open.asleep && !self.engine.takes(open.state.page.press);
            open.texts.clear();
            open.drag = None;
            open.not_seen_yet();
            match open.asleep {
                true => open.state.focus = None,
                false => open.state.reopened(),
            }
            self.page_sync(window, cx);
        }
    }

    /// The page is a screen of characters, which has all the room there is.
    pub fn page_fills(&self) -> bool {
        self.page.as_ref().is_some_and(|open| grid::alone(&open.state).is_some())
    }

    /// Whether a space does something on the page instead of being typed there.
    pub fn page_is_pressed(&self) -> bool {
        self.page.as_ref().is_some_and(|open| !open.state.types())
    }

    /// True when the key was used. All others go to the text field with the focus.
    pub fn page_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = &mut self.page else { return false };
        (open.touched, open.mouse) = (true, false);
        if open.state.takes_all() && named(key).as_deref() != Some("escape") {
            self.page_left_once = false;
            // None of them does anything else, also those without a name.
            named(key).into_iter().for_each(|name| self.page_tell(PageEvent::Key(name)));
            return true;
        }
        let (m, letter) = (key.modifiers, key.key.chars().count() == 1);
        if m.alt || m.function || (m.platform && !letter) || open.text().is_some_and(|t| t.input.composing(cx)) {
            return false;
        }
        let sides: HashMap<Stop, Side> = open.state.stops().map(|s| (s, open.side(s))).collect();
        let early = open.unseen && matches!(key.key.as_str(), "enter" | "space");
        let side = |s| sides.get(&s).copied().filter(|side| !early || *side != Side::Here).unwrap_or(Side::Below);
        let did = open.state.key(m.control, m.shift, &key.key, &side);
        self.page_left_once &= did == Did::Close;
        // The key that opens the launcher may still be held. We have no shortcuts with it, so a letter is a letter.
        if did == Did::Pass
            && m.platform
            && !m.control
            && let Some(text) = open.text()
        {
            let typed = if m.shift { key.key.to_uppercase() } else { key.key.clone() };
            text.input.insert(key.key_char.clone().unwrap_or(typed), window, cx);
            return true;
        }
        self.page_did(did, window, cx)
    }

    /// The button of the mouse goes down somewhere on the page.
    fn page_pressed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let around = self.around(window);
        let Some(open) = &mut self.page else { return };
        open.has_moved(around); // The window can be somewhere else without a new picture.
        (open.down, open.mouse, open.still) = (None, true, open.state.stir());
        if open.asks() {
            cx.notify();
        }
    }
    /// It goes down on this. A button hears of it before the row that it is in. What has come there only just now isn't meant, also if the button stays
    /// down for long.
    fn page_down(&mut self, stop: Stop) {
        if let Some(open) = self.page.as_mut().filter(|o| o.state.counts(stop, o.still)) {
            open.down = open.down.take().or_else(|| open.state.had_at(stop));
        }
    }
    /// It comes up, on the same thing. Since then a list may have moved, and something else lies there.
    fn page_same(&mut self, stop: Stop, window: &Window) -> bool {
        let around = self.around(window);
        let Some(open) = &mut self.page else { return false };
        open.has_moved(around);
        open.down.as_ref().and_then(|had| open.state.again(had)) == Some(stop)
    }

    /// Something on the page was clicked.
    fn page_click(&mut self, stop: Stop, act: impl FnOnce(&mut State) -> Did, window: &mut Window, cx: &mut Context<Self>) {
        self.page_left_once = false;
        if let Some(open) = self.page.as_mut().filter(|o| o.state.counts(stop, o.still)) {
            (open.state.focus, open.state.fresh, open.touched) = (Some(stop), false, true);
            let did = act(&mut open.state);
            self.page_did(did, window, cx);
        }
    }

    fn page_did(&mut self, did: Did, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match did {
            Did::Pass => return false,
            Did::Nothing => {}
            Did::Send(event) => self.page_tell(event),
            Did::Close => {
                self.page_leave(window, cx);
                return true;
            }
            Did::Scroll(by) => {
                if let Some(open) = &mut self.page {
                    let (scroll, seen) = (&open.cards.scroll, open.in_sight());
                    let to = scroll.bounds().size.height * by - scroll.offset().y;
                    open.cards.to(to.min(scroll.max_offset().y.abs()));
                    if !seen {
                        open.not_seen_yet();
                    }
                }
                cx.notify();
                return true;
            }
            Did::Pick(card, field) => self.page_pick(card, field, cx),
        }
        self.page_sync(window, cx);
        self.page_reveal();
        true
    }

    /// Escape, or the arrow at the top: to where the user came from, if the page has a button for that. The second time in a row it leads to the prompt,
    /// whatever has come of the first, so that no plugin can hold the user.
    fn page_leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let back = self.page.as_ref().and_then(|o| o.state.back()).filter(|_| !self.page_left_once);
        let Some(button) = back else {
            self.engine.typed(); // A page that is still on its way comes too late.
            return self.page_close(true, Some(window), cx);
        };
        self.page_left_once = true;
        self.page_tell(PageEvent::Back(button)); // Never a yes to anything.
        cx.notify();
    }

    /// The plugin gets what was typed before it gets anything else.
    fn page_tell(&mut self, event: PageEvent) {
        let Some(open) = &mut self.page else { return };
        let mut typed: Vec<Name> = open.unsent.drain().map(|(name, _)| name).collect();
        typed.sort();
        for name in typed {
            if let Some(Stop::Field(card, field)) = open.state.find(&name)
                && let Did::Send(change) = open.state.change(card, field)
            {
                self.engine.page_event(&open.state.page, change);
            }
        }
        // What comes of these may be another page.
        let pressed = !matches!(event, PageEvent::Change { .. } | PageEvent::Select { .. } | PageEvent::Closed);
        let press = if pressed { self.engine.press() } else { 0 };
        if pressed {
            let at = open.cards.scroll.offset().y;
            open.state.leaving(f32::from(-at));
            (open.press, open.at, open.touched) = (press, at, false);
        }
        self.engine.page_event_with(&open.state.page, event, Activation { press, ..Activation::default() });
    }

    /// Back to the prompt, or to the page that has been waiting.
    pub fn page_close(&mut self, tell: bool, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let awake = self.awake();
        self.page_left_once = false;
        self.page_end(tell, cx);
        self.page = self.behind.take();
        self.page_pictures(cx);
        if let Some(window) = window {
            // With what the user had begun to type. While the page slept, the prompt had the keyboard all the time.
            if awake {
                let text = self.text.clone();
                self.fill(&text, window, cx);
            }
            self.page_sync(window, cx);
        }
        cx.notify();
    }
    fn page_end(&mut self, tell: bool, cx: &mut Context<Self>) {
        if tell {
            self.page_tell(PageEvent::Closed);
        }
        if let Some(open) = self.page.take() {
            open.pictures.drop(cx);
            open.shaders.drop(cx);
        }
    }

    /// Make the window agree with the state: text fields, their text, the focus.
    fn page_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.page else { return };
        let stops: Vec<(Name, Stop)> = open.state.texts().into_iter().filter_map(|s| Some((open.state.name(s)?, s))).collect();
        open.texts.retain(|name, _| stops.iter().any(|(n, _)| n == name));
        for (name, stop) in stops {
            let (text, many, secret) = (open.state.text(stop), open.state.typing(stop) == Some(true), open.state.secret(stop).is_some());
            match open.texts.get(&name).filter(|t| (matches!(t.input, Field::Many(_)), t.secret) == (many, secret)) {
                Some(t) if t.input.value(cx) == text => {}
                Some(t) => t.input.set(text, window, cx),
                None => {
                    let made = make(name.clone(), text, open.state.placeholder(stop), (many, secret), window, cx);
                    open.texts.insert(name, made);
                }
            }
        }
        match open.text() {
            _ if open.asleep => {}
            Some(t) => t.input.focus(window, cx),
            None => open.focus.focus(window, cx),
        }
        self.page_left(cx);
    }

    /// Text of a field that no longer has the focus doesn't have to wait.
    fn page_left(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.page else { return };
        let here = open.state.focus.and_then(|s| open.state.name(s));
        let left: Vec<Name> = open.unsent.keys().filter(|n| Some(*n) != here.as_ref()).cloned().collect();
        left.iter().for_each(|name| self.page_text_done(name));
        cx.notify();
    }

    fn page_typed(&mut self, name: &Name, text: &str, cx: &mut Context<Self>) {
        self.engine.typed();
        let Some(open) = &mut self.page else { return };
        let Some(stop) = open.state.find(name) else { return };
        if open.state.text(stop) != text {
            open.state.stir();
            // Somebody types, perhaps into a field that has been scrolled away.
            self.page_left_once = false;
            (open.reveal, open.touched, open.mouse) = (true, true, false);
        }
        if open.state.typed(stop, text) {
            let own = name.clone();
            let wait = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let _ = this.update(cx, |this, _| this.page_text_done(&own));
            });
            open.unsent.insert(name.clone(), wait);
        }
        cx.notify();
    }
    fn page_text_done(&mut self, name: &Name) {
        let Some(open) = &mut self.page else { return };
        // Kept until the end, because this can run inside of it.
        let Some(_wait) = open.unsent.remove(name) else { return };
        if let Some(Stop::Field(card, field)) = open.state.find(name)
            && let Did::Send(event) = open.state.change(card, field)
        {
            self.engine.page_event(&open.state.page, event);
        }
    }

    /// Ask for a file or folder. The launcher lies above every window and holds the keyboard, so it hides until there is an answer.
    fn page_pick(&mut self, card: usize, field: usize, cx: &mut Context<Self>) {
        let Some(open) = &self.page else { return };
        let Some(name) = open.state.name(Stop::Field(card, field)) else { return };
        let folder = open.state.field(card, field).is_some_and(|f| matches!(f.input, Input::Folder(_)));
        let id = (open.state.page.provider.clone(), open.state.page.id);
        let there = cx.background_executor().spawn(there());
        cx.spawn(async move |this, cx| {
            let answer = match there.await {
                Ok(()) => {
                    let hidden = this.update(cx, |this, _| {
                        this.dialog.opens(this.window_there());
                        this.engine.send(Event::Hide);
                    });
                    if hidden.is_err() {
                        return;
                    }
                    let answer = cx.background_executor().spawn(choose(folder)).await;
                    let _ = this.update(cx, |this, _| this.dialog.ends());
                    answer
                }
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| {
                if !this.page_picked(&id, &name, answer, cx) {
                    this.left();
                }
            });
        })
        .detach();
    }

    /// The dialog has ended. False if its page is gone, and nobody waits for the answer.
    fn page_picked(
        &mut self,
        id: &(String, u64),
        name: &Name,
        answer: Result<Option<String>, ashpd::Error>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.page.as_mut().filter(|o| o.is(&id.0, id.1)) else { return false };
        let Some(stop) = open.state.find(name) else { return false };
        match answer {
            Ok(Some(path)) => {
                let mouse = open.mouse;
                self.page_typed(name, &path, cx);
                self.page.iter_mut().for_each(|open| open.mouse = mouse); // Nobody has typed this.
                self.page_text_done(name);
            }
            Ok(None) => {}
            Err(e) => {
                launcher_core::complain(format!("no dialog for files: {e}"));
                open.state.warn(stop, "Type the path here. No program that shows files has answered.");
                open.reveal = true;
            }
        }
        self.engine.send(Event::Show { token: None, text: None });
        cx.notify();
        true
    }
}

/// What a page that gets every key calls one: a letter or sign as it is typed ("a", "A", "?"), else its name ("space", "up", "f1"). Before it
/// "ctrl-", "alt-" and "shift-", in this order, where the letter doesn't say it. The key that opens the launcher may still be down, so it counts for
/// nothing. None for keys that aren't for typing, such as those for the volume.
fn named(key: &Keystroke) -> Option<String> {
    const NAMES: [&str; 15] = [
        "space", "enter", "tab", "escape", "backspace", "delete", "insert", "home", "end", "pageup", "pagedown", "left", "right", "up",
        "down",
    ];
    let (m, name) = (key.modifiers, key.key.as_str());
    let typed = key.key_char.as_deref().filter(|t| !m.control && !m.alt && !t.is_empty() && !t.contains(char::is_whitespace));
    if let Some(typed) = typed {
        return Some(typed.into());
    }
    let function = name.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok());
    if !(name.chars().count() == 1 || NAMES.contains(&name) || function) {
        return None;
    }
    let before = [(m.control, "ctrl-"), (m.alt, "alt-"), (m.shift, "shift-")];
    Some(before.iter().filter(|b| b.0).map(|b| b.1).chain([name]).collect())
}

/// Without a program that shows dialogs, this is what fails.
async fn there() -> Result<(), ashpd::Error> {
    FileChooserProxy::new().await?.get_property::<u32>("version").await.map(drop).map_err(Into::into)
}

/// GPUI's own way makes our window the parent of the dialog. Only a normal window may be one, and for ours the compositor ends the connection.
async fn choose(folder: bool) -> Result<Option<String>, ashpd::Error> {
    let title = if folder { "Choose a folder" } else { "Choose a file" };
    let request = SelectedFiles::open_file().title(title).directory(folder).multiple(false).send().await?;
    Ok(request.response().ok().and_then(|files| path(files.uris().first()?.as_str())))
}

/// The path in the address of a file.
fn path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = rest[rest.find('/')?..].bytes();
    let mut out = vec![];
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => u8::from_str_radix(str::from_utf8(&[bytes.next()?, bytes.next()?]).ok()?, 16).ok()?,
            other => other,
        });
    }
    String::from_utf8(out).ok()
}

fn make(name: Name, text: String, hint: String, (many, secret): (bool, bool), window: &mut Window, cx: &mut Context<Panel>) -> Text {
    // What the user does in the field itself: typing, or a click that brings the focus.
    fn heard(this: &mut Panel, name: &Name, event: &InputEvent, text: SharedString, cx: &mut Context<Panel>) {
        match event {
            InputEvent::Change => this.page_typed(name, &text, cx),
            InputEvent::Focus => {
                if let Some(open) = &mut this.page {
                    open.state.focus = open.state.find(name).or(open.state.focus);
                    open.state.fresh = false;
                    this.page_left(cx);
                }
            }
            _ => {}
        }
    }
    let end = text.len();
    if many {
        let input = cx.new(|cx| TextareaState::new(window, cx).placeholder(hint).default_value(text));
        input.update(cx, |i, cx| i.set_selected_range(end..end, cx));
        let events = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            let text = input.read(cx).value();
            heard(this, &name, event, text, cx);
        });
        Text { input: Field::Many(input), secret, _events: events }
    } else {
        // `page_text` writes what is in it while it is empty: the field itself would cut that off anywhere.
        let input = cx.new(|cx| InputState::new(window, cx).masked(secret).default_value(text));
        input.update(cx, |i, cx| i.set_selected_range(end..end, cx));
        let events = cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            let text = input.read(cx).value();
            heard(this, &name, event, text, cx);
        });
        Text { input: Field::One(input), secret, _events: events }
    }
}

#[cfg(test)]
mod tests {
    use super::{named, path};
    use gpui_kit::{Keystroke, Modifiers};

    #[test]
    fn names_of_keys() {
        let press = |key: &str, typed: Option<&str>, m: &str| {
            let modifiers = Modifiers {
                control: m.contains('c'),
                alt: m.contains('a'),
                shift: m.contains('s'),
                platform: m.contains('p'),
                ..Modifiers::default()
            };
            named(&Keystroke { modifiers, key: key.into(), key_char: typed.map(String::from) })
        };
        let all = [
            press("a", Some("a"), ""),
            press("a", Some("A"), "s"),
            press("?", Some("?"), ""),
            press("ö", Some("Ö"), "s"),
            press("a", Some("a"), "p"),
            press("a", None, "c"),
            press("a", Some("a"), "ca"),
            press("a", None, "cs"),
            press("space", Some(" "), ""),
            press("tab", None, "s"),
            press("up", None, "ac"),
            press("f12", None, ""),
            press("escape", None, ""),
            press("escape", None, "s"),
        ];
        let names = [
            "a", "A", "?", "Ö", "a", "ctrl-a", "ctrl-alt-a", "ctrl-shift-a", "space", "shift-tab", "ctrl-alt-up", "f12", "escape",
            "shift-escape",
        ];
        assert_eq!(all, names.map(|n| Some(n.to_string())));
        assert_eq!(["xf86audiomute", "dead_acute", "fx", ""].map(|k| press(k, None, "")), [None, None, None, None]);
    }

    #[test]
    fn addresses_of_files() {
        assert_eq!(path("file:///home/a%20b/%C3%A4.png").as_deref(), Some("/home/a b/ä.png"));
        assert_eq!(path("file://host/tmp/x").as_deref(), Some("/tmp/x"));
        for bad in ["https://example.org/x", "file://", "file:///x%2", "file:///x%zz", "file:///%ff"] {
            assert_eq!(path(bad), None, "{bad}");
        }
    }
}
