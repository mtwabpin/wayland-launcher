//! Calendars from the web. What came last stays on the disk, so that the agenda is there at once and without internet. A server is asked once an
//! hour at most, only when somebody looks, and only whether there is something new.
use crate::sources;
use launcher_core::Secret;
use launcher_http::{Http, Request};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Milliseconds.
pub const HOUR: i64 = 3_600_000;
/// Without an answer nobody was bothered, and the internet may be back soon.
const AGAIN: i64 = 300_000;
const PATIENCE: Duration = Duration::from_secs(30);

/// What we know about the copy on the disk. All times in milliseconds since 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Copy {
    pub etag: String,
    pub modified: String,
    /// When the server last said that this is the newest. 0: there is no copy.
    pub fresh: i64,
    /// Don't ask before this time.
    pub next: i64,
    /// Why it didn't work the last time.
    pub problem: String,
}

pub fn file(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.ics"))
}

pub fn forget(folder: &Path, id: &str) {
    // “.new” is one that was being written when the launcher ended.
    for end in ["ics", "json", "ics.new", "json.new"] {
        let _ = std::fs::remove_file(folder.join(format!("{id}.{end}")));
    }
}

impl Copy {
    pub fn read(folder: &Path, id: &str) -> Copy {
        let text = std::fs::read(folder.join(format!("{id}.json"))).unwrap_or_default();
        let copy: Copy = serde_json::from_slice(&text).unwrap_or_default();
        // Without the file itself nothing of that helps.
        if copy.fresh > 0 && !file(folder, id).exists() { Copy { next: copy.next, ..Copy::default() } } else { copy }
    }

    /// Is it time to ask? Also when somebody has set the clock back.
    pub fn old(&self, now: i64) -> bool {
        now >= self.next || self.next > now + HOUR
    }
}

/// Ask for a newer version, and keep it. The error is for the user.
pub fn fetch(http: &Http, folder: &Path, id: &str, host: &str, address: &Secret, now: i64) -> Copy {
    let mut copy = Copy::read(folder, id);
    copy.problem = String::new();
    match ask(http, host, address, &copy) {
        Ok(None) => (copy.fresh, copy.next) = (now, now + HOUR),
        Ok(Some((text, etag, modified))) => match sources::write(folder, &format!("{id}.ics"), without(&text, address).as_bytes()) {
            Ok(()) => copy = Copy { etag, modified, fresh: now, next: now + HOUR, problem: String::new() },
            Err(why) => (copy.next, copy.problem) = (now + HOUR, why),
        },
        Err((answered, why)) => {
            // The address could stand in it, and the address is a key.
            let why = if why.contains("://") || why.contains('?') || why.len() > 300 { format!("{host} can't be asked") } else { why };
            (copy.next, copy.problem) = (now + if answered { HOUR } else { AGAIN }, launcher_core::entry::clean(&why));
        }
    }
    let known = serde_json::to_vec(&copy).unwrap_or_default();
    sources::told(sources::write(folder, &format!("{id}.json"), &known));
    copy
}

/// A calendar can say where it comes from, and that is its address with the key. Such a line isn't kept. From an event only the address is taken.
fn without(text: &str, address: &Secret) -> String {
    // Without the host, which may be written in another way.
    let key = address.reveal().split_once("://").and_then(|(_, rest)| rest.find('/').map(|at| &rest[at..])).unwrap_or_default();
    let path = key.split('?').next().unwrap_or_default();
    // Shorter ones have no key in them, and are in many texts.
    let long = |k: &str| k.len() >= 10;
    let mut out = String::with_capacity(text.len());
    let (mut rest, mut event) = (text, false);
    while !rest.is_empty() {
        // One line with all that is folded into it.
        let ends = |at: &usize| !rest[at + 1..].starts_with([' ', '\t']);
        let end = rest.match_indices('\n').map(|(at, _)| at).find(ends).map_or(rest.len(), |at| at + 1);
        let (folded, after) = rest.split_at(end);
        rest = after;
        let joined;
        let line = if folded.trim_end().contains('\n') {
            joined = folded.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
            &joined
        } else {
            folded
        };
        match line.trim().to_ascii_uppercase().as_str() {
            "BEGIN:VEVENT" => event = true,
            "END:VEVENT" => event = false,
            _ if !event && long(path) && line.contains(path) => continue,
            _ if event && long(key) && line.contains(key) => {
                out.push_str(&taken_out(line, key));
                continue;
            }
            _ => {}
        }
        out.push_str(folded);
    }
    out
}

