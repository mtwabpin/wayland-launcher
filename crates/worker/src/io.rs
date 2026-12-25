//! The worker's end of the socket.
use crate::NO_HOST;
use launcher_wire::*;
use std::io::Error;

pub fn exit(code: i32) -> ! {
    unsafe { libc::_exit(code) }
}

fn write_all(mut data: &[u8]) {
    while !data.is_empty() {
        match unsafe { libc::write(FD, data.as_ptr().cast(), data.len()) } {
            n if n > 0 => data = &data[n as usize..],
            _ if Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {}
            _ => exit(NO_HOST), // The host is gone.
        }
    }
}

fn read_exact(mut buf: &mut [u8]) {
    while !buf.is_empty() {
        match unsafe { libc::read(FD, buf.as_mut_ptr().cast(), buf.len()) } {
            n if n > 0 => buf = &mut buf[n as usize..],
            n if n < 0 && Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {}
            _ => exit(NO_HOST),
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
        exit(NO_HOST);
    }
    let mut body = vec![0; len - 1];
    read_exact(&mut body);
    (head[4], body)
}

/// Send a request and wait for its answer.
pub fn ask(kind: u8, parts: &[&[u8]]) -> Result<Vec<u8>, String> {
    send(kind, parts)?;
    match recv() {
        (REPLY, mut b) if b.first() == Some(&0) => Ok(b.split_off(1)),
        (REPLY, b) if !b.is_empty() => Err(String::from_utf8_lossy(&b[1..]).into_owned()),
        _ => exit(NO_HOST),
    }
}

/// Report how a START or EVENT ended.
pub fn done(status: u8, text: &[u8]) {
    if send(DONE, &[&[status], text]).is_err() {
        let _ = send(DONE, &[&[DONE_ERROR], b"the result is too long"]);
    }
}
