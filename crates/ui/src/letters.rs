//! Which font draws which character. A font that lacks one needs help from another. GPUI's text system finds that one by trying the fonts of the
//! computer one after the other, for each word. All text passes through here first: a word whose font has everything, which is nearly all text,
//! goes on as it is. For the rest we look up which font has what, in a list that is read once, and name the one that the text system would have
//! found. What no font has gets the empty box of its own font.
//!
//! The text itself is never another one: every index in a line still belongs to the text that came in.
mod fonts;
mod order;
mod platform;

use fonts::Fonts;
use gpui_kit::*;
use icu_normalizer::properties::{CanonicalDecompositionBorrowed, Decomposed};
use icu_properties::{CodePointMapData, props::JoiningType};
use order::Order;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// A text with no more characters like that than this may still go to the text system for its search, until this much time is spent.
/// So the fonts are only read when there is a need.
const FEW: usize = 8;
const SEARCHES: Duration = Duration::from_millis(40);
/// How long the window waits for the fonts in all, before it shows boxes until they are read.
const PATIENCE: Duration = Duration::from_millis(150);
/// So many characters are remembered with their fonts. Then it begins again.
const MOST: usize = 4096;
/// A letter with more marks than this is none of any language. No font is looked for that has them all, and the others get no glyph.
const LONG: usize = 64;

static TURN: AtomicU32 = AtomicU32::new(0);

/// Another number means that characters may have other glyphs than before. For those who keep glyphs from one picture to the next.
pub fn turn() -> u32 {
    TURN.load(Relaxed)
}

/// GPUI's connection to the desktop, with our text system in it. It says so when the window has to be drawn once more.
pub fn platform() -> (Rc<dyn Platform>, async_channel::Receiver<()>) {
    let inner = gpui_kit::platform::current_platform(false);
    let (letters, news) = Letters::new(inner.text_system());
    (Rc::new(platform::Ours { inner, letters: Arc::new(letters) }), news)
}

/// Draws everything again after news. GPUI forgets its shaped lines when a font is added, and doesn't mind if there is none.
pub fn again(cx: &mut App) {
    let _ = cx.text_system().add_fonts(vec![]);
    cx.refresh_windows();
}

pub struct Letters {
    inner: Arc<dyn PlatformTextSystem>,
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
    news: async_channel::Sender<()>,
}

struct State {
    /// What was asked for with each number of a font.
    asked: HashMap<FontId, Asked>,
    /// The fonts that we bring.
    ours: Vec<Cow<'static, [u8]>>,
    known: Known,
    searches: Duration,
    patience: Duration,
    /// Something was drawn as missing that perhaps isn't.
    guessed: bool,
    /// The number of a face as the helper of a font. Not of its family: the italic one may lack what the upright one has.
    helpers: HashMap<(FontId, usize), Option<FontId>>,
    found: HashMap<(FontId, char), Option<FontId>>,
}

struct Asked {
    font: Font,
    /// It has all of ASCII, so that such text needs no look at its letters.
    plain: bool,
}

enum Known {
    Nothing,
    /// A thread reads the fonts.
    Soon,
    All(Fonts),
}

/// A piece of a text: the font for it, or none when no font has it, or none is known.
struct Piece {
    at: Range<usize>,
    /// The one that was asked for.
    own: FontId,
    font: Option<FontId>,
}

type Glyphs = Vec<(FontId, ShapedGlyph)>;

/// A text for the text system in the place of a part of ours, which has other characters where some are missing.
#[derive(Default)]
struct Stretch {
    level: u8,
    text: String,
    fonts: Vec<FontRun>,
    /// For each byte, where that is in the text that came in.
    back: Vec<(usize, Is)>,
}

/// What stands for a character of the text.
#[derive(Clone, Copy, PartialEq)]
enum Is {
    Itself,
    Missing,
    /// Something invisible beside a missing one.
    Mark,
}

impl Stretch {
    fn add(&mut self, c: char, at: usize, is: Is, font: FontId) {
        self.text.push(c);
        self.back.resize(self.text.len(), (at, is));
        match self.fonts.last_mut() {
            Some(last) if last.font_id == font => last.len += c.len_utf8(),
            _ => self.fonts.push(FontRun { len: c.len_utf8(), font_id: font }),
        }
    }
}

