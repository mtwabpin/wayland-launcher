use super::{Cow, Duration, FEW, Known, Letters, State, ignorable, turn}; // Not everything: the toolkit has a `test` of its own.
use gpui_kit::{Font, FontId, FontRun, FontStyle, FontWeight, GlyphId, LineLayout, Pixels, PlatformTextSystem, font, px};
use unicode_bidi::{BidiClass::*, BidiInfo, bidi_class};

/// With a real text system and the fonts of this computer, whatever they are, and ours, which every computer has.
pub fn letters() -> (Letters, async_channel::Receiver<()>) {
    let (letters, news) = Letters::new(gpui_kit::platform::current_platform(true).text_system());
    let ours: [&'static [u8]; 3] = [
        include_bytes!("../../fonts/FiraSans-Regular.otf"),
        include_bytes!("../../fonts/FiraMono-Regular.otf"),
        include_bytes!("../../fonts/FiraMono-Medium.otf"),
    ];
    letters.add_fonts(ours.map(Cow::Borrowed).into()).unwrap();
    (letters, news)
}

pub fn read(letters: &Letters) {
    let mut state = letters.state();
    letters.read(&mut state);
    let soon = |state: &mut State| matches!(state.known, Known::Soon);
    let (state, late) = letters.shared.ready.wait_timeout_while(state, Duration::from_secs(60), soon).unwrap();
    assert!(!late.timed_out());
    drop(state);
}

pub fn run(letters: &Letters, family: &'static str, len: usize) -> FontRun {
    FontRun { len, font_id: letters.font_id(&font(family)).unwrap() }
}

/// What is painted, and for which place in the text.
pub fn painted(line: &LineLayout) -> Vec<(FontId, u32, usize)> {
    line.runs.iter().flat_map(|run| run.glyphs.iter().map(|g| (run.font_id, g.id.0, g.index))).collect()
}

/// And where.
pub fn places(line: &LineLayout) -> impl Iterator<Item = Pixels> {
    line.runs.iter().flat_map(|run| run.glyphs.iter().map(|g| g.position.x))
}

pub const TEXTS: [&str; 17] = [
    "plain -> != fi",
    "Grüße, Ünïcödé, Ελλάδα, Привет",
    "c\u{327}a\u{301}\u{323}va e\u{301} \u{1e69} \u{1ed9}",
    "→ ⇒ ≠ ∞ ✓ ✗ ★ ☀ \u{e0b0} \u{f121}",
    "a 🙂 b 👨‍👩‍👧‍👦 c 👩🏽‍🚀 d 🇩🇪🇫🇷 e 1️⃣ #️⃣ ❤️ ☎️",
    "漢字かな交じり文、「引用」。",
    "안녕하세요 세계",
    "שלום עולם, abc 123",
    "مرحبا بالعالم ١٢٣ (abc)",
    "नमस्ते दुनिया क्षत्रिय",
    "สวัสดีชาวโลก",
    "no\u{a0}break\u{2003}wide\u{3000}\u{2011}thin\u{200a}.",
    "a\u{31388}b\u{31389}\u{3138a} c",
    "\u{31388}",
    "x\u{31388}שלום\u{31389}עולם\u{50000}🙂 ß",
    "a\u{1ab0}\u{301}\u{1abf}b\tc\u{7f}\u{85}d",
    "a\u{31388}\tb\tאבג\t1\u{31388}\tc",
];

/// Whether the fonts of this computer have everything in a text. Where they don't, the boxes are as wide and as many, but some have another index.
fn complete(letters: &Letters, text: &str, run: FontRun) -> bool {
    letters.pieces(text, &[run], &mut letters.state()).iter().all(|piece| piece.font.is_some())
}

