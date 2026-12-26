//! Words from right to left that need several fonts. The text system lays out their parts from left to right, as if they were words of their own in
//! the other direction. (When it searches for the fonts by itself, a word is one part, and all is well.) This turns them around.
use gpui_kit::{FontId, FontRun, Pixels, ShapedGlyph, px};
use std::ops::Range;
use unicode_bidi::BidiInfo;

/// In the order in which the text system lists them: from one side of the line to the other.
pub type Glyphs = Vec<(FontId, ShapedGlyph)>;

/// A part of a word: its glyphs in the order of the text, and its width.
type Part = (Range<usize>, Pixels);

/// `width` measures a text in one font.
pub fn straighten(text: &str, fonts: &[FontRun], glyphs: &mut Glyphs, width: impl Fn(&str, FontId) -> Pixels) {
    if fonts.len() < 2 {
        return;
    }
    let bidi = BidiInfo::new(text, None);
    if !bidi.has_rtl() {
        return;
    }
    let mut order: Vec<usize> = (0..glyphs.len()).collect();
    order.sort_by_key(|i| glyphs[*i].1.index);
    for word in words(text, &bidi, fonts, glyphs, &order, width) {
        turn(&word, glyphs, &order);
    }
}

fn words(
    text: &str,
    bidi: &BidiInfo,
    fonts: &[FontRun],
    glyphs: &Glyphs,
    order: &[usize],
    width: impl Fn(&str, FontId) -> Pixels,
) -> Vec<Vec<Part>> {
    let x = |at: usize| glyphs[order[at]].1.position.x;
    let index = |at: usize| order.get(at).map_or(text.len(), |i| glyphs[*i].1.index);
    let level = |at: usize| bidi.levels.get(index(at)).filter(|level| level.is_rtl());
    let part = |part: Range<usize>| {
        let own = text.get(index(part.start)..index(part.end)).unwrap_or_default();
        let width = width(own, glyphs[order[part.start]].0);
        (part, width)
    };
    let mut end = 0;
    let ends = fonts.iter().map(|run| (end += run.len, order.partition_point(|i| glyphs[*i].1.index < end)).1);
    let ends: Vec<usize> = ends.collect();
    let (mut words, mut from): (Vec<Vec<Part>>, _) = (vec![], 0);
    for (at, to) in ends.iter().copied().zip(ends.iter().copied().skip(1)) {
        // What comes later in the text has to be further left.
        if from < at && at < to && level(at).is_some() && level(at) == level(at - 1) && x(at) > x(at - 1) {
            let next = part(at..(at..to).find(|i| x(*i) < x(at - 1)).unwrap_or(to));
            match words.last_mut().filter(|word| word.last().is_some_and(|last| last.0.end == at)) {
                Some(word) => word.push(next),
                None => words.push(vec![part((from..at).rev().find(|i| x(*i) > x(at)).map_or(from, |i| i + 1)..at), next]),
            }
        }
        from = at;
    }
    words
}

fn turn(word: &[Part], glyphs: &mut Glyphs, order: &[usize]) {
    let all = word.iter().fold(px(0.), |sum, part| sum + part.1);
    let mut before = px(0.);
    let (mut places, mut parts): (Vec<Vec<usize>>, Vec<Glyphs>) = (vec![], vec![]);
    for (part, width) in word {
        let mut own = order[part.clone()].to_vec();
        own.sort_unstable();
        let right = all - *width - before - before;
        parts.push(own.iter().map(|i| glyphs[*i].clone()).collect());
        parts.iter_mut().last().into_iter().flatten().for_each(|glyph| glyph.1.position.x += right);
        places.push(own);
        before += *width;
    }
    // The first part is now on the right, also in the list.
    if places[0] < places[1] {
        parts.reverse();
    }
    let mut places = places.concat();
    places.sort_unstable();
    places.into_iter().zip(parts.into_iter().flatten()).for_each(|(i, glyph)| glyphs[i] = glyph);
}
