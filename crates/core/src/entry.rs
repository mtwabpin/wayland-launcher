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
    Plugin { id: String, why: String },
    Timer,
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
    Image(std::path::PathBuf),
}

/// Text never holds control characters: `Line::plain` and `Line::ansi` take them out.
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

/// No control characters except tab, which becomes spaces. Also drops the marks that reverse the direction of text.
pub fn clean(text: &str) -> String {
    let bidi = |c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.replace('\t', "    ").chars().filter(|c| !c.is_control() && !bidi(*c)).collect()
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