#[test]
fn a_line_looks_as_the_text_system_makes_it_by_searching() {
    let (letters, _news) = letters();
    read(&letters);
    let bold = Font { weight: FontWeight::MEDIUM, ..font("Fira Mono") };
    let slanted = Font { style: FontStyle::Italic, ..font("Fira Sans") };
    for font in [font("Fira Mono"), font("Fira Sans"), bold, slanted] {
        for text in TEXTS {
            let runs = [FontRun { len: text.len(), font_id: letters.font_id(&font).unwrap() }];
            let (ours, theirs) = (letters.layout_line(text, px(15.), &runs), letters.inner.layout_line(text, px(15.), &runs));
            if complete(&letters, text, runs[0]) || text.contains('\u{31388}') {
                assert_eq!(painted(&ours), painted(&theirs), "{font:?}: {text}");
                // A bit is left over from the space between two letters that are drawn with different fonts now.
                assert!(places(&ours).zip(places(&theirs)).all(|(a, b)| (a - b).abs() < px(0.2)), "{font:?}: {text}");
                assert!((ours.width - theirs.width).abs() < px(0.2), "{font:?}: {text}");
            }
            assert_eq!((ours.len, ours.ascent, ours.descent), (theirs.len, theirs.ascent, theirs.descent), "{font:?}: {text}");
        }
    }
}

/// The text system searches only when a font lacks a character of its text. So this is what keeps it quick.
#[test]
fn every_piece_is_in_a_font_that_has_it() {
    let (letters, _news) = letters();
    read(&letters);
    let all = TEXTS.concat() + &(0x4e00..0x4f00).chain(0x31388..0x31400).filter_map(char::from_u32).collect::<String>();
    let runs = [run(&letters, "Fira Sans", 21), run(&letters, "Fira Mono", all.len() - 21)];
    let pieces = letters.pieces(&all, &runs, &mut letters.state());
    let mut end = 0;
    for piece in &pieces {
        assert_eq!(piece.at.start, end);
        end = piece.at.end;
        let part = &all[piece.at.clone()];
        match piece.font {
            Some(font) => assert!(part.chars().all(|c| letters.has(font, c)), "{part}"),
            None => assert!(part.chars().all(|c| !letters.has(runs[1].font_id, c)), "{part}"),
        }
    }
    assert_eq!(end, all.len());
}

#[test]
fn every_index_belongs_to_the_text_that_came_in() {
    let (letters, _news) = letters();
    read(&letters);
    let known = |text: &&str| complete(&letters, text, run(&letters, "Fira Sans", text.len())) || text.contains('\u{31388}');
    let text = TEXTS.into_iter().filter(known).collect::<Vec<_>>().join(" ");
    // Not within an emoji of several characters: ours stays whole there.
    let third = text[..text.floor_char_boundary(text.len() / 3)].rfind(' ').unwrap_or(0);
    let runs = [run(&letters, "Fira Sans", third), run(&letters, "Fira Mono", text.len() - third)];
    let (ours, theirs) = (letters.layout_line(&text, px(15.), &runs), letters.inner.layout_line(&text, px(15.), &runs));
    for i in 0..=text.len() {
        assert!((ours.x_for_index(i) - theirs.x_for_index(i)).abs() < px(0.5), "{i} {:?}", &text[text.floor_char_boundary(i)..]);
    }
    let mut x = px(0.);
    while x < ours.width {
        let index = ours.index_for_x(x).unwrap();
        assert!(text.is_char_boundary(index) && ours.closest_index_for_x(x) <= text.len());
        x += px(3.);
    }
}