impl Letters {
    fn new(inner: Arc<dyn PlatformTextSystem>) -> (Letters, async_channel::Receiver<()>) {
        let (news, receiver) = async_channel::bounded(1);
        let state = State {
            asked: HashMap::new(),
            ours: vec![],
            known: Known::Nothing,
            searches: SEARCHES,
            patience: PATIENCE,
            guessed: false,
            helpers: HashMap::new(),
            found: HashMap::new(),
        };
        (Letters { inner, shared: Arc::new(Shared { state: Mutex::new(state), ready: Condvar::new(), news }) }, receiver)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.shared.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn has(&self, font: FontId, c: char) -> bool {
        has(&|c| self.inner.glyph_for_char(font, c).is_some(), c)
    }

    /// The fonts of the text have all of it, it is only read from the left, and all of it gets a glyph.
    fn usual(&self, text: &str, runs: &[FontRun], state: &State) -> bool {
        let plain = |run: &FontRun| state.asked.get(&run.font_id).is_some_and(|a| a.plain);
        if text.bytes().all(|b| matches!(b, b' '..=b'~')) && runs.iter().all(plain) {
            return true;
        }
        let all = crowded(text).is_empty()
            && parts(text, runs).all(|(at, run)| {
                let plain = plain(run);
                text[at].chars().all(|c| (plain && matches!(c, ' '..='~')) || self.has(run.font_id, c))
            });
        all && !order::turns(text)
    }

    /// Cuts the text where another font has to help. What belongs together, like a letter and its marks, stays in one font.
    fn pieces(&self, text: &str, runs: &[FontRun], state: &mut State) -> Vec<Piece> {
        let mut pieces: Vec<Piece> = vec![];
        for (at, run) in parts(text, runs) {
            let part = &text[at.clone()];
            let mut before = None; // The script of the word until now.
            for (i, cluster) in part.grapheme_indices(true) {
                // A mark can't join a space.
                let space = cluster.chars().next().filter(|c| c.is_whitespace()).map_or(0, char::len_utf8);
                let (space, cluster) = cluster.split_at(space);
                let own = cluster.chars().map(|c| c.script()).find(|s| specific(*s));
                before = if space.is_empty() { own.or(before) } else { own };
                let script = || before.or_else(|| part[i..].chars().take(FEW).map(|c| c.script()).find(|s| specific(*s)));
                self.cluster(space, run.font_id, None, state, &mut pieces);
                self.cluster(cluster, run.font_id, script(), state, &mut pieces);
            }
        }
        pieces
    }

    /// One font for all of it. If there is none, the one that has its start, and what that one lacks is missing.
    fn cluster(&self, mut cluster: &str, own: FontId, script: Option<Script>, state: &mut State, pieces: &mut Vec<Piece>) {
        if cluster.is_empty() {
            return;
        }
        let whole = match cluster.chars().all(|c| self.has(own, c)) {
            true => Some(own),
            false if cluster.chars().nth(LONG).is_some() => None,
            false => self.helper(own, cluster, script, state),
        };
        if whole.is_some() {
            return add(pieces, cluster.len(), own, whole);
        }
        while let Some(first) = cluster.chars().next() {
            let start = &cluster[..first.len_utf8()];
            let font = if self.has(own, first) { Some(own) } else { self.helper(own, start, script, state) };
            let lacks = |font| cluster.char_indices().find(|(_, c)| !self.has(font, *c)).map_or(cluster.len(), |(i, _)| i);
            let len = font.map_or(start.len(), lacks);
            add(pieces, len, own, font);
            cluster = &cluster[len..];
            if font.is_some()
                && let Some(next) = cluster.chars().next()
            {
                add(pieces, next.len_utf8(), own, None);
                cluster = &cluster[next.len_utf8()..];
            }
        }
    }

    /// The font that has all of a cluster, in the order in which the text system would look for it.
    fn helper(&self, own: FontId, cluster: &str, script: Option<Script>, state: &mut State) -> Option<FontId> {
        let State { known: Known::All(fonts), asked, helpers, found, .. } = state else { return None };
        let mut chars = cluster.chars();
        let single = chars.next().filter(|c| chars.next().is_none() && specific(c.script()));
        if let Some(font) = single.and_then(|c| found.get(&(own, c))) {
            return *font;
        }
        let needed: Vec<char> = cluster.chars().filter(|c| !ignorable(*c)).collect();
        let font = asked.get(&own).map(|a| a.font.clone()).unwrap_or_default();
        let helper = fonts.with(&needed, &font, script).into_iter().find_map(|(face, family, weight)| {
            let id = *helpers.entry((own, face)).or_insert_with(|| self.as_helper(&font, own, &family, weight, &needed));
            // The text system chooses among the faces of a family by itself.
            id.filter(|id| needed.iter().all(|c| self.has(*id, *c)))
        });
        if let Some(c) = single {
            if found.len() >= MOST {
                found.clear();
            }
            found.insert((own, c), helper);
        }
        helper
    }

    /// The number of a font as a helper of another one.
    fn as_helper(&self, font: &Font, own: FontId, family: &SharedString, weight: u16, needed: &[char]) -> Option<FontId> {
        let weight = FontWeight(weight.into());
        let glyph = |font, c: &char| self.inner.glyph_for_char(font, *c);
        let direct = self.inner.font_id(&Font { family: family.clone(), weight, fallbacks: None, ..font.clone() });
        if let Some(id) = direct.ok().filter(|id| needed.iter().all(|c| self.has(*id, *c))) {
            return Some(id);
        }
        // Some can't stand alone, like those of emoji. The text system only gives their number away with a character that it has drawn.
        let lacking = |by: &FontId| needed.iter().find(|c| glyph(*by, c).is_none()).copied();
        let drawn = |by: FontId| {
            let c = lacking(&by)?;
            let line = self.inner.layout_line(c.encode_utf8(&mut [0; 4]), px(16.), &[FontRun { len: c.len_utf8(), font_id: by }]);
            line.runs.first().map(|run| run.font_id).filter(|id| glyph(*id, &c).is_some())
        };
        let fallbacks = Some(FontFallbacks::from_fonts(vec![family.to_string()]));
        let id = [weight, font.weight].into_iter().find_map(|weight| {
            let both = self.inner.font_id(&Font { fallbacks: fallbacks.clone(), weight, ..font.clone() }).ok()?;
            drawn(both)
        })?;
        if font.style == FontStyle::Normal {
            return Some(id);
        }
        // One that isn't made for it is drawn at an angle, under another number, which only comes out of a search.
        let size = |font| (self.inner.font_metrics(font).units_per_em, self.inner.font_metrics(font).ascent);
        let same = |other: &FontId| size(*other) == size(id) && needed.iter().all(|c| glyph(*other, c) == glyph(id, c));
        drawn(own).filter(same).or(Some(id))
    }

    /// A line in pieces.
    fn compose(&self, text: &str, size: Pixels, runs: &[FontRun], pieces: &[Piece], order: Option<Order>) -> LineLayout {
        let stretches = self.stretches(text, pieces, order.as_ref());
        let mut widths = HashMap::new();
        let (mut laid, mut before): (Vec<(Glyphs, Pixels)>, _) = (vec![], px(0.));
        for stretch in &stretches {
            let (glyphs, mut wide) = self.lay(stretch, size, &mut widths);
            // A tab goes to the next one of the places that are as far from each other as it is wide alone.
            if stretch.text.ends_with('\t') && wide > px(0.) {
                // A bit more, as the sum may be a bit less than such a place that it has reached.
                wide = wide * ((before / wide + 0.001).floor() + 1.) - before;
            }
            before += wide;
            laid.push((glyphs, wide));
        }
        let levels: Vec<u8> = stretches.iter().map(|stretch| stretch.level).collect();
        let base = order.map_or(0, |order| order.base);
        let (mut places, mut width) = (order::on_screen(&levels), px(0.));
        for place in &places {
            let (glyphs, wide) = &mut laid[*place];
            glyphs.iter_mut().for_each(|glyph| glyph.1.position.x += width);
            width += *wide;
        }
        // The list of glyphs begins on the side where the line does.
        if base & 1 == 1 {
            places.reverse();
        }
        let glyphs = places.into_iter().flat_map(|place| {
            let mut glyphs = std::mem::take(&mut laid[place].0);
            if (levels[place] ^ base) & 1 == 1 {
                glyphs.reverse();
            }
            glyphs
        });
        // As high as with its own fonts alone, so that it doesn't lie lower or higher than its neighbours.
        let mut own: Vec<_> = runs.iter().map(|run| FontRun { len: 1, font_id: run.font_id }).collect();
        own.dedup();
        let alone = self.inner.layout_line(&"m".repeat(own.len()), size, &own);
        LineLayout { runs: in_runs(glyphs.collect()), width, len: text.len(), ..alone }
    }

    /// The parts that are laid out alone. One is enough for a text that is only read from the left, but for tabs.
    fn stretches(&self, text: &str, pieces: &[Piece], order: Option<&Order>) -> Vec<Stretch> {
        let mut all: Vec<Stretch> = vec![];
        let joined = joined(text);
        let mut missing = false;
        // Where the cluster of a character begins, which is the index of its boxes in the line, and whether there are any.
        let (mut clusters, mut cluster, mut torn) = (text.grapheme_indices(true).peekable(), 0, false);
        for piece in pieces {
            let font = piece.font.unwrap_or(piece.own);
            for (i, c) in text[piece.at.clone()].char_indices() {
                let at = piece.at.start + i;
                while let Some((start, whole)) = clusters.next_if(|(start, _)| *start <= at) {
                    // A mark can't join a space.
                    let space = whole.chars().next().filter(|c| c.is_whitespace() && start < at).map_or(0, char::len_utf8);
                    (cluster, torn) = (start + space, false);
                }
                let level = order.map_or(0, |order| order.levels[at]);
                // Each has one font, so that the parts of a word keep their order too.
                let begins = |last: &Stretch| {
                    let other = last.level != level || last.fonts.last().is_none_or(|run| run.font_id != font);
                    order.is_some() && other || c == '\t' || last.text.ends_with('\t')
                };
                // Letters that join do so across a cut as well: this invisible character stands for the neighbour.
                let other = |last: &Stretch| missing || piece.font.is_none() || last.fonts.last().is_some_and(|run| run.font_id != font);
                let joins = joined.get(at) == Some(&true) && all.last().is_some_and(|last| last.level == level && other(last));
                if let Some((last, run)) =
                    all.last_mut().filter(|_| joins).and_then(|last| last.fonts.last().copied().map(|run| (last, run)))
                {
                    last.add('\u{200d}', 0, Is::Mark, run.font_id);
                }
                missing = piece.font.is_none();
                if all.last().is_none_or(begins) {
                    let mut new = Stretch { level, ..Default::default() };
                    match order {
                        Some(_) => order::begin(level).into_iter().for_each(|mark| new.add(mark, 0, Is::Mark, font)),
                        // The text system takes the settings for signs like "!=" from the very start of the line.
                        None => new.add('\u{200b}', 0, Is::Mark, piece.own),
                    }
                    all.push(new);
                }
                let Some(last) = all.last_mut() else { continue };
                if joins {
                    // After the override it needs a character that has a direction, or it isn't in one part with the letter.
                    last.add(order::begin(level)[0], 0, Is::Mark, font);
                    last.add('\u{200d}', 0, Is::Mark, font);
                }
                match piece.font {
                    Some(_) if order.is_some() && order::leads(c) => last.add('\u{200e}', at, Is::Itself, font),
                    Some(_) => last.add(c, if torn { cluster } else { at }, Is::Itself, font),
                    None => {
                        // The space becomes a box. A mark after it mustn't join it.
                        last.add(' ', cluster, Is::Missing, font);
                        last.add('\u{200e}', cluster, Is::Mark, font);
                        torn = true;
                    }
                }
            }
        }
        all
    }

    /// One of them, with its indices in the whole text, and how wide it is.
    fn lay(&self, stretch: &Stretch, size: Pixels, widths: &mut HashMap<FontId, Pixels>) -> (Glyphs, Pixels) {
        let line = self.inner.layout_line(&stretch.text, size, &stretch.fonts);
        let listed = line.runs.into_iter();
        let mut glyphs: Glyphs = listed.flat_map(|run| run.glyphs.into_vec().into_iter().map(move |glyph| (run.font_id, glyph))).collect();
        // Where a box is and how much wider than the space it is. Everything on its right moves.
        let mut wider: Vec<(Pixels, Pixels)> = vec![];
        glyphs.retain_mut(|(font, glyph)| {
            let Some((index, is)) = stretch.back.get(glyph.index).copied() else { return false };
            glyph.index = index;
            if is == Is::Missing {
                let more = *widths.entry(*font).or_insert_with(|| self.wider(*font, glyph.id, size));
                glyph.id = GlyphId(0);
                wider.push((glyph.position.x, more));
            }
            is != Is::Mark
        });
        wider.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut sum = px(0.);
        for (_, more) in &mut wider {
            sum += *more;
            *more = sum;
        }
        for (_, glyph) in &mut glyphs {
            if let Some(last) = wider.partition_point(|w| w.0 < glyph.position.x).checked_sub(1) {
                glyph.position.x += wider[last].1;
            }
        }
        (glyphs, line.width + sum)
    }

    /// How much wider the box of a font is than another glyph.
    fn wider(&self, font: FontId, than: GlyphId, size: Pixels) -> Pixels {
        let wide = |id| self.inner.advance(font, id).map_or(0., |a| a.width);
        size * ((wide(GlyphId(0)) - wide(than)) / self.inner.font_metrics(font).units_per_em.max(1) as f32)
    }

    fn read(&self, state: &mut State) {
        if !matches!(state.known, Known::Nothing) {
            return;
        }
        state.known = Known::Soon;
        let (shared, ours) = (self.shared.clone(), state.ours.clone());
        let read = move || {
            let fonts = fonts::read(ours);
            let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.known = Known::All(fonts);
            if state.guessed {
                TURN.fetch_add(1, Relaxed);
                let _ = shared.news.try_send(());
            }
            shared.ready.notify_all();
        };
        let _ = std::thread::Builder::new().name("fonts".into()).spawn(read);
    }

    /// GPUI puts the paragraphs of a line one after the other, each with its own direction, and so do we. What ends one stands alone.
    fn paragraphs(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut line = LineLayout { font_size: size, len: text.len(), ..Default::default() };
        let (mut glyphs, mut start): (Glyphs, _) = (vec![], 0);
        while let Some(first) = text[start..].chars().next() {
            let end = text[start..].find(order::ends).filter(|end| *end > 0).map_or(text.len(), |end| start + end);
            let end = if order::ends(first) { start + first.len_utf8() } else { end };
            let of = |(at, run): (Range<usize>, &FontRun)| {
                let len = at.end.min(end).checked_sub(at.start.max(start))?;
                Some(FontRun { len, font_id: run.font_id })
            };
            let next = self.line(&text[start..end], size, &parts(text, runs).filter_map(of).collect::<Vec<_>>());
            for run in next.runs {
                glyphs.extend(run.glyphs.into_vec().into_iter().map(|mut glyph| {
                    glyph.index += start;
                    glyph.position.x += line.width;
                    (run.font_id, glyph)
                }));
            }
            line.width += next.width;
            (line.ascent, line.descent) = (line.ascent.max(next.ascent), line.descent.max(next.descent));
            start = end;
        }
        LineLayout { runs: in_runs(glyphs), ..line }
    }

    fn line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        let state = self.state();
        if self.usual(text, runs, &state) {
            drop(state);
            return self.inner.layout_line(text, size, runs);
        }
        if text.contains(order::ends) && text.chars().nth(1).is_some() {
            drop(state);
            return self.paragraphs(text, size, runs);
        }
        drop(state);
        let (out, order) = (crowded(text), Order::of(text));
        if out.is_empty() {
            return self.in_pieces(text, size, runs, order);
        }
        // The rest is laid out as if they weren't there. Only the order is that of the whole text.
        let mut out = out.into_iter().peekable();
        let (mut rest, mut back) = (String::new(), vec![]);
        for (i, c) in text.char_indices() {
            while out.next_if(|range| range.end <= i).is_some() {}
            if out.peek().is_none_or(|range| !range.contains(&i)) {
                rest.push(c);
                back.extend(i..i + c.len_utf8());
            }
        }
        let place = |i: usize| back.partition_point(|at| *at < i);
        let runs = parts(text, runs).map(|(at, run)| FontRun { len: place(at.end) - place(at.start), font_id: run.font_id });
        let order = order.map(|order| Order { levels: back.iter().map(|i| order.levels[*i]).collect(), ..order });
        let line = self.in_pieces(&rest, size, &runs.filter(|run| run.len > 0).collect::<Vec<_>>(), order);
        let glyphs = line.runs.into_iter().flat_map(|run| run.glyphs.into_vec().into_iter().map(move |glyph| (run.font_id, glyph)));
        let glyphs = glyphs.map(|(font, glyph)| (font, ShapedGlyph { index: back.get(glyph.index).map_or(text.len(), |i| *i), ..glyph }));
        LineLayout { runs: in_runs(glyphs.collect()), len: text.len(), ..line }
    }

