//! Volume, mute, and which speakers and microphone to use. Asks `wpctl`, the command of WirePlumber: linking PipeWire's library would make
//! every launcher need it, also where there is no PipeWire.
use crate::controls::{Group, quoted};
use crate::program::{self, Failed};
use launcher_core::entry::clean;
use launcher_core::{Action, Block, Call, Icon, Item, Kind, Output};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(3);

pub struct Sound {
    /// The program, and what comes before the arguments.
    wpctl: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Output,
    Input,
}

/// Speakers, headphones, a microphone.
#[derive(Clone, Debug, PartialEq)]
struct Device {
    id: u32,
    name: String,
    /// In percent.
    volume: u32,
    muted: bool,
    /// The one in use.
    chosen: bool,
}

impl Sound {
    pub fn new() -> Sound {
        Sound { wpctl: vec!["wpctl".into()] }
    }

    fn ask(&self, args: &[&str]) -> Result<String, String> {
        let command: Vec<&str> = self.wpctl.iter().map(String::as_str).chain(args.iter().copied()).collect();
        program::run(&command, PATIENCE).map_err(|failed| match failed {
            Failed::Missing => "The launcher controls sound through the program wpctl, a part of WirePlumber, and it isn't installed".into(),
            Failed::Said(why) if why.contains("connect to PipeWire") => "PipeWire, which plays the sound, isn't running".into(),
            Failed::Said(why) => format!("wpctl can't do this: {why}"),
        })
    }

    fn devices(&self, side: Side) -> Result<Vec<Device>, String> {
        Ok(devices(&self.ask(&["status"])?, side))
    }

    fn chosen(&self, side: Side) -> Result<Device, String> {
        let missing = if side == Side::Output { "There is no sound output" } else { "There is no microphone" };
        self.devices(side)?.into_iter().find(|d| d.chosen).ok_or_else(|| missing.into())
    }

    fn volume(&self, side: Side, text: &str, out: &Output) -> Result<(), String> {
        let device = self.chosen(side)?;
        let id = device.id.to_string();
        if text == "mute" {
            self.ask(&["set-mute", &id, if device.muted { "0" } else { "1" }])?;
        } else if !text.is_empty() {
            let volume = wanted(text, device.volume).ok_or("Write a volume from 0 to 100, or a step such as +5 or -5")?;
            self.ask(&["set-volume", &id, &format!("{volume}%")])?;
            // Whoever turns it up wants to hear something.
            if device.muted && volume > 0 {
                self.ask(&["set-mute", &id, "0"])?;
            }
        }
        // What it is now, not what it should be.
        let now = if text.is_empty() { device } else { self.chosen(side)? };
        let label = if now.muted { format!("{}: muted, at {} %", now.name, now.volume) } else { format!("{}: {} %", now.name, now.volume) };
        out.block(Block::Progress { value: now.volume.min(100) as f32 / 100.0, label });
        Ok(())
    }

    fn choose(&self, side: Side, name: &str, out: &Output) -> Result<(), String> {
        let command = if side == Side::Output { "output" } else { "input" };
        let mut devices = self.devices(side)?;
        if name.is_empty() {
            if devices.is_empty() {
                return Err(if side == Side::Output { "There is no sound output" } else { "There is no microphone" }.into());
            }
            devices.sort_by_key(|d| !d.chosen);
            out.block(Block::List(devices.iter().map(|d| d.item(command)).collect()));
            return Ok(());
        }
        let small = name.to_lowercase();
        let found = devices.iter().find(|d| d.name.to_lowercase() == small);
        let found = found.or_else(|| devices.iter().find(|d| small.split_whitespace().all(|word| d.name.to_lowercase().contains(word))));
        let found = found.ok_or_else(|| format!("Nothing here is called “{name}”. “{command}” lists what there is"))?;
        self.ask(&["set-default", &found.id.to_string()])?;
        // PipeWire changes over a moment later, or not at all when the launcher runs with limited rights.
        let mut tries = 0..10;
        while !self.devices(side)?.iter().any(|d| d.chosen && d.id == found.id) {
            tries.next().ok_or_else(|| format!("PipeWire doesn't change over to {}", found.name))?;
            std::thread::sleep(Duration::from_millis(50));
        }
        out.text(&format!("Sound {} {}", if side == Side::Output { "comes from" } else { "is recorded with" }, found.name));
        Ok(())
    }
}

