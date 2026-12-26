use super::{Cow, Duration, Known, Letters, State, turn}; // Not everything: the toolkit has a `test` of its own.
use gpui_kit::{Font, FontId, FontRun, FontStyle, FontWeight, LineLayout, Pixels, PlatformTextSystem, font, px};

/// With a real text system and the fonts of this computer, whatever they are, and ours, which every computer has.
fn letters() -> (Letters, async_channel::Receiver<()>) {
    let (letters, news) = Letters::new(gpui_kit::platform::current_platform(true).text_system());
    let ours: [&'static [u8]; 3] = [
        include_bytes!("../../fonts/FiraSans-Regular.otf"),
        include_bytes!("../../fonts/FiraMono-Regular.otf"),
        include_bytes!("../../fonts/FiraMono-Medium.otf"),
    ];
    letters.add_fonts(ours.map(Cow::Borrowed).into()).unwrap();
    (letters, news)
}

fn read(letters: &Letters) {
    let mut state = letters.state();
    letters.read(&mut state);
    let soon = |state: &mut State| matches!(state.known, Known::Soon);
    let (state, late) = letters.shared.ready.wait_timeout_while(state, Duration::from_secs(60), soon).unwrap();
    assert!(!late.timed_out());
    drop(state);
}

fn run(letters: &Letters, family: &'static str, len: usize) -> FontRun {
    FontRun { len, font_id: letters.font_id(&font(family)).unwrap() }
}

/// What is painted, and for which place in the text.
fn painted(line: &LineLayout) -> Vec<(FontId, u32, usize)> {
    line.runs.iter().flat_map(|run| run.glyphs.iter().map(|g| (run.font_id, g.id.0, g.index))).collect()
}

/// And where.
fn places(line: &LineLayout) -> impl Iterator<Item = Pixels> {
    line.runs.iter().flat_map(|run| run.glyphs.iter().map(|g| g.position.x))
}

const TEXTS: [&str; 16] = [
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
    let third = text.floor_char_boundary(text.len() / 3);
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
