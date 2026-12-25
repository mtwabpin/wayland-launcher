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
/// About the plugin's own database, see `pages`. Not JSON. It answers with one REPLY, too.
pub const PAGES: u8 = b'P';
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

/// The plugin's own database. SQL and the file come from strangers, so only the SQLite in the worker ever reads them. The launcher keeps the pages
/// of the file, by number, and knows nothing of what is in them.
pub mod pages {
    /// Bytes in a page.
    pub const SIZE: usize = 4096;
    /// The longest file, in pages.
    pub const MOST: u32 = (16 << 20) / SIZE as u32;
    /// How many a change can write at a time.
    pub const CHANGED: usize = (8 << 20) / SIZE;
    /// How many are in one message at most, to the launcher and to the worker.
    pub const TO_HOST: usize = 250;
    pub const TO_WORKER: usize = 1000;

    // The first byte of a question, and what follows. Numbers are little endian.
    /// u64 the version that the worker has, u32 the last page that it got of the newer one. The answer is `News`.
    pub const READ: u8 = 0;
    /// The same for somebody who wants to change something. Waits until nobody else does.
    pub const TURN: u8 = 1;
    /// Pages, for the change that comes with KEEP.
    pub const WRITE: u8 = 2;
    /// u64 the version that was changed, u32 how many pages the file has now, then pages. The answer is a u64, the new version, or 0: it isn't the
    /// newest any more, because the user has a second launcher. This and LEAVE end the turn.
    pub const KEEP: u8 = 3;
    pub const LEAVE: u8 = 4;

    /// How a page is written, wherever pages are: its number from 1 on, then its bytes.
    pub const ROW: usize = 4 + SIZE;

    #[derive(Debug, PartialEq)]
    pub struct News<'a> {
        pub version: u64,
        /// Of the whole file.
        pub count: u32,
        /// There are more pages than these.
        pub more: bool,
        pub pages: &'a [u8],
    }

    impl News<'_> {
        pub fn head(version: u64, count: u32, more: bool) -> Vec<u8> {
            [&version.to_le_bytes()[..], &count.to_le_bytes(), &[more as u8]].concat()
        }
        pub fn read(body: &[u8]) -> Option<News<'_>> {
            let (version, rest) = body.split_first_chunk::<8>()?;
            let (count, rest) = rest.split_first_chunk::<4>()?;
            let (more, pages) = rest.split_first()?;
            Some(News { version: u64::from_le_bytes(*version), count: u32::from_le_bytes(*count), more: *more != 0, pages })
        }
    }

    /// The pages in a message. None if it isn't made of whole ones with a number that a page can have.
    pub fn split(rows: &[u8]) -> Option<Vec<(u32, &[u8; SIZE])>> {
        let (rows, rest) = rows.as_chunks::<ROW>();
        let one =
            |row: &'_ [u8; ROW]| -> Option<u32> { Some(u32::from_le_bytes(*row.first_chunk::<4>()?)).filter(|n| (1..=MOST).contains(n)) };
        if !rest.is_empty() {
            return None;
        }
        rows.iter().map(|row| Some((one(row)?, row.last_chunk::<SIZE>()?))).collect()
    }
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
