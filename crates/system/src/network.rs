//! `data`: what went over the network. The kernel only has totals since the computer started. It can't say what an app had: the counters
//! are for each network card, those of a connection are gone when it closes, and connections as browsers use them for video (QUIC) have
//! none.
use crate::words::{size, time};
use crate::world::World;
use launcher_core::entry::clean;
use launcher_core::{Block, Output};
use serde_json::Value;
use std::ffi::OsStr;
use std::fs;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(3);
/// More cards than any desktop has.
const MOST: usize = 50;

#[derive(Clone, Debug, PartialEq)]
struct Card {
    /// "wlan0"
    name: String,
    what: &'static str,
    received: u64,
    sent: u64,
    /// It counts from when it was plugged in.
    comes_and_goes: bool,
}

/// `when`: "", "today" or "month".
pub fn show(world: &World, when: &str, out: &Output) -> Result<(), String> {
    if !matches!(when, "" | "today" | "month") {
        return Err("type “data”, “data today” or “data month”".into());
    }
    let cards = cards(world);
    if cards.is_empty() {
        return Err("this computer has no network card that counts".into());
    }
    if when.is_empty() {
        let up = world.read("proc/uptime").split(' ').next().and_then(|t| t.parse().ok()).and_then(|t| Duration::try_from_secs_f64(t).ok());
        table(&up.map_or("Since the computer started".into(), |up| format!("Since the computer started, {} ago", time(up))), &cards, out);
        if cards.iter().any(|c| c.comes_and_goes) {
            out.dim("What is plugged in counts from that moment on");
        }
    }
    // Another program may take a moment, so what the kernel knows is on the screen already.
    let kept = kept(world, &cards, out);
    let how = "Linux keeps no numbers for a day or a month. The small service vnstat does, and then they are here too. \
        On NixOS: services.vnstat.enable = true";
    if kept.is_empty() && !when.is_empty() {
        return Err(how.into());
    }
    let wanted: Vec<_> = kept.iter().filter(|(name, ..)| when.is_empty() || when == *name).collect();
    for (_, title, cards) in &wanted {
        table(title, cards, out);
    }
    if wanted.is_empty() && !when.is_empty() {
        out.text("Nothing was counted in this time yet");
    }
    out.dim("This is for the whole computer, with all its users and with the home network. Linux doesn’t tell which app it was");
    if kept.is_empty() {
        out.dim(how);
    }
    Ok(())
}

fn table(title: &str, cards: &[Card], out: &Output) {
    let line = |name: String, received: u64, sent: u64| vec![name, size(received), size(sent)];
    let twice = |what: &str| cards.iter().filter(|c| c.what == what).count() > 1;
    let mut rows: Vec<Vec<String>> = cards
        .iter()
        .map(|c| line(if twice(c.what) { format!("{} ({})", c.what, c.name) } else { c.what.into() }, c.received, c.sent))
        .collect();
    if cards.len() > 1 {
        let sum = |of: fn(&Card) -> u64| cards.iter().map(of).fold(0, u64::saturating_add);
        rows.push(line("Together".into(), sum(|c| c.received), sum(|c| c.sent)));
    }
    out.text(title);
    out.block(Block::Table { head: ["", "Received", "Sent"].map(String::from).into(), rows });
}

/// Those that are real devices. A VPN, a bridge and the like only pass on what goes through one of these, so they would count twice.
fn cards(world: &World) -> Vec<Card> {
    let folder = world.at("sys/class/net");
    let mut names: Vec<String> =
        fs::read_dir(&folder).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort();
    let card = |name: String| {
        let at = format!("sys/class/net/{name}");
        let device = folder.join(&name).join("device").canonicalize().ok()?;
        let count = |what: &str| world.read(&format!("{at}/statistics/{what}_bytes")).trim().parse::<u64>().ok();
        let is = |kind: &str| world.read(&format!("{at}/uevent")).lines().any(|l| l == format!("DEVTYPE={kind}"));
        let what = match () {
            () if is("wlan") || world.at(&format!("{at}/phy80211")).exists() => "Wi-Fi",
            () if is("wwan") => "Mobile",
            () if is("bluetooth") => "Bluetooth",
            () => "Cable",
        };
        let usb = fs::read_link(device.join("subsystem")).is_ok_and(|s| s.ends_with("usb"));
        Some(Card { name: clean(&name), what, received: count("rx")?, sent: count("tx")?, comes_and_goes: usb })
    };
    names.into_iter().take(MOST).filter_map(card).filter(|c| c.received > 0 || c.sent > 0).collect()
}

/// Today and this month, if vnstat runs on this computer and has kept them. Asking it only reads its database.
fn kept(world: &World, cards: &[Card], out: &Output) -> Vec<(&'static str, &'static str, Vec<Card>)> {
    let Some(text) = world.ask.ask("vnstat", &["--json"].map(OsStr::new), PATIENCE, out) else { return vec![] };
    let Ok(all) = serde_json::from_str::<Value>(&text) else { return vec![] };
    // The first version counted in other units.
    if all["jsonversion"] != "2" {
        return vec![];
    }
    let today = jiff::ZonedDateTime::now().date();
    let of = |list: &str, day: bool| -> Vec<Card> {
        let now = |entry: &&Value| {
            let is = |name: &str, n: i64| entry["date"][name].as_i64() == Some(n);
            is("year", today.year().into()) && is("month", today.month().into()) && (!day || is("day", today.day().into()))
        };
        let card = |card: &Card| {
            let its = all["interfaces"].as_array()?.iter().find(|i| i["name"] == card.name.as_str())?;
            let entry = its["traffic"][list].as_array()?.iter().find(now)?;
            Some(Card { received: entry["rx"].as_u64()?, sent: entry["tx"].as_u64()?, comes_and_goes: false, ..card.clone() })
        };
        cards.iter().filter_map(card).collect()
    };
    let all = [("today", "Today", of("day", true)), ("month", "This month", of("month", false))];
    all.into_iter().filter(|(_, _, cards)| !cards.is_empty()).collect()
}
