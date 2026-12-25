//! Finds a key in a text, in the forms in which websites write one there: each letter of it as itself, as in JSON, in an address or in HTML, in
//! every mixture, and also one form in another one, such as JSON in HTML. And the whole key in hex or base64, also as a part of something longer and
//! in several lines.
//!
//! From the end of the text to its start, it keeps for each place how much of the key fits from there on. So each place is looked at once, and the
//! time says nothing about how much of the key a text has: a plugin that sends guesses to a website which repeats them could measure that.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::{LazyLock, OnceLock};

/// So often one form can be in another one.
const DEPTH: usize = 3;
/// The longest that one letter can be, in bytes.
const REACH: usize = 64;
/// Letters that are looked for at every place. The rest of a longer key is compared only where these are.
const HEAD: usize = 63;
/// Ways to read what is at one place.
const WAYS: usize = 12;

/// One letter of what is looked for.
#[derive(Clone, Copy)]
enum Sign {
    /// Capital or small: names of headers lose that, and hex has both.
    Letter(char),
    /// Six bits in base64, of which these are known. The others belong to what stands before or after the key.
    Bits { value: u8, known: u8 },
}

impl Sign {
    fn fits(self, c: char) -> bool {
        match self {
            Sign::Letter(' ') => matches!(c, ' ' | '+' | '\u{a0}'),
            Sign::Letter(l) if l.is_ascii() => l.eq_ignore_ascii_case(&c),
            // A header isn't always UTF-8, and then this is all that is left of it.
            Sign::Letter(l) => c == '\u{fffd}' || l == c || l.to_lowercase().eq(c.to_lowercase()),
            Sign::Bits { value, known } => bits(c).is_some_and(|b| b & known == value),
        }
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// In both alphabets of base64, and with what becomes of a + in an address.
fn bits(c: char) -> Option<u8> {
    Some(match c {
        'A'..='Z' => c as u8 - b'A',
        'a'..='z' => c as u8 - b'a' + 26,
        '0'..='9' => c as u8 - b'0' + 52,
        '+' | '-' | ' ' => 62,
        '/' | '_' => 63,
        _ => return None,
    })
}

pub fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - part.len()));
        (0..4).for_each(|i| out.push(if i <= part.len() { BASE64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }));
    }
    out
}

/// What can stand between two signs: the end of a line in mails and certificates, and what some write between two bytes.
const LINES: &str = "\r\n";
const SPACE: &str = "\r\n\t ";
const BYTES: &str = "\r\n\t :-,";

struct Form {
    signs: Vec<Sign>,
    between: &'static str,
    /// What comes in its place.
    stand: String,
}

/// What to look for.
#[derive(Default)]
pub struct Forms {
    all: Vec<Form>,
    table: OnceLock<Table>,
}

/// The first letters of all forms as bits, one form behind the other, and behind each a free bit that says: all of it was there.
struct Table {
    words: usize,
    starts: Vec<u64>,
    ends: Vec<u64>,
    /// For each letter, which signs it fits.
    ascii: Vec<u64>,
    others: BTreeMap<char, Vec<u64>>,
    /// Which signs a letter can stand before.
    between: BTreeMap<char, Vec<u64>>,
}

impl Forms {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
    fn add(&mut self, signs: impl Iterator<Item = Sign>, between: &'static str, stand: &str) {
        self.all.push(Form { signs: signs.collect(), between, stand: stand.into() });
        self.table.take();
    }
    pub fn add_key(&mut self, key: &str, stand: &str) {
        self.add(key.chars().map(Sign::Letter), LINES, stand);
        self.add(key.bytes().flat_map(|b| format!("{b:02x}").into_bytes()).map(|b| Sign::Letter(b as char)), BYTES, stand);
        // Three bytes are four signs. So many bytes stand before the key in the first three.
        for before in 0..3 {
            let (start, end) = (before * 8, (before + key.len()) * 8);
            let sign = |i: usize| {
                let (mut value, mut known) = (0, 0);
                for bit in i * 6..i * 6 + 6 {
                    let at = bit.checked_sub(start).filter(|_| bit < end);
                    value = value << 1 | at.map_or(0, |at| key.as_bytes()[at / 8] >> (7 - at % 8) & 1);
                    known = known << 1 | at.is_some() as u8;
                }
                Sign::Bits { value, known }
            };
            self.add((start / 6..end.div_ceil(6)).map(sign), SPACE, stand);
        }
    }
    /// This base64 and nothing around it.
    pub fn add_base64(&mut self, text: &str, stand: &str) {
        self.add(text.chars().map(|c| bits(c).map_or(Sign::Letter(c), |value| Sign::Bits { value, known: 63 })), SPACE, stand);
    }

