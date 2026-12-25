//! Desktop notifications, over org.freedesktop.Notifications.
//!
//! One with buttons is remembered until it is closed, or for a day, so that a button does something. Only that long there is a connection.
use crate::bus::Buses;
use async_channel::{Receiver, Sender, WeakSender, bounded};
use launcher_core::entry::clean;
use launcher_core::{Alarm, NAME, complain};
use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::pin::{Pin, pin};
use std::sync::{Arc, OnceLock};
use std::task::Poll;
use std::time::{Duration, SystemTime};
use zbus::export::futures_core::Stream;
use zbus::{Connection, MatchRule, Message, MessageStream, Variant, fdo};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// More than this at once is a plugin gone wild.
const WAITING: usize = 20;
/// So many with buttons are remembered, and none for longer than a day: some servers never say that one was closed.
const OPEN: usize = 20;
const FORGET: i64 = 24 * 3600 * 1000;
const MOST_BUTTONS: usize = 5;
/// At login the launcher may be there before the notification server. So the first one tries this often.
const TRIES: usize = 15;

/// Gets the line of the button that was pressed.
type Press = Arc<dyn Fn(&str) + Send + Sync>;

struct Note {
    title: String,
    text: String,
    /// What is written on it, and its line.
    buttons: Vec<(String, String)>,
    press: Press,
}

enum Job {
    Show(Note),
    /// The oldest one was there for a day.
    Forget,
}

/// Shows a desktop notification, soon. Never waits: without a notification server it writes a line to stderr instead. The system keeps such
/// lines, so they don't say what the notification was about.
pub fn notify(title: &str, text: &str) {
    notify_with(title, text, &[], |_| ());
}

/// The same with buttons: what is written on each, and a line for `press`. It is called with a line from here and never with anything that
/// comes from the server, once for each notification at most, on a thread that may wait. Not every server shows buttons.
pub fn notify_with(title: &str, text: &str, buttons: &[(String, String)], press: impl Fn(&str) + Send + Sync + 'static) {
    static QUEUE: OnceLock<Sender<Job>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (queue, jobs) = bounded(WAITING);
        let again = queue.downgrade();
        let work = move || zbus::block_on(work(&Buses::current, jobs, again, Duration::from_secs(2)));
        if let Err(e) = std::thread::Builder::new().name("notify".into()).spawn(work) {
            complain(format!("can't show notifications: {e}"));
        }
        queue
    });
    let note = Note { title: title.into(), text: text.into(), buttons: buttons.into(), press: Arc::new(press) };
    if queue.try_send(Job::Show(note)).is_err() {
        complain("too many notifications at once, one is left out");
    }
}

/// Shows what comes, and listens for buttons as long as one can be pressed. `pause`: between two tries while there is no server yet.
async fn work(buses: &dyn Fn() -> Buses, jobs: Receiver<Job>, queue: WeakSender<Job>, pause: Duration) {
    let mut open: Option<Open> = None;
    let mut tries = TRIES;
    loop {
        match next(&mut open, &jobs).await {
            Next::Job(Job::Show(note)) => {
                let mut result = show(&mut open, &buses(), &note, &queue).await;
                while tries > 0 && result.as_ref().is_err_and(nobody_there) {
                    tries -= 1;
                    std::thread::sleep(pause);
                    result = show(&mut open, &buses(), &note, &queue).await;
                }
                match result {
                    Ok(()) => tries = 0,
                    Err(e) => complain(format!("can't show a notification: {e}")),
                }
            }
            Next::Job(Job::Forget) => open.iter_mut().for_each(|o| o.forget(now())),
            Next::Heard(message) => {
                if let Some((press, line)) = open.as_mut().and_then(|o| o.pressed(&message)) {
                    press(&line);
                }
            }
            Next::Closed => open = None, // The bus is gone.
            Next::End => return,
        }
        open.take_if(|o| o.notes.is_empty());
    }
}

enum Next {
    Job(Job),
    Heard(Message),
    Closed,
    End,
}

async fn next(open: &mut Option<Open>, jobs: &Receiver<Job>) -> Next {
    let mut job = pin!(jobs.recv());
    poll_fn(|cx| {
        if let Some(open) = open
            && let Poll::Ready(heard) = Pin::new(&mut open.signals).poll_next(cx)
        {
            return Poll::Ready(heard.and_then(Result::ok).map_or(Next::Closed, Next::Heard));
        }
        job.as_mut().poll(cx).map(|job| job.map_or(Next::End, Next::Job))
    })
    .await
}

/// Notifications whose buttons can still be pressed.
struct Open {
    bus: Connection,
    /// The connection of the server that showed them. A new server has another one, and counts from the start again.
    server: String,
    signals: MessageStream,
    notes: Vec<Shown>,
    /// Rings when the oldest one is to be forgotten.
    end: Alarm,
}

struct Shown {
    id: u32,
    at: i64,
    buttons: Vec<(String, String)>,
    press: Press,
}

fn now() -> i64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64
}

