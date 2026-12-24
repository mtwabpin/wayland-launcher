//! Milestone 0: can GPUI Kit carry this launcher? One panel in a layer-shell window, and benches around it.
//! The same source is built on standard GPUI and on GPUI Fast.

mod args;
mod card;
#[cfg(feature = "fast")]
mod dmabuf;
// Only GPUI Fast can take a texture without a copy.
#[cfg_attr(not(feature = "fast"), allow(dead_code))]
mod gl;
mod log_view;
mod panel;
mod stats;

use args::{Args, Bench, Frame, Keyboard};
use gpui_kit::{
    component::{Theme, ThemeMode},
    layer_shell::{Anchor as Edge, KeyboardInteractivity, Layer, LayerShellOptions},
    prelude::*,
    *,
};
use panel::{Dismiss, HEIGHT, Panel, WIDTH};
use std::{cell::RefCell, rc::Rc, sync::OnceLock, time::Duration};

#[cfg(all(feature = "standard", feature = "fast"))]
compile_error!("pick one backend: --features standard or --features fast");

const BACKEND: &str = if GPUI_FAST { "fast" } else { "standard" };
/// The shadow frame that the root view of GPUI Kit draws around every client-decorated window.
const KIT_SHADOW: f32 = 20.;

static BIRTH: OnceLock<u64> = OnceLock::new();

/// Ends the process at once. A plain `exit` runs Mesa's clean-up while its threads still draw, which now and then crashes.
fn leave() -> ! {
    // SAFETY: always sound. Standard output is line-buffered, so nothing is lost.
    unsafe { libc::_exit(0) }
}

/// Milliseconds since the process was started, by the clock of whoever started it if they passed it on.
fn age() -> f64 {
    (stats::now_ns() - BIRTH.get().copied().unwrap_or_default()) as f64 / 1e6
}

pub fn event(args: &Args, text: &str) {
    if !args.quiet {
        println!("event {:.1} {text}", age());
    }
}

/// Steps on the way to the first frame of a window, as `(name, ms since the process started)`.
type Steps = Rc<RefCell<Vec<(&'static str, f64)>>>;

fn mark(steps: &Steps, name: &'static str) {
    steps.borrow_mut().push((name, age()));
}

fn main() -> anyhow::Result<()> {
    let entered = stats::now_ns();
    let birth = std::env::var("UI_T0").ok().and_then(|v| v.parse().ok()).unwrap_or(entered);
    let _ = BIRTH.set(birth);
    let args = Rc::new(Args::parse()?);

    // The way out that a hang can't block: another thread, and no clean-up.
    let limit = Duration::from_secs_f32(args.seconds);
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        println!("time is up after {limit:?}");
        leave();
    });

    let steps: Steps = Rc::default();
    mark(&steps, "main");
    let app = application().with_assets(assets::Assets).with_quit_mode(QuitMode::Explicit);
    mark(&steps, "platform");
    app.run(move |cx| {
        mark(&steps, "event_loop");
        init(cx);
        mark(&steps, "kit_init");
        look(&args, cx);
        cx.bind_keys([KeyBinding::new("escape", Dismiss, Some("Launcher"))]);
        let entries = Rc::new((0..args.log).map(log_view::entry).collect::<Vec<_>>());
        mark(&steps, "theme_and_log");
        cx.spawn(async move |cx| {
            if let Err(error) = run(args, entries, steps, cx).await {
                eprintln!("error: {error:#}");
                std::process::exit(1);
            }
        })
        .detach();
    });
    Ok(())
}

fn look(args: &Args, cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        let bg: Hsla = rgb(0x1d2021).into();
        let (surface, fg, dim, accent): (Hsla, Hsla, Hsla, Hsla) =
            (rgb(0x3c3836).into(), rgb(0xfbf1c7).into(), rgb(0xbdae93).into(), rgb(log_view::ACCENT).into());
        let line = fg.opacity(0.12);
        theme.colors.background = bg.opacity(args.glass / 100.);
        theme.colors.foreground = fg;
        theme.colors.muted_foreground = dim;
        theme.colors.secondary = surface;
        theme.colors.border = line;
        theme.colors.window_border = fg.opacity(0.16);
        theme.colors.popover = bg;
        theme.colors.popover_foreground = fg;
        theme.colors.accent = surface;
        theme.colors.accent_foreground = fg;
        theme.colors.caret = accent;
        theme.colors.primary = accent;
        theme.colors.scrollbar = transparent_black();
        theme.colors.scrollbar_thumb = surface;
        theme.tokens = (&theme.colors).into();
        theme.window_radius = px(16.);
        theme.font_family = "Fira Sans".into();
        theme.mono_font_family = "Iosevka".into();
        theme.font_size = px(15.);
        if !args.blink {
            theme.cursor_blink = component::input::CursorBlink::steady();
        }
    });
    #[cfg(feature = "fast")]
    base::set_popups_beyond_window(!args.popups_inside, cx);
}