    /// The text without them.
    pub fn hide(&self, text: String) -> String {
        if self.is_empty() {
            return text;
        }
        let Some(found) = self.find(&text) else { return "…".into() };
        if found.is_empty() {
            return text;
        }
        let (mut out, mut last) = (String::with_capacity(text.len()), 0);
        for (range, number) in &found {
            out.push_str(&text[last..range.start]);
            // A short key a million times must not become a long text a million times.
            out.push_str(if found.len() > 1000 { "…" } else { &self.all[*number].stand });
            last = range.end;
        }
        out + &text[last..]
    }

    /// Where they are, from the start to the end. None: there is so much that looks like a key that nobody can say.
    fn find(&self, text: &str) -> Option<Vec<(Range<usize>, usize)>> {
        let mut reader = Reader::new(text);
        let places = self.places(text, &mut reader);
        let mut found: Vec<(Range<usize>, usize)> = vec![];
        // Only a key such as "aaaaaaaa" in a text such as "aaaaaaaaaaaaaaaaa" can need more.
        let mut steps = 100_000 + 8 * text.len();
        for (i, group) in places.iter().enumerate().filter(|(_, g)| **g != 0) {
            for at in (i * 64..i * 64 + 64).filter(|at| group >> (at % 64) & 1 == 1) {
                let mut longest = None;
                for (number, form) in self.all.iter().enumerate() {
                    if let Some(end) = reader.fits(at, form, &mut steps)?.filter(|end| longest.is_none_or(|(e, _)| *end > e)) {
                        longest = Some((end, number));
                    }
                }
                let Some((end, number)) = longest else { continue };
                match found.last_mut() {
                    Some((last, _)) if at < last.end => last.end = last.end.max(end),
                    _ => found.push((after_slashes(text, at, &places)..end, number)),
                }
            }
        }
        Some(found)
    }

    fn table(&self) -> Table {
        let heads: Vec<&[Sign]> = self.all.iter().map(|f| &f.signs[..f.signs.len().min(HEAD)]).collect();
        let words = heads.iter().map(|h| h.len() + 1).sum::<usize>().div_ceil(64);
        let (mut signs, mut starts, mut ends) = (vec![], vec![0u64; words], vec![0u64; words]);
        let set = |bits: &mut [u64], at: usize| bits[at / 64] |= 1 << (at % 64);
        let mut between = BTreeMap::<char, Vec<u64>>::new();
        for (h, form) in heads.into_iter().zip(&self.all) {
            set(&mut starts, signs.len());
            for c in form.between.chars() {
                let before = between.entry(c).or_insert_with(|| vec![0; words]);
                (1..h.len()).for_each(|i| set(before, signs.len() + i));
            }
            signs.extend(h.iter().copied().map(Some));
            set(&mut ends, signs.len());
            signs.push(None);
        }
        let fits = |c: char| {
            let mut bits = vec![0u64; words];
            signs.iter().enumerate().filter(|(_, s)| s.is_some_and(|s| s.fits(c))).for_each(|(i, _)| set(&mut bits, i));
            bits
        };
        let letters = signs.iter().filter_map(|s| if let Some(Sign::Letter(c)) = s { Some(*c) } else { None });
        let others = letters.filter(|c| !c.is_ascii()).flat_map(|c| c.to_lowercase().chain(c.to_uppercase()).chain([c]));
        let others = others.chain(['\u{fffd}', '\u{a0}']).map(|c| (c, fits(c))).collect();
        Table { words, ascii: (0..128u8).flat_map(|c| fits(c as char)).collect(), others, between, starts, ends }
    }

