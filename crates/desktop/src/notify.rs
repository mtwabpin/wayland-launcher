//! Desktop notifications, over org.freedesktop.Notifications.
use crate::bus::Buses;
use launcher_core::entry::clean;
use launcher_core::{NAME, complain};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::mpsc::{SyncSender, sync_channel};
use zbus::Variant;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// More than this at once is a plugin gone wild.
const WAITING: usize = 20;

/// Shows a desktop notification, soon. Never waits: without a notification server it writes a line to stderr instead. The system keeps such
/// lines, so they don't say what the notification was about.
pub fn notify(title: &str, text: &str) {
    static QUEUE: OnceLock<SyncSender<(String, String)>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (queue, waiting) = sync_channel::<(String, String)>(WAITING);
        let work = move || {
            for (title, text) in waiting {
                if let Err(e) = show(&Buses::current(), &title, &text) {
                    complain(format!("can't show a notification: {e}"));
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("notify".into()).spawn(work) {
            complain(format!("can't show notifications: {e}"));
        }
        queue
    });
    if queue.try_send((title.into(), text.into())).is_err() {
        complain("too many notifications at once, one is left out");
    }
}

fn show(buses: &Buses, title: &str, text: &str) -> zbus::Result<()> {
    let title = shorten(&clean(title), 200);
    let text = shorten(&text.lines().map(clean).collect::<Vec<_>>().join("\n"), 2000);
    buses.on_session(async |bus| {
        let can: Vec<String> = bus.call((SERVICE, PATH, SERVICE), "GetCapabilities", &()).await?;
        // Where the server understands markup, "a < b" would otherwise lose its end.
        let text = if can.iter().any(|c| c == "body-markup") { escape(&text) } else { text };
        let (actions, hints) = (Vec::<&str>::new(), HashMap::<&str, Variant>::new());
        let (replaces, icon, server_decides) = (0u32, "", -1i32);
        let body = (NAME, replaces, icon, title.as_str(), text.as_str(), actions, hints, server_decides);
        bus.call::<_, u32>((SERVICE, PATH, SERVICE), "Notify", &body).await.map(drop)
    })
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
mod tests {
    use super::*;
    use crate::testing::TestBus;
    use std::process::Command;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::{Duration, Instant};

    type Shown = (String, String, String, i32);

    struct Server {
        markup: bool,
        shown: Sender<Shown>,
        hangs: bool,
    }

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Server {
        fn get_capabilities(&self) -> Vec<&str> {
            if self.markup { vec!["body", "body-markup"] } else { vec!["body"] }
        }
        #[allow(clippy::too_many_arguments)]
        async fn notify(
            &self,
            app: String,
            _replaces: u32,
            _icon: String,
            title: String,
            text: String,
            _actions: Vec<String>,
            _hints: HashMap<String, zbus::OwnedVariant>,
            timeout: i32,
        ) -> u32 {
            if self.hangs {
                std::future::pending::<()>().await;
            }
            self.shown.send((app, title, text, timeout)).unwrap();
            1
        }
    }

    fn server(bus: &TestBus, markup: bool, hangs: bool) -> (zbus::Connection, Receiver<Shown>) {
        let (shown, seen) = channel();
        (bus.serve(SERVICE, PATH, Server { markup, shown, hangs }), seen)
    }

    #[test]
    fn arrives_as_it_was_written() {
        for (markup, text) in
            [(true, "1 &lt; 2 &amp; &lt;b&gt;bold&lt;/b&gt;\nsecond    line"), (false, "1 < 2 & <b>bold</b>\nsecond    line")]
        {
            let bus = TestBus::start();
            let (_server, seen) = server(&bus, markup, false);
            show(&bus.buses(), "Tea\u{0} is\n ready", "1 < 2 & <b>bold</b>\r\nsecond\tline\u{1b}\u{202e}").unwrap();
            assert_eq!(seen.recv().unwrap(), (NAME.into(), "Tea is ready".into(), text.into(), -1));
            show(&bus.buses(), "", &"ä".repeat(100_000)).unwrap();
            assert_eq!(seen.recv().unwrap().2.chars().count(), 2001);
        }
    }

    #[test]
    fn complaints_say_nothing_about_the_text() {
        const AGAIN: &str = "TEST_COMPLAINTS";
        if std::env::var_os(AGAIN).is_some() {
            (0..1000).for_each(|_| notify("xyzzy", "plugh"));
            return std::thread::sleep(Duration::from_millis(500));
        }
        // Another process, because the test program keeps this one's stderr.
        let mut again = Command::new(std::env::current_exe().unwrap());
        again.args(["--exact", "notify::tests::complaints_say_nothing_about_the_text", "--nocapture"]);
        let said = String::from_utf8(again.env(AGAIN, "").output().unwrap().stderr).unwrap();
        assert!(["can't show a notification: ", "too many"].iter().all(|part| said.contains(part)), "{said}");
        assert!(!["xyzzy", "plugh"].iter().any(|word| said.contains(word)), "{said}");
    }

    #[test]
    fn nobody_there() {
        let start = Instant::now();
        show(&Buses::current(), "a", "b").unwrap_err();
        let bus = TestBus::start();
        show(&bus.buses(), "a", "b").unwrap_err();
        let gone = Buses { session: Some("unix:path=/nowhere/bus".into()), ..bus.buses() };
        show(&gone, "a", "b").unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());

        let (_server, _seen) = server(&bus, false, true);
        let start = Instant::now();
        show(&Buses { patience: Duration::from_millis(200), ..bus.buses() }, "a", "b").unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        // The one for everybody else doesn't even wait for that.
        let start = Instant::now();
        (0..1000).for_each(|_| notify("a", "b"));
        assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
    }
}
