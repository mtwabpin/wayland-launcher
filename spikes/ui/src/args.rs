//! Command line, by hand: a dozen flags don't need a crate.

use anyhow::{Context as _, Result, bail};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bench {
    None,
    /// Print the time to the first frame, then leave.
    Startup,
    /// Open and close the window again and again in one process.
    Reopen,
    /// Scroll the log a fixed distance per second.
    Scroll,
    /// Scroll events come from outside. Record the frames they cause.
    Wheel,
    /// Leave the live card running.
    Card,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardPath {
    /// Standard GPUI: a new image every frame, the old one dropped.
    Image,
    /// GPUI Fast: one texture, pixels uploaded into it.
    Dynamic,
    /// GPUI Fast: no pixels on the CPU, the GL texture is imported as a dmabuf.
    Dmabuf,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keyboard {
    None,
    OnDemand,
    Exclusive,
}

/// How the window deals with the shadow frame that GPUI Kit's root draws around every window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Frame {
    /// Ask for exactly the panel's size and let things fall as they may.
    Plain,
    /// Make room for the shadow and move the window so the panel sits where it should.
    Placed,
}

#[derive(Clone, Debug)]
pub struct Args {
    pub seconds: f32,
    pub bench: Bench,
    pub blur: bool,
    pub glass: f32,
    pub keyboard: Keyboard,
    pub frame: Frame,
    pub screen: Option<(f32, f32)>,
    pub log: usize,
    pub card: Option<(u32, u32)>,
    pub path: CardPath,
    pub shader: String,
    pub fps: u32,
    pub blink: bool,
    pub hidden: bool,
    pub runs: usize,
    pub warmup: f32,
    pub speed: f32,
    pub popups_inside: bool,
    pub fit: bool,
    pub quiet: bool,
}

const HELP: &str = "\
A GPUI Kit launcher panel in a layer-shell window (milestone 0 prototype).

  --seconds N          leave after N seconds, enforced by a separate thread (default 8)
  --bench MODE         none | startup | reopen | scroll | wheel | card
  --keyboard MODE      none | on-demand | exclusive (default on-demand)
  --no-blur            don't ask the compositor for blur
  --glass P            how opaque the panel is, in percent (default 86, as in the mockup)
  --frame MODE         plain | placed (default placed): correct for the shadow frame of the Kit
  --screen WxH         logical size of the monitor, for standard GPUI, which gets it wrong at a scale like 1.25
  --log N              lines in the log (default 10000)
  --card WxH           show a live GLSL card of this many pixels
  --card-path MODE     image | dynamic | dmabuf (default: the best copying path of this backend)
  --shader NAME        rain | mountains (default rain)
  --fps N              frame rate of the card (default 30)
  --steady             a caret that doesn't blink
  --hidden             close the window after the first frame and stay resident
  --runs N             how many times --bench reopen opens the window (default 20)
  --warmup S           seconds before a bench starts to count (default 1)
  --speed N            scroll speed of --bench scroll in pixels per second (default 3000)
  --popups-inside      GPUI Fast: keep menus inside the window, as standard GPUI does
  --fit                resize the window with its content after a second
  --quiet              no event lines";

impl Args {
    pub fn parse() -> Result<Self> {
        let mut a = Self {
            seconds: 8.,
            bench: Bench::None,
            blur: true,
            glass: 86.,
            keyboard: Keyboard::OnDemand,
            frame: Frame::Placed,
            screen: None,
            log: 10_000,
            card: None,
            path: if cfg!(feature = "fast") { CardPath::Dynamic } else { CardPath::Image },
            shader: "rain".into(),
            fps: 30,
            blink: true,
            hidden: false,
            runs: 20,
            warmup: 1.,
            speed: 3000.,
            popups_inside: false,
            fit: false,
            quiet: false,
        };
        let mut args = std::env::args().skip(1);
        while let Some(flag) = args.next() {
            let mut value = || args.next().with_context(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--seconds" => a.seconds = value()?.parse()?,
                "--bench" => {
                    a.bench = match value()?.as_str() {
                        "none" => Bench::None,
                        "startup" => Bench::Startup,
                        "reopen" => Bench::Reopen,
                        "scroll" => Bench::Scroll,
                        "wheel" => Bench::Wheel,
                        "card" => Bench::Card,
                        other => bail!("unknown bench {other}"),
                    }
                }
                "--keyboard" => {
                    a.keyboard = match value()?.as_str() {
                        "none" => Keyboard::None,
                        "on-demand" => Keyboard::OnDemand,
                        "exclusive" => Keyboard::Exclusive,
                        other => bail!("unknown keyboard mode {other}"),
                    }
                }
                "--no-blur" => a.blur = false,
                "--glass" => a.glass = value()?.parse()?,
                "--frame" => {
                    a.frame = match value()?.as_str() {
                        "plain" => Frame::Plain,
                        "placed" => Frame::Placed,
                        other => bail!("unknown frame mode {other}"),
                    }
                }
                "--screen" => {
                    let v = value()?;
                    let (w, h) = v.split_once('x').context("--screen wants WxH")?;
                    a.screen = Some((w.parse()?, h.parse()?));
                }
                "--log" => a.log = value()?.parse()?,
                "--card" => {
                    let v = value()?;
                    let (w, h) = v.split_once('x').context("--card wants WxH")?;
                    a.card = Some((w.parse()?, h.parse()?));
                }
                "--card-path" => {
                    a.path = match value()?.as_str() {
                        "image" => CardPath::Image,
                        "dynamic" if cfg!(feature = "fast") => CardPath::Dynamic,
                        "dmabuf" if cfg!(feature = "fast") => CardPath::Dmabuf,
                        other => bail!("this backend has no card path {other}"),
                    }
                }
                "--shader" => a.shader = value()?,
                "--fps" => a.fps = value()?.parse()?,
                "--steady" => a.blink = false,
                "--hidden" => a.hidden = true,
                "--runs" => a.runs = value()?.parse()?,
                "--warmup" => a.warmup = value()?.parse()?,
                "--speed" => a.speed = value()?.parse()?,
                "--popups-inside" => a.popups_inside = true,
                "--fit" => a.fit = true,
                "--quiet" => a.quiet = true,
                "--help" | "-h" => {
                    println!("{HELP}");
                    std::process::exit(0);
                }
                other => bail!("unknown flag {other}, see --help"),
            }
        }
        if a.bench == Bench::Card && a.card.is_none() {
            a.card = Some((400, 250));
        }
        Ok(a)
    }

    pub fn warmup(&self) -> Duration {
        Duration::from_secs_f32(self.warmup)
    }
}