    /// One bit for each byte of the text: does something that is looked for start here?
    fn places(&self, text: &str, reader: &mut Reader) -> Vec<u64> {
        let Table { words, starts, ends, ascii, others, between } = self.table.get_or_init(|| self.table());
        let words = *words;
        let none = vec![0u64; words];
        let mut places = vec![0u64; text.len() / 64 + 1];
        // What fits from the last places on, each at its number modulo REACH.
        let mut near = vec![0u64; REACH * words];
        near[text.len() % REACH * words..][..words].copy_from_slice(ends);
        let mut now = vec![0u64; words];
        for (at, c) in text.char_indices().rev() {
            now.copy_from_slice(ends);
            let mut read = |c: char, end: usize| {
                let mask = if c.is_ascii() { &ascii[c as usize * words..][..words] } else { others.get(&c).map_or(&none[..], |m| &m[..]) };
                let next = &near[end % REACH * words..][..words];
                for i in 0..words {
                    let above = if i + 1 < words { next[i + 1] << 63 } else { 0 };
                    now[i] |= (next[i] >> 1 | above) & mask[i];
                }
                if let Some(before) = between.get(&c) {
                    (0..words).for_each(|i| now[i] |= next[i] & before[i]);
                }
            };
            if opens(c) {
                reader.ways(at, DEPTH).iter().for_each(|(c, end)| read(c, end));
            } else {
                read(c, at + c.len_utf8());
            }
            near[at % REACH * words..][..words].copy_from_slice(&now);
            let here = now.iter().zip(starts).any(|(n, s)| n & s != 0);
            places[at / 64] |= (here as u64) << (at % 64);
        }
        places
    }
}

/// `\\"` is a \ and the end of a text in JSON, and `\"` is a quotation mark. With a key behind them that starts with a quotation mark, only a slash
/// that belongs to it is taken away, or the rest wouldn't be JSON any more.
fn after_slashes(text: &str, at: usize, places: &[u64]) -> usize {
    let bytes = text.as_bytes();
    let behind = bytes[at..].iter().take_while(|b| **b == b'\\').count();
    let before = bytes[..at].iter().rev().take_while(|b| **b == b'\\').count();
    let own = bytes.get(at + behind).is_some_and(|b| !b.is_ascii_alphanumeric()) as usize & (before + behind);
    let start = at + behind.saturating_sub(own & 1);
    if places[start / 64] >> (start % 64) & 1 == 1 { start } else { at }
}

/// What can be read at one place: letters, and where each ends.
#[derive(Clone, Copy)]
struct Ways {
    count: u8,
    all: [(char, u32); WAYS],
}

