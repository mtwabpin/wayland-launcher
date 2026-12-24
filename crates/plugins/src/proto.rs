//! Messages between host and worker: `[u32 length][u8 kind][body]`, little endian. Bodies are JSON unless noted.
//! Both sides check the length before they allocate anything.
use std::io::Error;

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

// ---------- the worker's end ----------

pub fn exit(code: i32) -> ! {
    unsafe { libc::_exit(code) }
}

fn write_all(mut data: &[u8]) {
    while !data.is_empty() {
        match unsafe { libc::write(FD, data.as_ptr().cast(), data.len()) } {
            n if n > 0 => data = &data[n as usize..],
            _ if Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {}
            _ => exit(71), // The host is gone.
        }
    }
}

fn read_exact(mut buf: &mut [u8]) {
    while !buf.is_empty() {
        match unsafe { libc::read(FD, buf.as_mut_ptr().cast(), buf.len()) } {
            n if n > 0 => buf = &mut buf[n as usize..],
            n if n < 0 && Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {}
            _ => exit(71),
        }
    }
}

pub fn send(kind: u8, parts: &[&[u8]]) -> Result<(), String> {
    write_all(&frame(kind, parts, MAX_TO_HOST)?);
    Ok(())
}

pub fn recv() -> (u8, Vec<u8>) {
    let mut head = [0u8; 5];
    read_exact(&mut head);
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    if len == 0 || len > MAX_TO_WORKER {
        exit(71);
    }
    let mut body = vec![0; len - 1];
    read_exact(&mut body);
    (head[4], body)
}

/// Send a request and wait for its answer.
pub fn ask(body: &[u8]) -> Result<Vec<u8>, String> {
    send(CALL, &[body])?;
    match recv() {
        (REPLY, mut b) if b.first() == Some(&0) => Ok(b.split_off(1)),
        (REPLY, b) if !b.is_empty() => Err(String::from_utf8_lossy(&b[1..]).into_owned()),
        _ => exit(71),
    }
}

/// Report how a START or EVENT ended.
pub fn done(status: u8, text: &[u8]) {
    if send(DONE, &[&[status], text]).is_err() {
        let _ = send(DONE, &[&[DONE_ERROR], b"the result is too long"]);
    }
}
