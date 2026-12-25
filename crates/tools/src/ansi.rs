//! Turns the output of a program into lines: colours become tones, everything else meant for a terminal is dropped.
use launcher_core::entry::{Line, Span, Tone, clean};

/// The most one line may hold, in bytes. Each change of colour counts as `SPAN` bytes, because it costs that much memory.
const LIMIT: usize = 4_000;
const SPAN: usize = 32;
/// An escape sequence that never ends stops hiding text after this many bytes.
const LONGEST_SEQUENCE: usize = 1 << 20;

#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    tone: Option<Tone>,
    bold: bool,
    faint: bool,
    /// Written as an error. It has a tone of its own unless the program chose a colour.
    error: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Text,
    /// After ESC.
    Escape,
    /// ESC [ and numbers, up to a letter.
    Csi,
    /// A window title, a picture: up to BEL or ESC \.
    Long { title: bool, left: usize },
}

/// It may be fed in pieces cut anywhere.
#[derive(Default)]
pub struct Parser {
    style: Style,
    state: State,
    numbers: Vec<u8>,
    line: Vec<(Style, Vec<u8>)>,
    size: usize,
    column: usize,
    cut: bool,
    /// After a carriage return: the next text replaces the line.
    back: bool,
}

impl Parser {
    pub fn feed(&mut self, mut bytes: &[u8], error: bool, mut done: impl FnMut(Line)) {
        self.style.error = error;
        while let Some(&b) = bytes.first() {
            if self.state == State::Text && b >= 0x20 && b != 0x7f {
                let end = bytes.iter().position(|&b| b < 0x20 || b == 0x7f).unwrap_or(bytes.len());
                self.text(&bytes[..end]);
                bytes = &bytes[end..];
                continue;
            }
            bytes = &bytes[1..];
            match (self.state, b) {
                (State::Long { title, left }, _) => {
                    self.state = match b {
                        0x07 | 0x18 | 0x1a => State::Text,
                        0x1b => State::Escape, // ESC \ ends it, and any other sequence does too.
                        b'\n' if title => {
                            done(self.end());
                            State::Text
                        }
                        _ if left == 0 => State::Text,
                        _ => State::Long { title, left: left - 1 },
                    }
                }
                (_, 0x1b) => {
                    self.state = State::Escape;
                    self.numbers.clear();
                }
                (_, b'\n') => {
                    self.state = State::Text;
                    done(self.end());
                }
                (_, b'\r') => self.back = true,
                (_, 0x08) => self.backspace(),
                (State::Text, b'\t') => self.text(&b"        "[self.column % 8..]),
                (_, 0..0x20 | 0x7f) => {}
                (State::Escape, _) => {
                    self.state = match b {
                        b'[' => State::Csi,
                        b']' => State::Long { title: true, left: LONGEST_SEQUENCE },
                        b'P' | b'X' | b'^' | b'_' => State::Long { title: false, left: LONGEST_SEQUENCE },
                        0x20..0x30 => State::Escape, // One more letter follows, as in ESC ( B.
                        _ => State::Text,
                    }
                }
                (State::Csi, 0x40..) => {
                    self.state = State::Text;
                    let numbers = std::mem::take(&mut self.numbers);
                    match b {
                        b'm' => self.colour(&numbers),
                        // Back to the first column.
                        b'G' if matches!(&numbers[..], b"" | b"0" | b"1") => self.back = true,
                        // Erase the line, or what follows the cursor.
                        b'K' if numbers == b"2" || (self.back && matches!(&numbers[..], b"" | b"0")) => self.clear(),
                        _ => {}
                    }
                }
                (State::Csi, _) if self.numbers.len() < 100 => self.numbers.push(b),
                (State::Csi, _) => {}
                (State::Text, _) => unreachable!("handled above"),
            }
        }
    }

    /// The line so far, when the program hasn't ended it yet.
    pub fn unfinished(&self) -> Option<Line> {
        (!self.line.is_empty()).then(|| self.build())
    }

    fn text(&mut self, text: &[u8]) {
        if std::mem::take(&mut self.back) {
            self.clear();
        }
        if self.cut || text.is_empty() {
            return;
        }
        if self.line.last().is_none_or(|(style, _)| *style != self.style) {
            self.size += SPAN;
            self.line.push((self.style, vec![]));
        }
        let mut room = LIMIT.saturating_sub(self.size).min(text.len());
        if room < text.len() {
            self.cut = true;
            // Not in the middle of a character.
            while room > 0 && text[room] & 0xc0 == 0x80 {
                room -= 1;
            }
        }
        let text = &text[..room];
        self.size += room;
        self.column += text.iter().filter(|&&b| b & 0xc0 != 0x80).count();
        self.line.last_mut().unwrap().1.extend_from_slice(text);
    }

