//! Draws shaders: as wallpaper on every monitor, and as images. A process of its own, so that a crash in the graphics driver ends this
//! and not the launcher.
mod app;
mod args;
mod battery;
mod compiler;
mod governor;
mod pace;
mod server;
mod view;
mod wake;
mod wl;

use args::Args;
use launcher_core::config::{OnBattery, Power};
use launcher_core::ipc::Wallpaper;
use launcher_core::theme::Theme;
use launcher_shader::{Gallery, Look, Order, Saved, Studio, client, size};
use std::collections::BTreeMap;
use std::path::PathBuf;

const HELP: &str = "launcher-wallpaper: draws shaders as wallpaper and as images

  run                              show what was chosen last, on every monitor
  set SHADER [--output NAME] [--photo FILE] [--param NAME=VALUE]...
  off [--output NAME]
  pause | resume [--why REASON]
  power [--max-fps 60] [--battery still|slow|full] [--idle SECONDS]
  values NAME=NUMBER...            live numbers for shaders that follow them
  send JSON                        any message, as other programs send it
  status | quit
  list                             all shaders, with their settings
  export SHADER -o FILE.png [--size 1920x1080] [--at SECONDS] [--hour 0..24] [--photo FILE] [--param NAME=VALUE]... [--transparent]

SHADER is a name from the list, a path to a file, color:#1d2021 or photo:/path/to/picture.jpg";

fn main() {
    let mut words = std::env::args().skip(1);
    let command = words.next().unwrap_or_else(|| "run".into());
    match run(&command, Args::new(words)) {
        Ok(text) if text.is_empty() => {}
        Ok(text) => println!("{text}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

fn run(command: &str, mut a: Args) -> Result<String, String> {
    let message = match command {
        "run" => {
            let supply = a.text("--power-supply")?.unwrap_or("/sys/class/power_supply".into());
            let options = app::Options { state: Saved::path(), power_supply: supply.into(), seconds: a.number("--seconds", 0.1, 1e6)? };
            a.finish()?;
            return app::run(options).map(|()| String::new());
        }
        "list" => {
            a.finish()?;
            return Ok(list());
        }
        "export" => return export(a),
        "set" => {
            let output = a.text("--output")?;
            let (photo, params) = (a.text("--photo")?.map(|p| full(&p)), params(&a.all("--param")?)?);
            let shader = a.word().ok_or("which shader? “list” shows them")?;
            Wallpaper::Set { output, shader: spec(&shader), params, photo }
        }
        "off" => Wallpaper::Set { output: a.text("--output")?, shader: "off".into(), params: BTreeMap::new(), photo: None },
        "pause" => Wallpaper::Pause { why: a.text("--why")?.unwrap_or("user".into()) },
        "resume" => Wallpaper::Resume { why: a.text("--why")?.unwrap_or("user".into()) },
        "power" => {
            let old = Saved::load(&Saved::path()).power;
            let battery = match a.text("--battery")?.as_deref() {
                None => old.battery,
                Some("still") => OnBattery::Still,
                Some("slow") => OnBattery::Slow,
                Some("full") => OnBattery::Full,
                Some(o) => return Err(format!("--battery is still, slow or full, not “{o}”")),
            };
            let max_fps = a.number("--max-fps", 1.0, 1000.0)?.map_or(old.max_fps, |n| n as u32);
            let idle = a.number("--idle", 0.0, 1e6)?.map_or(old.idle, |n| n as u32);
            Wallpaper::Power { power: Power { max_fps, battery, idle } }
        }
        "values" => Wallpaper::Values { values: params(&std::iter::from_fn(|| a.word()).collect::<Vec<_>>())? },
        "send" => serde_json::from_str(&a.word().ok_or("send needs a message")?).map_err(|e| e.to_string())?,
        "status" => Wallpaper::Status,
        "quit" => Wallpaper::Quit,
        "help" | "--help" | "-h" => return Ok(HELP.into()),
        other => return Err(format!("“{other}” isn't known.\n\n{HELP}")),
    };
    a.finish()?;
    client::ask(&message)
}

/// The wallpaper has its own working folder, so it gets the whole path. A plain name is one from the gallery.
fn spec(shader: &str) -> String {
    if let Some(p) = shader.strip_prefix("photo:") {
        format!("photo:{}", full(p).display())
    } else if !shader.contains(':') && shader.contains(['/', '.']) {
        full(shader).to_string_lossy().into_owned()
    } else {
        shader.into()
    }
}

fn full(path: &str) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.into())
}

fn params(pairs: &[String]) -> Result<BTreeMap<String, f32>, String> {
    let read = |p: &String| {
        let (name, v) = p.split_once('=')?;
        Some((name.to_string(), v.parse::<f32>().ok().filter(|v| v.is_finite())?))
    };
    pairs.iter().map(|p| read(p).ok_or_else(|| format!("a value looks like speed=0.5, not “{p}”"))).collect()
}

fn list() -> String {
    let mut out = String::new();
    for e in Gallery::default().list() {
        out += &format!("{:<14} {}\n", e.id, e.title);
        for p in &e.header.params {
            let range = if p.choices.is_empty() { format!("{}..{}", p.min, p.max) } else { p.choices.join("|") };
            out += &format!("    {:<10} {range} = {}  {}\n", p.id, p.default, p.label);
        }
    }
    out.trim_end().into()
}

fn export(mut a: Args) -> Result<String, String> {
    let out = PathBuf::from(a.text("-o")?.ok_or("export needs -o FILE.png")?);
    let saved = Saved::load(&Saved::path());
    let theme = a.text("--theme")?.map(|t| serde_json::from_str::<Theme>(&t).map_err(|e| format!("--theme: {e}"))).transpose()?;
    let order = Order {
        size: size(&a.text("--size")?.unwrap_or("1920x1080".into()))?,
        at: a.number("--at", 0.0, 1e6)?,
        hour: a.number("--hour", 0.0, 24.0)?.map(|h| h as f32),
        params: params(&a.all("--param")?)?,
        values: params(&a.all("--value")?)?,
        photo: a.text("--photo")?.map(|p| full(&p)),
        look: Look::from(&theme.or(saved.theme).unwrap_or_default()),
        transparent: a.flag("--transparent"),
        shader: spec(&a.word().ok_or("export which shader? “list” shows them")?),
    };
    a.finish()?;
    Studio::new()?.export(&Gallery::default(), &order, &out)?;
    Ok(String::new())
}
