//! The rest of an event, read from its file when somebody opens it: notes and links.
use crate::ics::{Lines, Property, hash};
use crate::shelf::open;
use launcher_core::entry::clean;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::Path;

/// More than this is no note.
const NOTES: usize = 20_000;
/// Bytes of the lines that may have links in them.
const TEXTS: usize = 200_000;
const LINKS: usize = 8;

#[derive(Debug, Default, PartialEq)]
pub struct Details {
    pub notes: String,
    /// Whole addresses, those of video calls first.
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    pub host: String,
    pub call: bool,
}

/// Where people meet.
const CALLS: [&str; 14] = [
    "meet.google.com", "zoom.us", "zoom.com", "teams.microsoft.com", "teams.live.com", "webex.com", "whereby.com", "meet.jit.si",
    "gotomeeting.com", "bigbluebutton.org", "chime.aws", "around.co", "skype.com", "meet.goto.com",
];

/// `begins` is where the event was when the file was read. If the file is another one now, nothing is found.
pub fn read(path: &Path, begins: u64, id: u64) -> Option<Details> {
    let mut file = open(path).ok()?;
    file.get_mut().seek(SeekFrom::Start(begins)).ok()?;
    let mut lines = Lines::new(BufReader::new(file));
    let (mut notes, mut texts, mut depth, mut named) = (String::new(), String::new(), 0, None);
    while let Some(line) = lines.next().ok()? {
        let Some(p) = Property::read(&line) else { continue };
        match p.name.as_str() {
            "BEGIN" => depth += 1,
            "END" if depth <= 1 => break,
            "END" => depth -= 1,
            _ if depth > 1 => {}
            "UID" => named = Some(hash(p.value)),
            "DESCRIPTION" => notes = plain(&p.text()),
            // First here, first in the list.
            _ if texts.len() > TEXTS => {}
            "CONFERENCE" | "X-GOOGLE-CONFERENCE" | "X-MICROSOFT-SKYPETEAMSMEETINGURL" | "URL" | "LOCATION" => {
                texts.push_str(&p.text());
                texts.push('\n');
            }
            _ => {}
        }
    }
    // One without a UID has an id made of other things.
    if depth != 1 || named.is_some_and(|n| n != id) {
        return None;
    }
    texts.push_str(&notes);
    Some(Details { links: links(&texts), notes })
}

/// Google and Outlook write notes in HTML. Only the text of it stays, and where its links lead.
fn plain(text: &str) -> String {
    let small = text.to_ascii_lowercase();
    let html = ["<br", "<p>", "<p ", "</", "<div", "<html"].iter().any(|t| small.contains(t));
    let mut out = String::with_capacity(text.len());
    if html {
        let mut rest = text;
        while let Some(at) = rest.find('<') {
            out.push_str(&rest[..at]);
            let Some(end) = rest[at..].find('>') else { break };
            let tag = &rest[at + 1..at + end];
            let name = tag.trim_start_matches('/').split([' ', '/', '\n']).next().unwrap_or_default().to_ascii_lowercase();
            match name.as_str() {
                "br" | "p" | "div" | "li" | "tr" | "ul" | "ol" | "h1" | "h2" | "h3" if !out.ends_with("\n\n") => out.push('\n'),
                "a" if !tag.starts_with('/') => {
                    // The link itself, when its text is something else.
                    let link = tag.split(['"', '\'']).nth(1).filter(|l| l.starts_with("http"));
                    if let Some(link) = link.filter(|l| !rest[at + end + 1..].starts_with(*l)) {
                        out.push_str(link);
                        out.push(' ');
                    }
                }
                _ => {}
            }
            rest = &rest[at + end + 1..];
        }
        out.push_str(if rest.starts_with('<') { "" } else { rest });
        for (code, sign) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
            out = out.replace(code, sign);
        }
    } else {
        out.push_str(text);
    }
    let out: String = out.chars().take(NOTES).collect();
    let mut lines: Vec<String> = out.lines().map(|l| clean(l).trim_end().to_string()).collect();
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n").trim().into()
}

/// The web addresses in a text. Only these can be opened, and only by the user.
fn links(text: &str) -> Vec<Link> {
    let mut all: Vec<Link> = vec![];
    let mut rest = text;
    while let Some(at) = rest.find("http") {
        rest = &rest[at..];
        let end =
            rest.find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '\\' | '^' | '`' | '{' | '}' | '|'));
        let (one, after) = rest.split_at(end.unwrap_or(rest.len()));
        let one = one.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', ')', ']', '*']);
        // "http" alone, or inside a word.
        rest = if after.is_empty() && end.is_none() { "" } else { after };
        let Ok(url) = launcher_http::check_link(one) else { continue };
        let Some(host) = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)) else { continue };
        let call = CALLS.iter().any(|c| host == *c || host.strip_suffix(c).is_some_and(|h| h.ends_with('.')));
        if all.len() < 100 && !all.iter().any(|l| l.url == url) {
            all.push(Link { url, host, call });
        }
    }
    all.sort_by_key(|l| !l.call);
    all.truncate(LINKS);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_and_links() {
        let html = "Hello,<br><b>bring</b> &amp; share<ul><li>one</li></ul><a href=\"https://example.org/plan\">the plan</a> <a \
                    href=\"https://example.org/x\">https://example.org/x</a><p>a &lt; b";
        assert_eq!(plain(html), "Hello,\nbring & share\n\none\n\nhttps://example.org/plan the plan https://example.org/x\na < b");
        assert_eq!(plain("a < b and c > d\n\n\n\nend \u{202e}x"), "a < b and c > d\n\nend x");
        for broken in ["<a", "</", "<br", "<a href=", "x</p", "<<<>>>"] {
            plain(broken);
        }
        let text = "See https://example.org/a, (https://example.org/b) or http://intranet/x. Join: https://us02web.zoom.us/j/1?pwd=x \
                    https://zoom.us.evil.example/j file:///etc/passwd httpfoo https:// https://example.org/a";
        let all: Vec<_> = links(text).into_iter().map(|l| (l.url, l.call)).collect();
        let expected = [
            ("https://us02web.zoom.us/j/1?pwd=x", true),
            ("https://example.org/a", false),
            ("https://example.org/b", false),
            ("http://intranet/x", false),
            ("https://zoom.us.evil.example/j", false),
        ];
        assert_eq!(all, expected.map(|(u, c)| (u.to_string(), c)));
        assert_eq!(links(&"http".repeat(100_000)), []);
        assert_eq!(links(&"http://a.example/x ".repeat(100_000)).len(), 1);
    }
}