impl Ways {
    fn one(c: char, end: usize) -> Ways {
        let mut all = [('\0', 0); WAYS];
        all[0] = (c, end as u32);
        Ways { count: 1, all }
    }
    fn iter(&self) -> impl Iterator<Item = (char, usize)> {
        self.all[..self.count as usize].iter().map(|(c, end)| (*c, *end as usize))
    }
    fn add(&mut self, at: usize, c: char, end: usize) {
        if end - at < REACH && (self.count as usize) < WAYS && !self.iter().any(|w| w == (c, end)) {
            self.all[self.count as usize] = (c, end as u32);
            self.count += 1;
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    /// The places that were read last, for each depth.
    known: Vec<(usize, Ways)>,
}

fn opens(c: char) -> bool {
    matches!(c, '\\' | '%' | '&')
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Reader<'a> {
        Reader { text, known: vec![(usize::MAX, Ways::one('\0', 0)); REACH * DEPTH] }
    }

    /// What is there, if this many forms can be in one another.
    fn ways(&mut self, at: usize, depth: usize) -> Ways {
        let Some(c) = self.text[at..].chars().next() else { return Ways { count: 0, ..Ways::one('\0', 0) } };
        if depth == 0 || !opens(c) {
            return Ways::one(c, at + c.len_utf8());
        }
        let place = at % REACH * DEPTH + depth - 1;
        if self.known[place].0 == at {
            return self.known[place].1;
        }
        let less = self.ways(at, depth - 1);
        let mut all = less;
        for (c, end) in less.iter() {
            match c {
                '\\' => {
                    self.ways(end, depth - 1).iter().for_each(|(c, end)| all.add(at, c, end));
                    self.slash(end, depth - 1, &mut |c, end| all.add(at, c, end));
                }
                '%' => self.percent(end, depth - 1, &mut |c, end| all.add(at, c, end)),
                '&' => self.entity(end, depth - 1, &mut |c, end| all.add(at, c, end)),
                _ => {}
            }
        }
        self.known[place] = (at, all);
        all
    }

    /// The first way to read this place that is one of these letters.
    fn next(&mut self, at: usize, depth: usize, fine: impl Fn(char) -> bool) -> Option<(char, usize)> {
        let c = self.text[at..].chars().next()?;
        if !opens(c) {
            return fine(c).then_some((c, at + c.len_utf8()));
        }
        self.ways(at, depth).iter().find(|(c, _)| fine(*c))
    }
    /// So many digits, or at least one.
    fn number(&mut self, mut at: usize, depth: usize, base: u32, most: usize, all: bool) -> Option<(u32, usize)> {
        let mut number = 0;
        for i in 0..most {
            let Some((c, end)) = self.next(at, depth, |c| c.is_digit(base)) else {
                return (i > 0 && !all).then_some((number, at));
            };
            (number, at) = (number * base + c.to_digit(base)?, end);
        }
        Some((number, at))
    }

    /// Behind `\`: `u0026`, `u{26}`, `U00000026`, `x26`, and `n` for a new line.
    fn slash(&mut self, at: usize, depth: usize, add: &mut dyn FnMut(char, usize)) {
        let Some((kind, at)) = self.next(at, depth, |c| matches!(c, 'u' | 'U' | 'x' | 'n' | 'r' | 't')) else { return };
        match kind {
            'n' => add('\n', at),
            'r' => add('\r', at),
            't' => add('\t', at),
            'x' => self.bytes(at, depth, '\\', add),
            'U' => {
                if let Some((n, end)) = self.number(at, depth, 16, 8, true) {
                    char::from_u32(n).into_iter().for_each(|c| add(c, end));
                }
            }
            _ => self.utf16(at, depth, add),
        }
    }
    /// Behind `\u` or `%u`. What isn't in the first 65536 letters has two numbers.
    fn utf16(&mut self, at: usize, depth: usize, add: &mut dyn FnMut(char, usize)) {
        if let Some((_, at)) = self.next(at, depth, |c| c == '{') {
            if let Some((n, end)) = self.number(at, depth, 16, 6, false)
                && let Some((_, end)) = self.next(end, depth, |c| c == '}')
            {
                char::from_u32(n).into_iter().for_each(|c| add(c, end));
            }
            return;
        }
        let Some((first, end)) = self.number(at, depth, 16, 4, true) else { return };
        if let Some(c) = char::from_u32(first) {
            return add(c, end);
        }
        // A \\ or % can be read in more than one way, and only one of them goes on.
        let others = self.ways(end, depth);
        let second = others.iter().filter(|(c, _)| matches!(c, '\\' | '%')).find_map(|(_, at)| {
            let (_, at) = self.next(at, depth, |c| c == 'u')?;
            self.number(at, depth, 16, 4, true).filter(|(n, _)| (0xdc00..0xe000).contains(n))
        });
        if let Some((second, end)) = second
            && let Some(Ok(c)) = char::decode_utf16([first as u16, second as u16]).next()
        {
            add(c, end);
        }
    }
    /// Behind `%`: `26`, or `u0026` as old JavaScript writes it.
    fn percent(&mut self, at: usize, depth: usize, add: &mut dyn FnMut(char, usize)) {
        match self.next(at, depth, |c| c == 'u') {
            Some((_, at)) => self.utf16(at, depth, add),
            None => self.bytes(at, depth, '%', add),
        }
    }
    /// A letter whose bytes have two digits each. `again` is what stands before the second one.
    fn bytes(&mut self, at: usize, depth: usize, again: char, add: &mut dyn FnMut(char, usize)) {
        let Some((first, mut end)) = self.number(at, depth, 16, 2, true) else { return };
        // Not only in UTF-8, also as the first 256 letters of all.
        char::from_u32(first).into_iter().for_each(|c| add(c, end));
        let more = match first {
            0xc2..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf4 => 3,
            _ => return,
        };
        let mut all = vec![first as u8];
        for _ in 0..more {
            let others = self.ways(end, depth);
            let byte = others.iter().filter(|(c, _)| *c == again).find_map(|(_, at)| {
                let at = if again == '%' { at } else { self.next(at, depth, |c| c == 'x')?.1 };
                self.number(at, depth, 16, 2, true).filter(|(n, _)| (0x80..0xc0).contains(n))
            });
            let Some((byte, next)) = byte else { return };
            all.push(byte as u8);
            end = next;
        }
        if let Some(c) = std::str::from_utf8(&all).ok().and_then(|t| t.chars().next()) {
            add(c, end);
        }
    }
    /// Behind `&`: `#38;`, `#x26;` and `amp;`. Browsers read them without the `;` too. Then nobody knows where a number or name ends, so it can end
    /// anywhere.
    fn entity(&mut self, at: usize, depth: usize, add: &mut dyn FnMut(char, usize)) {
        let mut read = vec![];
        if let Some((_, at)) = self.next(at, depth, |c| c == '#') {
            let (base, most, mut at) = match self.next(at, depth, |c| c == 'x' || c == 'X') {
                Some((_, at)) => (16, 7, at),
                None => (10, 8, at),
            };
            let mut number = 0;
            while read.len() < most
                && let Some((c, end)) = self.next(at, depth, |c| c.is_digit(base))
            {
                number = number * base + c.to_digit(base).unwrap_or(0);
                read.push((char::from_u32(number), end));
                at = end;
            }
        } else {
            let (mut name, mut at) = (String::new(), at);
            while name.len() < 24
                && let Some((c, end)) = self.next(at, depth, |c| c.is_ascii_alphanumeric())
            {
                name.push(c);
                read.push((NAMED.get(&name).copied(), end));
                at = end;
            }
        }
        let Some((whole, last)) = read.last().copied() else { return };
        if let (Some((_, end)), Some(c)) = (self.next(last, depth, |c| c == ';'), whole) {
            return add(c, end);
        }
        read.into_iter().filter_map(|(c, end)| Some((c.filter(|c| *c >= ' ')?, end))).for_each(|(c, end)| add(c, end));
    }

    /// Where this form ends that starts here, if all of it is here. The outer None: nobody wants to know it that exactly.
    fn fits(&mut self, at: usize, form: &Form, steps: &mut usize) -> Option<Option<usize>> {
        let mut places = BTreeSet::from([at]);
        for (i, sign) in form.signs.iter().enumerate() {
            let mut next = BTreeSet::new();
            while let Some(at) = places.pop_first() {
                *steps = steps.checked_sub(1)?;
                for (c, end) in self.ways(at, DEPTH).iter() {
                    if sign.fits(c) {
                        next.insert(end);
                    }
                    if i > 0 && form.between.contains(c) {
                        places.insert(end);
                    }
                }
            }
            if next.is_empty() {
                return Some(None);
            }
            places = next;
        }
        Some(places.pop_last())
    }
}

/// The signs of a keyboard that have a name in HTML, and the letters of western Europe, from U+00A0 on.
#[rustfmt::skip]
const NAMES: [(char, &str); 33] = [
    ('!', "excl"), ('"', "quot"), ('#', "num"), ('$', "dollar"), ('%', "percnt"), ('&', "amp"), ('\'', "apos"), ('(', "lpar"), (')', "rpar"),
    ('*', "ast midast"), ('+', "plus"), (',', "comma"), ('.', "period"), ('/', "sol"), (':', "colon"), (';', "semi"), ('<', "lt"),
    ('=', "equals"), ('>', "gt"), ('?', "quest"), ('@', "commat"), ('[', "lsqb lbrack"), ('\\', "bsol"), (']', "rsqb rbrack"), ('^', "hat"),
    ('_', "lowbar underbar"), ('`', "grave diacriticalgrave"), ('{', "lcub lbrace"), ('|', "verbar vert verticalline"), ('}', "rcub rbrace"),
    ('€', "euro"), ('\n', "newline NewLine"), ('\t', "tab Tab"),
];
const LATIN: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro para middot \
    cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute \
    Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml \
    aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute \
    ucirc uuml yacute thorn yuml";

static NAMED: LazyLock<HashMap<String, char>> = LazyLock::new(|| {
    let latin = LATIN.split_whitespace().zip(0xa0..).filter_map(|(name, c)| Some((name.into(), char::from_u32(c)?)));
    let signs = NAMES.iter().flat_map(|(c, names)| names.split(' ').flat_map(|n| [(n.to_string(), *c), (n.to_uppercase(), *c)]));
    latin.chain(signs).collect()
});

#[cfg(test)]
mod tests {
    use super::*;