/// The key goes, but not from the address of something else that only begins like it: a page of the same website.
fn taken_out(line: &str, key: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(key) {
        let after = &rest[at + key.len()..];
        let more = after.trim_start_matches('.').starts_with(|c: char| c.is_alphanumeric() || "/_-%&=~+".contains(c));
        out.push_str(&rest[..at]);
        out.push_str(if more { key } else { "/" });
        rest = after;
    }
    out + rest
}

type New = (String, String, String);

/// None: what we have is still right. An error says too whether the server has answered at all.
fn ask(http: &Http, host: &str, address: &Secret, copy: &Copy) -> Result<Option<New>, (bool, String)> {
    let mut headers = vec![("Accept".to_string(), "text/calendar, */*;q=0.1".to_string())];
    if copy.fresh > 0 {
        let known = [("If-None-Match", &copy.etag), ("If-Modified-Since", &copy.modified)];
        headers.extend(known.into_iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.into(), v.clone())));
    }
    let request = Request {
        plugin: "calendar".into(),
        method: "GET".into(),
        url: address.reveal().into(),
        headers,
        body: None,
        timeout: PATIENCE,
        limit: launcher_http::MOST,
    };
    let answer = http.fetch(&[host.into()], &request).map_err(|why| {
        // It has sent us somewhere else, or sent too much: asking again soon doesn't help.
        (why.starts_with("not allowed") || why.contains("sent"), why)
    })?;
    let no = |why: String| Err((true, why));
    match answer.status {
        304 if copy.fresh > 0 => return Ok(None),
        200 => {}
        401 | 403 => return no(format!("{host} doesn't give this calendar away. Its address may have changed ({})", answer.status)),
        404 | 410 => return no(format!("{host} has no calendar at this address any more ({})", answer.status)),
        429 => return no(format!("{host} was asked too often")),
        status => return no(format!("{host} has a problem ({status})")),
    }
    let text = answer.body.trim_start_matches('\u{feff}').trim();
    let has = |part: Option<&str>, what: &str| part.is_some_and(|p| p.eq_ignore_ascii_case(what));
    if !has(text.get(..15), "BEGIN:VCALENDAR") {
        return no(format!("{host} sent something that isn't a calendar"));
    }
    // A connection that broke off must not take the events of next month away.
    if !has(text.get(text.len().saturating_sub(13)..), "END:VCALENDAR") {
        return Err((false, format!("{host} sent only a part of the calendar")));
    }
    let header = |name: &str| {
        let value = answer.headers.get(name).filter(|v| v.len() <= 1000 && v.bytes().all(|b| (b' '..=b'~').contains(&b)));
        value.cloned().unwrap_or_default()
    };
    Ok(Some((text.into(), header("etag"), header("last-modified"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_own_address_isnt_kept() {
        let text = |own: &str| {
            format!(
                "BEGIN:VCALENDAR\r\nSOURCE;VALUE=URI:{own}\r\nX-A:b\r\nBEGIN:VEVENT\r\nUID:1\r\nDESCRIPTION:See {own}. Cake: \
                 https://club.example/calendar-of-events/cake\r\nEND:VEVENT\r\nEND:VCALENDAR"
            )
        };
        let clean = |own: &str, text: &str| without(text, &Secret::new(own.into()));
        for own in ["https://club.example/calendar-of-events", "https://club.example/calendar-of-events/?ical=1&key=abc"] {
            let expected = text("https://club.example/").replace("SOURCE;VALUE=URI:https://club.example/\r\n", "");
            assert_eq!(clean(own, &text(own)), expected, "{own}");
            // Folded in the middle of it.
            let folded = text(own).replace("dar-of-ev", "dar-\r\n of-ev");
            assert_eq!(clean(own, &folded).replace("\r\n of", "of").replace("\r\n", "\n"), expected.replace("\r\n", "\n"), "{own}");
        }
        // Too short for a key, and nothing at all.
        assert_eq!(clean("https://club.example/a.ics", &text("/a.ics")), text("/a.ics"));
        assert_eq!(clean("https://club.example", &text("https://club.example")), text("https://club.example"));
    }
}
