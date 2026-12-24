//! Messages between host and worker: `[u32 length][u8 kind][body]`, little endian.
//! Both sides check the length before they allocate anything.
use std::sync::atomic::{AtomicU64, Ordering};

/// The worker's end of the socketpair. Every other descriptor is closed.
pub const FD: i32 = 3;
/// Longest message in either direction, kind byte included.
pub const MAX: usize = 256 * 1024;

// Worker to host.
pub const READY: u8 = b'Y';
pub const REFUSED: u8 = b'X';
pub const LOG: u8 = b'L';
pub const READ_FILE: u8 = b'F';
pub const NOW: u8 = b'N';
/// Body: one status byte, two times (script start and end), then text.
pub const DONE: u8 = b'D';
// Host to worker.
pub const START: u8 = b'S';
pub const REPLY: u8 = b'R';

pub const DONE_OK: u8 = 0;
pub const DONE_ERROR: u8 = 1;
pub const DONE_TIMEOUT: u8 = 2;

pub static SCRIPT_START: AtomicU64 = AtomicU64::new(0);

pub fn exit(code: i32) -> ! {
    unsafe { libc::_exit(code) }
}

fn write_all(mut data: &[u8]) {
    while !data.is_empty() {
        match unsafe { libc::write(FD, data.as_ptr().cast(), data.len()) } {
            n if n > 0 => data = &data[n as usize..],
            _ if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {}
            _ => exit(71), // The host is gone.
        }
    }
}

fn read_exact(mut buf: &mut [u8]) {
    while !buf.is_empty() {
        match unsafe { libc::read(FD, buf.as_mut_ptr().cast(), buf.len()) } {
            n if n > 0 => buf = &mut buf[n as usize..],
            n if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {}
            _ => exit(71),
        }
    }
}

pub fn frame(kind: u8, parts: &[&[u8]]) -> Result<Vec<u8>, String> {
    let len = 1 + parts.iter().map(|p| p.len()).sum::<usize>();
    if len > MAX {
        return Err(format!("message too long: {len} bytes, the limit is {MAX}"));
    }
    let mut out = Vec::with_capacity(4 + len);
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.push(kind);
    parts.iter().for_each(|p| out.extend_from_slice(p));
    Ok(out)
}

/// Worker side: send one message.
pub fn send(kind: u8, parts: &[&[u8]]) -> Result<(), String> {
    write_all(&frame(kind, parts)?);
    Ok(())
}

/// Worker side: wait for one message.
pub fn recv() -> (u8, Vec<u8>) {
    let mut head = [0u8; 5];
    read_exact(&mut head);
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    if len == 0 || len > MAX {
        exit(71);
    }
    let mut body = vec![0; len - 1];
    read_exact(&mut body);
    (head[4], body)
}

/// Worker side: send a request and wait for its answer.
pub fn ask(kind: u8, body: &[u8]) -> Result<Vec<u8>, String> {
    send(kind, &[body])?;
    match recv() {
        (REPLY, b) if b.first() == Some(&0) => Ok(b[1..].to_vec()),
        (REPLY, b) if !b.is_empty() => Err(String::from_utf8_lossy(&b[1..]).into_owned()),
        _ => exit(71),
    }
}

/// Worker side: report the end of the run and leave. A worker never runs a second script.
pub fn finish(status: u8, text: &[u8]) -> ! {
    let start = SCRIPT_START.load(Ordering::Relaxed).to_le_bytes();
    let end = crate::now_ns().to_le_bytes();
    let text = &text[..text.len().min(MAX - 18)];
    let _ = send(DONE, &[&[status], &start, &end, text]);
    exit(0)
}
