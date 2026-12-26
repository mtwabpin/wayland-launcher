//! `data`: what went over the network. The kernel only has totals since the computer started. It can't say what an app had: the counters
//! are for each network card, those of a connection are gone when it closes, and connections as browsers use them for video (QUIC) have
//! none.
//!
//! The log keeps this on the disk, so there is only a sum for each kind of card in it, and a name only when the kernel or udev made it up from the place
//! where the card is. Nothing here tells which networks they were, and no address.
use crate::ask::Question;
use crate::look::Look;
use crate::words::{size, time};
use crate::world::World;
use launcher_core::{Block, Output};
use serde_json::Value;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(3);
/// vnstat tells every day and hour that it knows, for each card.
const LIST: usize = 4 << 20;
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

/// `when`: "", "today", "week" or "month".
pub fn show(world: &Arc<World>, when: &str, out: &Output) -> Result<(), String> {
    if !matches!(when, "" | "today" | "week" | "month") {
        return Err("type “data”, “data today”, “data week” or “data month”".into());
    }
    let look = Look::kept(world, out);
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
    let kept = kept(&look, &cards);
    look.end();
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
    let name = |c: &Card| {
        let mut same = cards.iter().filter(|other| other.what == c.what);
        if same.clone().count() < 2 {
            return c.what.to_string();
        }
        let number = same.position(|other| other.name == c.name).unwrap_or_default() + 1;
        if usual(&c.name) { format!("{} ({})", c.what, c.name) } else { format!("{} {number}", c.what) }
    };
    let mut rows: Vec<Vec<String>> = cards.iter().map(|c| line(name(c), c.received, c.sent)).collect();
    if cards.len() > 1 {
        let sum = |of: fn(&Card) -> u64| cards.iter().map(of).fold(0, u64::saturating_add);
        rows.push(line("Together".into(), sum(|c| c.received), sum(|c| c.sent)));
    }
    out.text(title);
    out.block(Block::Table { head: ["", "Received", "Sent"].map(String::from).into(), rows });
}

/// "eth0", "wlp3s0": from the kernel or udev, by the place where the card is. Not "enx" with its address, and nothing that somebody has called it.
fn usual(name: &str) -> bool {
    let rest = ["eth", "wlan", "wwan", "usb", "en", "wl", "ww"].iter().find_map(|kind| name.strip_prefix(kind));
    rest.is_some_and(|r| r.ends_with(|c: char| c.is_ascii_digit()) && r.chars().all(|c| c.is_ascii_digit() || "opsPfudnbvir".contains(c)))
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
        Some(Card { name, what, received: count("rx")?, sent: count("tx")?, comes_and_goes: usb })
    };
    names.into_iter().take(MOST).filter_map(card).filter(|c| c.received > 0 || c.sent > 0).collect()
}

/// Today, this week and this month, if vnstat runs on this computer and has kept them. Asking it only reads its database.
fn kept(look: &Look, cards: &[Card]) -> Vec<(&'static str, &'static str, Vec<Card>)> {
    let Some(text) = look.ask(Question::new("vnstat", &["--json"], PATIENCE, LIST)) else { return vec![] };
    let Ok(all) = serde_json::from_str::<Value>(&text) else { return vec![] };
    // The first version counted in other units.
    if all["jsonversion"] != "2" {
        return vec![];
    }
    let today = jiff::ZonedDateTime::now().date();
    // How many days or months before now an entry is.
    let days = |date: &Value| {
        let day = jiff::civil::Date::new(number(date, "year")?, number(date, "month")?, number(date, "day")?).ok()?;
        Some(today.since(day).ok()?.get_days())
    };
    let months = |date: &Value| {
        Some((today.year() - number::<i16>(date, "year")?) as i32 * 12 + i32::from(today.month()) - i32::from(number::<i8>(date, "month")?))
    };
    let of = |list: &str, wanted: &dyn Fn(&Value) -> bool| -> Vec<Card> {
        let card = |card: &Card| {
            let its = all["interfaces"].as_array()?.iter().find(|i| i["name"] == card.name.as_str())?;
            let entries: Vec<&Value> = its["traffic"][list].as_array()?.iter().filter(|e| wanted(&e["date"])).collect();
            let sum = |what: &str| entries.iter().filter_map(|e| e[what].as_u64()).fold(0, u64::saturating_add);
            (!entries.is_empty()).then(|| Card { received: sum("rx"), sent: sum("tx"), comes_and_goes: false, ..card.clone() })
        };
        cards.iter().filter_map(card).collect()
    };
    let all = [
        ("today", "Today", of("day", &|date| days(date) == Some(0))),
        ("week", "The last 7 days", of("day", &|date| days(date).is_some_and(|d| (0..7).contains(&d)))),
        ("month", "This month", of("month", &|date| months(date) == Some(0))),
    ];
    all.into_iter().filter(|(_, _, cards)| !cards.is_empty()).collect()
}

fn number<T: TryFrom<i64>>(date: &Value, name: &str) -> Option<T> {
    T::try_from(date[name].as_i64()?).ok()
}
