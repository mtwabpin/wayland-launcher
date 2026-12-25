//! The log: one entry per command, made of blocks.
use serde::{Deserialize, Serialize};

pub type EntryId = i64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: EntryId,
    /// Milliseconds since 1970.
    pub at: i64,
    /// The line that was run.
    pub input: String,
    pub source: Source,
    pub state: State,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    User,
    /// The plugin's id and why it ran: "every 30 min".
    Plugin {
        id: String,
        why: String,
    },
    Timer,
    /// A notification of an app: its id, and its name as the user knows it.
    App {
        id: String,
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    Done,
    Failed(String),
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[rustfmt::skip]
pub enum Block {
    /// Running text, wrapped.
    Text(Vec<Line>),
    /// Program output: monospace, wrapped, spaces kept.
    Output(Vec<Line>),
    /// A result in large type.
    Big(String),
    Progress { value: f32, label: String },
    Table { head: Vec<String>, rows: Vec<Vec<String>> },
    List(Vec<crate::Item>),
    Image(#[serde(serialize_with = "crate::item::lossy")] std::path::PathBuf),
}

/// Text never holds control characters: `Line::plain` and `Line::toned` take them out. Whoever makes spans without them has to call
/// `clean`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line(pub Vec<Span>);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub text: String,
    #[serde(default)]
    pub tone: Tone,
    #[serde(default)]
    pub bold: bool,
}

/// A colour by its role in the theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Normal,
    Dim,
    Accent,
    Good,
    Warn,
    Error,
    Info,
}

/// Text as it is shown. Tabs become spaces, and what can't be seen goes, so that two names that look the same are the same: control
/// characters, marks for the direction of text, characters without width. Those that emoji and some scripts need stay where they are needed.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        let before = out.chars().next_back().unwrap_or(' ');
        let keep = match c {
            '\t' => {
                out.push_str("    ");
                false
            }
            // Joiners change how letters of Persian or Hindi connect, and make one emoji of several.
            '\u{200c}' | '\u{200d}' => {
                let after = rest.peek().copied().unwrap_or(' ');
                (joining(before) && joining(after)) || (c == '\u{200d}' && emoji(before) && emoji(after))
            }
            // The coloured or plain form of an emoji, and the number keys.
            '\u{fe0e}' | '\u{fe0f}' => (emoji(before) && !matches!(before, '\u{fe0e}' | '\u{fe0f}')) || rest.peek() == Some(&'\u{20e3}'),
            // The flags of England, Scotland and Wales are a black flag with invisible letters.
            '\u{e0020}'..='\u{e007f}' => matches!(before, '\u{1f3f4}' | '\u{e0020}'..='\u{e007e}'),
            c => !c.is_control() && !invisible(c),
        };
        if keep {
            out.push(c);
        }
    }
    out
}

/// Unicode's Default_Ignorable_Code_Point, as far as `clean` doesn't look at them one by one, with the line and paragraph separators.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}
/// Letters and vowel signs from Arabic to Tibetan, Burmese and Khmer, and the older forms of Arabic letters.
fn joining(c: char) -> bool {
    matches!(c, '\u{620}'..='\u{fff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{18af}' | '\u{a840}'..='\u{abff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}
fn emoji(c: char) -> bool {
    matches!(c,
        '©' | '®' | '‼' | '⁉' | '™' | 'ℹ' | '\u{2190}'..='\u{21ff}' | '\u{2300}'..='\u{23ff}' | 'Ⓜ' | '\u{25a0}'..='\u{27bf}' | '\u{2934}' | '\u{2935}'
        | '\u{2b00}'..='\u{2bff}' | '〰' | '〽' | '㊗' | '㊙' | '\u{fe0e}' | '\u{fe0f}' | '\u{1f000}'..='\u{1faff}')
}

impl Line {
    pub fn plain(text: &str) -> Line {
        Line::toned(text, Tone::Normal)
    }
    pub fn toned(text: &str, tone: Tone) -> Line {
        Line(vec![Span { text: clean(text), tone, bold: false }])
    }
    pub fn text(&self) -> String {
        self.0.iter().map(|s| s.text.as_str()).collect()
    }
}

impl Entry {
    /// All its text, for copying and for piping into the next command.
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        for b in &self.blocks {
            match b {
                Block::Text(l) | Block::Output(l) => out.extend(l.iter().map(Line::text)),
                Block::Big(t) => out.push(t.clone()),
                Block::Progress { label, .. } => out.push(label.clone()),
                Block::Table { head, rows } => out.extend(std::iter::once(head).chain(rows).map(|r| r.join("\t"))),
                Block::List(items) => out.extend(items.iter().map(|i| i.title.clone())),
                Block::Image(p) => out.push(p.display().to_string()),
            }
        }
        out.join("\n")
    }
}