/// By the rules themselves, not by examples: made-up texts of all kinds of characters, with a font and without.
#[test]
fn each_line_is_in_the_order_that_the_rules_give_to_its_text() {
    const POOLS: [&[&str]; 7] = [
        &["a", "delete", "xy", "漢字", "\u{31388}", "\u{50000}"],
        &["א", "שלום", "م", "مرحبا", "ש\u{5b7}", "\u{10d50}", "\u{10ec5}"],
        &["1", "25", "3.5", "٣", "٤٥", "\u{1ccf1}", "\u{1ccf5}", "\u{10e60}", "\u{10d41}"],
        &[" ", " ", " ", " ", "\t", "\u{2028}", "\u{1680}", "\u{b}"],
        &["+", "-", ",", ":", "%", "$", "(", ")", "[", "]", "!", "→", "🙂", "\u{20c1}", "\u{1f8d5}", "\u{1cef0}", "\u{2e28}", "\u{2e29}"],
        &["\u{301}", "\u{5b7}", "\u{10efd}", "\u{1e4ec}", "\u{200b}", "\u{ad}", "\u{200e}", "\u{200f}", "\u{61c}", "\n", "\u{2029}"],
        &[
            "\u{202a}", "\u{202b}", "\u{202d}", "\u{202e}", "\u{202c}", "\u{202c}", "\u{2066}", "\u{2067}", "\u{2068}", "\u{2069}",
            "\u{2069}",
        ],
    ];
    let (letters, _news) = letters();
    let (early, _early_news) = self::letters();
    read(&letters);
    let mut seed = std::env::var("SEED").ok().and_then(|seed| seed.parse().ok()).unwrap_or(1u64);
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let many = std::env::var("MANY").ok().and_then(|many| many.parse().ok()).unwrap_or(2000);
    for i in 0..many {
        let mut text = String::new();
        for _ in 0..2 + next(10) {
            let pool = POOLS[next(POOLS.len())];
            text += pool[next(pool.len())];
        }
        let cut = text.floor_char_boundary(next(text.len() + 1));
        let runs = |of| [run(of, "Fira Sans", cut), run(of, "Fira Mono", text.len() - cut)];
        // Few characters are searched for, as long as nobody knows the fonts. That takes long.
        early.state().searches = Duration::from_secs(60);
        let few = i % 20 == 0 && text.chars().filter(|c| runs(&early).iter().any(|run| !early.has(run.font_id, *c))).count() <= FEW;
        let letters = if few { &early } else { &letters };
        let line = letters.layout_line(&text, px(15.), &runs(letters));

        // What can be seen, from left to right. Of a letter with its marks only the beginning counts.
        let hidden =
            |c| matches!(bidi_class(c), BN | NSM | LRE | RLE | LRO | RLO | PDF | LRI | RLI | FSI | PDI) || c == '\t' || ignorable(c);
        let wide = |font, glyph| letters.advance(font, GlyphId(glyph)).is_ok_and(|size| size.width > 0.);
        let mut glyphs: Vec<_> = painted(&line).into_iter().zip(places(&line)).collect();
        glyphs.retain(|((font, glyph, at), _)| !text[*at..].starts_with(hidden) && wide(*font, *glyph));
        glyphs.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        let mut ours: Vec<usize> = glyphs.into_iter().map(|glyph| glyph.0.2).collect();
        ours.dedup();
        assert!(ours.len() >= text.matches('\u{31388}').count(), "{text:?}");

        let bidi = BidiInfo::new(&text, None);
        let mut right = vec![];
        for paragraph in &bidi.paragraphs {
            // What ends it has a place of its own, after it.
            let mut all = paragraph.range.clone();
            let end = text[all.clone()].char_indices().next_back().filter(|(_, c)| bidi_class(*c) == B);
            all.end = end.map_or(all.end, |(i, _)| all.start + i);
            let (levels, parts) = if all.is_empty() { (vec![], vec![]) } else { bidi.visual_runs(paragraph, all.clone()) };
            for part in parts {
                let mut own: Vec<_> = text[part.clone()].char_indices().map(|(i, _)| part.start + i).collect();
                if levels[part.start].is_rtl() {
                    own.reverse();
                }
                right.extend(own);
            }
            right.extend(end.map(|_| all.end));
        }
        // Nothing is left out. From right to left, a letter may share the place of a mark before it.
        let gone = right.iter().find(|i| {
            !text[**i..].starts_with(hidden) && !text[..**i].ends_with(hidden) && painted(&line).iter().all(|glyph| glyph.2 != **i)
        });
        assert_eq!(gone, None, "{text:?} {few}");
        right.retain(|i| ours.contains(i));
        assert_eq!(ours, right, "{text:?} {few}");
    }
}

#[test]
fn until_the_fonts_are_read_there_are_boxes_and_then_news() {
    let (letters, news) = letters();
    letters.state().patience = Duration::ZERO;
    let text: String = (0x4e00..0x4e20).chain(0x31388..0x31390).filter_map(char::from_u32).collect();
    let runs = [run(&letters, "Fira Sans", text.len())];
    let before = turn();
    let line = letters.layout_line(&text, px(15.), &runs);
    if !matches!(letters.state().known, Known::All(_)) {
        assert!(painted(&line).iter().all(|g| g.1 == 0), "a box for each");
        assert_eq!(painted(&line).len(), text.chars().count());
        assert!(news.recv_blocking().is_ok());
        assert_ne!(turn(), before);
    }
}

