//! The clipboard, through ext-data-control: the protocol for programs that follow it without having the keyboard focus.
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_callback::WlCallback, wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1 as Device},
    ext_data_control_manager_v1::ExtDataControlManagerV1 as Manager,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as Offer},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
};

/// The names under which programs offer plain text, the best first.
const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
/// Password managers mark their copies with it.
const SECRET: &str = "x-kde-passwordmanagerhint";
/// On what we put there ourselves.
const OURS: &str = "application/x-from-clipboard-history";
pub const LONGEST_TEXT: usize = 1 << 20;
pub const LARGEST_IMAGE: usize = 16 << 20;
/// A program that sends nothing for this long is given up.
const SILENCE: Timespec = Timespec { tv_sec: 3, tv_nsec: 0 };
/// So many programs may take their time at once.
const READERS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(Arc<str>),
    /// With its MIME type.
    Image(String, Arc<[u8]>),
}

impl Content {
    fn bytes(&self) -> &[u8] {
        match self {
            Content::Text(text) => text.as_bytes(),
            Content::Image(_, data) => data,
        }
    }
    pub fn size(&self) -> usize {
        self.bytes().len()
    }
}

/// The way to the clipboard while `follow` runs.
pub struct Link {
    connection: Connection,
    queue: QueueHandle<Follower>,
    manager: Manager,
    device: Device,
}

impl Link {
    /// Puts something into the clipboard. It stays there until somebody copies something else, or until `follow` ends.
    pub fn put(&self, content: &Content) -> Result<(), String> {
        let source = self.manager.create_data_source(&self.queue, content.clone());
        match content {
            Content::Text(_) => TEXT.iter().for_each(|name| source.offer(name.to_string())),
            Content::Image(mime, _) => source.offer(mime.clone()),
        }
        source.offer(OURS.into());
        self.device.set_selection(Some(&source));
        self.connection.flush().map_err(|e| format!("The compositor doesn't listen: {e}"))
    }
    /// Makes `follow` end.
    pub fn stop(&self) {
        self.device.destroy();
        self.connection.display().sync(&self.queue, ());
        let _ = self.connection.flush();
    }
}

type Seen = Arc<dyn Fn(u64, Content) + Send + Sync>;

/// Reports everything that is copied, with a number that counts up, until the compositor is gone or `stop` is called. Returns why it ended.
pub fn follow(seen: Seen, up: impl FnOnce(Link)) -> String {
    let lost = |e: &dyn std::fmt::Display| format!("The connection to the compositor is lost: {e}");
    // Never in our own tests: they would see what the person who runs them has copied.
    let connection = if cfg!(test) { None } else { Connection::connect_to_env().ok() };
    let Some(connection) = connection else { return "This works only in a Wayland session".into() };
    let (globals, mut queue) = match registry_queue_init::<Follower>(&connection) {
        Ok(all) => all,
        Err(e) => return lost(&e),
    };
    let handle = queue.handle();
    let Ok(manager) = globals.bind::<Manager, _, _>(&handle, 1..=1, ()) else {
        return "This compositor doesn't let other programs follow the clipboard".into();
    };
    let Ok(seat) = globals.bind::<WlSeat, _, _>(&handle, 1..=1, ()) else { return "This session has no keyboard or mouse".into() };
    let device = manager.get_data_device(&seat, &handle, ());
    up(Link { connection: connection.clone(), queue: handle, manager, device });
    let mut follower = Follower { seen, connection, last: 0, readers: Arc::default(), ended: false };
    while !follower.ended {
        if let Err(e) = queue.blocking_dispatch(&mut follower) {
            return lost(&e);
        }
    }
    "The compositor no longer reports what is copied".into()
}

/// Which of the offered types to read. None for what doesn't belong into a history.
fn choose(types: &[String]) -> Option<&str> {
    if types.iter().any(|t| t.eq_ignore_ascii_case(SECRET) || t == OURS) {
        return None;
    }
    let named = |name: &str| types.iter().find(|t| t.eq_ignore_ascii_case(name));
    let image = || named("image/png").or_else(|| types.iter().find(|t| t.starts_with("image/")));
    TEXT.iter().find_map(|name| named(name)).or_else(image).map(String::as_str)
}

struct Follower {
    seen: Seen,
    connection: Connection,
    last: u64,
    readers: Arc<AtomicUsize>,
    ended: bool,
}