    /// A line that needs more than its own fonts, or an order.
    fn in_pieces(&self, text: &str, size: Pixels, runs: &[FontRun], order: Option<Order>) -> LineLayout {
        let mut state = self.state();
        let mut pieces = self.pieces(text, runs, &mut state);
        let strange = pieces.iter().filter(|p| p.font.is_none()).map(|p| text[p.at.clone()].chars().count()).sum::<usize>();
        if strange > 0 && !matches!(state.known, Known::All(_)) {
            if strange <= FEW && !state.searches.is_zero() {
                let start = Instant::now();
                pieces.iter_mut().for_each(|piece| piece.font = Some(piece.font.unwrap_or(piece.own)));
                let line = match order {
                    Some(_) => self.compose(text, size, runs, &pieces, order),
                    None => self.inner.layout_line(text, size, runs),
                };
                state.searches = state.searches.saturating_sub(start.elapsed());
                return line;
            }
            self.read(&mut state);
            let start = Instant::now();
            let wait = state.patience;
            let soon = |state: &mut State| matches!(state.known, Known::Soon);
            state = self.shared.ready.wait_timeout_while(state, wait, soon).unwrap_or_else(PoisonError::into_inner).0;
            state.patience = state.patience.saturating_sub(start.elapsed());
            state.guessed |= matches!(state.known, Known::Soon);
            pieces = self.pieces(text, runs, &mut state);
        }
        drop(state);
        self.compose(text, size, runs, &pieces, order)
    }
}