struct Opened {
    window: AnyWindowHandle,
    panel: Entity<Panel>,
}

/// Opens the panel and returns once the compositor has asked for the frame after the first one,
/// which is the sign that the first one was shown.
async fn open(args: &Rc<Args>, entries: &Rc<Vec<log_view::Entry>>, steps: &Steps, cx: &mut AsyncApp) -> anyhow::Result<Opened> {
    let (shown, wait) = futures_channel();
    let task = cx.update(|cx| {
        mark(steps, "open_called");
        // Standard GPUI adds the Kit's shadow frame to the size it asked for, GPUI Fast doesn't.
        let placed = args.frame == Frame::Placed;
        let extra = if GPUI_FAST && placed { 2. * KIT_SHADOW } else { 0. };
        // So standard GPUI ends up half a frame too far right and down, unless we do the centering ourselves.
        let screen = args.screen.map(|(w, h)| size(px(w), px(h)));
        let screen = screen.or_else(|| cx.displays().first().map(|display| display.bounds().size)).filter(|_| placed && !GPUI_FAST);
        let margin = |whole: Pixels, panel: f32| (whole - px(panel)) / 2. - px(KIT_SHADOW);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(WIDTH + extra), px(HEIGHT + extra)),
            })),
            titlebar: None,
            is_resizable: false,
            // GPUI draws unfocused windows at 30 fps by default.
            inactive_frame_interval: None,
            window_background: if args.blur { WindowBackgroundAppearance::Blurred } else { WindowBackgroundAppearance::Transparent },
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "launcher-spike".into(),
                layer: Layer::Overlay,
                // No edge at all: the compositor centers the window.
                anchor: if screen.is_some() { Edge::TOP | Edge::LEFT } else { Edge::empty() },
                margin: screen.map(|screen| (margin(screen.height, HEIGHT), px(0.), px(0.), margin(screen.width, WIDTH))),
                keyboard_interactivity: match args.keyboard {
                    Keyboard::None => KeyboardInteractivity::None,
                    Keyboard::OnDemand => KeyboardInteractivity::OnDemand,
                    Keyboard::Exclusive => KeyboardInteractivity::Exclusive,
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        let (args, entries, steps) = (args.clone(), entries.clone(), steps.clone());
        gpui_kit::open_window(options, cx, move |window, cx| {
            mark(&steps, "window_and_gpu");
            let configured = steps.clone();
            // The first callback runs when the compositor has configured the window, just before the first real frame.
            window.on_next_frame(move |window, _| {
                mark(&configured, "configured");
                window.on_next_frame(move |_, _| {
                    mark(&configured, "shown");
                    shown();
                });
            });
            let panel = cx.new(|cx| Panel::new(&args, entries, window, cx));
            mark(&steps, "panel_built");
            panel
        })
    });
    let (window, panel) = task.await?;
    mark(steps, "first_draw_before_configure");
    wait.await;
    Ok(Opened { window, panel })
}

/// A one-shot signal without another crate.
fn futures_channel() -> (impl FnOnce() + 'static, impl Future<Output = ()>) {
    let state: Rc<RefCell<(bool, Option<std::task::Waker>)>> = Rc::default();
    let sender = state.clone();
    let send = move || {
        let mut state = sender.borrow_mut();
        state.0 = true;
        if let Some(waker) = state.1.take() {
            waker.wake();
        }
    };
    let wait = std::future::poll_fn(move |context| {
        let mut state = state.borrow_mut();
        if state.0 {
            return std::task::Poll::Ready(());
        }
        state.1 = Some(context.waker().clone());
        std::task::Poll::Pending
    });
    (send, wait)
}

