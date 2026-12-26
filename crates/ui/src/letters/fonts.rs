//! Which characters the fonts of this computer have. Read once, on a thread of its own, from the same places as GPUI's text system reads them.
use super::has;
use cosmic_text::fontdb::{Source, Stretch, Style};
use cosmic_text::skrifa::{FontRef, MetadataProvider};
use cosmic_text::{Fallback, FontSystem, PlatformFallback};
use gpui_kit::{Font, FontStyle, SharedString};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use unicode_script::Script;

/// So many ranges of characters are kept in all, 8 bytes each. Faces of one family mostly share theirs.
const MOST: usize = 2_000_000;
/// No honest font maps more than there are characters.
const LONGEST: usize = 0x11_0000;

/// First and last characters, in order.
type Ranges = [(u32, u32)];

pub struct Fonts {
    /// In the order in which they were found.
    faces: Vec<Face>,
    named: HashMap<String, Vec<usize>>,
    /// What at least one of them has.
    any: Vec<(u32, u32)>,
    locale: String,
    /// The faces for a font, the closest first.
    orders: HashMap<Like, Arc<[usize]>>,
}

/// What counts when another font has to help.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Like {
    weight: u16,
    stretch: u16,
    slant: Slant,
}

struct Face {
    family: SharedString,
    weight: u16,
    /// The weights that it can also be drawn at.
    weights: Option<(f32, f32)>,
    stretch: u16,
    slant: Slant,
    emoji: bool,
    has: Arc<Ranges>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slant {
    None,
    Italic,
    Oblique,
}

fn holds(ranges: &Ranges, c: char) -> bool {
    let c = c as u32;
    ranges.get(ranges.partition_point(|r| r.1 < c)).is_some_and(|r| r.0 <= c)
}

/// Sorts them and joins those that touch.
fn joined(mut all: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    all.sort_unstable();
    let mut out: Vec<(u32, u32)> = vec![];
    for (first, last) in all {
        match out.last_mut() {
            Some(before) if first <= before.1.saturating_add(1) => before.1 = before.1.max(last),
            _ => out.push((first, last)),
        }
    }
    out
}

fn characters(font: &FontRef) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = vec![];
    for (c, glyph) in font.charmap().mappings().take(LONGEST) {
        match out.last_mut() {
            _ if glyph.to_u32() == 0 => {}
            Some(last) if last.1.checked_add(1) == Some(c) => last.1 = c,
            _ => out.push((c, c)),
        }
    }
    joined(out)
}

pub fn read(ours: Vec<Cow<'static, [u8]>>) -> Fonts {
    let system = FontSystem::new_with_fonts(ours.into_iter().map(|bytes| Source::Binary(Arc::new(bytes))));
    let (mut faces, mut named, mut sets) = (vec![], HashMap::<String, Vec<usize>>::new(), HashSet::<Arc<Ranges>>::new());
    let (mut room, mut left_out) = (MOST, 0);
    for face in system.db().faces() {
        let Some((family, _)) = face.families.first() else { continue };
        let read = system.db().with_face_data(face.id, |data, index| {
            let font = FontRef::from_index(data, index).ok()?;
            let weights = font.axes().iter().find(|axis| axis.tag().to_be_bytes() == *b"wght").map(|a| (a.min_value(), a.max_value()));
            Some((characters(&font), weights))
        });
        let Some((has, weights)) = read.flatten() else { continue };
        let has = match sets.get(has.as_slice()) {
            Some(same) => same.clone(),
            None if has.len() > room => {
                left_out += 1;
                continue;
            }
            None => {
                room -= has.len();
                let new: Arc<Ranges> = has.into();
                sets.insert(new.clone());
                new
            }
        };
        for (name, _) in &face.families {
            named.entry(name.clone()).or_default().push(faces.len());
        }
        let slant = match face.style {
            Style::Normal => Slant::None,
            Style::Italic => Slant::Italic,
            Style::Oblique => Slant::Oblique,
        };
        let (weight, stretch) = (face.weight.0, face.stretch.to_number());
        faces.push(Face { family: family.into(), weight, weights, stretch, slant, emoji: face.post_script_name.contains("Emoji"), has });
    }
    if left_out > 0 {
        launcher_core::complain(format!("too many fonts: {left_out} are left out when another font has to help"));
    }
    let any = joined(sets.iter().flat_map(|set| set.iter().copied()).collect());
    Fonts { faces, named, any, locale: system.locale().into(), orders: HashMap::new() }
}

