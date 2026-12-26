//! The order in which a line is read on the screen, by the rules of Unicode for both directions. It depends on what kind each character is: a letter
//! that is read from the right, a digit, a sign. What stands for a missing character is of another kind. So the rules are asked about the text that
//! came in, each stretch that is read in one direction is laid out alone, and here is how the stretches stand beside each other.
use unicode_bidi::{BidiClass, BidiInfo, bidi_class};

pub struct Order {
    /// Odd: the line is read from the right.
    pub base: u8,
    /// For each byte. Neighbours of one level belong together, and what has an odd one is read from the right.
    pub levels: Vec<u8>,
}

/// Whether some of a text may be read from the right.
pub fn turns(text: &str) -> bool {
    use BidiClass::*;
    text.chars().any(|c| !c.is_ascii() && matches!(bidi_class(c), R | AL | AN | RLE | RLO | RLI))
}

impl Order {
    /// Of a text without paragraphs. None if all of it is read from the left.
    pub fn of(text: &str) -> Option<Order> {
        use BidiClass::*;
        if !turns(text) {
            return None;
        }
        let bidi = BidiInfo::new(text, None);
        let base = bidi.paragraphs.first()?.level.number();
        let mut levels: Vec<u8> = bidi.levels.iter().map(|level| level.number()).collect();
        // Spaces at the end and before tabs belong to the whole line: rule L1.
        let mut spaces = Some(0);
        for (i, c) in text.char_indices() {
            match bidi.original_classes[i] {
                B | S => levels[spaces.take().unwrap_or(i)..i + c.len_utf8()].fill(base),
                WS | FSI | LRI | RLI | PDI => _ = spaces.get_or_insert(i),
                RLE | LRE | RLO | LRO | PDF | BN => {}
                _ => spaces = None,
            }
        }
        levels[spaces.unwrap_or(text.len())..].fill(base);
        Some(Order { base, levels })
    }
}

/// Which stretch comes first on the left, which one next, and so on: rule L2.
pub fn on_screen(levels: &[u8]) -> Vec<usize> {
    let mut out: Vec<usize> = (0..levels.len()).collect();
    for level in (1..=levels.iter().copied().max().unwrap_or(0)).rev() {
        for part in out.chunk_by_mut(|a, b| (levels[*a] >= level) == (levels[*b] >= level)) {
            if levels[part[0]] >= level {
                part.reverse();
            }
        }
    }
    out
}

/// What a stretch begins with, so that all of it is read in its direction, whatever is in there.
pub fn begin(level: u8) -> [char; 2] {
    if level & 1 == 1 { ['\u{200f}', '\u{202e}'] } else { ['\u{200e}', '\u{202d}'] }
}

/// Whether a paragraph ends with this character.
pub fn ends(c: char) -> bool {
    matches!(c, '\n' | '\r') || (!c.is_ascii() || c.is_control()) && bidi_class(c) == BidiClass::B
}

/// Characters that lead the order themselves.
pub fn leads(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
