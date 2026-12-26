//! Made-up pages for `pages.sh`.
use launcher_core::page::{Body, Button, Card, ChartKind, Field, Input, Page, PageEvent, Picture, Row, Series, Tile};
use launcher_core::{Line, Span, Tone};
use std::{path::Path, sync::Arc};

fn card(id: &str, title: &str, column: u8, body: Body) -> Card {
    Card { id: id.into(), title: title.into(), column, body }
}
fn button(id: &str, label: &str, tone: Tone) -> Button {
    Button { id: id.into(), label: label.into(), tone }
}
fn field(id: &str, label: &str, help: &str, warn: &str, input: Input) -> Field {
    Field { id: id.into(), label: label.into(), help: help.into(), warn: warn.into(), input }
}
fn row(id: &str, title: &str, subtitle: &str, note: &str) -> Row {
    Row { id: id.into(), title: title.into(), subtitle: subtitle.into(), note: note.into(), ..Row::default() }
}
fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|w| w.to_string()).collect()
}
fn text(value: &str, hint: &str, lines: u8) -> Input {
    Input::Text { value: value.into(), hint: hint.into(), lines }
}

pub fn id(name: &str) -> u64 {
    name.bytes().map(u64::from).sum()
}

pub fn page(name: &str, folder: &Path) -> Option<Page> {
    let picture = |file: &str| Picture(std::fs::read(folder.join(file)).unwrap_or_default().into());
    let page = |title: &str, columns: u8, cards: Vec<Card>| Page {
        id: id(name),
        by: "Lua plugin: sample".into(),
        title: title.into(),
        columns,
        cards,
        ..Page::default()
    };
    Some(match name {
        "permissions" => {
            let about = Line(vec![Span {
                text: "Weather wants to do things a plugin can't do by itself.".into(),
                tone: Tone::Normal,
                bold: false,
            }]);
            let fields = vec![
                field("net", "Internet", "Only api.weather.example", "", Input::Switch(true)),
                field(
                    "files",
                    "Files in this folder",
                    "It can read and change everything in it.",
                    "Your whole home folder is a lot. Choose a smaller one.",
                    Input::Folder("/home".into()),
                ),
            ];
            let form = Body::Form { fields, submit: "Allow".into() };
            Page {
                by: "Permissions".into(),
                buttons: vec![button("later", "Not now", Tone::Normal)],
                ..page("Weather", 1, vec![card("about", "", 0, Body::Text(vec![about])), card("permissions", "", 0, form)])
            }
        }
        "todo" => {
            let task = |id: &str, title: &str, note: &str, done| Row {
                check: Some(done),
                buttons: vec![button("remove", "Remove", Tone::Normal)],
                ..row(id, title, "", note)
            };
            let rows = vec![
                task("milk", "Buy milk", "today", false),
                task("call", "Call the dentist", "tomorrow", false),
                task("book", "Give the book back", "", true),
            ];
            let form = Body::Form { fields: vec![field("new", "", "", "", text("", "A new task", 1))], submit: "Add".into() };
            Page {
                tabs: words(&["Open", "Done", "All"]),
                buttons: vec![button("clear", "Remove what is done", Tone::Error)],
                keys: vec![("n".into(), "New".into())],
                ..page(
                    "Tasks",
                    2,
                    vec![
                        card("tasks", "This week", 0, Body::List { rows, search: true, empty: "Nothing to do.".into() }),
                        card("add", "Add one", 1, form),
                        card("count", "", 1, Body::Stat { value: "2 of 3".into(), label: "still to do".into(), tone: Tone::Accent }),
                        card("week", "", 1, Body::Progress { value: 0.33, label: "This week".into() }),
                    ],
                )
            }
        }
        // More of them than there is room for beside the title.
        "tabs" => {
            let one = |id: &str, about: &str, on, check| Row { on: Some(on), check, ..row(id, id, about, "") };
            let rows = vec![
                one("battery", "How full it is", true, None),
                one("bluetooth", "Paired devices", false, None),
                one("both", "It says that it is a tick as well", true, Some(false)),
            ];
            Page {
                tabs: words(&["Look", "Search", "Wallpaper", "Calendar", "Plugins", "Private", "More", "Commands", "Aliases"]),
                ..page(
                    "Nine tabs",
                    1,
                    vec![card("commands", "Which commands there are", 0, Body::List { rows, search: true, empty: "".into() })],
                )
            }
        }
        // One with a value that isn't a number, one that is over, and a long one.
        "codes" => {
            let code = |id: &str, title: &str, about: &str, value: &str, left| Row {
                value: value.into(),
                left: Some(left),
                buttons: vec![button("copy", "Copy", Tone::Normal)],
                ..row(id, title, about, "")
            };
            let long = "One with a name that is much longer than there is room for beside all the other things in its row";
            let rows = vec![
                code("mail", "Mail", "ada@example.org", "482 913", 0.7),
                code("forge", "Forge", "ada", "067 251", 0.7),
                code("bank", long, "ada", "3381 0027", 0.12),
                code("odd", "Odd", "", &"9".repeat(200), f32::NAN),
                code("over", "Over", "", "000 000", 0.),
                row("note", "One without a code", "It has no bar either", "note"),
            ];
            page("Codes", 1, vec![card("codes", "", 0, Body::List { rows, search: true, empty: "No codes yet.".into() })])
        }
        // The second one ends when the window hides, as those of some providers do.
        "form" | "once" => {
            let choice = |value: &str, options: &[&str]| Input::Choice { value: value.into(), options: words(options) };
            let long: Vec<String> = (1..=30).map(|i| format!("Time zone number {i}")).collect();
            let fields = vec![
                field("name", "Name", "Others see it.", "", text("Ada", "Your name", 1)),
                field("note", "Note", "", "This is stored without a password.", text("First line\nSecond line", "", 4)),
                field("size", "Size", "", "", choice("Medium", &["Small", "Medium", "Large"])),
                field("zone", "Time zone", "", "", Input::Choice { value: long[2].clone(), options: long }),
                field("day", "Day", "", "", Input::Date("2026-12-24".into())),
                field("volume", "Volume", "", "", Input::Slider { value: 0.4, min: 0., max: 1., step: 0.05 }),
                field("loud", "Louder than allowed", "Bad for your ears.", "", Input::Switch(false)),
                field("photo", "Photo", "", "", Input::File(String::new())),
            ];
            page("Every field", 1, vec![card("form", "", 0, Body::Form { fields, submit: "Save".into() })])
        }
        "secret" => {
            let fields = vec![
                field("name", "Name", "", "", text("Ada", "", 1)),
                field("key", "Key", "It goes into the keyring, and only there.", "", Input::Secret { set: false }),
                field("other", "Another one", "", "", Input::Secret { set: true }),
            ];
            page("Accounts", 1, vec![card("form", "", 0, Body::Form { fields, submit: "Save".into() })])
        }
        // A game that gets every key, 80 cells wide. "screen" is one that is the whole page.
        "screen" => {
            let mut screen = page("Rain", 1, vec![card("screen", "", 0, Body::Grid(rain(0)))]);
            (screen.all_keys, screen.keys) = (true, vec![("space".into(), "Pause".into())]);
            screen
        }
        "charts" => {
            let series = |name: &str, values: Vec<Option<f32>>| Series { name: name.into(), values };
            let wave = |by: f32, n: usize| (0..n).map(|i| Some(((i as f32 * by).sin() * 9. + 12.).round())).collect::<Vec<_>>();
            let chart = |kind, series, labels: &[&str], unit: &str, selected| Body::Chart {
                kind,
                series,
                labels: words(labels),
                unit: unit.into(),
                selected,
            };
            let mut gap = wave(0.4, 24);
            gap[9..12].fill(None);
            let table: Vec<Vec<String>> = (1..=200)
                .map(|i| words(&[&format!("Entry {i}"), &format!("{} KB", i * 37 % 991), if i % 3 == 0 { "yesterday" } else { "today" }]))
                .collect();
            page(
                "Charts and tables",
                2,
                vec![
                    card(
                        "rain",
                        "Rain",
                        0,
                        chart(
                            ChartKind::Bars,
                            vec![series("Rain", wave(0.5, 12))],
                            &["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12"],
                            "mm",
                            Some(3),
                        ),
                    ),
                    card(
                        "lines",
                        "Temperature",
                        0,
                        chart(
                            ChartKind::Line,
                            vec![series("Inside", gap), series("Outside", wave(0.2, 24))],
                            &["0:00", "6:00", "12:00", "18:00", "24:00"],
                            "°C",
                            None,
                        ),
                    ),
                    card("dots", "Dots", 0, chart(ChartKind::Dots, vec![series("Dots", wave(1.3, 30))], &[], "", None)),
                    card("files", "Files", 1, Body::Table { head: words(&["Name", "Size", "Changed"]), rows: table, sort: true }),
                    card(
                        "code",
                        "Code",
                        1,
                        Body::Code {
                            text: "fn main() {\n\tprintln!(\"a line that is much too long for this narrow column of the page\");\n\n}"
                                .into(),
                            language: "Rust".into(),
                        },
                    ),
                ],
            )
        }
        "pictures" => {
            let tile = |i: usize| Tile {
                id: format!("t{i}"),
                title: ["Aurora", "Rain on a window", "Dunes", "Sea"][i % 4].into(),
                picture: (i != 5).then(|| picture(if i % 2 == 0 { "wide.png" } else { "tall.png" })),
                note: ["", "", "In use", "", "", "Your own"].get(i).copied().unwrap_or_default().into(),
            };
            let mut all = page(
                "Pictures",
                1,
                vec![
                    card("walls", "", 0, Body::Gallery { tiles: (0..9).map(tile).collect(), selected: Some(2) }),
                    card("one", "A wide one", 0, Body::Image(picture("wide.png"))),
                    card("bad", "A broken one", 0, Body::Image(Picture(Arc::from(*b"not a picture")))),
                    card("big", "One that is too large", 0, Body::Image(picture("bomb.png"))),
                ],
            );
            all.buttons = vec![button("use", "Use as wallpaper", Tone::Accent), button("off", "Turn off", Tone::Normal)];
            all
        }
        "shaders" => {
            let shader = |source: &str, params: &[(&str, f32)]| Body::Shader {
                source: source.into(),
                params: params.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            };
            let own = "void mainImage(out vec4 color, in vec2 p) { vec2 uv = p / iResolution.xy; color = vec4(uv, 0.5 + 0.5 * sin(iTime), 1.0); }";
            page(
                "Shaders",
                2,
                vec![
                    card("own", "Its own", 0, shader(own, &[])),
                    card("name", "From the gallery", 1, shader("dunes", &[])),
                    card("file", "A file of yours", 0, shader("photo:/etc/passwd", &[])),
                    card("bad", "A mistake", 1, shader("void mainImage(out vec4 color, in vec2 p) { color = nonsense; }", &[])),
                ],
            )
        }
        "long" => {
            let code = Body::Code { text: "x = 1\n".repeat(50_000), language: "Lua".into() };
            let text = Body::Text(vec![Line::plain(&"words ".repeat(50_000))]);
            let lines = Body::Text((0..4900).map(|i| Line::plain(&format!("line {i}"))).collect());
            let keys = vec![("n".into(), "New".into())];
            Page {
                keys,
                ..page(&"long ".repeat(50_000), 1, vec![card("text", "", 0, text), card("code", "", 0, code), card("lines", "", 0, lines)])
            }
        }
        "waves" => {
            let values: Vec<_> = (0..2000).map(|i| Some((i as f32 * 0.01).sin())).collect();
            let series = |n: usize| Series { name: format!("Wave {n}"), values: values.clone() };
            let chart = || Body::Chart {
                kind: ChartKind::Line,
                series: (0..20).map(series).collect(),
                labels: vec![],
                unit: String::new(),
                selected: None,
            };
            let keys = vec![("n".into(), "New".into())];
            Page {
                keys,
                ..page("As many charts as a plugin can send", 2, (0..50).map(|i| card(&format!("c{i}"), "Waves", i % 2, chart())).collect())
            }
        }
        "signs" => page("Signs", 1, vec![card("signs", "", 0, Body::Grid(super::grids::signs()))]),
        "blocks" => page("Blocks", 1, vec![card("blocks", "", 0, Body::Grid(super::grids::blocks()))]),
        "game" => {
            let edge = |l: &str, r: &str| Line::toned(&format!("{l}{}{r}", "─".repeat(40)), Tone::Dim);
            let line = |y: usize| {
                let cells = (0..40)
                    .map(|x| {
                        if y == 6 && (12..19).contains(&x) {
                            '█'
                        } else if (x, y) == (28, 10) {
                            '●'
                        } else {
                            ' '
                        }
                    })
                    .collect::<String>();
                let span = |text: &str, tone| Span { text: text.into(), tone, bold: false };
                Line(vec![span("│", Tone::Dim), span(&cells, Tone::Accent), span("│", Tone::Dim)])
            };
            let lines = std::iter::once(edge("┌", "┐")).chain((0..16).map(line)).chain([edge("└", "┘")]).collect();
            Page {
                keys: vec![("space".into(), "Pause".into()), ("r".into(), "Restart".into())],
                ..page("Snake", 1, vec![card("board", "", 0, Body::Grid(lines))])
            }
        }
        _ => return None,
    })
}

