//! The window of the launcher. Resident: it waits without a window until it is asked to show one.
mod dialog;
mod examples;
mod folded;
mod home;
mod icons;
mod keys;
mod letters;
mod log;
mod look;
mod menu;
mod page;
mod panel;
mod queue;
#[cfg(debug_assertions)]
mod sample;
mod search;
mod short;
mod status;
mod steady;
mod trouble;
mod untold;
mod wanted;
mod wayland;

use gpui_kit::{Application, QuitMode, layer_shell::KeyboardInteractivity, prelude::*};
use icons::Icons;
use keys::{Found, Keys};
use launcher_core::{Engine, Event, NAME, config::Apps};
use panel::Panel;
use std::io::Write;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;
use wanted::Wanted;

struct Args {
    show: bool,
    seconds: Option<f32>,
    keyboard: Option<KeyboardInteractivity>,
    /// For tests: made-up apps with the icons in this folder, and no socket.
    #[cfg(debug_assertions)]
    sample: Option<std::path::PathBuf>,
    /// For tests: the window's thread hangs after so many seconds.
    #[cfg(debug_assertions)]
    hang: Option<f32>,
    /// For tests: every window waits so many milliseconds before it is on the screen, and again before it takes the keyboard over, as on a busy computer.
    /// So does the start with `--show` before the first one, and a window in which F12 is pressed.
    #[cfg(debug_assertions)]
    slow: u64,
    /// For tests: the connection to the compositor ends after so many seconds.
    #[cfg(debug_assertions)]
    lose: Option<f32>,
}

fn args() -> Result<Args, String> {
    let mut out = Args {
        show: false,
        seconds: None,
        keyboard: None,
        #[cfg(debug_assertions)]
        sample: None,
        #[cfg(debug_assertions)]
        hang: None,
        #[cfg(debug_assertions)]
        slow: 0,
        #[cfg(debug_assertions)]
        lose: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--show" => out.show = true,
            "--seconds" => out.seconds = Some(value()?.parse().map_err(|_| "--seconds needs a number")?),
            "--keyboard" => {
                out.keyboard = Some(match value()?.as_str() {
                    "exclusive" => KeyboardInteractivity::Exclusive,
                    "on-demand" => KeyboardInteractivity::OnDemand,
                    "none" => KeyboardInteractivity::None,
                    other => return Err(format!("--keyboard can be exclusive, on-demand or none, not {other}")),
                })
            }
            #[cfg(debug_assertions)]
            "--hang" => out.hang = Some(value()?.parse().map_err(|_| "--hang needs a number")?),
            #[cfg(debug_assertions)]
            "--slow" => out.slow = value()?.parse().map_err(|_| "--slow needs a number")?,
            #[cfg(debug_assertions)]
            "--lose" => out.lose = Some(value()?.parse().map_err(|_| "--lose needs a number")?),
            #[cfg(debug_assertions)]
            "--sample" => out.sample = Some(value()?.into()),
            other => return Err(format!("unknown flag {other}. There are --show, --seconds N and --keyboard exclusive|on-demand|none")),
        }
    }
    Ok(out)
}

/// Ends at once. A plain `exit` runs Mesa's clean-up while its threads still draw, which now and then crashes.
pub fn leave(code: i32) -> ! {
    // SAFETY: always sound.
    unsafe { libc::_exit(code) }
}

/// Ends with an error, so that whoever started us can do it again.
fn lost(panel: &Panel) {
    let why = panel.wayland.as_ref().and_then(|w| w.complaint()).map(|w| format!(": {w}")).unwrap_or_default();
    launcher_core::complain(format!("the connection to the compositor has ended{why}"));
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(10));
        leave(1)
    });
    panel.engine.end();
    leave(1)
}

type Started = (Arc<Engine>, async_channel::Receiver<Event>);

fn start(args: &Args) -> Started {
    #[cfg(debug_assertions)]
    if let Some(icons) = &args.sample {
        return sample::start(icons.clone());
    }
    let _ = args;
    launcher_assembly::start().unwrap_or_else(|e| {
        launcher_core::complain(e);
        leave(1) // The keyboard's thread runs already, and `exit` may wait for it.
    })
}