async fn run(args: Rc<Args>, entries: Rc<Vec<log_view::Entry>>, steps: Steps, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let opened = open(&args, &entries, &steps, cx).await?;
    let sleep = |cx: &AsyncApp, time: Duration| cx.background_executor().timer(time);
    if !args.quiet {
        println!("backend {BACKEND} pid {}", std::process::id());
        for (name, at) in steps.borrow().iter() {
            println!("step {at:.1} {name}");
        }
        opened.window.update(cx, |_, window, cx| {
            println!(
                "window {:?} viewport {:?} scale {} refresh {:?} displays {:?}",
                window.bounds(),
                window.viewport_size(),
                window.scale_factor(),
                window.refresh_interval(cx),
                cx.displays().iter().map(|d| d.bounds()).collect::<Vec<_>>()
            );
        })?;
    }
    let pid = std::process::id() as i32;
    match args.bench {
        Bench::Startup => {
            let at = steps.borrow().last().map_or(f64::NAN, |(_, at)| *at);
            println!("first_frame_ms {at:.1}");
            leave();
        }
        Bench::Reopen => {
            let mut times = Vec::new();
            let mut last = opened;
            let mut settled = stats::Memory::default();
            for run in 0..args.runs {
                if run == 5 {
                    settled = stats::memory(pid);
                }
                last.window.update(cx, |_, window, _| window.remove_window())?;
                drop(last.panel);
                sleep(cx, Duration::from_millis(250)).await;
                let steps: Steps = Rc::default();
                last = open(&args, &entries, &steps, cx).await?;
                let steps = steps.borrow();
                let at = |name: &str| steps.iter().find(|(n, _)| *n == name).map_or(f64::NAN, |(_, at)| *at);
                let start = at("open_called");
                println!(
                    "reopen total={:.1} window={:.1} panel={:.1} first_draw={:.1} configured={:.1}",
                    at("shown") - start,
                    at("window_and_gpu") - start,
                    at("panel_built") - start,
                    at("first_draw_before_configure") - start,
                    at("configured") - start
                );
                times.push(at("shown") - start);
                sleep(cx, Duration::from_millis(150)).await;
            }
            println!("reopen_ms {}", stats::summary(&times));
            println!(
                "reopen_own_mib {:.1} after 5, {:.1} after {}",
                settled.own as f64 / 1024.,
                stats::memory(pid).own as f64 / 1024.,
                args.runs
            );
            leave();
        }
        Bench::Scroll | Bench::Wheel | Bench::Card => {
            let frames = opened.panel.read_with(cx, |panel, _| panel.frames.clone());
            sleep(cx, args.warmup()).await;
            if args.bench == Bench::Scroll {
                opened.window.update(cx, |_, window, cx| Panel::tick(&opened.panel, window, cx))?;
                sleep(cx, Duration::from_millis(200)).await;
            }
            *frames.borrow_mut() = Default::default();
            let skip = opened.panel.read_with(cx, |panel, cx| panel.card.as_ref().map_or(0, |card| card.read(cx).costs.at.len()));
            let (cpu, gpu, wall) = (stats::cpu_time(pid), stats::gpu(pid), stats::now_ns());
            let before = stats::memory(pid);
            let rest = (args.seconds as f64 - age() / 1e3 - 0.4).max(0.5);
            sleep(cx, Duration::from_secs_f64(rest)).await;
            let seconds = (stats::now_ns() - wall) as f64 / 1e9;
            let cpu = (stats::cpu_time(pid) - cpu).as_secs_f64();
            let gpu = (stats::gpu(pid).gfx - gpu.gfx).as_secs_f64();
            let after = stats::memory(pid);
            let frames = frames.borrow();
            let refresh = opened
                .window
                .update(cx, |_, window, cx| window.refresh_interval(cx))?
                .unwrap_or(Duration::from_micros(16_667))
                .as_secs_f64()
                * 1e3;
            let card = opened.panel.read_with(cx, |panel, cx| {
                panel.card.as_ref().map(|card| {
                    let card = card.read(cx);
                    (card.report(skip), card.costs.at[skip.min(card.costs.at.len())..].to_vec())
                })
            });
            let at = match (args.bench, &card) {
                (Bench::Scroll, _) => &frames.ticks,
                (Bench::Card, Some((_, at))) => at,
                _ => &frames.draws,
            };
            let expected = if args.bench == Bench::Card { 1e3 / args.fps as f64 } else { refresh };
            // Pauses between separate wheel strokes aren't missed frames.
            let gaps: Vec<f64> =
                at.windows(2).map(|w| (w[1] - w[0]) as f64 / 1e6).filter(|gap| args.bench != Bench::Wheel || *gap < 150.).collect();
            let missed: f64 = gaps.iter().map(|gap| (gap / expected).round().max(1.) - 1.).sum();
            let n = (at.len().max(1)) as f64;
            println!("seconds {seconds:.1} refresh_ms {refresh:.2} expected_ms {expected:.2}");
            println!("interval_ms {} missed={missed:.0}", stats::summary(&gaps));
            println!("log_draw_ms {}", stats::summary(&frames.draw_ms));
            println!("cpu_percent {:.1} cpu_ms_per_frame {:.2}", cpu / seconds * 100., cpu * 1e3 / n);
            println!("gpu_percent {:.1} gpu_ms_per_frame {:.2}", gpu / seconds * 100., gpu * 1e3 / n);
            println!("own_mib {:.0} -> {:.0}", before.own as f64 / 1024., after.own as f64 / 1024.);
            if let Some((report, _)) = card {
                println!("{report}");
            }
            leave();
        }
        Bench::None => {
            if args.hidden {
                sleep(cx, args.warmup()).await;
                opened.window.update(cx, |_, window, _| window.remove_window())?;
                drop(opened);
                event(&args, "hidden");
            } else if args.fit {
                sleep(cx, args.warmup()).await;
                for height in [300., 460., HEIGHT] {
                    let extra = if GPUI_FAST { 2. * KIT_SHADOW } else { 0. };
                    opened.window.update(cx, |_, window, _| window.resize(size(px(WIDTH + extra), px(height + extra))))?;
                    event(&args, &format!("resized to {height}"));
                    sleep(cx, Duration::from_secs(1)).await;
                }
            }
            std::future::pending::<()>().await;
        }
    }
    Ok(())
}