    fn backspace(&mut self) {
        let Some((_, text)) = self.line.last_mut() else { return };
        while text.pop().is_some_and(|b| b & 0xc0 == 0x80) {}
        self.column = self.column.saturating_sub(1);
        if text.is_empty() {
            self.line.pop();
            self.size = self.size.saturating_sub(SPAN);
        }
    }

    fn clear(&mut self) {
        self.line.clear();
        (self.size, self.column, self.cut, self.back) = (0, 0, false, false);
    }

    fn end(&mut self) -> Line {
        let line = self.build();
        self.clear();
        line
    }

    fn build(&self) -> Line {
        let span = |(style, text): &(Style, Vec<u8>)| {
            let text = String::from_utf8_lossy(text);
            Span {
                text: if text.is_ascii() { text.into_owned() } else { clean(&text) },
                tone: match style.tone {
                    None | Some(Tone::Normal) if style.faint => Tone::Dim,
                    None if style.error => Tone::Warn,
                    tone => tone.unwrap_or_default(),
                },
                bold: style.bold,
            }
        };
        let mut spans: Vec<Span> = self.line.iter().map(span).collect();
        if self.cut {
            spans.push(Span { text: " … the rest of this line is too long to show".into(), tone: Tone::Dim, bold: false });
        }
        Line(spans)
    }

    fn colour(&mut self, numbers: &[u8]) {
        if !numbers.iter().all(|b| matches!(b, b'0'..=b'9' | b';' | b':')) {
            return; // Not a colour, although it ends in m.
        }
        let text = String::from_utf8_lossy(numbers);
        // 38:2::r:g:b is one part, 38;2;r;g;b is five.
        let mut parts = text.split(';');
        while let Some(part) = parts.next() {
            let sub: Vec<&str> = part.split(':').collect();
            let number = |s: &str| s.parse::<u16>().unwrap_or(0);
            let s = &mut self.style;
            match number(sub[0]) {
                0 => *s = Style { error: s.error, ..Style::default() },
                1 => s.bold = true,
                2 => s.faint = true,
                22 => (s.bold, s.faint) = (false, false),
                n @ 30..=37 => s.tone = Some(palette(n - 30)),
                n @ 90..=97 => s.tone = Some(palette(n - 90 + 8)),
                39 => s.tone = None,
                n @ (38 | 48 | 58) => {
                    let mut rest: Vec<u16> = sub[1..].iter().map(|s| number(s)).collect();
                    if rest.is_empty() {
                        let kind = parts.next().map_or(0, number);
                        let count = match kind {
                            2 => 3,
                            5 => 1,
                            _ => 0,
                        };
                        rest = std::iter::once(kind).chain(parts.by_ref().take(count).map(number)).collect();
                    }
                    let tone = match rest[..] {
                        [5, n, ..] => Some(palette(n)),
                        [2, .., r, g, b] => Some(nearest(r, g, b)),
                        _ => None,
                    };
                    if n == 38 && tone.is_some() {
                        s.tone = tone;
                    }
                }
                _ => {}
            }
        }
    }
}

