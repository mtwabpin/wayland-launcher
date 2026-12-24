//! The window of the launcher. Resident: it waits without a window until it is asked to show one.
mod home;
mod icons;
mod log;
mod look;
mod panel;
#[cfg(debug_assertions)]
mod sample;
mod wayland;

use gpui_kit::{QuitMode, layer_shell::KeyboardInteractivity, prelude::*};
use launcher_core::{Engine, Event, NAME};
use panel::Panel;
use std::{sync::Arc, time::Duration};

struct Args {
    show: bool,
    seconds: Option<f32>,
    keyboard: KeyboardInteractivity,
    /// For tests: made-up apps with the icons in this folder, and no socket.
    #[cfg(debug_assertions)]
    sample: Option<std::path::PathBuf>,
}

fn args() -> Result<Args, String> {
    let mut out = Args {
        show: false,
        seconds: None,
        keyboard: KeyboardInteractivity::OnDemand,
        #[cfg(debug_assertions)]
        sample: None,
    };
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
            #[cfg(debug_assertions)]
            "--sample" => out.sample = Some(value()?.into()),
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

type Started = (Arc<Engine>, async_channel::Receiver<Event>);

fn start(args: &Args) -> Started {
    #[cfg(debug_assertions)]
    if let Some(icons) = &args.sample {
        return sample::start(icons.clone());
    }
    let _ = args;
    launcher_app::start().unwrap_or_else(|e| {
        eprintln!("{NAME}: {e}");
        std::process::exit(1)
    })
}

fn main() {
    // A layer window gets the focus without it, and programs we start must not inherit it.
    // SAFETY: no other thread is running yet.
    unsafe { std::env::remove_var("XDG_ACTIVATION_TOKEN") };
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
    let (engine, events) = start(&args);
    let app = gpui_kit::application().with_assets(look::Assets).with_quit_mode(QuitMode::Explicit);
    app.run(move |cx| {
        gpui_kit::init(cx);
        look::fonts(cx);
        look::apply(&engine.config(), cx);
        let panel = cx.new(|cx| Panel::new(engine, args.keyboard, cx));
        if args.show {
            panel::show(&panel, None, cx);
        }
        cx.spawn(async move |cx| {
            while let Ok(first) = events.recv().await {
                // Everything that is waiting, for one frame.
                let mut next = Some(first);
                while let Some(event) = next {
                    if let Event::Quit = event {
                        cx.update(|cx| panel::event(&panel, Event::Hide, cx));
                        let engine = cx.update(|cx| panel.read(cx).engine.clone());
                        cx.background_executor().spawn(async move { engine.end() }).await;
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