    /// All that a keyboard has, the letters of others, and what looks like one of the forms itself.
    const KEYS: [&str; 6] = ["aB+c/dE'9&z<q=", "\"x\\y`#$(1;2)", "41%41&amp;\\n", "Pä ss wörd €😀", "4f2a-9b1c-77d0", "\\u0041bcd%zz"];

    fn hidden(key: &str, text: &str) -> String {
        let mut forms = Forms::default();
        forms.add_key(key, "KEY");
        forms.hide(text.into())
    }
    fn units(c: char) -> String {
        c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("\\u{u:04x}")).collect()
    }
    fn percent(c: char) -> String {
        c.encode_utf8(&mut [0; 4]).bytes().map(|b| format!("%{b:02X}")).collect()
    }
    /// How one letter can be written.
    fn ways(c: char) -> Vec<String> {
        let all = vec![
            c.to_string(),
            units(c),
            units(c).to_uppercase().replace("\\U", "\\u"),
            format!("\\u{{{:x}}}", c as u32),
            format!("\\U{:08x}", c as u32),
            percent(c),
            percent(c).to_lowercase(),
            percent(c).replace('%', "\\x"),
            units(c).replace('\\', "%"),
            format!("&#{};", c as u32),
            format!("&#{:05};", c as u32),
            format!("&#x{:x};", c as u32),
            format!("&#X{:X};", c as u32),
        ];
        let sign = (!c.is_alphanumeric()).then(|| format!("\\{c}"));
        let named = NAMES.iter().filter(|n| n.0 == c).flat_map(|n| n.1.split(' ')).map(|n| format!("&{n};"));
        let latin = LATIN.split_whitespace().nth((c as usize).wrapping_sub(0xa0)).map(|n| format!("&{n};"));
        all.into_iter().chain(sign).chain(named).chain(latin).collect()
    }

