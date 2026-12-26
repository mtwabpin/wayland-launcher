//! Lines and blocks made of characters, U+2500 to U+259F. A font draws them for its own height of a line, so they stick out of a cell or
//! leave gaps between two. Here they are made of rectangles of whole pixels that fill the cell, and end at its edge.

/// Left, top, right and bottom, in pixels of the screen from the corner of the cell.
pub type Rect = [i32; 4];

#[derive(Debug, PartialEq)]
pub enum Shape {
    Rects(Vec<Rect>),
    /// The whole cell, in a part of the color.
    Shade(f32),
    /// A round corner between two edges: whether it goes to the right one, and to the bottom one. Then where its lines are, and how thick.
    Corner {
        right: bool,
        down: bool,
        at: (i32, i32),
        thick: i32,
    },
    /// From corner to corner: upwards, and downwards.
    Slanted {
        up: bool,
        down: bool,
        thick: i32,
    },
}

/// For each character from U+2500 its lines to the left, the top, the right and the bottom: 1 is a thin one, 2 a thick one, 3 a double one.
/// Those that are made in another way have a 0 here.
#[rustfmt::skip]
const LINES: [u16; 128] = [
    0x1010, 0x2020, 0x0101, 0x0202, 0,      0,      0,      0,      // ─━│┃┄┅┆┇
    0,      0,      0,      0,      0x0011, 0x0021, 0x0012, 0x0022, // ┈┉┊┋┌┍┎┏
    0x1001, 0x2001, 0x1002, 0x2002, 0x0110, 0x0120, 0x0210, 0x0220, // ┐┑┒┓└┕┖┗
    0x1100, 0x2100, 0x1200, 0x2200, 0x0111, 0x0121, 0x0211, 0x0112, // ┘┙┚┛├┝┞┟
    0x0212, 0x0221, 0x0122, 0x0222, 0x1101, 0x2101, 0x1201, 0x1102, // ┠┡┢┣┤┥┦┧
    0x1202, 0x2201, 0x2102, 0x2202, 0x1011, 0x2011, 0x1021, 0x2021, // ┨┩┪┫┬┭┮┯
    0x1012, 0x2012, 0x1022, 0x2022, 0x1110, 0x2110, 0x1120, 0x2120, // ┰┱┲┳┴┵┶┷
    0x1210, 0x2210, 0x1220, 0x2220, 0x1111, 0x2111, 0x1121, 0x2121, // ┸┹┺┻┼┽┾┿
    0x1211, 0x1112, 0x1212, 0x2211, 0x1221, 0x2112, 0x1122, 0x2221, // ╀╁╂╃╄╅╆╇
    0x2122, 0x2212, 0x1222, 0x2222, 0,      0,      0,      0,      // ╈╉╊╋╌╍╎╏
    0x3030, 0x0303, 0x0031, 0x0013, 0x0033, 0x3001, 0x1003, 0x3003, // ═║╒╓╔╕╖╗
    0x0130, 0x0310, 0x0330, 0x3100, 0x1300, 0x3300, 0x0131, 0x0313, // ╘╙╚╛╜╝╞╟
    0x0333, 0x3101, 0x1303, 0x3303, 0x3031, 0x1013, 0x3033, 0x3130, // ╠╡╢╣╤╥╦╧
    0x1310, 0x3330, 0x3131, 0x1313, 0x3333, 0,      0,      0,      // ╨╩╪╫╬╭╮╯
    0,      0,      0,      0,      0x1000, 0x0100, 0x0010, 0x0001, // ╰╱╲╳╴╵╶╷
    0x2000, 0x0200, 0x0020, 0x0002, 0x1020, 0x0102, 0x2010, 0x0201, // ╸╹╺╻╼╽╾╿
];

pub fn is_box(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259f}')
}

