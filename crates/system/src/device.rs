//! What a plugin may know about the computer: how full the battery is, and whether there is a network. No names and no addresses.
//! Whoever hands it to a plugin asks for the permission first.
use crate::world::World;
use serde_json::{Value, json};
use std::fs;
use std::time::Duration;
use zbus::OwnedVariant;
use zbus::connection::Builder;
use zbus::proxy::{CacheProperties, MethodFlags, Proxy};

/// A plugin waits for this.
const PATIENCE: Duration = Duration::from_millis(30);
const NM: &str = "org.freedesktop.NetworkManager";

/// `{ "level": 61, "charging": false }`, or null without a battery.
pub fn battery(world: &World) -> Value {
    let folder = "sys/class/power_supply";
    let mut all: Vec<Battery> = vec![];
    for supply in fs::read_dir(world.at(folder)).into_iter().flatten().flatten() {
        let name = supply.file_name();
        let get = |file: &str| world.read(&format!("{folder}/{}/{file}", name.to_string_lossy())).trim().to_string();
        // A mouse or a headset has a battery too, and a laptop can have an empty place for a second one.
        if get("type") != "Battery" || get("scope") == "Device" || get("present") == "0" {
            continue;
        }
        let number = |file: &str| get(file).parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0);
        let Some(level) = number("capacity") else { continue };
        // In charge or in energy, whichever this one counts. With the voltage one becomes the other.
        let energy = number("energy_now").zip(number("energy_full")).or_else(|| {
            let volts = number("voltage_min_design")? / 1e6;
            Some((number("charge_now")? * volts, number("charge_full")? * volts))
        });
        all.push(Battery {
            level: level.min(100.0),
            energy: energy.filter(|(_, full)| *full > 0.0),
            charging: get("status") == "Charging",
        });
    }
    let level = match all.as_slice() {
        [] => return Value::Null,
        [one] => one.level,
        // A large one counts for more than a small one, as far as they all say how large they are.
        all => match all.iter().map(|b| b.energy).collect::<Option<Vec<_>>>() {
            Some(known) => known.iter().map(|e| e.0).sum::<f64>() / known.iter().map(|e| e.1).sum::<f64>() * 100.0,
            None => all.iter().map(|b| b.level).sum::<f64>() / all.len() as f64,
        },
    };
    json!({ "level": level.clamp(0.0, 100.0).round() as u8, "charging": all.iter().any(|b| b.charging) })
}

struct Battery {
    level: f64,
    /// Now, and when it is full.
    energy: Option<(f64, f64)>,
    charging: bool,
}

/// `{ "online": true, "metered": false }`. Metered is null when nobody knows.
pub fn network(world: &World) -> Value {
    let online = online(world);
    json!({ "online": online, "metered": if online { metered(world, PATIENCE) } else { None } })
}

/// Whether there is a way out of the home network. Nobody on the internet is asked, so it can still be that nobody answers there.
fn online(world: &World) -> bool {
    const UP: u32 = 1;
    const REJECT: u32 = 0x200;
    let open = |flags: &str| u32::from_str_radix(flags, 16).is_ok_and(|f| f & UP != 0 && f & REJECT == 0);
    // A card without a cable can keep its routes for a while.
    let works = |card: &str| card != "lo" && !card.contains('/') && world.read(&format!("sys/class/net/{card}/operstate")).trim() != "down";
    let (four, six) = (world.read("proc/net/route"), world.read("proc/net/ipv6_route"));
    // card, target, gateway, flags, …, mask (the eighth)
    let four = four
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .any(|l| l.len() > 7 && l[1] == "00000000" && l[7] == "00000000" && open(l[3]) && works(l[0]));
    // target, its length, …, flags (the ninth), card
    let six = six
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .any(|l| l.len() > 9 && l[1] == "00" && l[0].bytes().all(|b| b == b'0') && open(l[8]) && works(l[9]));
    four || six
}

