//! What the computer can say about itself without root: details of an app, room on the disks, data that went over the network.
//! It only looks, and only when somebody asks: nothing is read or started before.
#![deny(clippy::print_stderr)] // It could end up on the disk. No names there.
mod ask;
mod device;
mod disks;
mod fetch;
mod flatpak;
mod folders;
mod info;
mod installs;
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
use serde_json::Value;
use world::World;

/// Finds the app that `open` would start. May wait, and gives a sentence for the user when there is none.
pub type AppOf = Box<dyn Fn(&str) -> Result<Details, String> + Send + Sync>;

pub struct System {
    app_of: AppOf,
    /// Made for each command, so that nothing is kept.
    world: Box<dyn Fn() -> World + Send + Sync>,
}

impl System {
    pub fn new(app_of: AppOf) -> System {
        System { app_of, world: Box::new(World::current) }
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
            ("data", "[today | month]", "What went over the network"),
            ("installs", "[<number>]", "Apps that came, went and changed, on NixOS"),
            ("fetch", "", "This computer in a few lines"),
        ]
        .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
        .into()
    }

    /// For plugins. Who asks for them has looked whether they may know it.
    fn answer(&self, what: &str, _data: &Value) -> Option<Result<Value, String>> {
        let look = match what {
            "device.battery" => device::battery,
            "device.network" => device::network,
            _ => return None,
        };
        Some(Ok(look(&(self.world)())))
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let text = call.args.join(" ");
        match call.name.as_str() {
            "info" => info::show(&(self.world)(), &(self.app_of)(&text)?, out),
            "storage" => storage::show(&(self.world)(), &text, out)?,
            "data" => network::show(&(self.world)(), &text, out)?,
            "installs" => installs::show(&(self.world)(), &text, out)?,
            "fetch" => fetch::show(&(self.world)(), out),
            other => return Err(format!("“{other}” isn't a command here")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
