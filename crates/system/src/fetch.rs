//! `fetch`: the computer in a few lines. Neither the name of the user nor of the computer is in it, so that it can be shown to others.
use crate::look::Look;
use crate::words::{fact, size, time};
use crate::world::World;
use launcher_core::{Block, Line, Output};
use std::sync::Arc;
use std::time::Duration;

pub fn show(world: &Arc<World>, out: &Output) {
    let mut facts = facts(world);
    let look = Look::kept(world, out);
    // The one with the home folder.
    if let Some(disk) = look.mounts.home(&look).and_then(|name| look.mounts.disk(name, &look)) {
        let of = disk.size.map(|all| format!(" of {}", size(all))).unwrap_or_default();
        facts.push(("Disk", format!("{} free{of}", size(disk.free))));
    }
    facts.push(("Launcher", env!("CARGO_PKG_VERSION").into()));
    out.block(Block::Text(facts.iter().map(|(label, value)| fact(label, value)).collect::<Vec<Line>>()));
    look.end();
}

/// Only what is known.
fn facts(world: &World) -> Vec<(&'static str, String)> {
    // `NAME="value"`, or `name : value`
    let value = |text: &str, key: &str, sign: char| {
        let mut lines = text.lines().filter_map(|l| l.split_once(sign));
        lines.find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().trim_matches(['"', '\'']).to_string()).filter(|v| !v.is_empty())
    };
    let cpus = world.read("proc/cpuinfo");
    let processor = value(&cpus, "model name", ':').map(|name| {
        let threads = cpus.lines().filter(|l| l.split(':').next().is_some_and(|k| k.trim() == "processor")).count();
        format!("{}, {threads} threads", name.replace("(R)", "").replace("(TM)", ""))
    });
    let memory = world.read("proc/meminfo");
    let kb = |key: &str| value(&memory, key, ':')?.strip_suffix(" kB")?.parse::<u64>().ok()?.checked_mul(1024);
    let memory =
        kb("MemTotal").zip(kb("MemAvailable")).map(|(all, free)| format!("{} of {} in use", size(all.saturating_sub(free)), size(all)));
    let up = world.read("proc/uptime").split(' ').next().and_then(|t| t.parse().ok()).and_then(|t| Duration::try_from_secs_f64(t).ok());
    // Lenovo keeps the name that people know in the version, all others in the name.
    let device = |file: &str| Some(world.read(&format!("sys/class/dmi/id/{file}")).trim().to_string()).filter(|t| !t.is_empty());
    let maker = device("sys_vendor");
    let model = device(if maker.as_deref() == Some("LENOVO") { "product_version" } else { "product_name" });
    [
        ("System", value(&world.read("etc/os-release"), "PRETTY_NAME", '=')),
        ("Kernel", world.read("proc/sys/kernel/osrelease").lines().next().map(String::from)),
        ("Computer", model),
        ("Processor", processor),
        ("Memory", memory),
        ("Desktop", std::env::var("XDG_CURRENT_DESKTOP").ok().filter(|d| !d.is_empty())),
        ("On for", up.map(time)),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some((label, value?)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn only_what_is_known() {
        let t = Folder::new("fetch");
        assert!(facts(&t.world()).iter().all(|f| f.0 == "Desktop"));
        t.file("etc/os-release", "NAME=Some\nPRETTY_NAME=\"Some Linux 7\"\n");
        t.file("proc/cpuinfo", "processor\t: 0\nmodel name\t: Fast(R) One\n\nprocessor\t: 1\nmodel name\t: Fast(R) One\n");
        t.file("proc/meminfo", "MemTotal:       2000000 kB\nMemFree: 1 kB\nMemAvailable:   1000000 kB\n");
        t.file("proc/uptime", "7500.5 1.0\n");
        t.file("sys/class/dmi/id/sys_vendor", "LENOVO\n");
        t.file("sys/class/dmi/id/product_version", "Book 9\n");
        let known: Vec<_> = facts(&t.world()).into_iter().filter(|f| f.0 != "Desktop").map(|(l, v)| format!("{l}: {v}")).collect();
        let want = [
            "System: Some Linux 7", "Computer: Book 9", "Processor: Fast One, 2 threads", "Memory: 1.0 GB of 2.0 GB in use",
            "On for: 2 h 5 min",
        ];
        assert_eq!(known, want);
    }
}