#[test]
fn a_few_go_the_old_way_until_the_time_for_it_is_spent() {
    let (letters, _news) = letters();
    let runs = [run(&letters, "Fira Sans", 5)];
    letters.layout_line("a\u{31388}", px(15.), &runs);
    assert!(matches!(letters.state().known, Known::Nothing), "no reason to read the fonts yet");
    letters.state().searches = Duration::ZERO;
    letters.layout_line("b\u{31388}", px(15.), &runs);
    assert!(!matches!(letters.state().known, Known::Nothing));
}

#[test]
fn letters_join_across_fonts() {
    // Beh joins both neighbours, alef only the one before it. Marks don't count, a letter of another script doesn't join.
    let places = |text: &str| (0..text.len()).filter(|i| super::joined(text).get(*i) == Some(&true)).collect::<Vec<_>>();
    assert_eq!(places("\u{628}\u{8a1}\u{628}"), [2, 5]);
    assert_eq!(places("\u{628}\u{627}\u{628}"), [2]);
    assert_eq!(places("\u{628}\u{64e}\u{628}"), [2, 3, 4]);
    assert_eq!(places("\u{628}\u{5d0}\u{628}a \u{628}"), [0; 0]);

    let (letters, _news) = letters();
    read(&letters);
    for text in ["\u{645}\u{8a0}\u{645}", "\u{628}\u{8a1}\u{628}", "\u{6af}\u{6cf}\u{631}\u{627}\u{646}\u{6cc}"] {
        let runs = [run(&letters, "Fira Sans", text.len())];
        if letters.pieces(text, &runs, &mut letters.state()).iter().any(|piece| piece.font.is_none()) {
            continue; // No font of this computer has it.
        }
        let (ours, theirs) = (letters.layout_line(text, px(24.), &runs), letters.inner.layout_line(text, px(24.), &runs));
        assert!((ours.width - theirs.width).abs() < px(0.1), "{text:?}: {:?} and {:?}", ours.width, theirs.width);
    }
}

#[test]
fn a_long_line_takes_as_long_as_it_is_long() {
    let (letters, _news) = letters();
    read(&letters);
    // Marks that a font has and marks that none has in turns, and letters from the left and the right in turns.
    for text in [format!("a{}", "\u{301}\u{10efd}".repeat(10_000)), "a\u{5d0}".repeat(10_000)] {
        let start = std::time::Instant::now();
        letters.layout_line(&text, px(15.), &[run(&letters, "Fira Sans", text.len())]);
        assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    }
}

#[test]
fn only_so_many_marks_of_a_letter_get_a_glyph() {
    let (letters, _news) = letters();
    read(&letters);
    let long = super::LONG;
    let width = |part: &str, many: usize| {
        let text = "ab".to_string() + &part.repeat(many) + "cd";
        let line = letters.layout_line(&text, px(15.), &[run(&letters, "Fira Mono", text.len())]);
        let glyphs: Vec<_> = line.runs.iter().flat_map(|run| run.glyphs.iter()).collect();
        assert_eq!(line.len, text.len());
        // What comes after them is there, and in its place.
        let last = glyphs.iter().map(|glyph| glyph.index).max();
        assert_eq!(last, Some(text.len() - 1), "{part:?}");
        assert!(line.closest_index_for_x(line.width) == text.len() && line.x_for_index(text.len() - 2) < line.width);
        assert!(glyphs.len() < 2 * long, "{part:?}: {}", glyphs.len());
        line.width
    };
    // Marks with a font and without, characters that can't be seen, and clusters of other kinds: joined emoji, old Korean, Devanagari.
    let parts = [
        "\u{301}", "\u{301}\u{10efd}", "\u{200b}", "\u{200d}", "\u{2060}", "\u{ad}", "\u{fe0f}", "\u{e0061}", "\u{2066}\u{2069}",
        "\u{202b}\u{202c}",
    ];
    for part in parts.into_iter().chain(["\u{200d}\u{1f469}", "\u{1100}", "\u{94d}\u{915}"]) {
        assert_eq!(width(part, 2_000), width(part, 200), "{part:?}");
    }
    // Usual text has all of its glyphs, whatever its length.
    for text in ["漢字".repeat(100), "e\u{301}".repeat(100), "שׁ".repeat(100), "🇩🇪👩🏽\u{200d}🚀".repeat(50), "क\u{94d}ष".repeat(50)]
    {
        assert!(super::crowded(&text).is_empty(), "{text}");
    }
}