impl Follower {
    /// Somebody copied something.
    fn copied(&mut self, offer: &Offer) {
        self.last += 1;
        let types = offer.data::<Mutex<Vec<String>>>().map(|t| std::mem::take(&mut *t.lock().unwrap())).unwrap_or_default();
        let Some(mime) = choose(&types).map(String::from) else { return };
        if self.readers.load(Ordering::Relaxed) >= READERS {
            return;
        }
        let Ok((from, to)) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC) else { return };
        offer.receive(mime.clone(), to.as_fd());
        if self.connection.flush().is_err() {
            return;
        }
        drop(to);
        let (seen, readers, number) = (self.seen.clone(), self.readers.clone(), self.last);
        readers.fetch_add(1, Ordering::Relaxed);
        let left = readers.clone();
        let work = move || {
            let content = if mime.starts_with("image/") {
                read(&from, LARGEST_IMAGE).map(|data| Content::Image(mime, data.into()))
            } else {
                read(&from, LONGEST_TEXT).and_then(|data| String::from_utf8(data).ok()).map(|text| Content::Text(text.into()))
            };
            if let Some(content) = content {
                seen(number, content);
            }
            readers.fetch_sub(1, Ordering::Relaxed);
        };
        if std::thread::Builder::new().name("clipboard-read".into()).spawn(work).is_err() {
            left.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// Everything up to the end. None when it is too much, or doesn't come.
fn read(from: &OwnedFd, limit: usize) -> Option<Vec<u8>> {
    let (mut all, mut part) = (vec![], [0; 1 << 16]);
    loop {
        if poll(&mut [PollFd::new(from, PollFlags::IN)], Some(&SILENCE)).ok()? == 0 {
            return None;
        }
        match rustix::io::read(from, &mut part[..]).ok()? {
            0 => return Some(all),
            n if all.len() + n > limit => return None,
            n => all.extend_from_slice(&part[..n]),
        }
    }
}

fn write(to: &OwnedFd, mut data: &[u8]) {
    while !data.is_empty() {
        // Once `poll` below says that there is room, a pipe takes this much without blocking. The program that pastes may have stopped
        // reading.
        let part = &data[..data.len().min(4096)];
        if !matches!(poll(&mut [PollFd::new(to, PollFlags::OUT)], Some(&SILENCE)), Ok(1..)) {
            return;
        }
        match rustix::io::write(to, part) {
            Ok(n) => data = &data[n..],
            Err(_) => return,
        }
    }
}

impl Dispatch<Device, ()> for Follower {
    fn event(me: &mut Self, _: &Device, event: device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            device::Event::Selection { id: Some(offer) } => {
                me.copied(&offer);
                offer.destroy();
            }
            // What is only marked, not copied.
            device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            device::Event::Finished => me.ended = true,
            _ => {}
        }
    }
    event_created_child!(Follower, Device, [device::EVT_DATA_OFFER_OPCODE => (Offer, Mutex::default())]);
}

impl Dispatch<Offer, Mutex<Vec<String>>> for Follower {
    fn event(_: &mut Self, _: &Offer, event: offer::Event, types: &Mutex<Vec<String>>, _: &Connection, _: &QueueHandle<Self>) {
        if let offer::Event::Offer { mime_type } = event {
            types.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<Source, Content> for Follower {
    fn event(_: &mut Self, source: &Source, event: source::Event, content: &Content, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            source::Event::Send { fd, .. } => {
                let content = content.clone();
                let _ = std::thread::Builder::new().name("clipboard-write".into()).spawn(move || write(&fd, content.bytes()));
            }
            source::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

/// The answer to `stop`.
impl Dispatch<WlCallback, ()> for Follower {
    fn event(me: &mut Self, _: &WlCallback, _: <WlCallback as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        me.ended = true;
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Follower {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Follower: ignore WlSeat);
delegate_noop!(Follower: Manager);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_type_is_read() {
        let choose = |types: &[&str]| choose(&types.iter().map(|t| t.to_string()).collect::<Vec<_>>()).map(String::from);
        for (types, want) in [
            (&["text/html", "TEXT", "text/plain", "text/plain;charset=utf-8"][..], Some("text/plain;charset=utf-8")),
            (&["TARGETS", "text/plain;charset=UTF-8"], Some("text/plain;charset=UTF-8")),
            // A spreadsheet offers a picture of its cells as well.
            (&["image/png", "UTF8_STRING"], Some("UTF8_STRING")),
            (&["text/html", "image/bmp", "image/png"], Some("image/png")),
            (&["image/webp"], Some("image/webp")),
            (&["text/plain", "x-kde-passwordManagerHint"], None),
            (&["text/plain", OURS], None),
            (&["text/uri-list-of-something"], None),
            (&[], None),
        ] {
            assert_eq!(choose(types).as_deref(), want, "{types:?}");
        }
    }

    #[test]
    fn reads_and_writes() {
        let pipe = || rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).unwrap();
        let through = |size: usize, limit: usize| {
            let (from, to) = pipe();
            let writer = std::thread::spawn(move || write(&to, &vec![7; size]));
            let got = read(&from, limit).map(|data| data.len());
            drop(from);
            writer.join().unwrap();
            got
        };
        assert_eq!(through(0, 10), Some(0));
        assert_eq!(through(300_000, 300_000), Some(300_000));
        assert_eq!(through(300_001, 300_000), None);
        // The one that pastes is gone.
        let (from, to) = pipe();
        drop(from);
        write(&to, &[7; 100_000]);
    }
}