impl Open {
    async fn new(bus: &Connection, server: &str, queue: &WeakSender<Job>) -> zbus::Result<Open> {
        let signal = MatchRule::builder().msg_type(zbus::message::Type::Signal);
        let rule = signal.sender(server).interface(SERVICE).path(PATH).build()?;
        let signals = MessageStream::for_match_rule(rule, bus, None).await?;
        let queue = queue.clone();
        let end = Alarm::new("notify-end", move || {
            if let Some(queue) = queue.upgrade() {
                let _ = queue.try_send(Job::Forget); // When it is full, the next notification sets it again.
            }
        });
        Ok(Open { bus: bus.clone(), server: server.into(), signals, notes: vec![], end })
    }

    fn add(&mut self, id: u32, note: &Note) {
        self.notes.retain(|n| n.id != id);
        self.notes.push(Shown { id, at: now(), buttons: note.buttons.clone(), press: note.press.clone() });
        self.forget(now());
    }

    fn forget(&mut self, now: i64) {
        // The other direction is for a clock that was set back.
        self.notes.retain(|n| (now - n.at).abs() < FORGET);
        self.notes.drain(..self.notes.len().saturating_sub(OPEN));
        if let Err(e) = self.end.set(self.notes.first().map(|n| n.at + FORGET)) {
            complain(format!("the buttons of a notification stay longer than a day: {e}"));
        }
    }

    /// What to do about a message on the bus. Everybody there can say that a button was pressed, but the bus itself writes down who says so.
    fn pressed(&mut self, message: &Message) -> Option<(Press, String)> {
        let header = message.header();
        if header.sender().is_none_or(|s| s.as_str() != self.server) {
            return None;
        }
        let at = |id: u32| self.notes.iter().position(|n| n.id == id);
        match header.member()?.as_str() {
            "ActionInvoked" => {
                let (id, key): (u32, String) = message.body().deserialize().ok()?;
                let at = at(id)?;
                let line = self.notes[at].buttons.get(key.parse::<usize>().ok()?)?.1.clone();
                Some((self.notes.remove(at).press, line))
            }
            "NotificationClosed" => {
                let (id, _why): (u32, u32) = message.body().deserialize().ok()?;
                self.notes.remove(at(id)?);
                None
            }
            _ => None,
        }
    }
}

async fn show(open: &mut Option<Open>, buses: &Buses, note: &Note, queue: &WeakSender<Job>) -> zbus::Result<()> {
    let title = shorten(&clean(&note.title), 200);
    let text = shorten(&note.text.lines().map(clean).collect::<Vec<_>>().join("\n"), 2000);
    let bus = match open {
        Some(open) => open.bus.clone(),
        None => connect(buses).await?,
    };
    let answer = bus.call_method(Some(SERVICE), PATH, Some(SERVICE), "GetCapabilities", &()).await?;
    let can: Vec<String> = answer.body().deserialize()?;
    let can = |what: &str| can.iter().any(|c| c == what);
    // Where the server understands markup, "a < b" would otherwise lose its end.
    let text = if can("body-markup") { escape(&text) } else { text };
    let server = answer.header().sender().filter(|_| !note.buttons.is_empty() && can("actions")).map(|s| s.to_string());
    if let Some(server) = &server {
        if open.as_ref().is_none_or(|o| o.server != *server) {
            *open = Some(Open::new(&bus, server, queue).await?);
        }
        // An alarm that rings again: the one before goes, and doesn't only change its text, because nobody would notice that.
        let same = open.iter_mut().find_map(|o| Some(o.notes.remove(o.notes.iter().position(|n| n.buttons == note.buttons)?)));
        if let Some(same) = same {
            let _ = bus.call_method(Some(server.as_str()), PATH, Some(SERVICE), "CloseNotification", &same.id).await;
        }
    }
    let mut actions = vec![];
    for (i, (label, _)) in note.buttons.iter().enumerate().take(if server.is_some() { MOST_BUTTONS } else { 0 }) {
        actions.extend([i.to_string(), shorten(&clean(label), 40)]);
    }
    let hints = HashMap::<&str, Variant>::new();
    let (replaces, icon, server_decides) = (0u32, "", -1i32);
    let body = (NAME, replaces, icon, title.as_str(), text.as_str(), actions, hints, server_decides);
    let to = server.as_deref().unwrap_or(SERVICE);
    let id: u32 = bus.call_method(Some(to), PATH, Some(SERVICE), "Notify", &body).await?.body().deserialize()?;
    if let Some(open) = open.as_mut().filter(|_| server.is_some()) {
        open.add(id, note);
    }
    Ok(())
}

async fn connect(buses: &Buses) -> zbus::Result<Connection> {
    let address = buses.session.as_deref().ok_or_else(|| zbus::Error::Address("there is none".into()))?;
    zbus::connection::Builder::address(address).method_timeout(buses.patience).build().await
}

/// There is a bus, but no notification server on it, or not yet.
fn nobody_there(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::FDO(e) => matches!(**e, fdo::Error::ServiceUnknown(_) | fdo::Error::NameHasNoOwner(_)),
        zbus::Error::MethodError(name, ..) => name.ends_with(".ServiceUnknown") || name.ends_with(".NameHasNoOwner"),
        _ => false,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn shorten(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.into(),
    }
}

#[cfg(test)]
mod tests;
