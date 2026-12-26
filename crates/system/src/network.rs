//! `data`: what went over the network. The kernel only has totals since the computer started. It can't say what an app had: the counters
//! are for each network card, those of a connection are gone when it closes, and connections as browsers use them for video (QUIC) have
//! none.
//!
//! The log keeps this on the disk, so there is only a sum for each kind of card in it, and a name only when the kernel or udev made it up from the place
//! where the card is. Nothing here tells which networks they were, and no address.
//!
//! What counts is a real card, one that is here now or one that vnstat still remembers. All other connections (VPN, bridge, container) only pass on what
//! goes through a card, so they are left out, and a line says how many. For one that isn't here any more only its name can tell what it was.
use crate::ask::Question;
use crate::look::Look;
use crate::words::{count, size, time};
use crate::world::World;
use launcher_core::{Block, Output};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(3);
/// vnstat tells every day and hour that it knows, for each card.
const LIST: usize = 4 << 20;
/// More cards than any desktop has.
const MOST: usize = 50;
/// And more names of connections, with one for each container.
const NAMES: usize = 5000;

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
    let here = Here::now(world);
    if when.is_empty() && !here.cards.is_empty() {
        since_the_start(world, &here.cards, out);
    }
    // Another program may take a moment, so what the kernel knows is on the screen already.
    let kept = kept(&look, &here);
    let how = "Linux keeps no numbers for a day or a month. The small service vnstat does, and then they are here too. \
        On NixOS: services.vnstat.enable = true";
    if here.cards.is_empty() && kept.as_ref().is_none_or(|k| k.cards.is_empty()) {
        return Err(look.nothing("this computer has no network card that counts"));
    }
    if kept.is_none() && !when.is_empty() {
        return Err(look.nothing(how));
    }
    look.end();
    if let Some(kept) = &kept {
        let wanted: Vec<_> = kept.times.iter().filter(|(name, _, cards)| (when.is_empty() || when == *name) && !cards.is_empty()).collect();
        for (_, title, cards) in &wanted {
            table(title, cards, &kept.cards, out);
        }
        if wanted.is_empty() {
            out.text("Nothing was counted in this time yet");
        }
        kept.left_out().into_iter().for_each(|note| out.dim(&note));
    }
    out.dim("This is for the whole computer, with all its users and with the home network. Linux doesn’t tell which app it was");
    if kept.is_none() && look.answered() {
        out.dim(how);
    }
    Ok(())
}

fn since_the_start(world: &World, cards: &[Card], out: &Output) {
    let some: Vec<Card> = cards.iter().filter(|c| c.used()).cloned().collect();
    if some.is_empty() {
        out.text("Nothing went over the network since the computer started");
        return;
    }
    let up = world.read("proc/uptime").split(' ').next().and_then(|t| t.parse().ok()).and_then(|t| Duration::try_from_secs_f64(t).ok());
    table(&up.map_or("Since the computer started".into(), |up| format!("Since the computer started, {} ago", time(up))), &some, cards, out);
    if some.iter().any(|c| c.comes_and_goes) {
        out.dim("What is plugged in counts from that moment on");
    }
}

/// `known` are all cards, so that one is called the same in each table.
fn table(title: &str, cards: &[Card], known: &[Card], out: &Output) {
    let line = |name: String, received: u64, sent: u64| vec![name, size(received), size(sent)];
    let name = |c: &Card| {
        let mut same = known.iter().filter(|other| other.what == c.what);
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
    rest.is_some_and(|r| r.ends_with(|c: char| c.is_ascii_digit()) && r.chars().all(|c| c.is_ascii_digit() || "opsPfudnbvirc".contains(c)))
}

/// What kind of card has this name, for one that isn't here now. Only the kernel and udev call something so, and only a real card. A name that somebody
/// has chosen, such as that of a VPN, says nothing: None.
fn kind(name: &str) -> Option<&'static str> {
    let address = |rest: &str| rest.len() == 12 && rest.bytes().all(|b| b.is_ascii_hexdigit());
    let by_address = ["enx", "wlx", "wwx"].iter().any(|kind| name.strip_prefix(kind).is_some_and(address));
    let bluetooth = name.strip_prefix("bnep").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    match name.get(..2)? {
        _ if bluetooth => Some("Bluetooth"),
        _ if !by_address && !usual(name) => None,
        "wl" => Some("Wi-Fi"),
        "ww" => Some("Mobile"),
        _ => Some("Cable"),
    }
}

