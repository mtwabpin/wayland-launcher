//! Draws shaders: as wallpaper on every monitor, and as images. A process of its own, so that a crash in the graphics driver ends this
//! and not the launcher.
/// Like `eprintln!`, but it doesn't end the program when the terminal it was started from is gone.
macro_rules! say {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($text)*);
    }};
}

mod again;
mod app;
mod args;
mod battery;
mod compiler;
mod governor;
mod monitors;
mod pace;
mod preview;
mod server;
mod view;
mod wake;
mod wl;

use args::Args;
use launcher_core::config::{OnBattery, Power};
use launcher_core::ipc::Wallpaper;
use launcher_core::theme::Theme;
use launcher_shader::{Gallery, Look, Order, Saved, Studio, check, client, settings, size, thumbs};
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
  monitors                         names and sizes in pixels, as JSON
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
    check::ENABLED.store(command != "try", std::sync::atomic::Ordering::Relaxed);
    let message = match command {
        "run" => {
            let supply = a.text("--power-supply")?.unwrap_or("/sys/class/power_supply".into());
            let after_reset = again::numbers(&mut a)?;
            let seconds = a.number("--seconds", 0.1, 1e6)?;
            let options = app::Options { state: Saved::path(), power_supply: supply.into(), seconds, after_reset };
            a.finish()?;
            return app::run(options).map(|()| String::new());
        }
        "list" => {
            a.finish()?;
            return Ok(list());
        }
        "export" => return export(a),
        "monitors" => {
            a.finish()?;
            return serde_json::to_string(&monitors::list()?).map_err(|e| e.to_string());
        }
        // These three are for the launcher itself.
        "preview" => {
            let pixels = a.flag("--pixels");
            a.finish()?;
            return preview::run(pixels).map(|()| String::new());
        }
        "try" => {
            let memory = a.word().and_then(|w| w.parse().ok()).ok_or("“try” needs a limit in MB, and a shader to read")?;
            return Ok(check::answer(memory));
        }
        "thumbs" => {
            let (look, also, ready) = (Look::from(&theme(&mut a)?), a.all("--also")?, a.text("--ready")?);
            a.finish()?;
            if let Some(folder) = ready {
                return thumbs::make_ready(&PathBuf::from(folder)).map(|()| String::new());
            }
            return thumbs::make(&Gallery::default(), &look, &also).map(|problems| problems.join("\n"));
        }
        "set" => {
            let output = a.text("--output")?;
            let (photo, pairs) = (a.text("--photo")?.map(|p| full(&p)), a.all("--param")?);
            let shader = spec(&a.word().ok_or("Which shader? “list” shows them")?);
            let params = params(&shader, &pairs)?;
            Wallpaper::Set { output, shader, params, photo, follow: BTreeMap::new() }
        }
        "off" => Wallpaper::Set {
            output: a.text("--output")?,
            shader: "off".into(),
            params: BTreeMap::new(),
            photo: None,
            follow: BTreeMap::new(),
        },
        "pause" => Wallpaper::Pause { why: a.text("--why")?.unwrap_or(app::USER.into()) },
        "resume" => Wallpaper::Resume { why: a.text("--why")?.unwrap_or(app::USER.into()) },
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
        "values" => Wallpaper::Values { values: numbers(&std::iter::from_fn(|| a.word()).collect::<Vec<_>>())? },
        "send" => serde_json::from_str(&a.word().ok_or("“send” needs a message")?).map_err(|e| e.to_string())?,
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

/// Settings of a shader by name. A shader that can't be found is reported later, by whoever draws it.
fn params(shader: &str, pairs: &[String]) -> Result<BTreeMap<String, f32>, String> {
    if pairs.is_empty() {
        return Ok(BTreeMap::new());
    }
    settings(&Gallery::default().find(shader)?.header(), pairs)
}

fn numbers(pairs: &[String]) -> Result<BTreeMap<String, f32>, String> {
    let read = |p: &String| {
        let (name, v) = p.split_once('=')?;
        Some((name.to_string(), v.parse::<f32>().ok().filter(|v| v.is_finite())?))
    };
    pairs.iter().map(|p| read(p).ok_or_else(|| format!("A value looks like speed=0.5, not “{p}”"))).collect()
}

fn list() -> String {
    let mut out = String::new();
    for e in Gallery::default().list() {
        out += &format!("{:<14} {}\n", e.id, e.title);
        for p in &e.header.params {
            let (range, value) = match p.choices.get(p.default as usize) {
                Some(choice) => (p.choices.join("|"), choice.clone()),
                None => (format!("{}..{}", p.min, p.max), p.default.to_string()),
            };
            out += &format!("    {:<10} {range} = {value}  {}\n", p.id, p.label);
        }
    }
    out.trim_end().into()
}

/// The one given as JSON, or the one the launcher set last.
fn theme(a: &mut Args) -> Result<Theme, String> {
    match a.text("--theme")? {
        Some(t) => serde_json::from_str(&t).map_err(|e| format!("--theme: {e}")),
        None => Ok(Saved::load(&Saved::path()).theme.unwrap_or_default()),
    }
}

fn export(mut a: Args) -> Result<String, String> {
    let out = PathBuf::from(a.text("-o")?.ok_or("“export” needs -o FILE.png")?);
    let (pairs, values) = (a.all("--param")?, numbers(&a.all("--value")?)?);
    // "12s" reads well in a command, and is what the launcher's own command takes.
    let at = a
        .text("--at")?
        .map(|t| t.trim_end_matches('s').parse::<f64>().ok().filter(|t| (0.0..1e6).contains(t)).ok_or("--at needs seconds, such as 12"));
    let (size, hour, photo) = (size(&a.text("--size")?.unwrap_or("1920x1080".into()))?, a.number("--hour", 0.0, 24.0)?, a.text("--photo")?);
    let (look, transparent) = (Look::from(&theme(&mut a)?), a.flag("--transparent"));
    let shader = spec(&a.word().ok_or("Which shader? “list” shows them")?);
    let order = Order {
        params: params(&shader, &pairs)?,
        values,
        at: at.transpose()?,
        hour: hour.map(|h| h as f32),
        photo: photo.map(|p| full(&p)),
        look,
        transparent,
        size,
        shader,
    };
    a.finish()?;
    Studio::new()?.export(&Gallery::default(), &order, &out)?;
    Ok(String::new())
}
