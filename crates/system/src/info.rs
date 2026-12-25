//! `info <app>`
use launcher_apps::Details;
use launcher_core::entry::clean;
use launcher_core::{Block, Line, Output, Span, Tone, paths};

/// "From  Nix": the first word dim.
fn fact(label: &str, value: &str) -> Line {
    let dim = Span { text: format!("{label}  "), tone: Tone::Dim, bold: false };
    Line(vec![dim, Span { text: clean(value), ..Span::default() }])
}

pub fn show(app: &Details, out: &Output) {
    out.block(Block::List(app.items.clone()));
    let mut facts = vec![fact("Starts", &app.command.join(" "))];
    if app.program.is_none() {
        facts.push(Line::toned(&format!("The program {} isn't installed", app.command[0]), Tone::Warn));
    }
    facts.push(fact("Desktop file", &paths::short(&app.file)));
    out.block(Block::Text(facts));
}