fn in_runs(glyphs: Glyphs) -> Vec<ShapedRun> {
    let mut runs: Vec<(FontId, Vec<ShapedGlyph>)> = vec![];
    for (font, glyph) in glyphs {
        match runs.last_mut() {
            Some(run) if run.0 == font => run.1.push(glyph),
            _ => runs.push((font, vec![glyph])),
        }
    }
    runs.into_iter().map(|(font_id, glyphs)| ShapedRun { font_id, glyphs: ShapedGlyphs::from_vec(glyphs) }).collect()
}

/// What gets no glyph: marks and characters that can't be seen, when there are more than `LONG` in a row. GPUI doesn't shorten a letter with its
/// marks, and lays out all of a line many times to find that out. Their places in the text stay, beside the last one that has a glyph.
fn crowded(text: &str) -> Vec<Range<usize>> {
    let (mut out, mut row): (Vec<Range<usize>>, _) = (vec![], 0);
    if text.len() <= LONG {
        return out;
    }
    for (start, cluster) in text.grapheme_indices(true) {
        for (i, c) in cluster.char_indices() {
            if c.is_ascii() || i == 0 && !ignorable(c) {
                row = 0;
                continue;
            }
            row += 1;
            let at = start + i;
            match out.last_mut() {
                _ if row <= LONG => {}
                Some(last) if last.end == at => last.end += c.len_utf8(),
                _ => out.push(at..at + c.len_utf8()),
            }
        }
    }
    out
}