fn main() {
    // A layer window gets the focus without it, and programs we start must not inherit it.
    // SAFETY: no other thread is running yet.
    unsafe { std::env::remove_var("XDG_ACTIVATION_TOKEN") };
    // Whoever started us may ignore the end of its children. We want to know how ours ended.
    // SAFETY: the default action needs no function of ours.
    unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
    let args = args().unwrap_or_else(|e| {
        launcher_core::complain(e);
        std::process::exit(2)
    });
    // For tests: a thread of its own ends the program even when the window hangs.
    if let Some(seconds) = args.seconds {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f32(seconds.clamp(0., 1e6)));
            leave(0)
        });
    }
    // First of all, because the user may be typing already.
    let (found, finds) = async_channel::unbounded();
    let known = Arc::new(OnceLock::<Arc<Engine>>::new());
    let own = known.clone();
    let first_text = found.clone();
    let found = move |f: Found| {
        // Said here, because the window may still be busy opening: a page that comes now mustn't take the rest of the word.
        if let (Found::Key(..), Some(engine)) = (&f, own.get()) {
            engine.typed();
        }
        drop(found.try_send(f))
    };
    let keys = match args.keyboard {
        None | Some(KeyboardInteractivity::Exclusive) => Keys::start(found),
        _ => None,
    };
    let wanted = Arc::new(Wanted::new(args.show));
    let first = wanted.now(); // Later it can have changed: events come from another thread.
    if args.show
        && let Some(keys) = &keys
    {
        keys.grab(first, false);
        // Whoever started us types as soon as we listen.
        let (ready, wait) = std::sync::mpsc::sync_channel(1);
        keys.ready(ready);
        let _ = wait.recv_timeout(Duration::from_millis(200));
    }
    let (engine, reports) = start(&args);
    let _ = known.set(engine.clone());
    let (icons, news) = Icons::new();
    let events = on_time(reports, engine.clone(), wanted.clone(), keys.clone(), first_text, icons.clone());
    let keyboard = args.keyboard.unwrap_or(if keys.is_some() { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::OnDemand });
    let (platform, redraw) = letters::platform();
    let app = Application::with_platform(platform).with_assets(look::Assets).with_quit_mode(QuitMode::Explicit);
    app.run(move |cx| {
        gpui_kit::init(cx);
        look::fonts(cx);
        look::apply(&engine.config(), cx);
        let panel = cx.new(|cx| Panel::new(engine, keyboard, keys, finds.clone(), wanted, icons, cx));
        #[cfg(debug_assertions)]
        if args.show && args.slow > 0 {
            trace("held back before the first window");
            std::thread::sleep(Duration::from_millis(args.slow));
        }
        if args.show {
            panel::show(&panel, first, None, cx);
        } else {
            panel::warm_up(&panel, cx);
        }
        #[cfg(debug_assertions)]
        panel.update(cx, |p, _| p.slow = Duration::from_millis(args.slow));
        #[cfg(debug_assertions)]
        if let Some(seconds) = args.hang {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                std::thread::sleep(Duration::from_secs(3600));
            })
            .detach();
        }
        #[cfg(debug_assertions)]
        if let Some(seconds) = args.lose {
            let panel = panel.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                cx.update(|cx| panel.read(cx).wayland.iter().for_each(|w| w.lose()));
            })
            .detach();
        }
        // Every other end goes through `leave`. Here GPUI has stopped by itself, because the compositor is gone or has closed our connection.
        // What GPUI cleans up next would still use it, and crash.
        let last = panel.clone();
        cx.on_app_quit(move |cx| {
            lost(last.read(cx));
            async {}
        })
        .detach();
        let drawing = panel.clone();
        cx.spawn(async move |cx| {
            while let Ok(()) = news.recv().await {
                while news.try_recv().is_ok() {} // One new frame for all of them.
                cx.update(|cx| drawing.update(cx, |_, cx| cx.notify()));
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Ok(()) = redraw.recv().await {
                cx.update(letters::again);
            }
        })
        .detach();
        let typing = panel.clone();
        cx.spawn(async move |cx| {
            while let Ok(found) = finds.recv().await {
                cx.update(|cx| panel::found(&typing, found, cx));
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Some(first) = events.next().await {
                // Everything that is waiting, for one frame.
                let mut next = Some(first);
                while let Some((turn, event)) = next {
                    if let Event::Quit = event {
                        cx.update(|cx| panel::event(&panel, turn, Event::Hide, cx));
                        cx.update(|cx| panel.update(cx, |p, _| p.over()));
                        let engine = cx.update(|cx| panel.read(cx).engine.clone());
                        cx.background_executor().spawn(async move { engine.end() }).await;
                        leave(0)
                    }
                    // Keys that this window got while it was busy may still wait behind this, although they were typed first. They would be lost with the
                    // window, or an Enter would be for a new text. One round of GPUI's loop brings them.
                    let last = match event {
                        Event::Hide | Event::Show { text: Some(_), .. } => cx.update(|cx| panel.read(cx).window_there()),
                        Event::Config(_) => cx.update(|cx| panel.read(cx).moves()),
                        _ => false,
                    };
                    if last {
                        cx.background_executor().timer(Duration::from_millis(1)).await;
                    }
                    cx.update(|cx| panel::event(&panel, turn, event, cx));
                    next = events.now();
                }
            }
            leave(0)
        })
        .detach();
    });
}