impl Card {
    fn used(&self) -> bool {
        self.received > 0 || self.sent > 0
    }
}

/// What the kernel knows now.
struct Here {
    /// Those that are real devices, also when nothing went through them yet.
    cards: Vec<Card>,
    /// A VPN, a bridge, a container and the like only pass on what goes through one of the cards, so they would count twice.
    others: HashSet<String>,
}

impl Here {
    fn now(world: &World) -> Here {
        let folder = world.at("sys/class/net");
        let all = fs::read_dir(&folder).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
        let mut names: Vec<String> = all.take(NAMES).collect();
        names.sort();
        let (cards, others): (Vec<_>, Vec<_>) = names.into_iter().partition(|name| folder.join(name).join("device").exists());
        Here { cards: cards.into_iter().take(MOST).filter_map(|name| card(world, name)).collect(), others: others.into_iter().collect() }
    }
}

fn card(world: &World, name: String) -> Option<Card> {
    let at = format!("sys/class/net/{name}");
    let device = world.at(&at).join("device").canonicalize().ok()?;
    let bytes = |what: &str| world.read(&format!("{at}/statistics/{what}_bytes")).trim().parse::<u64>().ok();
    let is = |kind: &str| world.read(&format!("{at}/uevent")).lines().any(|l| l == format!("DEVTYPE={kind}"));
    let what = match () {
        () if is("wlan") || world.at(&format!("{at}/phy80211")).exists() => "Wi-Fi",
        () if is("wwan") => "Mobile",
        () if is("bluetooth") => "Bluetooth",
        () => kind(&name).unwrap_or("Cable"),
    };
    let usb = fs::read_link(device.join("subsystem")).is_ok_and(|s| s.ends_with("usb"));
    Some(Card { name, what, received: bytes("rx")?, sent: bytes("tx")?, comes_and_goes: usb })
}

/// What vnstat has counted.
struct Kept {
    /// Those that are here, and then those that were here before.
    cards: Vec<Card>,
    /// For "today" and so on: its title, and the cards that carried something.
    times: Vec<(&'static str, &'static str, Vec<Card>)>,
    /// How many aren't counted because they only pass on what goes through a card.
    passed_on: usize,
    /// And how many because nobody can tell whether they were cards.
    unclear: usize,
}

impl Kept {
    fn left_out(&self) -> Vec<String> {
        let of = |n: usize| count(n, "connection", "connections");
        let passed_on = (self.passed_on > 0).then(|| {
            format!(
                "Not counted: {} such as a VPN, a bridge or a container. What goes through one goes through a card too",
                of(self.passed_on)
            )
        });
        let unclear = (self.unclear > 0).then(|| {
            let are = if self.unclear == 1 { "isn’t" } else { "aren’t" };
            format!("Not counted: {} that {are} here now and may have been a VPN, a bridge or a container", of(self.unclear))
        });
        passed_on.into_iter().chain(unclear).collect()
    }
}

