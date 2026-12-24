//! A moving picture of a shader for the window, drawn by a process of its own.
//!
//! The window asks for each frame, so a preview that nobody looks at costs nothing. Frames stay on the graphics card ("dmabuf"), or come as
//! pixels in shared memory where the window can't open those.
use crate::{client, why};
use crate::dmabuf::Buffer;
use launcher_core::theme::Theme;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, VecDeque};
use std::io::{IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What to draw.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    /// As for `Gallery::find`. With `text` only the name used in messages.
    pub shader: String,
    /// GLSL that isn't in the gallery, from a plugin for example. Treated like any other shader the launcher doesn't know.
    pub text: Option<String>,
    pub params: BTreeMap<String, f32>,
    /// Live values by name, such as "battery".
    pub values: BTreeMap<String, f32>,
    pub photo: Option<PathBuf>,
    pub theme: Theme,
    /// In pixels, and how many of them make one point: 1.25 at 125%.
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// Frames a second at most. 0: a still picture.
    pub fps: f32,
}

#[derive(Debug)]
pub enum Shot {
    /// The two pictures that frames alternate between from now on. Sent first, and again after a change of size.
    Buffers { width: u32, height: u32, buffers: [Buffer; 2] },
    /// This one of the two is finished. Copy it before the next call of `next`.
    Frame(usize),
    /// It doesn't compile, is too slow, or the process ended. The last frame can stay on screen. `show` tries again, unless it ended.
    Problem(String),
}

#[derive(Serialize, Deserialize)]
pub enum Ask {
    /// Each has a higher number than the one before.
    Show(Box<Scene>, u64),
    Next,
}

#[derive(Serialize, Deserialize)]
pub enum Tell {
    /// Two files come with it. For each: layout, bytes in a row, offset.
    Buffers { width: u32, height: u32, layout: [(u64, u32, u32); 2] },
    /// And the number of the scene that is on it.
    Frame(usize, u64),
    /// With the number of the scene too, or `ALWAYS`.
    Problem(String, u64),
}
pub const ALWAYS: u64 = u64::MAX;

pub struct Preview {
    wire: Mutex<Wire>,
    shown: Mutex<(u64, Option<Scene>)>,
    /// The first number with the shader that is on now. What still comes with a lower one shows another shader.
    since: Arc<AtomicU64>,
    /// The number of the last frame.
    last: Arc<AtomicU64>,
}

impl Preview {
    /// `on` is called from a thread. With `pixels` the buffers are ordinary memory for `read`, else dmabufs in RGBA.
    pub fn start(pixels: bool, on: impl FnMut(Shot) + Send + 'static) -> Result<Preview, String> {
        Preview::start_as(&client::program(), pixels, on)
    }

    pub fn start_as(program: &Path, pixels: bool, mut on: impl FnMut(Shot) + Send + 'static) -> Result<Preview, String> {
        let fail = |e: std::io::Error| format!("Can't start {}: {}", program.display(), why(&e));
        let (ours, theirs) = UnixStream::pair().map_err(fail)?;
        let mut wire = Wire::new(ours.try_clone().map_err(fail)?);
        let mut command = Command::new(program);
        command.arg("preview").args(pixels.then_some("--pixels")).stdin(OwnedFd::from(theirs)).stdout(Stdio::null());
        let child = command.spawn().map_err(fail)?;
        drop(command); // It holds their end of the socket, which would never close.
        let (since, last) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let (from, newest) = (since.clone(), last.clone());
        let listen = move || {
            while let Ok(message) = wire.receive(None) {
                match message {
                    Some(Tell::Frame(_, number) | Tell::Problem(_, number)) if number < from.load(Relaxed) => {}
                    Some(Tell::Frame(n, number)) => {
                        newest.store(number, Relaxed);
                        on(Shot::Frame(n.min(1)));
                    }
                    Some(Tell::Problem(e, _)) => on(Shot::Problem(e)),
                    Some(Tell::Buffers { width, height, layout }) => {
                        let mut one = |(modifier, stride, offset)| Some(Buffer { fd: wire.files.pop_front()?, modifier, stride, offset });
                        let [a, b] = layout.map(&mut one);
                        if let (Some(a), Some(b)) = (a, b) {
                            on(Shot::Buffers { width, height, buffers: [a, b] });
                        }
                    }
                    None => {}
                }
            }
            if !end(child) {
                on(Shot::Problem("The preview ended unexpectedly".into()));
            }
        };
        std::thread::Builder::new().name("preview".into()).spawn(listen).map_err(fail)?;
        Ok(Preview { wire: Mutex::new(Wire::new(ours)), shown: Mutex::default(), since, last })
    }

