//! `feed.parse`: RSS, RDF and Atom. It runs in the sandbox, because the text comes from strangers.
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{Value, json};

/// How much of a summary is kept.
const SUMMARY: usize = 600;

pub fn parse(text: &str) -> Result<Value, String> {
    let options = ParsingOptions { allow_dtd: true, nodes_limit: 200_000, ..ParsingOptions::default() };
    let document = Document::parse_with_options(text.trim_start_matches('\u{feff}').trim_start(), options).map_err(|e| format!("not a feed: {e}"))?;
    let root = document.root_element();
    let atom = name(root) == "feed";
    if !atom && !["rss", "rdf"].contains(&name(root).to_lowercase().as_str()) {
        return Err(format!("not a feed: it starts with <{}>", name(root)));
    }
    let channel = if atom { root } else { child(root, "channel").unwrap_or(root) };
    // In RDF the items lie beside the channel.
    let items = root.descendants().filter(|n| name(*n) == if atom { "entry" } else { "item" }).take(500).map(item);
    Ok(json!({ "title": words(&first(channel, &["title"])), "link": link(channel), "items": items.collect::<Vec<_>>() }))
}

fn item(n: Node) -> Value {
    let link = link(n);
    let title = words(&first(n, &["title"]));
    let text = words(&first(n, &["description", "summary", "encoded", "content"]));
    let id = first(n, &["guid", "id"]);
    json!({
        "id": if !id.is_empty() { id } else if !link.is_empty() { link.clone() } else { title.clone() },
        "title": title, "link": link, "date": first(n, &["pubDate", "published", "updated", "date"]),
        "text": text.chars().take(SUMMARY).collect::<String>(),
    })
}

/// Without the prefix: dc:date is a date too.
fn name<'a>(n: Node<'a, '_>) -> &'a str {
    n.tag_name().name()
}
fn child<'a, 'd>(n: Node<'a, 'd>, wanted: &str) -> Option<Node<'a, 'd>> {
    n.children().find(|c| name(*c) == wanted)
}
/// The text of the first of these that has any.
fn first(n: Node, names: &[&str]) -> String {
    let text = |c: Node| c.descendants().filter_map(|d| if d.is_text() { d.text() } else { None }).collect::<String>().trim().to_string();
    names.iter().filter_map(|w| child(n, w).map(text)).find(|t| !t.is_empty()).unwrap_or_default()
}
fn link(n: Node) -> String {
    let links = || n.children().filter(|c| name(*c) == "link");
    let atom = links().filter(|l| l.attribute("rel").is_none_or(|r| r == "alternate")).find_map(|l| l.attribute("href"));
    atom.map_or_else(|| first(n, &["link"]), |l| l.trim().into())
}

/// Text without HTML: tags away, and the characters that are written as a word or a number.
fn words(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('<') {
            // A lone “<” is only a character.
            let tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
            match rest.find('>').filter(|_| tag) {
                Some(end) => {
                    out.push(' ');
                    rest = &rest[end + 1..];
                }
                None => {
                    out.push('<');
                    rest = &rest[1..];
                }
            }
            continue;
        }
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let known = end.and_then(|end| {
            let word = &rest[1..end];
            let number = word.strip_prefix('#').and_then(|n| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok()));
            let c = match word {
                "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => ' ', "hellip" => '…', "mdash" => '—', "ndash" => '–',
                "lsquo" => '‘', "rsquo" => '’', "ldquo" => '“', "rdquo" => '”',
                _ => char::from_u32(number?)?,
            };
            Some((c, end + 1))
        });
        let (c, length) = known.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[length..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_of_feeds() {
        let rss = r#"<?xml version="1.0"?><!DOCTYPE rss><rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><title>News &amp; more</title>
            <link>https://n.example.org/</link><item><title><![CDATA[<b>One</b> &amp; two]]></title><link> https://n.example.org/1 </link><dc:date>2026-12-24</dc:date>
            <description>&lt;p&gt;It&amp;#8217;s 3 &lt; 4&lt;/p&gt;&lt;p&gt;Next&lt;/p&gt;</description></item></channel></rss>"#;
        let v = parse(rss).unwrap();
        assert_eq!((&v["title"], &v["link"]), (&json!("News & more"), &json!("https://n.example.org/")));
        let want = json!({ "id": "https://n.example.org/1", "title": "One & two", "link": "https://n.example.org/1", "date": "2026-12-24", "text": "It’s 3 < 4 Next" });
        assert_eq!(v["items"], json!([want]));

        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title type="html">A</title><link rel="self" href="x"/><link href="https://a.example.org/"/>
            <entry><id>urn:1</id><title>First</title><link rel="alternate" href="https://a.example.org/1"/><updated>2026-12-24T10:00:00Z</updated>
            <content type="xhtml"><div xmlns="http://www.w3.org/1999/xhtml"><p>Hello <i>there</i></p></div></content></entry></feed>"#;
        let v = parse(atom).unwrap();
        assert_eq!(v["link"], "https://a.example.org/");
        let want = json!({ "id": "urn:1", "title": "First", "link": "https://a.example.org/1", "date": "2026-12-24T10:00:00Z", "text": "Hello there" });
        assert_eq!(v["items"], json!([want]));

        let rdf = r##"<rdf:RDF xmlns:rdf="r" xmlns="p"><channel><title>R</title></channel><item><title>x</title></item><item/></rdf:RDF>"##;
        assert_eq!(parse(rdf).unwrap()["items"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn broken_feeds() {
        for bad in ["", "hello", "<html></html>", "<rss>", "{\"a\":1}"] {
            assert!(parse(bad).unwrap_err().starts_with("not a feed"), "{bad}");
        }
        // Entities that grow without end.
        let bomb = format!("<!DOCTYPE rss [<!ENTITY a \"{0}\"><!ENTITY b \"{1}\"><!ENTITY c \"{2}\">]><rss><channel><title>&c;</title></channel></rss>", "x".repeat(1000), "&a;".repeat(1000), "&b;".repeat(1000));
        assert!(parse(&bomb).is_err());
        assert_eq!(words("a & b &unknown; &#xFFFFFFFF; <3 <b"), "a & b &unknown; &#xFFFFFFFF; <3 <b");
        let text = "é<b>&amp;ß</b>&#8217;";
        for i in 0..text.chars().count() {
            words(&text.chars().take(i).collect::<String>());
        }
    }
}
