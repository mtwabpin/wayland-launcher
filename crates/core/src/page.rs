//! Pages: what a plugin shows in place of the log. Made of cards, so that plugins never draw.
use crate::{Line, Tone};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub id: u64,
    /// Who gets the events. Set by the engine.
    pub provider: String,
    /// "Lua plugin: weather", "Permissions". Set by the launcher and never by a plugin, so that no plugin can pass itself off as the launcher.
    pub by: String,
    pub title: String,
    pub tabs: Vec<String>,
    pub tab: usize,
    /// 1 or 2.
    pub columns: u8,
    pub cards: Vec<Card>,
    pub buttons: Vec<Button>,
    /// The one of the buttons that leads back to where the user came from, such as "Cancel" below a form. Escape presses it. A second Escape right
    /// after it always leads to the prompt, so that no plugin can hold the user on its pages.
    pub back: Option<String>,
    /// ("space", "Pause"): shown as hints, and sent to the plugin.
    pub keys: Vec<(String, String)>,
    /// `Activation::press` of the command, the result or the event that this page answers. Only the answer to the last thing the user did
    /// gets the keyboard by itself. 0 for a page that nobody asked for just now. Set by the launcher and never by a plugin.
    pub press: u64,
    /// Every key goes to the page as `PageEvent::Key`, also letters and arrows: for games and other screens made of characters. Only Escape, and
    /// what opens the launcher, still belong to the launcher.
    pub all_keys: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub column: u8,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[rustfmt::skip]
pub enum Body {
    Text(Vec<Line>),
    Stat { value: String, label: String, tone: Tone },
    Progress { value: f32, label: String },
    #[serde(skip)]
    Image(Picture),
    /// Pictures side by side, to choose one. Moving on it sends `Select`, and Enter sends `Row` with the id of the tile.
    #[serde(skip)]
    Gallery { tiles: Vec<Tile>, selected: Option<usize> },
    Code { text: String, language: String },
    List { rows: Vec<Row>, search: bool, empty: String },
    Table { head: Vec<String>, rows: Vec<Vec<String>>, sort: bool },
    Chart { kind: ChartKind, series: Vec<Series>, labels: Vec<String>, unit: String, selected: Option<usize> },
    Form { fields: Vec<Field>, submit: String },
    /// Characters in a fixed grid: games, clocks, big text.
    Grid(Vec<Line>),
    Shader { source: String, params: BTreeMap<String, f32> },
    /// Buttons that belong to what stands above them, in a row. They send `PageEvent::Button`, like those at the end of the page.
    Buttons(Vec<Button>),
}

/// A picture file as it was read, so that nobody can swap it afterwards. The window checks what is in it.
#[derive(Clone, PartialEq)]
pub struct Picture(pub Arc<[u8]>);

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Picture({} bytes)", self.0.len())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tile {
    pub id: String,
    pub title: String,
    /// None: not there yet.
    pub picture: Option<Picture>,
    /// "In use"
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChartKind {
    Line,
    Bars,
    Dots,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub values: Vec<Option<f32>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// At the right side.
    pub note: String,
    /// Something to tick off, such as a todo: ticked, it is done and struck through.
    pub check: Option<bool>,
    /// A switch, for something that is on or off. It sends the same `Check` as a tick.
    pub on: Option<bool>,
    pub buttons: Vec<Button>,
    /// Large and in the font for code, at the right side: a 2FA code. The search of the list doesn't look at it.
    pub value: String,
    /// From 0 to 1, a thin bar at the lower edge: the time that is left.
    pub left: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub id: String,
    pub label: String,
    /// Accent for the main button, Error for one that destroys something.
    #[serde(default)]
    pub tone: Tone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub warn: String,
    pub input: Input,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[rustfmt::skip]
pub enum Input {
    Text { value: String, hint: String, lines: u8 },
    Choice { value: String, options: Vec<String> },
    Switch(bool),
    /// 2026-12-24
    Date(String),
    Slider { value: f32, min: f32, max: f32, step: f32 },
    Folder(String),
    File(String),
    /// For a password or a key. What is typed is shown as dots. It comes only with `Submit`, never with `Change`, and it is gone from the window
    /// then. `set`: there is one already, which is never sent to the window.
    Secret { set: bool },
}

/// What the user does on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[rustfmt::skip]
pub enum PageEvent {
    Tab(usize),
    Button(String),
    /// `Page::back`, pressed with Escape or the arrow at the top. The window sends it, so that it never counts as a yes of the user: nobody reads a
    /// label before Escape.
    Back(String),
    /// `button` is None for Enter on the row.
    Row { card: String, row: String, button: Option<String> },
    Check { card: String, row: String, on: bool },
    /// A bar or point of a chart.
    Select { card: String, index: usize },
    Change { card: String, field: String, value: Value },
    Submit { card: String, values: BTreeMap<String, Value> },
    Key(String),
    Closed,
}
