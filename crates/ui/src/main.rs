//! The window of the launcher. Resident: it waits without a window until it is asked to show one.
mod home;
mod icons;
mod log;
mod look;
mod panel;
mod wayland;

use gpui_kit::{QuitMode, layer_shell::KeyboardInteractivity, prelude::*};
use launcher_core::{Event, NAME};
use panel::Panel;
use std::time::Duration;

struct Args {
    show: bool,
    seconds: Option<f32>,
    keyboard: KeyboardInteractivity,
}

fn args() -> Result<Args, String> {
    let mut out = Args { show: false, seconds: None, keyboard: KeyboardInteractivity::OnDemand };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--show" => out.show = true,
            "--seconds" => out.seconds = Some(value()?.parse().map_err(|_| "--seconds needs a number")?),
            "--keyboard" => {
                out.keyboard = match value()?.as_str() {
                    "exclusive" => KeyboardInteractivity::Exclusive,
                    "on-demand" => KeyboardInteractivity::OnDemand,
                    "none" => KeyboardInteractivity::None,
                    other => return Err(format!("--keyboard can be exclusive, on-demand or none, not {other}")),
                }
            }
            other => return Err(format!("unknown flag {other}. There are --show, --seconds N and --keyboard exclusive|on-demand|none")),
        }
    }
    Ok(out)
}

/// Ends at once. A plain `exit` runs Mesa's clean-up while its threads still draw, which now and then crashes.
fn leave() -> ! {
    // SAFETY: always sound.
    unsafe { libc::_exit(0) }
}

fn main() {
    let args = args().unwrap_or_else(|e| {
        eprintln!("{NAME}: {e}");
        std::process::exit(2)
    });
    // For tests: a thread of its own ends the program even when the window hangs.
    if let Some(seconds) = args.seconds {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f32(seconds.clamp(0., 1e6)));
            leave()
        });
    }
    // A token for our first window. No program we start may use it a second time.
    // SAFETY: no other thread reads the environment yet.
    unsafe { std::env::remove_var("XDG_ACTIVATION_TOKEN") };
    let (engine, events) = launcher_app::start().unwrap_or_else(|e| {
        eprintln!("{NAME}: {e}");
        std::process::exit(1)
    });
    let app = gpui_kit::application().with_assets(look::Assets).with_quit_mode(QuitMode::Explicit);
    app.run(move |cx| {
        gpui_kit::init(cx);
        look::fonts(cx);
        look::apply(&engine.config(), cx);
        let panel = cx.new(|cx| Panel::new(engine.clone(), args.keyboard, cx));
        if args.show {
            panel::show(&panel, None, cx);
        }
        cx.spawn(async move |cx| {
            while let Ok(first) = events.recv().await {
                // Everything that is waiting, for one frame.
                let mut next = Some(first);
                while let Some(event) = next {
                    if let Event::Quit = event {
                        engine.end();
                        leave()
                    }
                    cx.update(|cx| panel::event(&panel, event, cx));
                    next = events.try_recv().ok();
                }
            }
            leave()
        })
        .detach();
    });
}