/// Characters that all change with each step, 80 by 25.
pub fn rain(step: usize) -> Vec<Line> {
    let edge = |l: &str, r: &str| Line::toned(&format!("{l}{}{r}", "─".repeat(78)), Tone::Dim);
    let line = |y: usize| {
        let cell = |x: usize| ['0', '1', 'a', 'Z', '█', '·', ' ', ' '][(x * 7 + (y + 200 - step % 200) * (x % 5 + 1)) % 8];
        let part = |from: usize, tone, bold| Span { text: (from..from + 26).map(cell).collect(), tone, bold };
        let edge = || Span { text: "│".into(), tone: Tone::Dim, bold: false };
        Line(vec![edge(), part(0, Tone::Good, false), part(26, Tone::Normal, true), part(52, Tone::Accent, false), edge()])
    };
    std::iter::once(edge("┌", "┐")).chain((0..23).map(line)).chain([edge("└", "┘")]).collect()
}

/// What a plugin would do: a new version of the page, or of one card.
pub fn answer(event: &PageEvent) -> Option<Card> {
    let PageEvent::Submit { card: id, values } = event else { return None };
    (id == "add").then(|| {
        let help = format!("Added {}.", values["new"]);
        card("add", "Add one", 1, Body::Form { fields: vec![field("new", "", &help, "", text("", "A new task", 1))], submit: "Add".into() })
    })
}