/// The 256 colours of a terminal.
fn palette(n: u16) -> Tone {
    match n {
        1 | 9 => Tone::Error,
        2 | 10 => Tone::Good,
        3 | 11 => Tone::Warn,
        4 | 12 => Tone::Accent,
        5 | 6 | 13 | 14 => Tone::Info,
        0 | 8 => Tone::Dim, // Black would be invisible on a dark panel.
        7 | 15 => Tone::Normal,
        16..=231 => {
            let level = |n: u16| if n == 0 { 0 } else { 55 + 40 * n };
            let n = n - 16;
            nearest(level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        n => nearest(8 + 10 * (n - 232).min(23), 8 + 10 * (n - 232).min(23), 8 + 10 * (n - 232).min(23)),
    }
}

fn nearest(r: u16, g: u16, b: u16) -> Tone {
    let (r, g, b) = (r.min(255) as i32, g.min(255) as i32, b.min(255) as i32);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    if high - low < 40 {
        return if high < 150 { Tone::Dim } else { Tone::Normal };
    }
    let part = |a: i32, b: i32| 60 * (a - b) / (high - low);
    let hue = if high == r {
        part(g, b)
    } else if high == g {
        120 + part(b, r)
    } else {
        240 + part(r, g)
    };
    match hue.rem_euclid(360) {
        20..70 => Tone::Warn,
        70..165 => Tone::Good,
        165..200 => Tone::Info,
        200..260 => Tone::Accent,
        260..330 => Tone::Info,
        _ => Tone::Error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(pieces: &[&[u8]]) -> Vec<Line> {
        let (mut p, mut out) = (Parser::default(), vec![]);
        for piece in pieces {
            p.feed(piece, false, |l| out.push(l));
        }
        out.extend(p.unfinished());
        out
    }
    fn texts(input: &[u8]) -> Vec<String> {
        lines(&[input]).iter().map(Line::text).collect()
    }

    #[test]
    #[rustfmt::skip]
    fn colours() {
        let of = |s: &str| lines(&[s.as_bytes()])[0].0.iter().map(|s| (s.text.clone(), s.tone, s.bold)).collect::<Vec<_>>();
        let one = |s: &str| of(&format!("\x1b[{s}mx"))[0].1;
        assert_eq!(
            of("a\x1b[1;31mb\x1b[0mc"),
            [("a".into(), Tone::Normal, false), ("b".into(), Tone::Error, true), ("c".into(), Tone::Normal, false),]
        );
        // The same colour again doesn't start a new piece.
        assert_eq!(of("\x1b[32ma\x1b[32mb\x1b[0;32mc").len(), 1);
        for (code, tone) in [
            ("32", Tone::Good), ("93", Tone::Warn), ("34", Tone::Accent), ("2", Tone::Dim), ("90", Tone::Dim), ("38;5;196", Tone::Error),
            ("38;5;240", Tone::Dim), ("38;2;0;255;0", Tone::Good), ("38:2::255:0:0", Tone::Error), ("48;5;1", Tone::Normal), ("31;39", Tone::Normal),
            ("48;2;31;31;31", Tone::Normal), ("38;5", Tone::Normal), ("38", Tone::Normal), ("99999999999", Tone::Normal), ("?31", Tone::Normal),
            ("38;5;60000", Tone::Normal),
        ] {
            assert_eq!(one(code), tone, "{code}");
        }
    }

    #[test]
    fn sequences_are_dropped_wherever_they_are_cut() {
        let input = b"\x1b]0;a title\x07one\x1b[2J\x1b[?25l \x1b(Btwo\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\r\n\x1bPq#0;2~\n~\x1b\\\x1b[31mred \xe2\x82\xac\x1b[0m\x1b7\n50%\r100%\n";
        let whole = lines(&[input]);
        assert_eq!(whole.iter().map(Line::text).collect::<Vec<_>>(), ["one twolink", "red €", "100%"]);
        for i in 0..input.len() {
            assert_eq!(lines(&[&input[..i], &input[i..]]), whole, "cut at {i}");
        }
        let bytes: Vec<&[u8]> = input.chunks(1).collect();
        assert_eq!(lines(&bytes), whole);
    }

    #[test]
    fn terminal_habits() {
        for (input, want) in [
            ("a\r\nb\r\r\nc", vec!["a", "b", "c"]),
            ("10%\r20%\r30%", vec!["30%"]),
            ("10%\r", vec!["10%"]),
            ("wait\x1b[2K\x1b[1Gdone\n", vec!["done"]),
            ("wait\r\x1b[K\nx\x1b[K\n", vec!["", "x"]),
            ("|\x08/\x08é\x08-\n", vec!["-"]),
            ("a\tb\nlonger one\tc", vec!["a       b", "longer one      c"]),
            ("\n\n", vec!["", ""]),
            ("\x1b]0;never ends\nnext", vec!["", "next"]),
            ("\x1b[3\nnext", vec!["", "next"]),
            ("a\0b\x07c", vec!["abc"]),
            ("a\u{202e}b\u{9b}c", vec!["abc"]),
        ] {
            assert_eq!(texts(input.as_bytes()), want, "{input:?}");
        }
        assert_eq!(texts(b"\xff\xfeabc\xe2\x82"), ["\u{fffd}\u{fffd}abc\u{fffd}"]);
    }

    #[test]
    fn long_lines_are_cut() {
        let text = texts("é".repeat(1_000_000).as_bytes());
        assert!(
            text[0].starts_with("éé")
                && text[0].ends_with("too long to show")
                && !text[0].contains('\u{fffd}')
                && text[0].len() < LIMIT + 100
        );
        let colours = lines(&["\x1b[31mx\x1b[32my".repeat(100_000).as_bytes()]);
        assert!(colours[0].0.len() < 200);
        assert_eq!(texts(&[b"x".repeat(9_000), b"\rshort\n".to_vec()].concat()), ["short"]);
    }

    #[test]
    fn random_bytes() {
        let mut seed = 1u64;
        for _ in 0..3_000 {
            let input: Vec<u8> = (0..60)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    const PIECES: &[u8] = b"\x1b[]0;m1\n\r\x08\t38:5PK\\\x07ab\xc3\xa9\xff";
                    PIECES[(seed >> 40) as usize % PIECES.len()]
                })
                .collect();
            for line in lines(&[&input]) {
                assert!(line.text().chars().all(|c| !c.is_control()), "{input:?}");
            }
        }
    }
}