/// The new volume. Steps start from the present one. More than 100 % only makes sound worse.
fn wanted(text: &str, now: u32) -> Option<u32> {
    let text = text.trim_end_matches('%').trim();
    let step = |sign: char| text.strip_prefix(sign)?.trim().parse::<u32>().ok().filter(|n| *n <= 100);
    match (step('+'), step('-')) {
        (Some(n), _) => Some((now + n).min(100)),
        (_, Some(n)) => Some(now.saturating_sub(n)),
        _ => text.parse().ok().filter(|n| *n <= 100),
    }
}

/// Reads the tree that "wpctl status" draws:
/// ```text
/// Audio
///  ├─ Sinks:
///  │  *   29. Fake speakers                       [vol: 1.00 MUTED]
/// ```
/// "wpctl list" would be easier to read, but it is new and gives no names that people know.
fn devices(status: &str, side: Side) -> Vec<Device> {
    let wanted = if side == Side::Output { "Sinks:" } else { "Sources:" };
    let audio = status.lines().skip_while(|l| l.trim_end() != "Audio").skip(1).take_while(|l| l.starts_with(' '));
    let list = audio.skip_while(|l| !l.trim_end().ends_with(wanted)).skip(1).take_while(|l| !l.contains("─ "));
    list.filter_map(|line| {
        let line = line.trim_start_matches([' ', '│']);
        let (chosen, line) = line.strip_prefix('*').map_or((false, line), |rest| (true, rest));
        let (id, rest) = line.trim_start().split_once(". ")?;
        let (name, state) = rest.rsplit_once("[vol: ")?;
        let mut state = state.trim_end().trim_end_matches(']').split_whitespace();
        let volume: f32 = state.next()?.parse().ok()?;
        Some(Device {
            id: id.parse().ok()?,
            name: clean(name.trim()),
            volume: (volume.clamp(0.0, 10.0) * 100.0).round() as u32,
            muted: state.next() == Some("MUTED"),
            chosen,
        })
    })
    .collect()
}

impl Device {
    fn item(&self, command: &str) -> Item {
        let volume = if self.muted { "muted".into() } else { format!("{} %", self.volume) };
        Item {
            id: format!("{command}:{}", self.id),
            title: self.name.clone(),
            subtitle: if self.chosen { format!("in use, {volume}") } else { volume },
            icon: Icon::Builtin("command".into()),
            kind: Kind::Command,
            matched: vec![],
            score: 0,
            action: Action::Run(format!("{command} {}", quoted(&self.name))),
            more: vec![],
            provider: String::new(),
        }
    }
}