    #[test]
    fn every_letter_in_every_way() {
        for key in KEYS {
            let ways: Vec<Vec<String>> = key.chars().map(ways).collect();
            // Each way for all letters, and then mixed: another one for each letter.
            for i in 0..ways.iter().map(Vec::len).max().unwrap() {
                for step in [0, 1, 3, 7] {
                    let text: String = ways.iter().enumerate().map(|(n, w)| w[(i + n * step) % w.len()].as_str()).collect();
                    assert_eq!(hidden(key, &format!("<{text}> {text}.")), "<KEY> KEY.", "{key} as {text}");
                    let cut: String = ways[1..].iter().map(|w| w[i % w.len()].as_str()).collect();
                    assert_eq!(hidden(key, &cut), cut, "without the first letter");
                }
            }
        }
        for (key, text) in [
            ("aB+c/dE'9&z<q=", "aB&#43c/dE&#399&ampz&ltq="),
            ("aB+c/dE'9&z<q=", "aB&#x2B;c/dE&#x279&amp;z&lt;q&#x3d"),
            ("aB+c/dE'z&z<q=", "aB&#43c/dE&#39z&AMPz&LTq&#61"),
        ] {
            assert_eq!(hidden(key, text), "KEY", "{key} without the last sign of an entity");
        }
        assert_eq!(hidden("abcdefgh", "ABCDEFGH abcdefg h"), "KEY abcdefg h", "small letters in the name of a header");
        assert_eq!(hidden("ab cd ef", "ab+cd%20ef ab&nbsp;cd ef"), "KEY KEY");
        assert_eq!(hidden("passwörd", "passw\u{fffd}rd"), "KEY", "a header that isn't UTF-8");
    }