    /// Shows this from now on, and draws the first frame without being asked. The same shader with other settings is there at once.
    /// True when it is another shader or photo than before: then the last frame shows the wrong thing and has to go, and the next one that
    /// comes is right. That may take half a second.
    pub fn show(&self, scene: &Scene) -> bool {
        let mut shown = self.shown.lock().unwrap();
        let same = |s: &Scene| s.shader == scene.shader && s.text == scene.text && s.photo == scene.photo;
        let other = !shown.1.as_ref().is_some_and(same);
        *shown = (shown.0 + 1, Some(scene.clone()));
        if other {
            self.since.store(shown.0, Relaxed);
        }
        self.send(&Ask::Show(Box::new(scene.clone()), shown.0));
        other
    }

    /// Whether the last frame shows what `show` wants. A window that reads its messages later than they come has to ask before it shows one.
    pub fn right(&self) -> bool {
        self.last.load(Relaxed) >= self.since.load(Relaxed)
    }

    /// The window is done with the last frame and wants another. It comes when it is due, or never if the picture stands still.
    pub fn next(&self) {
        self.send(&Ask::Next);
    }

    fn send(&self, message: &Ask) {
        // When this fails the process has ended, and the other thread says so.
        let _ = self.wire.lock().unwrap().send(message, &[]);
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        let _ = self.wire.lock().unwrap().socket.shutdown(Shutdown::Both);
    }
}

/// Waits for the process, which ends when its socket does. True if it ended well.
fn end(mut child: Child) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return false,
        }
    }
    let _ = child.kill(); // Stuck in the driver, probably.
    let _ = child.wait();
    false
}

impl Buffer {
    /// The pixels of a buffer made with `pixels`: blue, green, red, alpha, the top row first.
    pub fn read(&self, height: u32) -> std::io::Result<Vec<u8>> {
        let mut out = vec![0; self.stride as usize * height as usize];
        std::fs::File::from(self.fd.try_clone()?).read_exact_at(&mut out, 0)?;
        Ok(out)
    }
}

/// One line of JSON for each message, with open files beside it.
pub struct Wire {
    socket: UnixStream,
    unread: Vec<u8>,
    pub files: VecDeque<OwnedFd>,
}

/// The other side has hung up, or says things that make no sense.
pub struct Gone;

impl Wire {
    pub fn new(socket: UnixStream) -> Wire {
        Wire { socket, unread: vec![], files: VecDeque::new() }
    }

    pub fn send(&mut self, message: &impl Serialize, files: &[BorrowedFd]) -> Result<(), Gone> {
        let mut line = serde_json::to_vec(message).map_err(|_| Gone)?;
        line.push(b'\n');
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
        let mut beside = SendAncillaryBuffer::new(&mut space);
        if !files.is_empty() {
            beside.push(SendAncillaryMessage::ScmRights(files));
        }
        let mut rest = &line[..];
        while !rest.is_empty() {
            match sendmsg(&self.socket, &[IoSlice::new(rest)], &mut beside, SendFlags::NOSIGNAL) {
                Ok(n) => rest = &rest[n..],
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => return Err(Gone),
            }
            beside.clear(); // They went with the first bytes.
        }
        Ok(())
    }

    /// The next message. None when none has come after `limit`.
    pub fn receive<T: DeserializeOwned>(&mut self, limit: Option<Duration>) -> Result<Option<T>, Gone> {
        const MAX: usize = 4 << 20;
        let until = limit.map(|l| Instant::now() + l);
        let mut seen = 0;
        loop {
            if let Some(end) = self.unread[seen..].iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.unread.drain(..=seen + end).collect();
                return serde_json::from_slice(&line).map(Some).map_err(|_| Gone);
            }
            seen = self.unread.len();
            if seen > MAX {
                return Err(Gone);
            }
            if let Some(until) = until {
                use rustix::event::{PollFd, PollFlags, Timespec, poll};
                let left = until.saturating_duration_since(Instant::now());
                let left = Timespec { tv_sec: left.as_secs() as i64, tv_nsec: left.subsec_nanos() as i64 };
                match poll(&mut [PollFd::new(&self.socket, PollFlags::IN)], Some(&left)) {
                    Ok(0) => return Ok(None),
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(_) => return Err(Gone),
                }
            }
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
            let mut beside = RecvAncillaryBuffer::new(&mut space);
            let mut bytes = [0; 16 << 10];
            match recvmsg(self.socket.as_fd(), &mut [IoSliceMut::new(&mut bytes)], &mut beside, RecvFlags::CMSG_CLOEXEC) {
                Ok(m) if m.bytes > 0 => {
                    self.unread.extend_from_slice(&bytes[..m.bytes]);
                    for m in beside.drain() {
                        if let RecvAncillaryMessage::ScmRights(files) = m {
                            self.files.extend(files);
                        }
                    }
                }
                Err(rustix::io::Errno::INTR) => {}
                _ => return Err(Gone),
            }
        }
    }
}