/// Today, this week and this month, if vnstat runs on this computer. Asking it only reads its database.
fn kept(look: &Look, here: &Here) -> Option<Kept> {
    let text = look.ask(Question::new("vnstat", &["--json"], PATIENCE, LIST))?;
    let all: Value = serde_json::from_str(&text).ok()?;
    // The first version counted in other units.
    let theirs = all["interfaces"].as_array().filter(|_| all["jsonversion"] == "2")?;
    let mut cards: Vec<Card> = here.cards.clone();
    let mut times = TIMES.map(|(name, title)| (name, title, vec![]));
    let (mut passed_on, mut unclear) = (0, 0);
    let mut seen = HashSet::new();
    for one in theirs.iter().take(NAMES) {
        let Some(name) = one["name"].as_str().filter(|name| *name != "lo" && seen.insert(name.to_string())) else { continue };
        let sums = sums(&one["traffic"]);
        if sums.iter().all(|s| *s == (0, 0)) {
            continue;
        }
        let card = match cards.iter().find(|c| c.name == name).cloned() {
            Some(card) => card,
            None if here.others.contains(name) => {
                passed_on += 1;
                continue;
            }
            // Pulled out, or it has another name since the last start.
            None => match kind(name).filter(|_| cards.len() < 2 * MOST) {
                Some(what) => {
                    cards.push(Card { name: name.into(), what, received: 0, sent: 0, comes_and_goes: false });
                    cards[cards.len() - 1].clone()
                }
                None => {
                    unclear += 1;
                    continue;
                }
            },
        };
        for ((_, _, cards), (received, sent)) in times.iter_mut().zip(sums) {
            cards.push(Card { received, sent, comes_and_goes: false, ..card.clone() });
        }
    }
    let place = |card: &Card| cards.iter().position(|c| c.name == card.name);
    for (_, _, used) in &mut times {
        used.retain(Card::used);
        used.sort_by_key(place);
    }
    Some(Kept { times: times.into(), cards, passed_on, unclear })
}

const TIMES: [(&str, &str); 3] = [("today", "Today"), ("week", "The last 7 days"), ("month", "This month")];

/// Received and sent, for each of `TIMES`.
fn sums(traffic: &Value) -> [(u64, u64); 3] {
    let today = jiff::ZonedDateTime::now().date();
    // How many days or months before now an entry is.
    let days = |date: &Value| {
        let day = jiff::civil::Date::new(number(date, "year")?, number(date, "month")?, number(date, "day")?).ok()?;
        Some(today.since(day).ok()?.get_days())
    };
    let months = |date: &Value| {
        Some((today.year() - number::<i16>(date, "year")?) as i32 * 12 + i32::from(today.month()) - i32::from(number::<i8>(date, "month")?))
    };
    let of = |list: &str, wanted: &dyn Fn(&Value) -> bool| {
        let entries: Vec<&Value> = traffic[list].as_array().into_iter().flatten().filter(|e| wanted(&e["date"])).collect();
        let sum = |what: &str| entries.iter().filter_map(|e| e[what].as_u64()).fold(0, u64::saturating_add);
        (sum("rx"), sum("tx"))
    };
    [
        of("day", &|date| days(date) == Some(0)),
        of("day", &|date| days(date).is_some_and(|d| (0..7).contains(&d))),
        of("month", &|date| months(date) == Some(0)),
    ]
}

fn number<T: TryFrom<i64>>(date: &Value, name: &str) -> Option<T> {
    T::try_from(date[name].as_i64()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_cards() {
        for (name, what) in [
            ("eth0", Some("Cable")),
            ("enp0s31f6", Some("Cable")),
            ("enp0s20f0u2u1c2i3", Some("Cable")),
            ("enx00aabbccddee", Some("Cable")),
            ("usb0", Some("Cable")),
            ("wlan1", Some("Wi-Fi")),
            ("wlp3s0", Some("Wi-Fi")),
            ("wwan0", Some("Mobile")),
            ("bnep0", Some("Bluetooth")),
            ("enx-mine", None),
            ("eth0.100", None),
            ("ethereum", None),
            ("wlan", None),
            ("bnep", None),
            ("veth0a1b2c3", None),
            ("wg0", None),
            ("tun0", None),
            ("br0", None),
            ("docker0", None),
            ("é", None),
            ("", None),
        ] {
            assert_eq!(kind(name), what, "{name}");
        }
    }
}
