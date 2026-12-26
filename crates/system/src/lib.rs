//! What the computer can say about itself without root: details of an app, room on the disks, data that went over the network.
//! It only looks, and only when somebody asks.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
mod device;
mod info;
#[cfg(test)]
mod testing;
mod world;

use launcher_apps::Details;
use launcher_core::{Call, CommandInfo, Output, Provider};
use serde_json::Value;
use world::World;

/// Finds the app that `open` would start. May wait, and gives a sentence for the user when there is none.
pub type AppOf = Box<dyn Fn(&str) -> Result<Details, String> + Send + Sync>;

pub struct System {
    app_of: AppOf,
}

impl System {
    pub fn new(app_of: AppOf) -> System {
        System { app_of }
    }
}

impl Provider for System {
    fn id(&self) -> &str {
        "system"
    }

    fn commands(&self) -> Vec<CommandInfo> {
        [("info", "<app>", "Where an app comes from, what it starts and what else it offers")]
            .map(|(name, usage, about)| CommandInfo { name: name.into(), usage: usage.into(), about: about.into() })
            .into()
    }

    /// For plugins, see `device` in plugins/api.rs.
    fn answer(&self, what: &str, _data: &Value) -> Option<Result<Value, String>> {
        let look = match what {
            "device.battery" => device::battery,
            "device.network" => device::network,
            _ => return None,
        };
        Some(Ok(look(&World::current())))
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        match call.name.as_str() {
            "info" => info::show(&(self.app_of)(&call.args.join(" "))?, out),
            other => return Err(format!("“{other}” isn't a command here")),
        }
        Ok(())
    }
}
