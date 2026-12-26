//! Where the things of a page are, and whether they can be seen at this moment.
//!
//! Enter and Space press only what is in sight, so this has to be right whenever a key comes. Places are measured each time the page is laid out, but
//! after that GPUI may move the whole picture when the wheel turns, without laying anything out again. So a place counts from the start of what
//! scrolls, and is compared with how far that is scrolled only when somebody asks.
use super::state::Stop;
use crate::look::px;
use gpui_kit::{prelude::*, *};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// Kept free above and below what is brought into view.
const SPACE: f32 = 12.;
/// Of something that is higher than the page has room for, so much must be in sight.
const PART: f32 = 44.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Here,
    Above,
    Below,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spot {
    /// What the keys act on.
    Of(Stop),
    /// What should be seen with it: the name and the help of a field, or the first rows below a search.
    With(Stop),
    /// All rows of the list or table in this card, or the part of them that is shown at once.
    Rows(usize),
}

/// Something that scrolls: the cards, or the buttons below them.
#[derive(Clone, Default)]
pub struct Room {
    pub scroll: ScrollHandle,
    places: Rc<RefCell<Places>>,
}
#[derive(Default)]
struct Places {
    start: Point<Pixels>,
    all: HashMap<Spot, Bounds<Pixels>>,
}

impl Room {
    /// The first thing in what scrolls. Everything after it is measured from here.
    pub fn start(&self) -> impl IntoElement + use<> {
        let places = self.places.clone();
        let begin = move |at: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            *places.borrow_mut() = Places { start: at.origin, ..Places::default() };
        };
        canvas(begin, |_, _, _, _| {}).absolute().top_0().left_0().size_0()
    }

    /// Lies over something and notes where that is.
    pub fn mark(&self, spot: Spot) -> impl IntoElement + use<> {
        let places = self.places.clone();
        let note = move |at: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            let mut places = places.borrow_mut();
            let start = places.start;
            places.all.insert(spot, Bounds { origin: at.origin - start, size: at.size });
        };
        canvas(note, |_, _, _, _| {}).absolute().inset_0()
    }

    pub fn place(&self, spot: Spot) -> Option<Bounds<Pixels>> {
        self.places.borrow().all.get(&spot).copied()
    }
    pub fn forget(&self) {
        self.places.borrow_mut().all.clear();
    }

    pub fn side(&self, thing: Bounds<Pixels>) -> Side {
        let (from, view) = (-self.scroll.offset().y, self.scroll.bounds().size);
        // What reaches beyond the right edge can't be scrolled to. There is something of it, or it isn't in sight.
        let wide = thing.right().min(view.width) - thing.left().max(gpui_kit::px(0.));
        match side((thing.top(), thing.bottom()), (from, from + view.height)) {
            Side::Here if wide < thing.size.width.min(px(PART) / 2.) => Side::Below,
            side => side,
        }
    }

    /// Scrolls until it can be seen, and no further than that. False if it is there already.
    pub fn show(&self, thing: Bounds<Pixels>) -> bool {
        let (from, high) = (-self.scroll.offset().y, self.scroll.bounds().size.height);
        let to = show((thing.top(), thing.bottom()), (from, from + high)).min(self.scroll.max_offset().y.abs());
        self.to(to)
    }
    pub fn to(&self, to: Pixels) -> bool {
        let to = -to.max(gpui_kit::px(0.));
        let moves = (self.scroll.offset().y - to).abs() >= gpui_kit::px(0.5);
        if moves {
            self.scroll.set_offset(point(gpui_kit::px(0.), to));
        }
        moves
    }
}

type Span = (Pixels, Pixels);

/// Where `thing` is for somebody who sees `view`.
pub fn side(thing: Span, view: Span) -> Side {
    let (high, room) = (thing.1 - thing.0, view.1 - view.0);
    let seen = thing.1.min(view.1) - thing.0.max(view.0);
    // All of it. If there is no room for that, as much as `show` brings into view, but not a mere edge of it.
    let least = high.min((room - px(2. * SPACE)).max(px(PART)));
    match seen + gpui_kit::px(1.) >= least && seen > gpui_kit::px(0.) {
        true => Side::Here,
        false if thing.0 < view.0 => Side::Above,
        false => Side::Below,
    }
}

/// Where the view has to begin for `thing` to be seen. If it is higher than the view, its beginning counts.
pub fn show(thing: Span, view: Span) -> Pixels {
    let room = view.1 - view.0;
    let space = px(SPACE).min((room - (thing.1 - thing.0)) / 2.).max(gpui_kit::px(0.));
    let (first, last) = (thing.0 - space, thing.1 + space - room);
    if first < view.0 { first } else { view.0.max(last.min(first)) }
}

#[cfg(test)]
mod tests {
    use super::{Side, show, side};
    use gpui_kit::px;

    fn at(thing: (f32, f32), view: (f32, f32)) -> Side {
        side((px(thing.0), px(thing.1)), (px(view.0), px(view.1)))
    }

    #[test]
    fn only_all_of_it_is_in_sight() {
        let view = (100., 500.);
        assert_eq!(at((100., 144.), view), Side::Here);
        assert_eq!(at((456., 500.), view), Side::Here);
        assert_eq!(at((456.5, 500.5), view), Side::Here, "a part of a pixel is nothing");
        assert_eq!([at((90., 134.), view), at((470., 514.), view)], [Side::Above, Side::Below], "a part of it isn't enough");
        assert_eq!([at((0., 44.), view), at((900., 944.), view)], [Side::Above, Side::Below]);
        // Higher than there is room for: a picture, or a field with a long help.
        assert_eq!(at((112., 900.), view), Side::Here);
        assert_eq!([at((400., 1200.), view), at((-700., 200.), view)], [Side::Below, Side::Above]);
        // No room at all, because of far too many buttons or keys below the page.
        for view in [(0., 0.), (0., 20.)] {
            assert_eq!(at((0., 44.), view), Side::Below);
        }
    }

    #[test]
    fn what_is_shown_is_in_sight() {
        for high in [10., 44., 300., 390., 400., 2000.] {
            for room in [50., 100., 400.] {
                for from in [0., 90., 700., 3000.] {
                    let (thing, view) = ((px(800.), px(800. + high)), (px(from), px(from + room)));
                    let to = show(thing, view);
                    assert_eq!(side(thing, (to, to + px(room))), Side::Here, "{high} in {room}, from {from}");
                    assert_eq!(show(thing, (to, to + px(room))), to, "and it stays there");
                }
            }
        }
        // No further than needed.
        assert_eq!(show((px(100.), px(144.)), (px(0.), px(400.))), px(0.));
        assert_eq!(show((px(500.), px(544.)), (px(0.), px(400.))), px(156.));
        assert_eq!(show((px(500.), px(544.)), (px(900.), px(1300.))), px(488.));
    }
}