    #[test]
    fn one_form_in_another() {
        let json = |t: &str| serde_json::to_string(t).unwrap();
        let go = |t: &str| json(t).replace('&', "\\u0026").replace('<', "\\u003c").replace('>', "\\u003e");
        let html = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;").replace('\'', "&#39;");
        let address = |t: &str| t.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_string() } else { percent(c) }).collect::<String>();
        let all: [&dyn Fn(&str) -> String; 4] = [&json, &go, &html, &address];
        for key in KEYS {
            for (i, text) in (0..64).map(|i| (i, all[i / 16](&all[i / 4 % 4](&all[i % 4](key))))) {
                let got = hidden(key, &text);
                assert!(got.contains("KEY") && !got.contains(&text), "{i}: {key} as {text}: {got}");
                // It is JSON as before.
                if i / 16 < 2 {
                    assert!(serde_json::from_str::<String>(&got).is_ok(), "{text}: {got}");
                }
            }
        }
        // A slash before the key belongs to the text, or the text wouldn't be JSON any more.
        for (key, before) in [("abcdefgh", "\\"), ("\"bcdefgh", "\\"), ("/bcdefgh", "\n"), ("abcdefgh", "\\\\\\")] {
            let got = hidden(key, &json(&format!("{before}{key}")));
            assert_eq!(serde_json::from_str::<String>(&got).unwrap(), format!("{before}KEY"));
        }
        // What stands before the key looks as if its first letters belonged to it.
        for (key, before) in [("41&bcdefg", "%"), ("0041&bcdefg", "\\u"), ("38;bc&def", "&#"), ("amp;bc&def", "&"), ("41&bcdefg", "%25")] {
            for text in [format!("{before}{key}"), format!("{before}{}", html(key)), format!("{before}{}", go(&html(key)))] {
                assert!(hidden(key, &text).contains("KEY"), "{text}");
            }
        }
    }

    #[test]
    fn hex_and_base64() {
        for key in KEYS {
            for before in ["", "x", "me:", "Bearer ", "token="] {
                for after in ["", ":", ":x", "xyz"] {
                    let text = format!("{before}{key}{after}");
                    let one = base64(text.as_bytes());
                    let web = one.replace('+', "-").replace('/', "_").replace('=', "");
                    for text in [one.replace('/', "\\/"), one.replace('+', "%2B").replace('/', "%2F"), one, web] {
                        let got = hidden(key, &text);
                        assert_eq!(got.matches("KEY").count(), 1, "{before}{key}{after} as {text}: {got}");
                        // Not one letter of it can be read in what is left.
                        let left = got.trim_end_matches(['=']).len() - 3;
                        assert!(left <= (before.len() + after.len()) * 4 / 3 + 1, "{before}{key}{after} as {text}: {got}");
                    }
                    let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
                    for text in [hex.to_uppercase(), hex] {
                        assert_eq!(hidden(key, &text).len(), (before.len() + after.len()) * 2 + 3);
                    }
                }
            }
        }
        // In lines, as in mails and certificates, also in JSON, and bytes with something between them.
        let long = "aB+c/dE'9&z<q=".repeat(9);
        for key in KEYS.into_iter().chain([long.as_str()]) {
            for (length, end) in [(76, "\r\n"), (64, "\n"), (4, "\n"), (76, "\n  ")] {
                let lines = |text: &str| text.as_bytes().chunks(length).map(|l| str::from_utf8(l).unwrap()).collect::<Vec<_>>().join(end);
                for before in ["", "x", "Bearer "] {
                    let text = lines(&base64(format!("{before}{key}").as_bytes()));
                    let json = serde_json::to_string(&text).unwrap();
                    for text in [json.replace("\\n", "\\u000a"), json.replace('"', "\\\"").replace("\\n", "\\\\n"), json, text] {
                        let got = hidden(key, &text);
                        assert!(got.contains("KEY") && got.len() < before.len() * 5 + 14, "{before}{key} as {text}: {got}");
                    }
                }
            }
            for between in [" ", ":", "-", ", ", "\n"] {
                let hex = key.bytes().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(between);
                assert_eq!(hidden(key, &format!("({hex})")), "(KEY)", "{key} as {hex}");
            }
        }
        assert_eq!(hidden("abcdefgh", "abcd\r\nefgh abcd\\nefgh abcd efgh"), "KEY KEY abcd efgh");
        assert_eq!(["", "f", "fo", "foo", "foob"].map(|t| base64(t.as_bytes())), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn more_than_one() {
        let mut forms = Forms::default();
        forms.add_key("abcdefgh", "SHORT");
        forms.add_key("abcdefghijkl", "LONG");
        forms.add_base64("bWU6YWJjZGVmZ2g=", "AUTH");
        assert_eq!(forms.hide("abcdefghijkl abcdefgh Basic bWU6YWJjZGVmZ2g= xbWU6YWJjZGVmZ2h".into()), "LONG SHORT Basic AUTH xbWU6SHORT");
        // A key of which only the start is there, and one of 4000 letters.
        let long: String = (0..4000u32).map(|i| char::from(b'!' + ((i.wrapping_mul(2654435761) >> 13) % 89) as u8)).collect();
        assert_eq!(hidden(&long, &long[..3999]), long[..3999]);
        assert_eq!(hidden(&long, &format!("x{long}y{}z", base64(long.as_bytes()))), "xKEYyKEYz".replace("KEYz", "KEY==z"));
    }

    /// The largest answer there is, twice: nothing in it makes this slow, and nothing in it becomes longer.
    #[test]
    fn a_large_answer() {
        let key = "aB+c/dE'9&z<q=aB+c/dE'9&z<q=aB+c/dE'9&z<q=";
        let mut forms = Forms::default();
        forms.add_key(key, &"x".repeat(60));
        let mut same = Forms::default();
        same.add_key("aaaaaaaa", &"x".repeat(60));
        let texts = [
            ("words", "The quick brown fox jumps over the lazy dog. "),
            ("the key without its end", &key[..41]),
            ("the key", key),
            ("\\", "\\"),
            ("%25", "%25"),
            ("%", "%"),
            ("&", "&"),
            ("&amp;", "&amp;"),
            ("\\u005c", "\\u005c"),
            ("%5C", "%5C"),
            ("a", "a"),
            ("\\&%", "\\&%"),
            ("new lines", "\n"),
            ("\\n", "\\n"),
            ("names", "&amplifier"),
            ("numbers", "&#1234567"),
            ("letters", "wörter für 東京"),
        ];
        for (name, part) in texts {
            let text = part.repeat((8 << 20) / part.len());
            for (whose, forms) in [("a key", &forms), ("aaaaaaaa", &same)] {
                let (start, length) = (std::time::Instant::now(), text.len());
                let got = forms.hide(text.clone());
                println!("{whose} in 8 MB of {name}: {:?}, {} bytes", start.elapsed(), got.len());
                assert!(got.len() <= length, "{name}");
            }
        }
    }
}