/// How the character is made in a cell so wide and high, with thin lines so thick. None for all others.
pub fn shape(c: char, (w, h): (i32, i32), thin: i32) -> Option<Shape> {
    let thin = thin.clamp(1, (w.min(h) / 3).max(1));
    let thick = (thin * 2).min(w.min(h)).max(1);
    let part = |of: i32, n: i32| (of * n + 4) / 8; // So many eighths.
    let one = |rect: Rect| Shape::Rects(vec![rect]);
    let shape = match c {
        '\u{2504}' | '\u{2505}' | '\u{2508}' | '\u{2509}' | '\u{254c}' | '\u{254d}' => {
            Shape::Rects(dashes(c, w, h, if c as u32 & 1 == 0 { thin } else { thick }).map(|(from, to, a, b)| [from, a, to, b]).collect())
        }
        '\u{2506}' | '\u{2507}' | '\u{250a}' | '\u{250b}' | '\u{254e}' | '\u{254f}' => {
            Shape::Rects(dashes(c, h, w, if c as u32 & 1 == 0 { thin } else { thick }).map(|(from, to, a, b)| [a, from, b, to]).collect())
        }
        '\u{256d}'..='\u{2570}' => {
            let (right, down) = (matches!(c, '╭' | '╰'), matches!(c, '╭' | '╮'));
            Shape::Corner { right, down, at: ((w - thin) / 2, (h - thin) / 2), thick: thin }
        }
        '\u{2571}'..='\u{2573}' => Shape::Slanted { up: c != '╲', down: c != '╱', thick: thin },
        '\u{2500}'..='\u{257f}' => {
            let all = LINES[c as usize - 0x2500];
            Shape::Rects(lines([12, 8, 4, 0].map(|by| (all >> by & 0xf) as u8), w, h, thin, thick))
        }
        '▀' => one([0, 0, w, part(h, 4)]),
        '\u{2581}'..='\u{2588}' => one([0, part(h, 0x2588 - c as i32).min(h - 1), w, h]),
        '\u{2589}'..='\u{258f}' => one([0, 0, part(w, 0x2590 - c as i32).max(1), h]),
        '▐' => one([part(w, 4), 0, w, h]),
        '░' => Shape::Shade(0.25),
        '▒' => Shape::Shade(0.5),
        '▓' => Shape::Shade(0.75),
        '▔' => one([0, 0, w, part(h, 1).max(1)]),
        '▕' => one([w - part(w, 1).max(1), 0, w, h]),
        '\u{2596}'..='\u{259f}' => {
            // Top left, top right, bottom left, bottom right.
            let four = [0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111][c as usize - 0x2596];
            let (x, y) = (part(w, 4), part(h, 4));
            let all = [(8, [0, 0, x, y]), (4, [x, 0, w, y]), (2, [0, y, x, h]), (1, [x, y, w, h])];
            Shape::Rects(all.into_iter().filter(|(bit, _)| four & bit != 0).map(|(_, rect)| rect).collect())
        }
        _ => return None,
    };
    Some(shape)
}

/// The pieces of a dashed line, along it and across it. Half a gap at both ends, so that it goes on evenly in the next cell.
fn dashes(c: char, long: i32, wide: i32, thick: i32) -> impl Iterator<Item = (i32, i32, i32, i32)> {
    let n = match c {
        '\u{2504}'..='\u{2507}' => 3,
        '\u{2508}'..='\u{250b}' => 4,
        _ => 2,
    };
    let gap = (long / (n * 4)).max(1);
    let across = (wide - thick) / 2;
    (0..n).map(move |i| {
        let from = long * i / n + gap / 2;
        (from, (long * (i + 1) / n - (gap - gap / 2)).max(from + 1), across, across + thick)
    })
}

/// Lines from the edges to the middle, to the left, the top, the right and the bottom, joined as they should be.
fn lines(arms: [u8; 4], w: i32, h: i32, thin: i32, thick: i32) -> Vec<Rect> {
    let gap = thin.max(w / 8);
    let double = 2 * thin + gap;
    let width = |arm: u8| [0, thin, thick, double][arm as usize];
    let mut out = vec![];
    for (i, arm) in arms.into_iter().enumerate().filter(|(_, arm)| *arm > 0) {
        let level = i % 2 == 0;
        let (long, wide) = if level { (w, h) } else { (h, w) };
        // What crosses it: on the side with the smaller numbers, and on the other.
        let (before, after) = if level { (arms[1], arms[3]) } else { (arms[0], arms[2]) };
        let crossing = before.max(after);
        // Where a line of this width begins in the middle, seen along this one.
        let middle = |of: i32| (long - of) / 2;
        // From its end in the middle to the edge. The far side of what crosses it, or the near one, where there is a second line.
        let along = |near: bool, crossed: i32| {
            let (a, b) =
                if near { (middle(double) + thin + gap, middle(double) + thin) } else { (middle(crossed), middle(crossed) + crossed) };
            if i < 2 { (0, b) } else { (a, long) }
        };
        let mut add = |(from, to): (i32, i32), across: i32, wide: i32| {
            out.push(if level { [from, across, to, across + wide] } else { [across, from, across + wide, to] });
        };
        let across = (wide - width(arm)) / 2;
        if arm == 3 {
            let one = |side: u8| match crossing {
                3 => along(side == 3, double),
                0 => along(false, double),
                _ => along(false, width(crossing)),
            };
            add(one(before), across, thin);
            add(one(after), across + thin + gap, thin);
        } else {
            // One that comes from one side only ends at the first line of a double one.
            let ends = before == 3 && after == 3 && arms[(i + 2) % 4] == 0;
            let crossed = if crossing > 0 { width(crossing) } else { width(arm) };
            add(along(ends, crossed), across, width(arm));
        }
    }
    let cut = |[a, b, c, d]: Rect| [a.clamp(0, w), b.clamp(0, h), c.clamp(0, w), d.clamp(0, h)];
    out.into_iter().map(cut).filter(|r| r[0] < r[2] && r[1] < r[3]).collect()
}

#[cfg(test)]
mod tests {
    use super::{Shape, shape};

    const SIZES: [(i32, i32); 4] = [(9, 18), (10, 21), (3, 6), (31, 62)];

