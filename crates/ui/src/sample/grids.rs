//! Grids with every kind of character, to look at: lines and blocks, wide letters, what the font of the launcher doesn't have, and lines in
//! which characters belong together.
use launcher_core::{Line, Span, Tone};

pub fn signs() -> Vec<Line> {
    let span = |text: &str, tone, bold| Span { text: text.into(), tone, bold };
    let row = |from: u32, n: u32| (from..from + n).filter_map(char::from_u32).collect::<String>();
    let mut lines: Vec<Line> = (0..5).map(|i| Line::toned(&row(0x2500 + i * 32, 32), Tone::Accent)).collect();
    // Two of each, side by side and one below the other: they have to touch and not to lie over each other.
    let pairs = "█▓▒░▀▄▌▐▚▞▙▟│─╳╬┼╋";
    for _ in 0..2 {
        lines.push(Line::toned(&pairs.chars().flat_map(|c| [c, c, ' ']).collect::<String>(), Tone::Good));
    }
    let frames = [
        "┌──┬──┐┏━━┳━━┓╔══╦══╗╭──┬──╮╓──╥──╖╒══╤══╕",
        "│ab│日│┃ab┃日┃║ab║日║│ab│日│║ab║日║│ab│日│",
        "├──┼──┤┣━━╋━━┫╠══╬══╣├──┼──┤╟──╫──╢╞══╪══╡",
        "│██│▀▄│┃██┃▀▄┃║██║▀▄║│██│▀▄│║██║▀▄║│██│▀▄│",
        "└──┴──┘┗━━┻━━┛╚══╩══╝╰──┴──╯╙──╨──╜╘══╧══╛",
    ];
    lines.extend(frames.map(Line::plain));
    lines.push(Line(vec![
        span("Hamburg ", Tone::Normal, false),
        span("Hamburg ", Tone::Accent, true),
        span("äößéñ ΩλЖя €→∞≠✓★●◆", Tone::Good, false),
    ]));
    lines.push(Line(vec![
        span("日本語 한국어 中文 ", Tone::Normal, false),
        span("ｱｲｳｴｵﾊﾛｰ⣿⡇", Tone::Good, false),
        span(" 🎈🚀🍕|", Tone::Normal, false),
    ]));
    lines.push(Line::plain("e\u{301}a\u{308} 🇫🇷 👩\u{200d}🚀 ❤\u{fe0f} █▌|"));
    lines.push(Line::toned("سلام नमस्ते ┃", Tone::Dim));
    lines.push(Line(vec![span("g", Tone::Error, false), span("jpqy", Tone::Warn, false), span(" => != ff fi --", Tone::Normal, true)]));
    lines
}

/// Two thousand Chinese characters, each one only once.
pub fn different() -> Vec<Line> {
    let row = |from: u32| (from..from + 50).filter_map(char::from_u32).collect::<String>();
    (0..40).map(|i| Line::plain(&row(0x4e00 + i * 50))).collect()
}

/// A line that is read from the right, between two of blocks that show where the grid begins and ends.
pub fn from_the_right() -> Vec<Line> {
    let edge = || Line::toned(&"█".repeat(24), Tone::Good);
    vec![edge(), Line::plain("السلام عليكم ورحمة الله"), edge()]
}

/// Nothing but full blocks: one even rectangle, if they fill their cells.
pub fn blocks() -> Vec<Line> {
    vec![Line::toned(&"█".repeat(20), Tone::Good); 10]
}