impl Group for Sound {
    fn commands(&self) -> &[(&str, &str, &str)] {
        &[
            ("volume", "[<0 to 100, +5 or -5>]", "How loud it is, or make it louder and quieter"),
            ("mute", "", "Sound off, or on again"),
            ("mic", "[<0 to 100, +5, -5 or mute>]", "How loud the microphone is, change it, or mute it"),
            ("output", "[<name>]", "Where sound comes from: speakers, headphones"),
            ("input", "[<name>]", "Which microphone to use"),
        ]
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let text = call.args.join(" ");
        match call.name.as_str() {
            "volume" => self.volume(Side::Output, &text, out),
            "mute" => self.volume(Side::Output, "mute", out),
            "mic" => self.volume(Side::Input, &text, out),
            "output" => self.choose(Side::Output, &text, out),
            _ => self.choose(Side::Input, &text, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Log, run};

    const STATUS: &str = "PipeWire 'pipewire-0' [1.6.12, me@here, cookie:1]
 └─ Clients:
        33. WirePlumber                         [1.6.12, me@here, pid:25]

Audio
 ├─ Devices:
 │      40. Built-in Audio                      [alsa]
 │  
 ├─ Sinks:
 │  *   29. Fake speakers                       [vol: 0.45 MUTED]
 │      30. Fake [old] \"headphones\"            [vol: 1.20]
 │      nonsense
 │  
 ├─ Sources:
 │      31. Fake microphone                     [vol: 1.00]
 │  
 ├─ Filters:
 │    - loopback
 │      60. output.loopback                     [Stream/Output/Audio]
 └─ Streams:
        55. Firefox
             56. output_FL       > Fake speakers:playback_FL  [active]

Video
 ├─ Sinks:
 │  *   70. A screen                            [vol: 1.00]
Settings
";

    #[test]
    fn reads_the_tree() {
        let device = |id, name: &str, volume, muted, chosen| Device { id, name: name.into(), volume, muted, chosen };
        let speakers = [device(29, "Fake speakers", 45, true, true), device(30, "Fake [old] \"headphones\"", 120, false, false)];
        assert_eq!(devices(STATUS, Side::Output), speakers);
        assert_eq!(devices(STATUS, Side::Input), [device(31, "Fake microphone", 100, false, false)]);
        for nothing in ["", "Audio", "Audio\n ├─ Sinks:", "Video\n ├─ Sinks:\n │  *   70. A screen  [vol: 1.00]"] {
            assert_eq!(devices(nothing, Side::Output), []);
        }
    }

    #[test]
    fn volumes() {
        for (text, now, want) in [
            ("30", 50, Some(30)), ("30%", 50, Some(30)), ("+5", 50, Some(55)), ("+ 5 %", 98, Some(100)), ("-5", 3, Some(0)), ("0", 9, Some(0)),
            ("100", 0, Some(100)), ("101", 0, None), ("loud", 0, None), ("", 0, None), ("+", 0, None), ("--5", 9, None), ("+4294967295", 9, None), ("1.5", 0, None),
        ] {
            assert_eq!(wanted(text, now), want, "{text}");
        }
    }

    /// A pretended wpctl that writes down what it is asked.
    fn sound(log: &Log, status: &str, answer: &str) -> Sound {
        let script = format!("echo \"$*\" >> '{0}'; [ $1 = status ] && cat <<'END' && exit\n{status}\nEND\n:; {answer}", log.path().display());
        Sound { wpctl: ["sh", "-c", &script, "wpctl"].map(String::from).into() }
    }

    #[test]
    fn commands() {
        let log = Log::new();
        let sound = sound(&log, STATUS, "");
        let shown = |line: &str| run(&sound, line);
        assert_eq!(shown("volume"), Ok("Fake speakers: muted, at 45 %".into()));
        assert_eq!(log.take(), "status\n");
        shown("volume +10").unwrap();
        assert_eq!(log.take(), "status\nset-volume 29 55%\nset-mute 29 0\nstatus\n");
        shown("mute").unwrap();
        assert_eq!(log.take(), "status\nset-mute 29 0\nstatus\n");
        assert_eq!(shown("volume loud").unwrap_err(), "Write a volume from 0 to 100, or a step such as +5 or -5");
        assert_eq!(shown("mic 50").unwrap_err(), "There is no microphone");
        assert_eq!(shown("output"), Ok("Fake speakers\nFake [old] \"headphones\"".into()));
        log.take();
        // This one never does what it is told.
        assert_eq!(shown("output head old").unwrap_err(), "PipeWire doesn't change over to Fake [old] \"headphones\"");
        assert!(log.take().starts_with("status\nset-default 30\nstatus\n"));
        assert_eq!(shown(&format!("output {}", quoted("Fake speakers"))), Ok("Sound comes from Fake speakers".into()));
        assert_eq!(log.take(), "status\nset-default 29\nstatus\n");
        assert!(shown("output tv").unwrap_err().starts_with("Nothing here is called “tv”"));
    }

    #[test]
    fn what_can_be_missing() {
        let log = Log::new();
        let not_there = Sound { wpctl: vec!["/nowhere/wpctl".into()] };
        assert!(run(&not_there, "volume").unwrap_err().contains("wpctl, a part of WirePlumber, and it isn't installed"));
        let broken = Sound { wpctl: ["sh", "-c", "echo 'E 12:00 noise' >&2; echo 'Could not connect to PipeWire' >&2; exit 2"].map(String::from).into() };
        assert_eq!(run(&broken, "volume").unwrap_err(), "PipeWire, which plays the sound, isn't running");
        assert_eq!(run(&sound(&log, "Audio", ""), "volume").unwrap_err(), "There is no sound output");
        assert_eq!(run(&sound(&log, STATUS, "echo no >&2; exit 3"), "volume 5").unwrap_err(), "wpctl can't do this: no");
        let start = std::time::Instant::now();
        assert!(matches!(program::run(&["sleep", "20"], Duration::from_millis(100)), Err(Failed::Said(why)) if why == "it doesn't answer"));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