/// Looks at the events on a thread of its own before the window gets them, so that a busy window can't delay taking the keyboard.
/// Toggle becomes Show or Hide on the way, and Reveal becomes Show.
fn on_time(
    events: async_channel::Receiver<Event>,
    engine: Arc<Engine>,
    wanted: Arc<Wanted>,
    keys: Option<Keys>,
    finds: async_channel::Sender<Found>,
    icons: Icons,
) -> queue::Receiver {
    let (to, out) = queue::new(engine.unseen());
    let mut place = engine.config().window.place;
    std::thread::spawn(move || {
        while let Ok(event) = events.recv_blocking() {
            if let Event::Ready(done) = event {
                keys.iter().for_each(|k| k.ready(done.clone()));
                continue;
            }
            let (event, turn, change) = wanted::decide(event, &wanted, &engine, &mut place);
            let event = match event {
                // Among the keys, as long as they come this way. What is typed before it stays before it, and what is typed after it behind it.
                Event::Show { token, text: Some(text) } if change || keys.as_ref().is_some_and(|k| k.hears(turn)) => {
                    let _ = finds.try_send(Found::Text(turn, text));
                    Event::Show { token, text: None }
                }
                other => other,
            };
            if let Event::Quit = event {
                // Also when the window hangs. If there is no room for this thread, the event still goes on, and a window that works ends.
                let _ = std::thread::Builder::new().spawn(|| {
                    std::thread::sleep(Duration::from_secs(10));
                    leave(1)
                });
            }
            if change {
                let show = wanted::is_there(turn);
                trace(&format!("{} {turn}", if show { "show" } else { "hide" }));
                match &keys {
                    Some(keys) if show => keys.grab(turn, matches!(event, Event::Config(_))),
                    Some(keys) => keys.release(turn),
                    None => {}
                }
            }
            if let Event::Results { search, items, .. } = &event {
                icons.prepare(*search, items, engine.config().window.apps != Apps::Off);
            }
            if !to.send(turn, event) {
                return;
            }
        }
    });
    out
}

/// With LAUNCHER_TRACE in the environment (or whatever the name is by then): what happens when, in milliseconds, and how much processor
/// time this thread has used, which says more on a busy machine.
pub fn trace(what: &str) {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os(format!("{}_TRACE", NAME.to_uppercase())).is_some());
    if *ON {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_micros() % 1_000_000_000;
        // SAFETY: a valid pointer, and all-zero is a valid `timespec`.
        let used = unsafe {
            let mut used: libc::timespec = std::mem::zeroed();
            libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut used);
            used
        };
        let used = used.tv_sec as f64 * 1000. + used.tv_nsec as f64 / 1e6;
        let _ = writeln!(std::io::stderr(), "{:10.2} {used:8.2} {what}", now as f64 / 1000.);
    }
}

/// With LAUNCHER_TRACE=keys, also who hears which key. Not in a program that somebody uses, or it would write down what they type.
pub fn trace_key(_who: &str, _key: &gpui_kit::Keystroke) {
    #[cfg(debug_assertions)]
    if std::env::var(format!("{}_TRACE", NAME.to_uppercase())).is_ok_and(|v| v == "keys") {
        trace(&format!("{_who} hears {}", _key.key));
    }
}

#[cfg(test)]
mod tests {
    use crate::keys::Found;
    use launcher_core::{Engine, Event, store::Memory};
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    use std::process::Command;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// Runs itself again as a process of its own, because it changes a limit.
    #[test]
    fn quitting_without_room_for_a_thread() {
        if std::env::var_os("ALONE").is_none() {
            let mut me = Command::new(std::env::current_exe().unwrap());
            let out = me.args(["tests::quitting_without_room_for_a_thread", "--exact", "--nocapture"]).env("ALONE", "1").output().unwrap();
            let said = [out.stdout, out.stderr].map(|s| String::from_utf8_lossy(&s).into_owned()).concat();
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        let (engine, _reports) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let (send, reports) = async_channel::unbounded();
        let events = super::on_time(reports, engine, Arc::default(), None, async_channel::unbounded().0, super::Icons::new().0);
        setrlimit(Resource::Nproc, Rlimit { current: Some(1), ..getrlimit(Resource::Nproc) }).unwrap();
        assert!(std::thread::Builder::new().spawn(|| ()).is_err(), "the test itself doesn't work here");
        send.send_blocking(Event::Quit).unwrap();
        let start = Instant::now();
        while !matches!(events.now(), Some((_, Event::Quit))) {
            assert!(start.elapsed() < Duration::from_secs(5), "the window never hears that it shall end");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn text_for_a_new_window_goes_the_way_of_the_keys() {
        let (engine, _reports) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![]);
        let ((send, reports), (found, finds)) = (async_channel::unbounded(), async_channel::unbounded());
        let events = super::on_time(reports, engine, Arc::default(), None, found, super::Icons::new().0);
        // The turn, the text that comes with the event, and the one that comes with the keys.
        let show = |text: &str| {
            send.send_blocking(Event::Show { token: None, text: Some(text.into()) }).unwrap();
            let start = Instant::now();
            loop {
                if let Some((turn, Event::Show { text, .. })) = events.now() {
                    let first = finds.try_recv().ok().map(|f| if let Found::Text(turn, text) = f { (turn, text) } else { panic!("a key") });
                    return (turn, text, first);
                }
                assert!(start.elapsed() < Duration::from_secs(5), "nothing comes");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        assert_eq!(show("a"), (1, None, Some((1, "a".into()))));
        assert_eq!(show("b"), (1, Some("b".into()), None), "without `keys` nothing says that this one hasn't the keyboard yet");
        send.send_blocking(Event::Hide).unwrap();
        assert_eq!(show("c"), (3, None, Some((3, "c".into()))));
    }
}
