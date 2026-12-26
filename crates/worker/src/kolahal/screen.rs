//! `tty.screen`: a grid of characters that the plugin draws on, frame by frame. Here it is a page with one card.
use super::marks::{Line, Piece};
use super::values::{number, some, text};
use serde_json::Value;

/// This fills the panel. The preludes have the same numbers.
pub const COLS: usize = 80;
pub const ROWS: usize = 25;
pub const CARD: &str = "screen";
/// As in Kolahal: what one call may draw, in whole screens.
const SCREENS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    c: char,
    tone: &'static str,
    bold: bool,
}
const BLANK: Cell = Cell { c: ' ', tone: "", bold: false };

pub struct Screen {
    pub title: String,
    pub fps: f64,
    pub start: f64,
    pub last: f64,
    pub open: bool,
    cells: Vec<Cell>,
    drawn: usize,
}

/// A color, or a table with one. A background is a color in Kolahal; without one here, an inverted cell keeps its text.
fn style(v: &Value) -> Result<(&'static str, bool), String> {
    let color = if v.is_object() { &v["color"] } else { v };
    let tone = some(color).map_or(Ok(""), |c| super::marks::tone("style", &text(c)))?;
    Ok((if v["faint"] == true { "dim" } else { tone }, v["bold"] == true))
}

impl Screen {
    pub fn new(spec: &Value, name: &str, now: f64) -> Screen {
        let title = super::marks::plain(&text(&spec["title"]));
        Screen {
            title: if title.is_empty() { name.into() } else { title },
            fps: number(&spec["fps"]).unwrap_or(10.0).clamp(0.0, 30.0),
            start: now,
            last: now,
            open: false,
            cells: vec![BLANK; COLS * ROWS],
            drawn: 0,
        }
    }
    /// Before each function of the plugin.
    pub fn rest(&mut self) {
        self.drawn = 0;
    }

    fn put(&mut self, col: i64, row: i64, cell: Cell) {
        if (0..COLS as i64).contains(&col) && (0..ROWS as i64).contains(&row) {
            self.cells[row as usize * COLS + col as usize] = cell;
        }
    }

    pub fn draw(&mut self, op: &str, args: &[Value]) -> Result<(), String> {
        let get = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let at = |i: usize| {
            number(get(i))
                .map(|n| n.floor().clamp(-10_000.0, 10_000.0) as i64)
                .ok_or_else(|| format!("g.{op}: argument {} must be a number", i + 1))
        };
        let mut spent = |n: usize| {
            self.drawn += n;
            if self.drawn > SCREENS * COLS * ROWS { Err(format!("g.{op}: more than {SCREENS} whole screens in one call")) } else { Ok(()) }
        };
        match op {
            "clear" => {
                spent(COLS * ROWS)?;
                self.cells.fill(BLANK);
            }
            "put" => {
                let (left, top, said) = (at(0)?, at(1)?, text(get(2)));
                let (tone, bold) = style(get(3))?;
                spent(said.len())?;
                let (mut col, mut row) = (left, top);
                for c in super::marks::plain(&said).chars() {
                    if c == '\n' {
                        (col, row) = (left, row + 1);
                    } else if !c.is_control() {
                        self.put(col, row, Cell { c, tone, bold });
                        col += 1;
                    }
                }
            }
            "fill" => {
                let (col, row, wide, high) = (at(0)?.max(0), at(1)?.max(0), at(2)?, at(3)?);
                let c = text(get(4)).chars().next().filter(|c| !c.is_control()).unwrap_or(' ');
                let (tone, bold) = style(get(5))?;
                let (right, bottom) = ((at(0)? + wide).min(COLS as i64), (at(1)? + high).min(ROWS as i64));
                spent(((right - col).max(0) * (bottom - row).max(0)) as usize)?;
                for y in row..bottom {
                    (col..right).for_each(|x| self.put(x, y, Cell { c, tone, bold }));
                }
            }
            "box" => {
                let (col, row, wide, high) = (at(0)?, at(1)?, at(2)?.min(10_000), at(3)?.min(10_000));
                if wide < 2 || high < 2 {
                    return Err("g.box: a box needs a width and a height of 2 or more".into());
                }
                let (tone, bold) = style(get(4))?;
                spent(((wide.min(COLS as i64) + high.min(ROWS as i64)) * 2) as usize)?;
                let (right, bottom) = (col + wide - 1, row + high - 1);
                for x in (col + 1).max(0)..right.min(COLS as i64) {
                    [row, bottom].into_iter().for_each(|y| self.put(x, y, Cell { c: '─', tone, bold }));
                }
                for y in (row + 1).max(0)..bottom.min(ROWS as i64) {
                    [col, right].into_iter().for_each(|x| self.put(x, y, Cell { c: '│', tone, bold }));
                }
                for (x, y, c) in [(col, row, '┌'), (right, row, '┐'), (col, bottom, '└'), (right, bottom, '┘')] {
                    self.put(x, y, Cell { c, tone, bold });
                }
            }
            "bar" => {
                let (col, row, wide) = (at(0)?, at(1)?, at(2)?.clamp(0, COLS as i64));
                let value = number(get(3)).unwrap_or(0.0).clamp(0.0, 1.0);
                let (tone, bold) = style(get(4))?;
                spent(wide as usize)?;
                let eighths = (value * wide as f64 * 8.0).round() as i64;
                for i in 0..wide {
                    let c = match eighths - i * 8 {
                        ..=0 => ' ',
                        n @ 1..8 => char::from_u32(0x2590 - n as u32).unwrap_or('█'),
                        _ => '█',
                    };
                    self.put(col + i, row, Cell { c, tone, bold });
                }
            }
            _ => return Err(format!("there is no g.{op}")),
        }
        Ok(())
    }

