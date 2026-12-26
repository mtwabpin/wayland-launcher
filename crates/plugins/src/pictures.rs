//! Pictures from the web in a page, `image = "https://…"`. The launcher gets them under the plugin's permission for the internet, with its hosts and
//! its limits. A picture that can't be had leaves a line in its place, not a page that doesn't open.
use crate::api::{REQUESTS, allowed, once_more};
use crate::run::{Run, Stop};
use crate::{files, keys, pace};
use launcher_http as http;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// So many are fetched at the same time.
const AT_ONCE: usize = 6;
const TIME: Duration = Duration::from_secs(10);
/// One that failed is tried again after this, when the page is shown anew.
const AGAIN: Duration = Duration::from_secs(30);
/// Bytes that stay in memory for a page that shows them again, without those that it shows now.
const KEPT: usize = 8 << 20;

type Got = Result<Arc<[u8]>, String>;

/// Those of the open page, by address.
#[derive(Default)]
pub struct Pictures(BTreeMap<String, (Got, Instant)>);

impl Pictures {
    pub fn find(&self, address: &str) -> Got {
        self.0.get(address).map_or_else(|| Err("nobody has asked for it".into()), |p| p.0.clone())
    }
    fn size(&self) -> usize {
        self.0.values().filter_map(|p| p.0.as_ref().ok()).map(|p| p.len()).sum()
    }
}

/// Is this from the web, and not a file of the plugin?
pub fn is_address(image: &str) -> bool {
    image.contains("://")
}

/// Get what these cards need and isn't here yet. The inner error is for the plugin: it isn't allowed to do this.
pub fn get(run: &mut Run, cards: &[Value]) -> Result<Result<(), String>, Stop> {
    let needed: BTreeSet<&str> = cards.iter().filter_map(|c| c.get("image")?.as_str()).filter(|i| is_address(i)).collect();
    if needed.is_empty() {
        return Ok(Ok(()));
    }
    if let Err(e) = allowed(run, "internet") {
        return Ok(Err(e));
    }
    if run.pictures.size() > KEPT {
        run.pictures.0.retain(|address, _| needed.contains(address.as_str()));
    }
    let fine = |run: &Run, address: &str| run.pictures.0.get(address).is_some_and(|(got, at)| got.is_ok() || at.elapsed() < AGAIN);
    let missing: Vec<String> = needed.into_iter().filter(|a| !fine(run, a)).map(String::from).collect();
    let hosts = run.plugin.manifest.as_ref().and_then(|m| m.permissions.internet.as_ref()).map(|i| i.hosts.clone()).unwrap_or_default();
    let mut all = vec![];
    for address in missing {
        if let Err(e) = once_more(&mut run.used.requests, REQUESTS, "requests") {
            return Ok(Err(e));
        }
        let (plugin, limit, mut rules) = (run.plugin.id.clone(), files::LIMIT, hosts.clone());
        let mut request = http::Request {
            plugin,
            method: "GET".into(),
            url: address.clone(),
            headers: vec![],
            body: None,
            timeout: TIME.min(run.left()),
            limit,
        };
        let sent = match keys::fill(run, &mut request, None, &mut rules)? {
            Ok(sent) => sent,
            Err(e) => return Ok(Err(e)),
        };
        run.costs(pace::price("http.get")); // The threads that get them are not the one that `slowly` counts.
        all.push((address, request, rules, sent));
    }
    let host = run.host.clone();
    let got = run.slowly(move || {
        let one = |(address, request, rules, sent): (String, http::Request, Vec<String>, keys::Sent)| {
            let mut seen = vec![];
            let got = host.http.fetch_seen(&rules, &request, &mut seen).and_then(picture);
            (address, got, sent, seen)
        };
        let mut done = vec![];
        while !all.is_empty() {
            let some = all.split_off(all.len().saturating_sub(AT_ONCE));
            std::thread::scope(|s| {
                let threads: Vec<_> = some.into_iter().map(|a| s.spawn(|| one(a))).collect();
                done.extend(threads.into_iter().filter_map(|t| t.join().ok()));
            });
        }
        done
    })?;
    for (address, got, sent, seen) in got {
        let got = match got {
            Err(e) => Err(keys::Search::new(run, &sent, &seen)?.hide(run, e)?),
            got => got,
        };
        match got {
            Err(e) if e.starts_with("not allowed") => return Ok(Err(e)),
            got => drop(run.pictures.0.insert(address, (got, Instant::now()))),
        }
    }
    Ok(Ok(()))
}

/// The same kinds as from a file. Sites often send a page with an apology instead.
fn picture(answer: http::Answer<Vec<u8>>) -> Got {
    let is = |start: &[u8]| answer.body.starts_with(start);
    let known = is(b"\x89PNG\r\n\x1a\n") || is(b"\xff\xd8\xff") || is(b"GIF8") || is(b"RIFF") && answer.body.get(8..12) == Some(b"WEBP");
    match answer.status {
        200 if known => Ok(answer.body.into()),
        200 => Err("what is there isn't a png, jpg, webp or gif".into()),
        status => Err(format!("the website answered with {status}")),
    }
}
