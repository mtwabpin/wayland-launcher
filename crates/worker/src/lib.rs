//! Runs inside the worker process: close the sandbox, start the language, run what the host sends.
mod base;
mod feed;
mod io;
mod js;
mod kolahal;
mod lua;
mod names;
mod sandbox;

pub use names::ALL as FUNCTIONS;

use launcher_wire::{self as wire, Event, Start};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MIB: u64 = 1 << 20;

// How this process ends when it can't go on. Nothing depends on the numbers: the launcher only shows them, as in "exit code 71".
/// It never got ready, because the sandbox could not be closed or the language didn't start. The reason was sent before.
const NOT_READY: i32 = 70;
/// Nobody to talk to: the launcher is gone, or what came from it is not a valid message.
const NO_HOST: i32 = 71;

pub enum Fault {
    /// One line for the user, with the place in the script.
    Error(String),
    Memory,
}

pub enum Engine {
    Lua(lua::Engine),
    Js(js::Engine),
}

impl Engine {
    pub fn new(lang: &str, mem: usize) -> Result<Engine, String> {
        match lang {
            "lua" => lua::Engine::new(mem).map(Engine::Lua).map_err(|e| e.to_string()),
            "js" => js::Engine::new(mem).map(Engine::Js).map_err(|e| e.to_string()),
            _ => Err(format!("unknown language {lang}")),
        }
    }
    fn load(&self, s: &Start) -> Result<(), Fault> {
        match self {
            Engine::Lua(e) => e.load(&s.file, &s.source, &s.settings),
            Engine::Js(e) => e.load(&s.file, &s.source, &s.settings),
        }
    }
    fn call(&self, e: &Event) -> Result<Value, Fault> {
        match self {
            Engine::Lua(l) => l.call(&e.kind, &e.name, &e.args),
            Engine::Js(j) => j.call(&e.kind, &e.name, &e.args),
        }
    }
}

/// Test workers give scripts a function `attack(name, argument)` that runs native code.
#[cfg(feature = "testing")]
pub type Native = fn(&str, &str) -> String;

/// The processor time of this process, so that waiting and a busy computer don't count as the plugin's own time.
fn used_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: the call writes one `timespec`, and `ts` is one.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

static DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);

fn start_clock(ms: u64) {
    DEADLINE.store(used_ns() + ms * 1_000_000, Ordering::Relaxed);
}

/// Called by both languages every few thousand steps. It ends the process instead of raising an error, because a script can catch
/// an error and carry on. The host has a clock of its own, for code that never gets here.
fn check_time() {
    if used_ns() > DEADLINE.load(Ordering::Relaxed) {
        io::done(wire::DONE_TIMEOUT, b"");
        io::exit(0);
    }
}

fn request(body: &[u8]) -> Result<Vec<u8>, String> {
    let answer = io::ask(wire::CALL, &[body]);
    check_time();
    answer
}

/// `launcher-worker <lua|js> <memory in MiB> <the host's namespaces>`, started by the host, not by hand.
pub fn main() {
    if let Err(e) = run(|_| {}) {
        let _ = io::send(wire::REFUSED, &[e.as_bytes()]);
        io::exit(NOT_READY);
    }
}

/// `zone`: the time zone of this worker, as in the variable TZ, so that a test doesn't depend on the computer's.
#[cfg(feature = "testing")]
pub fn main_with(zone: &str, native: Native) {
    // SAFETY: this is the first thing that the program does, and it has one thread.
    unsafe { std::env::set_var("TZ", zone) };
    let add = move |e: &Engine| match e {
        Engine::Lua(l) => l.native(native),
        Engine::Js(j) => j.native(native),
    };
    if let Err(e) = run(add) {
        let _ = io::send(wire::REFUSED, &[e.as_bytes()]);
        io::exit(NOT_READY);
    }
}

fn run(prepare: impl Fn(&Engine)) -> Result<(), String> {
    sandbox::undumpable()?;
    let args: Vec<String> = std::env::args().collect();
    let [_, lang, mem, host] = args.as_slice() else { return Err("bad arguments".into()) };
    let mem: u64 = mem.parse().map_err(|_| "bad arguments")?;
    let host: Vec<u64> = host.split(',').filter_map(|n| n.parse().ok()).collect();

    // Dates in JavaScript need the time zone, which libc reads from a file the first time.
    // SAFETY: tzset(3) declares it like this: `void tzset(void)`.
    unsafe extern "C" {
        fn tzset();
    }
    // SAFETY: it reads the environment and sets variables of libc. That would only be wrong beside another thread that uses them, and
    // `enter` below checks that there is none.
    unsafe { tzset() };
    // What `main_with` has set. A worker must have no environment.
    // SAFETY: as above.
    #[cfg(feature = "testing")]
    unsafe {
        std::env::remove_var("TZ")
    };

    // The language stops at `mem`. The system limit is the backstop: a growing string needs its old and new copy at once, and the
    // program itself needs some room.
    sandbox::enter(&host, (2 * mem + 64) * MIB)?;
    let mem = (mem * MIB) as usize;
    let engine = Engine::new(lang, mem)?;
    prepare(&engine);
    io::send(wire::READY, &[])?;
    // Takes the place of the engine, for a shared plugin of Kolahal.
    let mut kolahal: Option<kolahal::Engine> = None;

    loop {
        let (kind, body) = io::recv();
        let result = match kind {
            wire::START => {
                let Ok(start) = serde_json::from_slice::<Start>(&body) else { io::exit(NO_HOST) };
                start_clock(start.ms);
                if start.kolahal.is_null() {
                    engine.load(&start).map(|_| Value::Null)
                } else {
                    kolahal = Some(kolahal::Engine::new(lang == "js", mem, start));
                    Ok(Value::Null)
                }
            }
            wire::EVENT => {
                let Ok(event) = serde_json::from_slice::<Event>(&body) else { io::exit(NO_HOST) };
                start_clock(event.ms);
                match &kolahal {
                    Some(k) => k.call(&event),
                    None => engine.call(&event),
                }
            }
            _ => io::exit(NO_HOST),
        };
        base::settle();
        match result {
            Ok(value) => io::done(wire::DONE_OK, value.to_string().as_bytes()),
            Err(Fault::Error(text)) => {
                // Cut at a character, so that what arrives is still text.
                io::done(wire::DONE_ERROR, text.chars().take(4000).collect::<String>().as_bytes())
            }
            Err(Fault::Memory) => io::done(wire::DONE_MEMORY, b""),
        }
    }
}
