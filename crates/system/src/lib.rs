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
use std::sync::Mutex;
use std::time::{Duration, Instant};
use world::World;

/// Finds the app that `open` would start. May wait, and gives a sentence for the user when there is none.
pub type AppOf = Box<dyn Fn(&str) -> Result<Details, String> + Send + Sync>;

/// So long an answer about the computer stays as it is.
const KEEP: Duration = Duration::from_secs(2);

pub struct System {
    app_of: AppOf,
    world: World,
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
        System { app_of, world: World::current(), battery: Known::default(), network: Known::default() }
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
        match what {
            "device.battery" => Some(Ok(self.battery.or(|| device::battery(&self.world)))),
            "device.network" => Some(Ok(self.network.or(|| device::network(&self.world)))),
            _ => None,
        }
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        match call.name.as_str() {
            "info" => info::show(&(self.app_of)(&call.args.join(" "))?, out),
            other => return Err(format!("“{other}” isn't a command here")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn a_loop_does_not_read_the_files_each_time() {
        let t = testing::Folder::new("loop");
        let battery = |level: &str| {
            t.file("sys/class/power_supply/BAT0/type", "Battery\n");
            t.file("sys/class/power_supply/BAT0/capacity", level);
        };
        battery("80");
        let system = System { world: t.world(), ..System::new(Box::new(|_| Err("nobody".into()))) };
        let ask = |what: &str| system.answer(what, &Value::Null).unwrap().unwrap();
        let reads = || system.world.reads.load(Relaxed);
        let start = Instant::now();
        let (level, way) = (json!({ "level": 80, "charging": false }), json!({ "online": false, "metered": null }));
        assert_eq!((ask("device.battery"), ask("device.network")), (level.clone(), way.clone()));
        let once = reads();
        assert!(once > 0);
        battery("79");
        for _ in 0..5000 {
            assert!(ask("device.network") == way && (ask("device.battery") == level || start.elapsed() >= KEEP));
        }
        // On a very busy computer this may have taken longer than an answer stays.
        let times = 1 + (start.elapsed().as_millis() / KEEP.as_millis()) as usize;
        assert!(reads() <= once * times, "{} reads, {once} for one look, {times} looks", reads());
        std::thread::sleep(KEEP);
        assert_eq!(ask("device.battery")["level"], 79, "it isn't kept for ever");
        assert!(system.answer("device.name", &Value::Null).is_none());
    }
}