    pub fn lines(&self) -> Vec<Line> {
        let row = |cells: &[Cell]| {
            let mut all: Vec<Piece> = vec![];
            for c in cells {
                match all.last_mut() {
                    // A space looks the same in every color.
                    Some(p) if (p.tone == c.tone && p.bold == c.bold) || c.c == ' ' => p.text.push(c.c),
                    _ => all.push(Piece::new(c.c, c.tone, c.bold)),
                }
            }
            Line::Text(all)
        };
        self.cells.chunks(COLS).map(row).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text_of(s: &Screen, row: usize) -> String {
        s.cells[row * COLS..(row + 1) * COLS].iter().map(|c| c.c).collect::<String>().trim_end().into()
    }

    #[test]
    fn drawing_stays_on_the_grid() {
        let mut s = Screen::new(&json!({ "fps": 99 }), "Rain", 0.0);
        assert_eq!((s.title.as_str(), s.fps), ("Rain", 30.0));
        s.draw("put", &[json!(-1), json!(0), json!("hello\nyou"), json!("warn")]).unwrap();
        s.draw("box", &[json!(0), json!(2), json!(4), json!(3)]).unwrap();
        s.draw("bar", &[json!(0), json!(6), json!(4), json!(0.4)]).unwrap();
        s.draw("fill", &[json!(78), json!(7), json!(9), json!(99), json!("#"), json!({ "color": "good", "bold": true })]).unwrap();
        assert_eq!([0, 1, 2, 3, 4].map(|r| text_of(&s, r)), ["ello", "ou", "┌──┐", "│  │", "└──┘"]);
        assert_eq!((text_of(&s, 6).as_str(), text_of(&s, 7).trim_start()), ("█▋", "##"));
        assert_eq!(s.lines()[0], Line::Text(vec![Piece::new("ello".to_string() + &" ".repeat(76), "warn", false)]));
        for bad in [("put", json!(["x", 0, "a"])), ("put", json!([0, 0, "a", "pink"])), ("box", json!([0, 0, 1, 1])), ("spin", json!([]))] {
            assert!(s.draw(bad.0, bad.1.as_array().unwrap()).is_err(), "{bad:?}");
        }
        for huge in [json!([1e300, -1e300, 1e300, 1e300]), json!([-9999, -9999, 1e9, 1e9, 1])] {
            for op in ["fill", "box", "bar"] {
                let _ = s.draw(op, huge.as_array().unwrap());
            }
        }
        // No more than some whole screens in one call.
        s.rest();
        assert!((0..9).any(|_| s.draw("clear", &[]).is_err()));
    }
}
