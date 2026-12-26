//! A moving picture of a shader for the window, drawn by a process of its own.
//!
//! The window asks for each frame, so a preview that nobody looks at costs nothing. Frames stay on the graphics card ("dmabuf"), or come as
//! pixels in shared memory where the window can't open those.
use crate::dmabuf::Buffer;
use crate::{client, why};
use launcher_core::theme::Theme;
use rustix::io::Errno;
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
use std::sync::{Arc, Condvar, Mutex};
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
    /// It has read the scene with this number, and will draw it if no other one comes first.
    Taken(u64),
    /// It reads nothing until its next message.
    Compiling,
    /// Two files come with it. For each: layout, bytes in a row, offset.
    Buffers { width: u32, height: u32, layout: [(u64, u32, u32); 2] },
    /// And the number of the scene that is on it.
    Frame(usize, u64),
    /// With the number of the scene too, or `EVERY_SCENE`.
    Problem(String, u64),
}
/// Instead of the number of one scene: nothing can be drawn at all.
pub const EVERY_SCENE: u64 = u64::MAX;

/// So long the process may leave a scene lying. Then it is stuck, in the graphics driver for example, and a new one takes its place. That one
/// may take twice as long, because the computer may just be busy.
const PATIENCE: Duration = Duration::from_secs(2);
/// So many times that long while it compiles: a large shader takes seconds.
const COMPILING: u32 = 5;
/// So many new ones in a row.
const TRIES: u32 = 3;

/// Nothing here waits for the process: `show` and `next` only leave a note for a thread that does.
pub struct Preview(Arc<Shared>);

struct Shared {
    notes: Mutex<Notes>,
    news: Condvar,
    /// The first number with the shader that is on now. What still comes with a lower one shows another shader.
    since: AtomicU64,
    /// The number of the last frame.
    last: AtomicU64,
    patience: Duration,
}

#[derive(Default)]
struct Notes {
    /// To the process. None while a new one starts.
    socket: Option<Arc<UnixStream>>,
    /// The newest one, with its number.
    scene: Option<Scene>,
    number: u64,
    /// The process hasn't been sent that one.
    waiting: bool,
    /// The window wants another frame.
    next: bool,
    /// The number of the scene that the process hasn't taken yet, and when it was sent.
    sent: Option<(u64, Instant)>,
    compiling: bool,
    /// New processes since one of them took something.
    tries: u32,
    stuck: bool,
    over: bool,
}

impl Preview {
    /// `on` is called from a thread. With `pixels` the buffers are ordinary memory for `read`, else dmabufs in RGBA.
    pub fn start(pixels: bool, on: impl FnMut(Shot) + Send + 'static) -> Result<Preview, String> {
        Preview::start_as(&client::program(), pixels, on)
    }

    pub fn start_as(program: &Path, pixels: bool, on: impl FnMut(Shot) + Send + 'static) -> Result<Preview, String> {
        Preview::start_with(program, pixels, PATIENCE, on)
    }

    fn start_with(program: &Path, pixels: bool, patience: Duration, on: impl FnMut(Shot) + Send + 'static) -> Result<Preview, String> {
        let (program, fail) = (program.to_path_buf(), |e: std::io::Error| format!("Can't start the preview: {}", why(&e)));
        let (child, socket) = launch(&program, pixels)?;
        let notes = Notes { socket: Some(socket.clone()), ..Notes::default() };
        let shared = Arc::new(Shared {
            notes: Mutex::new(notes),
            news: Condvar::new(),
            since: AtomicU64::new(0),
            last: AtomicU64::new(0),
            patience,
        });
        let preview = Preview(shared.clone()); // From here on a failure ends the process.
        let sender = shared.clone();
        std::thread::Builder::new().name("preview-scenes".into()).spawn(move || sender.send()).map_err(fail)?;
        let listen = move || shared.listen(&program, pixels, (child, socket), on);
        std::thread::Builder::new().name("preview".into()).spawn(listen).map_err(fail)?;
        Ok(preview)
    }

    /// Shows this from now on, and draws the first frame without being asked. The same shader with other settings is there at once.
    /// True when it is another shader or photo than before: then the last frame shows the wrong thing and has to go, and the next one that
    /// comes is right. That may take half a second.
    pub fn show(&self, scene: &Scene) -> bool {
        let mut notes = self.0.notes.lock().unwrap();
        let same = |s: &Scene| s.shader == scene.shader && s.text == scene.text && s.photo == scene.photo;
        let other = !notes.scene.as_ref().is_some_and(same);
        (notes.scene, notes.number, notes.waiting) = (Some(scene.clone()), notes.number + 1, true);
        if other {
            self.0.since.store(notes.number, Relaxed);
        }
        self.0.news.notify_all();
        other
    }

    /// Whether the last frame shows what `show` wants. A window that reads its messages later than they come has to ask before it shows one.
    pub fn right(&self) -> bool {
        self.0.last.load(Relaxed) >= self.0.since.load(Relaxed)
    }