    /// The cell as text, one character for each pixel.
    fn drawn(c: char, (w, h): (i32, i32), thin: i32) -> Vec<String> {
        let Some(Shape::Rects(rects)) = shape(c, (w, h), thin) else { panic!("{c} isn't made of rectangles") };
        let at = |x: i32, y: i32| rects.iter().any(|r| (r[0]..r[2]).contains(&x) && (r[1]..r[3]).contains(&y));
        (0..h).map(|y| (0..w).map(|x| if at(x, y) { '#' } else { '.' }).collect()).collect()
    }

    #[test]
    fn nothing_leaves_its_cell_and_nothing_is_empty() {
        for c in '\u{2500}'..='\u{259f}' {
            for size in SIZES {
                for thin in [0, 1, 2, 9] {
                    match shape(c, size, thin) {
                        Some(Shape::Rects(rects)) => {
                            assert!(!rects.is_empty(), "{c} {size:?}");
                            for [a, b, x, y] in rects {
                                assert!(
                                    0 <= a && a < x && x <= size.0 && 0 <= b && b < y && y <= size.1,
                                    "{c} {size:?} {:?}",
                                    [a, b, x, y]
                                );
                            }
                        }
                        Some(_) => {}
                        None => panic!("{c}"),
                    }
                }
            }
        }
        assert_eq!((shape('a', (9, 18), 1), shape('■', (9, 18), 1)), (None, None));
    }

    #[test]
    fn a_line_reaches_the_edges_that_it_goes_to() {
        for c in ('\u{2500}'..='\u{257f}').filter(|c| !('\u{256d}'..='\u{2573}').contains(c)) {
            let arms = super::LINES[c as usize - 0x2500];
            if arms == 0 {
                continue; // Dashes, which end before it.
            }
            let all = drawn(c, (10, 20), 1);
            let left = all.iter().any(|l| l.starts_with('#'));
            let right = all.iter().any(|l| l.ends_with('#'));
            let edges = [left, all[0].contains('#'), right, all[19].contains('#')];
            assert_eq!(edges, [12, 8, 4, 0].map(|by| arms >> by & 0xf > 0), "{c}");
        }
    }

    #[test]
    fn blocks_fill_their_part() {
        let count = |c, size: (i32, i32)| drawn(c, size, 1).concat().matches('#').count() as i32;
        for (w, h) in [(9, 18), (10, 21)] {
            assert_eq!(count('█', (w, h)), w * h);
            assert_eq!(count('▀', (w, h)) + count('▄', (w, h)), w * h, "the two halves make a whole one");
            assert_eq!(count('▌', (w, h)) + count('▐', (w, h)), w * h);
            assert_eq!(count('▚', (w, h)) + count('▞', (w, h)), w * h);
            assert_eq!(count('▙', (w, h)) + count('▝', (w, h)), w * h);
            assert_eq!(count('▛', (w, h)) + count('▗', (w, h)), w * h);
            assert_eq!(count('▜', (w, h)) + count('▖', (w, h)), w * h);
            assert_eq!(count('▟', (w, h)) + count('▘', (w, h)), w * h);
        }
        assert_eq!(drawn('▖', (4, 4), 1), ["....", "....", "##..", "##.."]);
        assert_eq!(drawn('▝', (4, 4), 1), ["..##", "..##", "....", "...."]);
        assert_eq!((drawn('▁', (2, 8), 1)[7].as_str(), drawn('▏', (8, 1), 1)[0].as_str()), ("##", "#......."));
    }

    #[test]
    fn corners_and_crossings() {
        let is = |c, want: [&str; 7]| assert_eq!(drawn(c, (7, 7), 1), want, "{c}");
        is('┌', [".......", ".......", ".......", "...####", "...#...", "...#...", "...#..."]);
        is('┤', ["...#...", "...#...", "...#...", "####...", "...#...", "...#...", "...#..."]);
        is('╔', [".......", ".......", "..#####", "..#....", "..#.###", "..#.#..", "..#.#.."]);
        is('╬', ["..#.#..", "..#.#..", "###.###", ".......", "###.###", "..#.#..", "..#.#.."]);
        is('╠', ["..#.#..", "..#.#..", "..#.###", "..#....", "..#.###", "..#.#..", "..#.#.."]);
        is('╪', ["...#...", "...#...", "#######", "...#...", "#######", "...#...", "...#..."]);
        is('╤', [".......", ".......", "#######", ".......", "#######", "...#...", "...#..."]);
        is('╟', ["..#.#..", "..#.#..", "..#.#..", "..#.###", "..#.#..", "..#.#..", "..#.#.."]);
        is('╒', [".......", ".......", "...####", "...#...", "...####", "...#...", "...#..."]);
        is('╜', ["..#.#..", "..#.#..", "..#.#..", "#####..", ".......", ".......", "......."]);
        is('╴', [".......", ".......", ".......", "####...", ".......", ".......", "......."]);
    }
}
