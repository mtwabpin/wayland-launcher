//! Calendars that were made up, against dates that were worked out by others: the files in tests/data come from the scripts beside them.
use super::*;
use crate::event::When;
use crate::ics::{Budget, Found};
use crate::rule::{Fuel, Rule};
use jiff::ZonedDateTime;
use jiff::civil::DateTime;
use launcher_core::page::{Body, Card};
use launcher_core::secrets::{InMemory, NoSecrets};
use launcher_core::store::{Memory, Store};
use launcher_core::{Block, Commands, Entry, Page, Settings, State as Phase};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

mod provider;
mod reading;

/// A folder that is gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("agenda-{}-{}-{name}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn berlin() -> TimeZone {
    TimeZone::get("Europe/Berlin").unwrap()
}

fn budget() -> Budget {
    Budget { events: 100_000, memory: 64 << 20, fuel: Fuel(30_000_000), end: Instant::now() + Duration::from_secs(60) }
}

fn read(text: &str) -> Found {
    ics::read(text.as_bytes(), &berlin(), &mut budget()).unwrap()
}

/// A calendar with these lines in it.
fn calendar(inside: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}\r\nEND:VCALENDAR\r\n", inside.trim().replace('\n', "\r\n"))
}

fn event(inside: &str) -> String {
    calendar(&format!("BEGIN:VEVENT\n{}\nEND:VEVENT", inside.trim()))
}

fn seconds(text: &str) -> i64 {
    text.parse::<jiff::Timestamp>().unwrap().as_second()
}

/// All times of all events between two moments, as "start|end|title", sorted.
fn times(found: &Found, from: i64, to: i64) -> Vec<String> {
    let day = |t: i64| berlin().to_datetime(jiff::Timestamp::from_second(t).unwrap()).date().to_string();
    let mut out = vec![];
    for event in &found.events {
        event.between(from, to, &mut Fuel(10_000_000), &mut |When { from, to }| {
            let show = |t| if event.whole_day { day(t) } else { t.to_string() };
            out.push(format!("{}|{}|{}", show(from), show(to), event.title));
        });
    }
    out.sort();
    out
}
