//! Whether the desktop wants light or dark programs, for a theme such as “nord-auto”. Asks the settings portal, and listens to it only while the
//! theme in use follows that: without one there is no thread and no connection.
use crate::bus::{Buses, Place};
use async_channel::{Receiver, Sender, bounded};
use launcher_core::{Engine, Provider, config::Config};
use std::future::poll_fn;
use std::io::ErrorKind;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::task::Poll;
use zbus::export::futures_core::Stream;
use zbus::proxy::{OwnerChangedStream, SignalStream};
use zbus::{Error, Message, OwnedVariant, Proxy, Variant, fdo};

const PORTAL: Place = ("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings");
const WHAT: (&str, &str) = ("org.freedesktop.appearance", "color-scheme");
/// What `color-scheme` can be: 0 is no wish, 1 dark, 2 light.
const LIGHT: u32 = 2;
/// Just after the login the portal may still be starting, and one answer takes as long as `Buses::patience`.
const TRIES: u32 = 4;

pub struct Appearance {
    buses: Buses,
    engine: OnceLock<Weak<Engine>>,
    /// Dropping it ends the thread.
    listening: Mutex<Option<Sender<()>>>,
}

impl Appearance {
    pub fn new(buses: &Buses) -> Appearance {
        Appearance { buses: buses.clone(), engine: OnceLock::new(), listening: Mutex::default() }
    }
}

impl Provider for Appearance {
    fn id(&self) -> &str {
        "appearance"
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.engine.set(engine);
    }

    fn configure(&self, config: &Arc<Config>) {
        let mut listening = self.listening.lock().unwrap();
        if !config.theme.follows.desktop {
            *listening = None;
            return;
        }
        // The other end is gone when the thread is, for example because there was no message bus. The next change of the settings tries again.
        if listening.as_ref().is_some_and(|l| !l.is_closed()) {
            return;
        }
        let Some(engine) = self.engine.get().cloned() else { return };
        let (sender, stop) = bounded(1);
        let buses = self.buses.clone();
        let listen = move || {
            // A computer without the portal is no mistake: the theme is dark there.
            let _ = buses.on_session(async |bus| listen(&bus.proxy(PORTAL).await?, &engine, stop.clone()).await);
            // Without a message bus nobody will ever say anything.
            if let Some(engine) = engine.upgrade().filter(|_| !stop.is_closed()) {
                engine.surround(|around| around.known = true);
            }
        };
        if std::thread::Builder::new().name("appearance".into()).spawn(listen).is_ok() {
            *listening = Some(sender);
        }
    }
}

enum News {
    Changed(Message),
    /// The portal has started, again or for the first time, or it is gone.
    Portal {
        there: bool,
    },
}

/// Until the theme follows it no more, or the launcher ends, or the message bus.
async fn listen(portal: &Proxy<'_>, engine: &Weak<Engine>, stop: Receiver<()>) -> zbus::Result<()> {
    // Before the question, so that nothing that happens in between is lost.
    let mut changes = portal.receive_signal_with_args("SettingChanged", &[(0, WHAT.0), (1, WHAT.1)]).await?;
    let mut portals = portal.receive_owner_changed().await?;
    let mut stop = std::pin::pin!(stop);
    let mut light = ask(portal).await;
    loop {
        let Some(engine) = engine.upgrade() else { return Ok(()) };
        if stop.is_closed() {
            return Ok(());
        }
        // Without an answer it stays as it was.
        engine.surround(|around| (around.light, around.known) = (light.unwrap_or(around.light), true));
        drop(engine);
        light = match next(&mut changes, &mut portals, stop.as_mut()).await {
            None => return Ok(()),
            Some(News::Changed(message)) => message.body().deserialize::<(String, String, OwnedVariant)>().ok().and_then(|b| read(&b.2)),
            Some(News::Portal { there: true }) => ask(portal).await,
            Some(News::Portal { there: false }) => None,
        };
    }
}

