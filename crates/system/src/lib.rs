//! What the computer can say about itself without root: details of an app, room on the disks, data that went over the network.
//! It only looks, and only when somebody asks.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
mod ask;
mod device;
mod disks;
mod fetch;
mod flatpak;
mod folders;
mod info;
mod installs;
mod look;
mod network;
mod nix;
mod processes;
mod storage;
#[cfg(test)]
mod testing;
mod traces;
mod words;
mod world;

use launcher_apps::Details;
use launcher_core::{Call, CommandInfo, Output, Provider};
use look::{BUSY, No};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use world::World;

/// Finds the app that `open` would start. May wait, and gives a sentence for the user when there is none.
pub type AppOf = Box<dyn Fn(&str) -> Result<Details, String> + Send + Sync>;

/// So long an answer about the computer stays as it is.
const KEEP: Duration = Duration::from_secs(2);
/// To find an app among those that are installed.
const APPS: Duration = Duration::from_secs(8);

pub struct System {
    app_of: Arc<AppOf>,
    world: Arc<World>,
    battery: Known,
    network: Known,
}

/// The last answer to one question, the same for all plugins. One that asks in a loop doesn't make the launcher read the files each time.
#[derive(Default)]
struct Known(Mutex<Option<(Instant, Value)>>);

impl Known {
    /// Whoever asks while somebody else looks waits for that answer.
    fn or(&self, look: impl FnOnce() -> Value) -> Value {
        let mut known = launcher_core::lock(&self.0);
        if let Some((_, answer)) = known.as_ref().filter(|(at, _)| at.elapsed() < KEEP) {
            return answer.clone();
        }
        let answer = look();
        *known = Some((Instant::now(), answer.clone()));
        answer
    }
}

impl System {
    pub fn new(app_of: AppOf) -> System {
        System { app_of: Arc::new(app_of), world: Arc::new(World::current()), battery: Known::default(), network: Known::default() }
    }
}

impl System {
    /// It looks for new apps first, in all folders that the system names, and one of those can be on another computer.
    fn app(&self, text: String, out: &Output) -> Result<Details, String> {
        let app_of = self.app_of.clone();
        let app = self.world.looks.look(Path::new("apps"), self.world.patience.min(APPS), out, &mut |_| {}, move |_| app_of(&text));
        app.unwrap_or_else(|no| match no {
            No::Busy => Err(BUSY.into()),
            No::Silent | No::Stopped => Err("the folders with the apps don't answer. One of them may be on another computer".into()),
        })
    }
}

impl Provider for System {
    fn id(&self) -> &str {
        "system"
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [
            ("info", "<app>", "Where an app comes from, whether it runs, and how much room it takes"),
            ("storage", "[<folder>]", "Room on the disks, and what takes the most in your home folder. Nothing is deleted"),
            ("data", "[today | week | month]", "What went over the network"),
            ("installs", "[<number>]", "Apps that came, went and changed, on NixOS"),
            ("fetch", "", "This computer in a few lines"),
        ]
        .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
        .into()
    }

    /// `storage` and `info` show paths and names in the home folder, and `info` also what an app starts, which can be a private address in the web. So these
    /// lines and what comes out of them are only in memory: not in the log on the disk, not in the history, not in a backup, and no plugin hears of them.
    /// `data`, `installs` and `fetch` stay in the log. What is in them, and why that is plain enough, stands at the beginning of their files.
    fn private(&self, command: &str) -> bool {
        matches!(command.split_whitespace().next(), Some("storage" | "info"))
    }

    /// For plugins, see `device` in plugins/api.rs.
    fn answer(&self, what: &str, _data: &Value) -> Option<Result<Value, String>> {
        match what {
            "device.battery" => Some(Ok(self.battery.or(|| device::battery(&self.world)))),
            "device.network" => Some(Ok(self.network.or(|| device::network(&self.world)))),
            _ => None,
        }
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let (world, text) = (&self.world, call.args.join(" "));
        match call.name.as_str() {
            "info" => info::show(world, &self.app(text, out)?, out),
            "storage" => storage::show(world, &text, out)?,
            "data" => network::show(world, &text, out)?,
            "installs" => installs::show(world, &text, out)?,
            "fetch" => fetch::show(world, out),
            other => return Err(format!("“{other}” isn't a command here")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