/// For each place in a text, whether the letters before and after it join, as in Arabic. Marks between them don't count.
fn joined(text: &str) -> Vec<bool> {
    let types = CodePointMapData::<JoiningType>::new();
    let (mut places, mut since, mut onward) = (vec![], 0, false);
    for (i, c) in text.char_indices() {
        let joining = types.get(c);
        if joining == JoiningType::Transparent {
            continue;
        }
        if onward && matches!(joining, JoiningType::DualJoining | JoiningType::RightJoining | JoiningType::JoinCausing) {
            places.resize(since, false);
            places.resize(i + 1, true);
        }
        onward = matches!(joining, JoiningType::DualJoining | JoiningType::LeftJoining | JoiningType::JoinCausing);
        since = i + c.len_utf8();
    }
    places
}

fn add(pieces: &mut Vec<Piece>, len: usize, own: FontId, font: Option<FontId>) {
    match pieces.last_mut() {
        Some(last) if (last.own, last.font) == (own, font) => last.at.end += len,
        last => {
            let start = last.map_or(0, |last| last.at.end);
            pieces.push(Piece { at: start..start + len, own, font });
        }
    }
}

/// Each run with its place in the text. Runs that don't fit the text are cut to it.
fn parts<'a>(text: &'a str, runs: &'a [FontRun]) -> impl Iterator<Item = (Range<usize>, &'a FontRun)> {
    let mut end: usize = 0;
    runs.iter().filter_map(move |run| {
        let start = end;
        end = text.floor_char_boundary(start.saturating_add(run.len));
        (start < end).then_some((start..end, run))
    })
}