async fn next(changes: &mut SignalStream<'_>, portals: &mut OwnerChangedStream<'_>, mut stop: Pin<&mut Receiver<()>>) -> Option<News> {
    poll_fn(|context| {
        // Nobody ever sends anything here: it is ready when the other end is dropped.
        if stop.as_mut().poll_next(context).is_ready() {
            return Poll::Ready(None);
        }
        if let Poll::Ready(owner) = Pin::new(&mut *portals).poll_next(context) {
            return Poll::Ready(owner.map(|o| News::Portal { there: o.is_some() }));
        }
        Pin::new(&mut *changes).poll_next(context).map(|m| m.map(News::Changed))
    })
    .await
}

/// Whether it wants light programs. None: nobody knows.
async fn ask(portal: &Proxy<'_>) -> Option<bool> {
    for _ in 0..TRIES {
        let answer = match portal.call::<_, _, OwnedVariant>("ReadOne", &WHAT).await {
            // Portals from before 2023 have only this one.
            Err(e) if unknown(&e) => portal.call("Read", &WHAT).await,
            other => other,
        };
        match answer {
            Ok(value) => return read(&value),
            Err(Error::InputOutput(e)) if e.kind() == ErrorKind::TimedOut => {}
            Err(Error::FDO(e)) if matches!(*e, fdo::Error::NoReply(_) | fdo::Error::TimedOut(_) | fdo::Error::Timeout(_)) => {}
            Err(_) => return None,
        }
    }
    None
}

fn unknown(e: &Error) -> bool {
    matches!(e, Error::MethodError(..)) || matches!(e, Error::FDO(e) if matches!(**e, fdo::Error::UnknownMethod(_)))
}

