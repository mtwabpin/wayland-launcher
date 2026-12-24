//! Runs inside the worker process: close the sandbox, start the language, run what the host sends.
mod js;
mod lua;
pub mod sandbox;

use crate::proto;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MIB: u64 = 1 << 20;

/// The plugin's main file. The worker runs it once, then waits for events.
#[derive(Serialize, Deserialize)]
pub struct Start {
    pub file: String,
    pub source: String,
    pub settings: Value,
    /// How long it may work, not counting the time it waits for the host.
    pub ms: u64,
}

/// Call one handler: a command, a timer, an event, something on a page.
#[derive(Serialize, Deserialize)]
pub struct Event {
    pub kind: String,
    pub name: String,
    pub args: Vec<Value>,
    pub ms: u64,
}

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

fn now_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

static DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);

fn start_clock(ms: u64) {
    DEADLINE.store(now_ns() + ms * 1_000_000, Ordering::Relaxed);
}

/// Called by both languages every few thousand steps. It ends the process instead of raising an error, because a script can catch
/// an error and carry on. The host has a clock of its own, for code that never gets here.
fn check_time() {
    if now_ns() > DEADLINE.load(Ordering::Relaxed) {
        proto::done(proto::DONE_TIMEOUT, b"");
        proto::exit(0);
    }
}

/// Waiting for the host doesn't count as the plugin's own time.
fn request(body: &[u8]) -> Result<Vec<u8>, String> {
    let before = now_ns();
    let answer = proto::ask(body);
    DEADLINE.fetch_add(now_ns() - before, Ordering::Relaxed);
    check_time();
    answer
}

/// `launcher-worker <lua|js> <memory in MiB> <the host's namespaces>`, started by the host, not by hand.
pub fn main() {
    if let Err(e) = run(|_| {}) {
        let _ = proto::send(proto::REFUSED, &[e.as_bytes()]);
        proto::exit(70);
    }
}

#[cfg(feature = "testing")]
pub fn main_with(native: Native) {
    let add = move |e: &Engine| match e {
        Engine::Lua(l) => l.native(native),
        Engine::Js(j) => j.native(native),
    };
    if let Err(e) = run(add) {
        let _ = proto::send(proto::REFUSED, &[e.as_bytes()]);
        proto::exit(70);
    }
}

fn run(prepare: impl Fn(&Engine)) -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, lang, mem, host] = args.as_slice() else { return Err("bad arguments".into()) };
    let mem: u64 = mem.parse().map_err(|_| "bad arguments")?;
    let host: Vec<u64> = host.split(',').filter_map(|n| n.parse().ok()).collect();

    // Dates in JavaScript need the time zone, which libc reads from a file the first time.
    unsafe extern "C" {
        fn tzset();
    }
    unsafe { tzset() };

    // The language stops at `mem`. The system limit is the backstop: a growing string needs its old and new copy at once, and the
    // program itself needs some room.
    sandbox::enter(&host, (2 * mem + 64) * MIB)?;
    let engine = Engine::new(lang, (mem * MIB) as usize)?;
    prepare(&engine);
    proto::send(proto::READY, &[])?;

    loop {
        let (kind, body) = proto::recv();
        let result = match kind {
            proto::START => {
                let Ok(start) = serde_json::from_slice::<Start>(&body) else { proto::exit(71) };
                start_clock(start.ms);
                engine.load(&start).map(|_| Value::Null)
            }
            proto::EVENT => {
                let Ok(event) = serde_json::from_slice::<Event>(&body) else { proto::exit(71) };
                start_clock(event.ms);
                engine.call(&event)
            }
            _ => proto::exit(71),
        };
        match result {
            Ok(value) => proto::done(proto::DONE_OK, value.to_string().as_bytes()),
            Err(Fault::Error(text)) => {
                // Cut at a character, so that what arrives is still text.
                proto::done(proto::DONE_ERROR, text.chars().take(4000).collect::<String>().as_bytes())
            }
            Err(Fault::Memory) => proto::done(proto::DONE_MEMORY, b""),
        }
    }
}