/// Whether the connection costs by amount, if NetworkManager runs and has an opinion. It isn't started for this.
fn metered(world: &World, patience: Duration) -> Option<bool> {
    let address = world.bus.as_deref()?;
    let answer = zbus::block_on(async {
        let bus = Builder::address(address).method_timeout(patience).build().await?;
        let nm = zbus::proxy::Builder::<Proxy>::new(&bus)
            .destination(NM)
            .path("/org/freedesktop/NetworkManager")
            .interface("org.freedesktop.DBus.Properties")
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        nm.call_with_flags::<_, _, OwnedVariant>("Get", MethodFlags::NO_AUTO_START, &(NM, "Metered")).await
    });
    // 1 and 2 are certain, 3 and 4 are good guesses, such as for the hotspot of a phone.
    match u32::try_from(answer.ok()??).ok()? {
        1 | 3 => Some(true),
        2 | 4 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Bus, Folder};

    #[test]
    fn batteries_of_the_computer() {
        let t = Folder::new("battery");
        let put = |name: &str, files: &[(&str, &str)]| {
            for (file, text) in files {
                t.file(&format!("sys/class/power_supply/{name}/{file}"), &format!("{text}\n"));
            }
        };
        let now = || battery(&t.world());
        assert_eq!(now(), Value::Null);
        put("AC", &[("type", "Mains"), ("online", "1")]);
        put("mouse", &[("type", "Battery"), ("scope", "Device"), ("status", "Charging"), ("capacity", "3")]);
        put("BAT9", &[("type", "Battery"), ("present", "0"), ("capacity", "0")]);
        assert_eq!(now(), Value::Null);
        put("BAT0", &[("type", "Battery"), ("status", "Discharging"), ("capacity", "80")]);
        assert_eq!(now(), json!({ "level": 80, "charging": false }));
        put("BAT1", &[("type", "Battery"), ("status", "Charging"), ("capacity", "41")]);
        assert_eq!(now(), json!({ "level": 61, "charging": true }), "nobody says how large they are");
        // 40 of 50 Wh, and 1 of 2.5 Ah with 10 V, which is 10 of 25 Wh.
        put("BAT0", &[("energy_now", "40000000"), ("energy_full", "50000000")]);
        put("BAT1", &[("charge_now", "1000000"), ("charge_full", "2500000"), ("voltage_min_design", "10000000")]);
        assert_eq!(now(), json!({ "level": 67, "charging": true }));
        put("BAT0", &[("energy_now", "-1"), ("energy_full", "0"), ("capacity", "900")]);
        assert_eq!(now(), json!({ "level": 71, "charging": true }), "odd numbers do no harm");
    }

    const HEAD: &str = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n";
    const NONE: &str = "00000000000000000000000000000000";

    #[test]
    fn a_way_out() {
        let t = Folder::new("online");
        let is = |four: &str, six: &str| {
            t.file("proc/net/route", &format!("{HEAD}{four}"));
            t.file("proc/net/ipv6_route", six);
            online(&t.world())
        };
        let four = |card: &str, target: &str, flags: &str| format!("{card}\t{target}\t0101A8C0\t{flags}\t0\t0\t600\t{target}\t0\t0\t0\n");
        let six = |length: &str, flags: &str, card: &str| {
            format!("{NONE} {length} {NONE} 00 {NONE} 00000400 00000001 00000000 {flags}     {card}\n")
        };
        assert!(!online(&t.world()) && !is("", ""));
        assert!(is(&four("wlan0", "00000000", "0003"), ""));
        assert!(is("", &six("00", "00000003", "wlan0")));
        // Only the home network, a way that is closed, and what every computer has.
        assert!(!is(&four("wlan0", "0001A8C0", "0001"), &six("40", "00000001", "wlan0")));
        assert!(!is(&four("wlan0", "00000000", "0200"), &six("00", "00200200", "lo")));
        t.file("sys/class/net/eth0/operstate", "down\n");
        assert!(!is(&four("eth0", "00000000", "0003"), "odd\n"));
        assert_eq!(network(&t.world()), json!({ "online": false, "metered": null }));
    }

    struct Manager(u32);
    #[zbus::interface(name = "org.freedesktop.NetworkManager")]
    impl Manager {
        #[zbus(property)]
        fn metered(&self) -> u32 {
            self.0
        }
    }

    #[test]
    fn what_costs_by_amount() {
        let t = Folder::new("metered");
        t.file("proc/net/route", &format!("{HEAD}wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n"));
        let bus = Bus::start(&t);
        let world = |bus: &str| {
            let mut world = t.world();
            world.bus = Some(bus.into());
            world
        };
        let long = Duration::from_secs(10); // The computer may be busy with other things.
        assert_eq!(network(&world(&bus.address)), json!({ "online": true, "metered": null }), "nobody is there, and nobody is started");
        for (says, want) in [(0, None), (1, Some(true)), (2, Some(false)), (3, Some(true)), (4, Some(false)), (9, None)] {
            let _manager = bus.serve(NM, "/org/freedesktop/NetworkManager", Manager(says));
            assert_eq!(metered(&world(&bus.address), long), want, "{says}");
        }
        assert_eq!(metered(&world("unix:path=/nowhere"), long), None);
    }
}