/// The older function wraps the value once more.
fn read(value: &Variant<'_>) -> Option<bool> {
    match value {
        Variant::U32(n) => Some(*n == LIGHT),
        Variant::Variant(inner) => match &**inner {
            Variant::U32(n) => Some(*n == LIGHT),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestBus;
    use launcher_core::store::Memory;
    use launcher_core::theme::{Around, Follows, Theme, following};
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use zbus::Connection;

    /// A pretended portal. `old`: without the new function.
    struct Portal {
        value: Arc<AtomicU32>,
        asked: Arc<AtomicUsize>,
        old: bool,
        slow: Duration,
    }

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read_one(&self, space: &str, key: &str) -> fdo::Result<Variant<'static>> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(self.slow);
            assert_eq!((space, key), WHAT);
            if self.old { Err(fdo::Error::UnknownMethod("no".into())) } else { Ok(Variant::U32(self.value.load(Ordering::Relaxed))) }
        }
        fn read(&self, _space: &str, _key: &str) -> Variant<'static> {
            Variant::Variant(Box::new(Variant::U32(self.value.load(Ordering::Relaxed))))
        }
    }

    struct Test {
        bus: TestBus,
        engine: Arc<Engine>,
        value: Arc<AtomicU32>,
        asked: Arc<AtomicUsize>,
        appearance: Arc<Appearance>,
    }

    fn theme(auto: bool) -> Config {
        Config { theme: Theme { follows: Follows { desktop: auto, ..Follows::default() }, ..Theme::default() }, ..Config::default() }
    }

    impl Test {
        fn new() -> Test {
            let bus = TestBus::start();
            let buses = Buses { patience: Duration::from_millis(300), ..bus.buses() };
            let appearance = Arc::new(Appearance::new(&buses));
            let (engine, _) = Engine::new(theme(false), Arc::new(Memory::default()), vec![appearance.clone()]);
            Test { bus, engine, value: Arc::default(), asked: Arc::default(), appearance }
        }
        fn portal(&self, old: bool, slow: Duration) -> Connection {
            let portal = Portal { value: self.value.clone(), asked: self.asked.clone(), old, slow };
            self.bus.serve(PORTAL.0, PORTAL.1, portal)
        }
        fn change(&self, portal: &Connection, value: u32) {
            self.value.store(value, Ordering::Relaxed);
            let body = (WHAT.0, WHAT.1, Variant::U32(value));
            zbus::block_on(portal.emit_signal(None::<&str>, PORTAL.1, PORTAL.2, "SettingChanged", &body)).unwrap();
        }
        fn until(&self, what: &str, done: impl Fn(&Test) -> bool) {
            let start = Instant::now();
            while !done(self) {
                assert!(start.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn light(&self, light: bool) {
            self.until(&format!("light: {light}"), |t| t.engine.around().light == light);
        }
        fn listens(&self) -> bool {
            self.appearance.listening.lock().unwrap().as_ref().is_some_and(|l| !l.is_closed())
        }
        fn connections(&self, bus: &Connection) -> usize {
            let dbus = "org.freedesktop.DBus";
            let answer = zbus::block_on(bus.call_method(Some(dbus), "/org/freedesktop/DBus", Some(dbus), "ListNames", &())).unwrap();
            answer.body().deserialize::<Vec<String>>().unwrap().len()
        }
        fn asked(&self) -> usize {
            self.asked.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn follows_the_portal_only_while_the_theme_wants_it() {
        let t = Test::new();
        let portal = t.portal(false, Duration::ZERO);
        t.value.store(2, Ordering::Relaxed);
        assert!(!t.listens());
        t.engine.set_config(theme(true));
        t.light(true);
        t.change(&portal, 1);
        t.light(false);
        t.change(&portal, 2);
        t.light(true);
        // No wish at all is dark, as the launcher is without any settings.
        t.change(&portal, 0);
        t.light(false);
        assert_eq!(t.asked(), 1, "a change says what is new, so nobody asks");
        // Another setting changes: it is still the same thread.
        t.engine.set_config(Config { results: 3, ..theme(true) });
        t.change(&portal, 2);
        t.light(true);
        assert_eq!(t.asked(), 1);
        // Another theme: it isn't told any more, and nobody listens.
        let connected = t.connections(&portal);
        t.engine.set_config(theme(false));
        t.until("the thread ends, and its connection", |t| t.connections(&portal) < connected);
        t.change(&portal, 1);
        assert!(t.engine.around().light && !t.listens());
        // Chosen again: it asks what is true now.
        t.engine.set_config(theme(true));
        t.light(false);
    }

    #[test]
    fn a_portal_that_is_missing_old_or_restarted() {
        let t = Test::new();
        t.engine.set_config(theme(true));
        t.value.store(2, Ordering::Relaxed);
        // It comes only now, and knows only the old function.
        let first = t.portal(true, Duration::ZERO);
        t.light(true);
        // It is gone: everything stays.
        drop(first);
        let second = t.portal(false, Duration::ZERO);
        t.until("it asks the new one", |t| t.asked() >= 2);
        assert!(t.engine.around().light);
        drop(second);
        t.value.store(1, Ordering::Relaxed);
        let _third = t.portal(false, Duration::ZERO);
        t.light(false);
        assert!(t.listens());
    }

    #[test]
    fn a_slow_portal_and_no_bus() {
        let t = Test::new();
        t.value.store(2, Ordering::Relaxed);
        // Slower than the patience: it is asked a few times, and nobody waits for it.
        let _portal = t.portal(false, Duration::from_millis(500));
        let start = Instant::now();
        t.engine.set_config(theme(true));
        assert!(start.elapsed() < Duration::from_millis(200));
        t.until("it asks again", |t| t.asked() >= 2);
        assert_eq!(t.engine.around(), Around::default(), "nobody knows yet");
        t.until("it gives up", |t| t.engine.around().known);
        assert!(!t.engine.around().light);
        let nowhere = Arc::new(Appearance::new(&Buses { session: None, system: None, patience: Duration::from_secs(5) }));
        let (engine, _) = Engine::new(theme(true), Arc::new(Memory::default()), vec![nowhere]);
        t.until("nobody will ever say it", |_| engine.around().known);
        assert_eq!(engine.around(), Around { known: true, ..Around::default() });
    }

    #[test]
    fn what_portals_say() {
        let of = |v: Variant| read(&v);
        assert_eq!(
            [of(Variant::U32(0)), of(Variant::U32(1)), of(Variant::U32(2)), of(Variant::U32(9))],
            [false, false, true, false].map(Some)
        );
        assert_eq!(of(Variant::Variant(Box::new(Variant::U32(2)))), Some(true));
        assert_eq!([of(Variant::Bool(true)), of(Variant::Str("light".into()))], [None, None]);
        // The name says which one it is, and the theme says that it follows.
        let mut all = Theme::built_in();
        following(&mut all, &Around { light: true, known: true, wallpaper: None });
        assert!(all.iter().any(|t| t.name == "gruvbox-auto" && t.light && t.follows.desktop));
    }
}