fn specific(script: Script) -> bool {
    !matches!(script, Script::Common | Script::Inherited | Script::Latin | Script::Unknown)
}

/// Whether a font can show a character: by a glyph of its own, or as the text system puts it together from others.
fn has(glyph: &impl Fn(char) -> bool, c: char) -> bool {
    const DECOMPOSITION: CanonicalDecompositionBorrowed<'static> = CanonicalDecompositionBorrowed::new();
    glyph(c)
        || match c {
            '\t' => true,
            '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => glyph(' '),
            '\u{2011}' => glyph('\u{2010}'),
            _ if ignorable(c) => true,
            _ => match DECOMPOSITION.decompose(c) {
                Decomposed::Default => false,
                Decomposed::Singleton(one) => has(glyph, one),
                Decomposed::Expansion(one, mark) => glyph(mark) && has(glyph, one),
            },
        }
}

/// Characters that show nothing when a font has no glyph for them, as HarfBuzz sees it.
fn ignorable(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fff0}'..='\u{fff8}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}')
}

impl PlatformTextSystem for Letters {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        if fonts.is_empty() {
            return Ok(()); // From `again`.
        }
        self.state().ours.extend(fonts.iter().cloned());
        self.inner.add_fonts(fonts)
    }
    fn font_id(&self, font: &Font) -> Result<FontId> {
        let id = self.inner.font_id(font)?;
        let mut state = self.state();
        state.asked.entry(id).or_insert_with(|| {
            let plain = (' '..='~').all(|c| self.inner.glyph_for_char(id, c).is_some());
            Asked { font: font.clone(), plain }
        });
        Ok(id)
    }
    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.line(text, size, runs)
    }

    // The rest is as it was.
    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.inner.set_missing_glyph_sink(sink)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.inner.all_font_names()
    }
    fn prewarm_fonts(&self, fonts: &[FontId]) {
        self.inner.prewarm_fonts(fonts)
    }
    fn font_metrics(&self, font: FontId) -> FontMetrics {
        self.inner.font_metrics(font)
    }
    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        self.inner.typographic_bounds(font, glyph)
    }
    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        self.inner.advance(font, glyph)
    }
    fn glyph_for_char(&self, font: FontId, c: char) -> Option<GlyphId> {
        self.inner.glyph_for_char(font, c)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.inner.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(&self, params: &RenderGlyphParams, bounds: Bounds<DevicePixels>) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.inner.rasterize_glyph(params, bounds)
    }
    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        self.inner.recommended_rendering_mode(font, size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.inner.glyph_dilation_for_color(color)
    }
}

#[cfg(test)]
mod tests;