    /// The window is done with the last frame and wants another. It comes when it is due, or never if the picture stands still.
    pub fn next(&self) {
        self.0.notes.lock().unwrap().next = true;
        self.0.news.notify_all();
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        let mut notes = self.0.notes.lock().unwrap();
        notes.over = true;
        notes.hang_up();
        self.0.news.notify_all();
    }
}

impl Notes {
    /// The thread that listens notices, and starts a new process.
    fn give_up(&mut self) {
        self.stuck = true;
        self.hang_up();
    }

    fn hang_up(&mut self) {
        (self.sent, self.compiling) = (None, false);
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

impl Shared {
    /// Sends one scene at a time. As long as the process hasn't taken it, a newer one replaces the one that waits here.
    fn send(&self) {
        let mut notes = self.notes.lock().unwrap();
        while !notes.over {
            let patience = self.patience * (1 << notes.tries) * if notes.compiling { COMPILING } else { 1 };
            let left = notes.sent.map(|(_, at)| patience.saturating_sub(at.elapsed()));
            if left == Some(Duration::ZERO) {
                notes.give_up();
                continue;
            }
            let message = match (&notes.socket, &notes.scene) {
                (Some(_), Some(scene)) if notes.waiting && notes.sent.is_none() => Some(Ask::Show(Box::new(scene.clone()), notes.number)),
                (Some(_), _) if notes.next && !notes.waiting => Some(Ask::Next),
                _ => None,
            };
            let Some(message) = message else {
                notes = match left {
                    Some(left) => self.news.wait_timeout(notes, left).unwrap().0,
                    None => self.news.wait(notes).unwrap(),
                };
                continue;
            };
            match message {
                Ask::Show(_, number) => (notes.waiting, notes.sent) = (false, Some((number, Instant::now()))),
                Ask::Next => notes.next = false,
            }
            let socket = notes.socket.clone().unwrap();
            drop(notes);
            // A long shader doesn't fit into the socket at once, so this can wait for the process. If it ends meanwhile, the other thread sees it.
            let result = socket.set_write_timeout(Some(patience)).map_or(Ok(()), |()| send(&socket, &message, &[]));
            notes = self.notes.lock().unwrap();
            if result == Err(Errno::AGAIN) && !notes.over {
                notes.give_up();
            }
        }
    }

    /// Passes on what the process says, and starts a new one when it is stuck.
    fn listen(&self, program: &Path, pixels: bool, (mut child, mut socket): (Child, Arc<UnixStream>), mut on: impl FnMut(Shot)) {
        loop {
            self.pass_on(socket, &mut on);
            let mut notes = self.notes.lock().unwrap();
            notes.hang_up();
            let (over, stuck) = (notes.over, std::mem::take(&mut notes.stuck));
            notes.tries += 1;
            // One that ended by itself would do it again.
            notes.over |= !stuck || notes.tries > TRIES;
            let last = notes.over;
            self.news.notify_all();
            drop(notes);
            if over || !stuck {
                if !end(child) && !over {
                    on(Shot::Problem("The preview ended unexpectedly".into()));
                }
                return;
            }
            let _ = child.kill();
            // The driver can hold on to it for a while.
            let _ = std::thread::Builder::new().name("preview-end".into()).spawn(move || child.wait());
            if last {
                return on(Shot::Problem("The preview doesn't answer".into()));
            }
            (child, socket) = match launch(program, pixels) {
                Ok(new) => new,
                Err(e) => {
                    self.notes.lock().unwrap().over = true;
                    self.news.notify_all();
                    return on(Shot::Problem(e));
                }
            };
            let mut notes = self.notes.lock().unwrap();
            // Its first frame comes without being asked for.
            (notes.waiting, notes.next) = (notes.scene.is_some(), false);
            if !notes.over {
                notes.socket = Some(socket.clone());
            } else {
                let _ = socket.shutdown(Shutdown::Both);
            }
            self.news.notify_all();
        }
    }

    /// Until the process ends, or somebody hangs up.
    fn pass_on(&self, socket: Arc<UnixStream>, on: &mut impl FnMut(Shot)) {
        let Ok(socket) = socket.try_clone() else { return };
        let mut wire = Wire::new(socket);
        while let Ok(message) = wire.receive(None) {
            let compiling = matches!(message, Some(Tell::Compiling));
            if std::mem::replace(&mut self.notes.lock().unwrap().compiling, compiling) != compiling {
                self.news.notify_all();
            }
            match message {
                Some(Tell::Taken(number)) => {
                    let mut notes = self.notes.lock().unwrap();
                    if notes.sent.is_some_and(|s| s.0 == number) {
                        (notes.sent, notes.tries) = (None, 0);
                        self.news.notify_all();
                    }
                }
                Some(Tell::Frame(_, number) | Tell::Problem(_, number)) if number < self.since.load(Relaxed) => {}
                Some(Tell::Frame(n, number)) => {
                    self.last.store(number, Relaxed);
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
                Some(Tell::Compiling) | None => {}
            }
        }
    }
}

fn launch(program: &Path, pixels: bool) -> Result<(Child, Arc<UnixStream>), String> {
    let fail = |e: std::io::Error| format!("Can't start {}: {}", program.display(), why(&e));
    let (ours, theirs) = UnixStream::pair().map_err(fail)?;
    let mut command = Command::new(program);
    command.arg("preview").args(pixels.then_some("--pixels")).stdin(OwnedFd::from(theirs)).stdout(Stdio::null());
    let child = command.spawn().map_err(fail)?;
    // `command` holds their end of the socket too, which would never close. It goes here.
    Ok((child, Arc::new(ours)))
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

fn send(socket: &UnixStream, message: &impl Serialize, files: &[BorrowedFd]) -> Result<(), Errno> {
    let mut line = serde_json::to_vec(message).map_err(|_| Errno::INVAL)?;
    line.push(b'\n');
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
    let mut beside = SendAncillaryBuffer::new(&mut space);
    if !files.is_empty() {
        beside.push(SendAncillaryMessage::ScmRights(files));
    }
    let mut rest = &line[..];
    while !rest.is_empty() {
        match sendmsg(socket, &[IoSlice::new(rest)], &mut beside, SendFlags::NOSIGNAL) {
            Ok(n) => rest = &rest[n..],
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e),
        }
        beside.clear(); // They went with the first bytes.
    }
    Ok(())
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
        send(&self.socket, message, files).map_err(|_| Gone)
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
                    Ok(_) | Err(Errno::INTR) => {}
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
                Err(Errno::INTR) => {}
                _ => return Err(Gone),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc::{Receiver, channel};

    /// A program that is only a shell script. It gets a folder of its own.
    fn script(name: &str, text: &str, patience: u64) -> (PathBuf, Preview, Receiver<(Instant, Shot)>) {
        let dir = std::env::temp_dir().join(format!("preview-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("program");
        std::fs::write(&program, format!("#!/bin/sh\ncd '{}'\n{text}\n", dir.display())).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (to, shots) = channel();
        loop {
            let to = to.clone();
            let on = move |shot| drop(to.send((Instant::now(), shot)));
            match Preview::start_with(&program, true, Duration::from_millis(patience), on) {
                // Another test starts a program just now. Until that one runs, its process still has our file open for writing.
                Err(e) if e.contains("Text file busy") => std::thread::sleep(Duration::from_millis(5)),
                preview => return (dir, preview.unwrap(), shots),
            }
        }
    }

    fn scene(shader: &str, size: usize) -> Scene {
        let (params, values) = (BTreeMap::new(), BTreeMap::new());
        let text = Some("x".repeat(size));
        Scene {
            shader: shader.into(),
            text,
            params,
            values,
            photo: None,
            theme: Theme::default(),
            width: 9,
            height: 9,
            scale: 1.0,
            fps: 1.0,
        }
    }

    #[test]
    fn a_stuck_process_never_holds_up_the_window() {
        // More than a socket holds, and nobody reads it.
        let (dir, p, shots) = script("stuck", "echo x >> starts; exec sleep 20", 250);
        let start = Instant::now();
        for n in 0..40 {
            p.show(&scene(&format!("{n}"), 60_000));
            p.next();
        }
        assert!(start.elapsed() < Duration::from_millis(300), "{:?}", start.elapsed());
        // 250, 500, 1000 and 2000 ms.
        let (at, shot) = shots.recv_timeout(Duration::from_secs(15)).unwrap();
        assert!(matches!(&shot, Shot::Problem(e) if e.contains("doesn't answer")), "{shot:?}");
        assert!(at - start >= Duration::from_millis(3700), "{:?}", at - start);
        assert_eq!(std::fs::read_to_string(dir.join("starts")).unwrap().lines().count(), 1 + TRIES as usize);
        // Then it is over, and still nothing waits.
        p.show(&scene("late", 60_000));
        drop(p);
        assert!(shots.recv_timeout(Duration::from_secs(5)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_newest_scene_wins() {
        // Reads one line at a time, slowly, and says that it has it.
        let read = r#"while read -r l; do echo "$l" >> seen; n=${l##*,}; sleep 0.1; echo "{\"Taken\":${n%%]*}}" >&0; done"#;
        let (dir, p, shots) = script("newest", read, 5000);
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            p.show(&scene(&format!("at {}", start.elapsed().as_millis()), 10));
            std::thread::sleep(Duration::from_millis(5));
        }
        p.show(&scene("the last one", 10));
        std::thread::sleep(Duration::from_millis(600));
        let seen = std::fs::read_to_string(dir.join("seen")).unwrap();
        assert!((3..=8).contains(&seen.lines().count()), "{} of 100 scenes were sent", seen.lines().count());
        assert!(seen.lines().last().unwrap().contains("the last one"), "{seen}");
        drop(p);
        assert!(shots.recv_timeout(Duration::from_secs(5)).is_err(), "the end is no problem");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_process_that_ends_is_not_started_again() {
        let (dir, p, shots) = script("ends", "echo x >> starts; sleep 0.1; exit 3", 5000);
        p.show(&scene("a", 10));
        assert!(matches!(shots.recv_timeout(Duration::from_secs(5)).unwrap().1, Shot::Problem(e) if e.contains("unexpectedly")));
        assert!(shots.recv_timeout(Duration::from_secs(5)).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("starts")).unwrap().lines().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
