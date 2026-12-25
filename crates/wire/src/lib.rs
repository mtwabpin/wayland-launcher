//! What the launcher and the worker of a plugin say to each other: `[u32 length][u8 kind][body]`, little endian. Bodies are JSON unless noted.
//! Both sides check the length before they allocate anything.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The worker's end of the socketpair. Every other descriptor is closed.
pub const FD: i32 = 3;
/// Longest messages, kind byte included. Answers are longer because of web pages and files.
pub const MAX_TO_HOST: usize = 1 << 20;
pub const MAX_TO_WORKER: usize = 10 << 20;

// Worker to host.
/// The sandbox is closed. No body.
pub const READY: u8 = b'Y';
/// It could not be closed. Body: the reason as text.
pub const REFUSED: u8 = b'X';
/// Ask the host to do something: `["store.get", "key"]`. It answers with one REPLY.
pub const CALL: u8 = b'C';
/// The answer to START and to each EVENT: a status byte, then the result, or the error as text.
pub const DONE: u8 = b'D';
// Host to worker.
pub const START: u8 = b'S';
pub const EVENT: u8 = b'E';
/// A zero byte and the result, or a one byte and the error as text.
pub const REPLY: u8 = b'R';

pub const DONE_OK: u8 = 0;
pub const DONE_ERROR: u8 = 1;
pub const DONE_TIMEOUT: u8 = 2;
pub const DONE_MEMORY: u8 = 3;

pub fn frame(kind: u8, parts: &[&[u8]], max: usize) -> Result<Vec<u8>, String> {
    let len = 1 + parts.iter().map(|p| p.len()).sum::<usize>();
    if len > max {
        return Err(format!("too long: {} KB, the limit is {} KB", len >> 10, max >> 10));
    }
    let mut out = Vec::with_capacity(4 + len);
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.push(kind);
    parts.iter().for_each(|p| out.extend_from_slice(p));
    Ok(out)
}

/// The plugin's main file. The worker runs it once, then waits for events.
#[derive(Serialize, Deserialize)]
pub struct Start {
    pub file: String,
    pub source: String,
    pub settings: Value,
    /// For a shared plugin of Kolahal what its header says, and otherwise nothing: it runs in another way.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub kolahal: Value,
    /// How much processor time it may use.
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

pub const NAMESPACES: [&str; 7] = ["user", "net", "pid", "ipc", "uts", "cgroup", "mnt"];

/// The identity of each namespace this process is in. The worker gets the launcher's, and every one of its own must differ.
pub fn namespace_ids() -> Result<Vec<u64>, String> {
    use std::os::unix::fs::MetadataExt;
    let id = |name: &&str| {
        let path = format!("/proc/self/ns/{name}");
        std::fs::metadata(&path).map(|m| m.ino()).map_err(|e| format!("{path}: {e}"))
    };
    NAMESPACES.iter().map(id).collect()
}