impl Fonts {
    /// The families that have all these characters, each with the weight of its font, in the order in which cosmic-text 0.19 looks for them
    /// (`FontFallbackIter`): those that are known to be made for a script, some that are known to have much, then all by how close they are to the font of the text.
    pub fn with(&mut self, needed: &[char], font: &Font, script: Option<Script>) -> Vec<(SharedString, u16)> {
        if !needed.iter().all(|c| has(&|c| holds(&self.any, c), *c)) {
            return vec![];
        }
        let like = self.like(font);
        let Like { weight, .. } = like;
        let order = match self.orders.get(&like) {
            Some(order) => order.clone(),
            None => {
                let mut order: Vec<usize> = (0..self.faces.len()).collect();
                order.sort_by_key(|i| (self.faces[*i].distance(like), *i));
                if self.orders.len() > 16 {
                    self.orders.clear();
                }
                self.orders.entry(like).or_insert(order.into()).clone()
            }
        };
        let made_for = script.map_or(&[][..], |script| PlatformFallback.script_fallback(script, &self.locale));
        // Of these families only the closest one is looked at.
        let listed = made_for.iter().chain(PlatformFallback.common_fallback()).filter_map(|name| {
            let faces = self.named.get(*name)?.iter().copied().filter(|i| self.faces[*i].comes_in(weight));
            faces.min_by_key(|i| (self.faces[*i].distance(like), *i))
        });
        let mut out: Vec<(SharedString, u16)> = vec![];
        for face in listed.chain(order.iter().copied()).map(|i| &self.faces[i]) {
            if needed.iter().all(|c| has(&|c| holds(&face.has, c), *c)) {
                out.push((face.family.clone(), face.at(weight)));
                if out.len() == 3 {
                    break; // The first one does, unless the text system knows better.
                }
            }
        }
        out
    }

    /// What the text system takes for this font: the closest of its family, but at an angle if it was asked for that.
    fn like(&self, font: &Font) -> Like {
        let weight = font.weight.0.round().clamp(1., 1000.) as u16;
        let upright = font.style == FontStyle::Normal;
        let own = self.named.get(&*font.family).into_iter().flatten().map(|i| &self.faces[*i]);
        let own = own.min_by_key(|face| ((face.slant == Slant::None) != upright, face.at(weight).abs_diff(weight)));
        let Some(face) = own else { return Like { weight, stretch: Stretch::Normal.to_number(), slant: Slant::of(upright) } };
        let slant = if face.slant == Slant::None { Slant::of(upright) } else { face.slant };
        Like { weight: face.at(weight), stretch: face.stretch, slant }
    }
}

impl Slant {
    fn of(upright: bool) -> Slant {
        if upright { Slant::None } else { Slant::Italic }
    }
}

impl Face {
    /// The weight at which it is drawn when this one is asked for.
    fn at(&self, weight: u16) -> u16 {
        self.weights.map_or(self.weight, |(least, most)| (weight as f32).clamp(least, most.max(least)) as u16)
    }

    fn comes_in(&self, weight: u16) -> bool {
        self.weight == weight || self.weights.is_some_and(|(least, most)| (least..=most).contains(&(weight as f32)))
    }

    /// `FontMatchKey` in cosmic-text.
    fn distance(&self, like: Like) -> impl Ord + use<> {
        let slanted = match (like.slant, self.slant) {
            (a, b) if a == b => 0,
            (Slant::None, _) | (_, Slant::None) => 2,
            _ => 1,
        };
        (!self.emoji, self.weight.abs_diff(like.weight), self.stretch.abs_diff(like.stretch), slanted, self.weight, self.stretch)
    }
}
