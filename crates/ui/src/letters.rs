//! Which font draws which character. A font that lacks one needs help from another. GPUI's text system finds that one by trying the fonts of the
//! computer one after the other, for each word. All text passes through here first: a word whose font has everything, which is nearly all text,
//! goes on as it is. For the rest we look up which font has what, in a list that is read once, and name the one that the text system would have
//! found. What no font has gets the empty box of its own font.
//!
//! The text itself is never another one: every index in a line still belongs to the text that came in.
mod fonts;
mod platform;
mod turned;

use fonts::Fonts;
use gpui_kit::*;
use icu_normalizer::properties::{CanonicalDecompositionBorrowed, Decomposed};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use turned::Glyphs;
use unicode_bidi::{BidiClass, bidi_class};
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
    /// The number of a font as the helper of another one.
    helpers: HashMap<(FontId, SharedString, u16), Option<FontId>>,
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

/// A piece of a text: the font for it, or none when no font has it.
struct Piece {
    at: Range<usize>,
    font: Option<FontId>,
}

/// What stands for a character of the text.
#[derive(Clone, Copy, PartialEq)]
enum Is {
    Itself,
    Missing,
    /// Something invisible beside a missing one.
    Mark,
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

    /// The fonts of the text have all of it.
    fn usual(&self, text: &str, runs: &[FontRun], state: &State) -> bool {
        let plain = |run: &FontRun| state.asked.get(&run.font_id).is_some_and(|a| a.plain);
        if text.bytes().all(|b| matches!(b, b' '..=b'~')) && runs.iter().all(plain) {
            return true;
        }
        parts(text, runs).all(|(at, run)| {
            let plain = plain(run);
            text[at].chars().all(|c| (plain && matches!(c, ' '..='~')) || self.has(run.font_id, c))
        })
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
        while let Some(first) = cluster.chars().next() {
            let font = match cluster.chars().all(|c| self.has(own, c)) {
                true => Some(own),
                false => self.helper(own, cluster, script, state),
            };
            let (font, len) = match font {
                Some(font) => (Some(font), cluster.len()),
                None => {
                    let start = &cluster[..first.len_utf8()];
                    let font = if self.has(own, first) { Some(own) } else { self.helper(own, start, script, state) };
                    let lacks = |font| cluster.char_indices().find(|(_, c)| !self.has(font, *c)).map_or(cluster.len(), |(i, _)| i);
                    (font, font.map_or(start.len(), lacks))
                }
            };
            add(pieces, len, font);
            cluster = &cluster[len..];
            if font.is_some()
                && let Some(next) = cluster.chars().next()
            {
                add(pieces, next.len_utf8(), None);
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
        let helper = fonts.with(&needed, &font, script).into_iter().find_map(|(family, weight)| {
            let key = (own, family.clone(), weight);
            let id = *helpers.entry(key).or_insert_with(|| self.as_helper(&font, own, &family, weight, &needed));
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

    /// A line in pieces. For each character that is missing there is a space, which then becomes a box.
    fn compose(&self, text: &str, size: Pixels, runs: &[FontRun], pieces: &[Piece]) -> LineLayout {
        let (mut other, mut fonts, mut back) = (String::with_capacity(text.len()), vec![], Vec::with_capacity(text.len()));
        let mut parts = parts(text, runs).peekable();
        // Where the cluster of a character begins, which is the index of its boxes in the line, and whether there are any.
        let (mut clusters, mut cluster, mut torn) = (text.grapheme_indices(true).peekable(), 0, false);
        let mut direction = None;
        for piece in pieces {
            while parts.next_if(|(at, _)| at.end <= piece.at.start).is_some() {}
            let Some(own) = parts.peek().map(|(_, run)| run.font_id) else { break };
            let mut start = other.len();
            let mut add = |c: char, at: usize, is: Is| {
                back.resize(back.len() + c.len_utf8(), (at, is));
                other.push(c);
            };
            if start == 0 && piece.font != Some(own) {
                // The text system takes the settings for signs like "!=" from the very start of the line.
                add('\u{200b}', 0, Is::Mark);
                fonts.push(FontRun { len: '\u{200b}'.len_utf8(), font_id: own });
                start = '\u{200b}'.len_utf8();
            }
            for (i, c) in text[piece.at.clone()].char_indices() {
                let at = piece.at.start + i;
                while let Some((start, whole)) = clusters.next_if(|(start, _)| *start <= at) {
                    // A mark can't join a space.
                    let space = whole.chars().next().filter(|c| c.is_whitespace() && start < at).map_or(0, char::len_utf8);
                    (cluster, torn) = (start + space, false);
                }
                let class = bidi_class(c);
                if class != BidiClass::NSM {
                    direction = match class {
                        BidiClass::L => Some('\u{200e}'),
                        BidiClass::R | BidiClass::AL => Some('\u{200f}'),
                        BidiClass::EN | BidiClass::AN if piece.font.is_some() => Some('\u{200e}'),
                        _ => None,
                    };
                }
                if piece.font.is_some() {
                    add(c, if torn { cluster } else { at }, Is::Itself);
                    continue;
                }
                // A space has no direction. Between two invisible marks it gets that of the character, or the words beside it would change places.
                direction.into_iter().for_each(|mark| add(mark, cluster, Is::Mark));
                add(' ', cluster, Is::Missing);
                direction.into_iter().for_each(|mark| add(mark, cluster, Is::Mark));
                torn = true;
            }
            fonts.push(FontRun { len: other.len() - start, font_id: piece.font.unwrap_or(own) });
        }
        let mut line = self.inner.layout_line(&other, size, &fonts);
        let listed = std::mem::take(&mut line.runs).into_iter();
        let mut glyphs = listed.flat_map(|run| run.glyphs.into_vec().into_iter().map(move |glyph| (run.font_id, glyph))).collect();
        let width = |text: &str, font_id| self.inner.layout_line(text, size, &[FontRun { len: text.len(), font_id }]).width;
        turned::straighten(&other, &fonts, &mut glyphs, width);
        // Where a box is and how much wider than the space it is. Everything on its right moves.
        let mut wider: Vec<(Pixels, Pixels)> = vec![];
        let mut widths = HashMap::new();
        glyphs.retain_mut(|(font, glyph)| {
            let (index, is) = back.get(glyph.index).copied().unwrap_or((text.len(), Is::Itself));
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
        // As high as with its own fonts alone, so that it doesn't lie lower or higher than its neighbours.
        let mut own: Vec<_> = runs.iter().map(|run| FontRun { len: 1, font_id: run.font_id }).collect();
        own.dedup();
        let alone = self.inner.layout_line(&"m".repeat(own.len()), size, &own);
        LineLayout { runs: in_runs(glyphs), width: line.width + sum, len: text.len(), ascent: alone.ascent, descent: alone.descent, ..line }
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

    fn line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut state = self.state();
        if self.usual(text, runs, &state) {
            drop(state);
            return self.inner.layout_line(text, size, runs);
        }
        let mut pieces = self.pieces(text, runs, &mut state);
        if !matches!(state.known, Known::All(_)) {
            let strange = pieces.iter().filter(|p| p.font.is_none()).map(|p| text[p.at.clone()].chars().count()).sum::<usize>();
            if strange <= FEW && !state.searches.is_zero() {
                let start = Instant::now();
                let line = self.inner.layout_line(text, size, runs);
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
        self.compose(text, size, runs, &pieces)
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

fn add(pieces: &mut Vec<Piece>, len: usize, font: Option<FontId>) {
    match pieces.last_mut() {
        Some(last) if last.font == font => last.at.end += len,
        last => {
            let start = last.map_or(0, |last| last.at.end);
            pieces.push(Piece { at: start..start + len, font });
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
