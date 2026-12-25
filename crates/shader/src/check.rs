//! Tries a shader of the user's in a process of its own before this one compiles it. The compiler of the graphics driver can need gigabytes
//! for a kilobyte of text. `guard` refuses the ways to do that which we know. For the others the new process has a limit for its memory
//! and its time. The limit isn't on the wallpaper itself: that one shows what the user has already chosen, and must not end because of
//! something new.
use crate::{Canvas, Frame, Look, Part, Pointer, START, Source, Studio, date};
use launcher_core::{paths, theme::Theme};
use rustix::process::{Resource, Rlimit, Signal, set_parent_process_death_signal, setrlimit};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// For `Renderer::compile`: whether to do this. Off at first, because only the program that draws can: it starts itself again.
pub static ENABLED: AtomicBool = AtomicBool::new(false);
/// In MB. Our heaviest shader needs a quarter of it, and that is with a picture for a monitor.
const MEMORY: u64 = 1024;
/// Of the processor, and a little more by the clock.
const SECONDS: u64 = 20;
/// Then a shader that took too much gets another chance: the driver may be a new one.
const AGAIN: Duration = Duration::from_secs(86400);

/// Whether this process may compile it. Shaders of the launcher are tested already.
pub fn check(source: &Source) -> Result<(), String> {
    static FINE: Mutex<Vec<String>> = Mutex::new(vec![]);
    // One after the other: together they would need too much again.
    let mut fine = launcher_core::lock(&FINE);
    if source.builtin || fine.contains(&source.text) {
        return Ok(());
    }
    let note = paths::cache().join("shaders").join(format!("too-much-{:016x}", crate::thumbs::checksum(source.text.bytes())));
    let young = std::fs::metadata(&note).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age < AGAIN));
    if young && let Ok(why) = std::fs::read_to_string(&note) {
        return Err(format!("{} {why}", source.name));
    }
    match alone(Path::new("/proc/self/exe"), source, MEMORY)? {
        Tried::Fine(_) => {
            fine.push(source.text.clone());
            Ok(())
        }
        Tried::TooMuch(why) => {
            // Without the note it is only tried once more.
            let _ = std::fs::create_dir_all(note.parent().unwrap()).and_then(|()| std::fs::write(&note, &why));
            Err(format!("{} {why}", source.name))
        }
    }
}

#[derive(Debug)]
pub enum Tried {
    /// The most memory it had, in KB.
    Fine(u64),
    TooMuch(String),
}

/// Runs `program try` with a limit in MB. An error is one of the shader's own, or one of this computer.
pub fn alone(program: &Path, source: &Source, memory: u64) -> Result<Tried, String> {
    let failed = |e: std::io::Error| format!("Can't try out {}: {}", source.name, crate::why(&e));
    let mut command = Command::new(program);
    command.args(["try", &memory.to_string()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(failed)?;
    // It reads everything before it does anything, or it is gone, and then there is no answer.
    let _ = serde_json::to_writer(child.stdin.take().unwrap(), &(&source.name, &source.text));
    let start = Instant::now();
    let slow = loop {
        if child.try_wait().map_err(failed)?.is_some() {
            break start.elapsed() > Duration::from_secs(SECONDS);
        }
        if start.elapsed() > Duration::from_secs(SECONDS + 5) {
            let _ = child.kill();
            let _ = child.wait();
            break true;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut answer = String::new();
    let _ = child.stdout.take().unwrap().read_to_string(&mut answer);
    Ok(match answer.split_once(' ') {
        Some(("fine", peak)) => Tried::Fine(peak.trim().parse().unwrap_or(0)),
        Some(("wrong", why)) => return Err(why.trim_end().into()),
        _ if slow => Tried::TooMuch(format!("takes more than {SECONDS} seconds to get ready for this graphics card")),
        _ => Tried::TooMuch(format!("makes the graphics driver stop, probably because it needs more than {memory} MB of memory")),
    })
}

/// The new process: its answer to `alone`.
pub fn answer(memory: u64) -> String {
    let _ = set_parent_process_death_signal(Some(Signal::KILL));
    for (what, most) in [(Resource::Data, memory << 20), (Resource::Cpu, SECONDS), (Resource::Core, 0)] {
        let _ = setrlimit(what, Rlimit { current: Some(most), maximum: Some(most) });
    }
    let result: Result<(), String> = (|| {
        let (name, text) = serde_json::from_reader(std::io::stdin().lock()).map_err(|e| e.to_string())?;
        let (studio, look, none) = (Studio::new()?, Look::from(&Theme::default()), BTreeMap::new());
        let r = &studio.renderer;
        let shader = r.compile(&Source { name, text, path: None, builtin: false })?;
        let photo = r.photo(&[128; 16], (2, 2))?;
        let frame = Frame {
            width: 320,
            height: 200,
            time: START,
            date: date(None),
            scale: 1.0,
            look: &look,
            params: &none,
            values: &none,
            photo: Some(&photo),
            pointer: Pointer::default(),
        };
        // The driver finishes the machine code only when something is drawn. How long a whole picture takes isn't a question for here.
        let canvas = Canvas::new(r, 1, 1)?;
        canvas.bind(r);
        r.begin(&shader, &frame, Part { x: 160, y: 100, width: 1, height: 1 }, false);
        r.rows(Part { x: 160, y: 100, width: 1, height: 1 }, 0, 1);
        r.finish(Duration::from_secs(SECONDS));
        Ok(())
    })();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.split("VmHWM:").nth(1).and_then(|s| s.split_whitespace().next()).unwrap_or("0");
    match result {
        Ok(()) => format!("fine {peak}"),
        // It has to fit into the pipe, because nobody reads before the end. A file full of mistakes makes a long list.
        Err(e) => format!("wrong {}", e.chars().take(4000).collect::<String>()),
    }
}
