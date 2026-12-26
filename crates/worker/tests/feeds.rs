//! What websites can do to the feeds plugin, with a pretended one in place of the internet.
mod common;
use common::{Launcher, folder};
use launcher_core::page::{Body, Card, Row};
use launcher_core::{Event, Page, PageEvent, State};
use launcher_plugins::Http;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
enum Answer {
    Text(String),
    /// The first half, and then one byte at a time.
    Drip(String),
    /// Nothing at all.
    Silent,
    /// What stands behind the version of HTTP, the headers, and the text.
    Full(&'static str, &'static str, String),
}
use Answer::{Drip, Full, Silent, Text};

/// What each website answers, by its name, and what it was asked, in small letters.
#[derive(Default)]
struct Websites(Mutex<HashMap<String, (Answer, Vec<String>)>>);

impl Websites {
    fn open() -> (Arc<Websites>, SocketAddr) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (all, at) = (Arc::new(Websites::default()), listener.local_addr().unwrap());
        let websites = all.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let websites = websites.clone();
                std::thread::spawn(move || {
                    let head = BufReader::new(&stream).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
                    let head: Vec<String> = head.map(|l| l.to_lowercase()).collect();
                    let host = head.iter().find_map(|l| l.strip_prefix("host: ")).unwrap_or_default();
                    let Some(answer) = websites.0.lock().unwrap().get_mut(host).map(|(answer, asked)| {
                        asked.push(head.join("\n"));
                        answer.clone()
                    }) else {
                        return;
                    };
                    let _ = reply(&stream, answer); // The plugin may have gone.
                });
            }
        });
        (all, at)
    }
    fn set(&self, host: &str, answer: Answer) {
        self.0.lock().unwrap().insert(host.into(), (answer, vec![]));
    }
    fn asked(&self, host: &str) -> usize {
        self.0.lock().unwrap()[host].1.len()
    }
    /// The last question, with its headers.
    fn head(&self, host: &str) -> String {
        self.0.lock().unwrap()[host].1.last().cloned().unwrap_or_default()
    }
}

fn reply(mut out: impl Write, answer: Answer) -> std::io::Result<()> {
    let (text, now) = match &answer {
        Text(text) => (text, text.len()),
        Drip(text) => (text, text.len() / 2),
        Silent => {
            std::thread::sleep(Duration::from_secs(60));
            return Ok(());
        }
        Full(status, headers, text) => {
            return write!(out, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{text}", text.len());
        }
    };
    write!(out, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", text.len())?;
    out.write_all(&text.as_bytes()[..now])?;
    for byte in &text.as_bytes()[now..] {
        std::thread::sleep(Duration::from_millis(300));
        out.write_all(&[*byte])?;
    }
    Ok(())
}

/// The last tab of the page.
const WEBSITES: usize = 3;
/// How long the page waits for one website, in the code of the plugin.
const PATIENCE: (&str, &str) = ("const EACH = 5;", "const EACH = ");

fn channel(title: &str, items: &str) -> String {
    format!("<rss><channel><title>{title}</title>{items}</channel></rss>")
}
fn article(title: &str, link: &str) -> String {
    format!("<item><title>{title}</title><link>{link}</link></item>")
}
/// A good feed with one article.
fn good(title: &str, n: usize) -> Answer {
    Text(channel(title, &article(&format!("{title} {n}"), &format!("https://x.example.org/{title}/{n}"))))
}

/// The plugin as it is, but without its timer, which would ask the websites as well, at any moment. `patience`: seconds for one website.
fn launcher(patience: u32) -> (Launcher, Arc<Websites>) {
    let (websites, at) = Websites::open();
    let l = Launcher::bare(folder(), Http::with_server(at));
    let from = common::shipped().join("feeds");
    let read = |name: &str| std::fs::read_to_string(from.join(name)).unwrap();
    let change = |text: String, from: &str, to: &str| {
        assert!(text.contains(from), "there is no {from} in the plugin any more");
        text.replace(from, to)
    };
    let code = change(read("main.js"), "timer(\"fetch\"", "command(\"fetch\"");
    let code = change(code, PATIENCE.0, &format!("{}{patience}", PATIENCE.1));
    let toml = change(change(read("plugin.toml"), "[[timer]]", "[[command]]"), "every = \"30m\"\n", "");
    let to = l.dir.join("launcher/plugins/feeds");
    std::fs::create_dir_all(&to).unwrap();
    for file in std::fs::read_dir(&from).unwrap().flatten() {
        std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    std::fs::write(to.join("main.js"), code).unwrap();
    std::fs::write(to.join("plugin.toml"), toml).unwrap();
    l.text("plugin reload");
    l.text("plugin allow feeds");
    l.engine.opened();
    l.others.lock().unwrap().clear(); // The page with the question.
    (l, websites)
}
/// Add these websites in this order, which is also the order in which they are asked. Then let them answer something else.
fn follow(l: &Launcher, websites: &Websites, all: Vec<(&str, Answer)>) {
    for (host, _) in &all {
        websites.set(host, good(host, 0)); // Only a good one can be added.
        assert_eq!(l.text(&format!("feeds add {host}")), format!("Added {host}"));
    }
    all.into_iter().for_each(|(host, answer)| websites.set(host, answer));
}
fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}
fn rows(p: &Page) -> Vec<Row> {
    p.cards
        .iter()
        .find_map(|c| if let Body::List { rows, .. } = &c.body { Some(rows.clone()) } else { None })
        .unwrap_or_else(|| panic!("{p:?}"))
}

/// Press “Look for news”, and wait until this article is there. The page must stay open meanwhile.
fn look(l: &Launcher, p: &Page, article: &str) -> Arc<Page> {
    assert!(!rows(p).iter().any(|r| r.title == article), "“{article}” is there before anybody looked");
    l.engine.page_event(p, PageEvent::Button(p.buttons[0].id.clone()));
    l.wait(|e| match e {
        Event::ClosePage { page, .. } if *page == p.id => panic!("the page closed itself while it waited for “{article}”"),
        Event::Page(p) if rows(p).iter().any(|r| r.title == article) => Some(p.clone()),
        _ => None,
    })
}
fn open(l: &Launcher) -> Arc<Page> {
    l.engine.submit("feeds");
    page(l)
}
/// What the page says about a website, below its name.
fn about(l: &Launcher, p: &Page, host: &str) -> String {
    l.engine.page_event(p, PageEvent::Tab(WEBSITES));
    l.wait(|e| match e {
        Event::Page(p) if p.tab == WEBSITES => rows(p).into_iter().find(|r| r.subtitle.contains(host)).map(|r| r.subtitle),
        _ => None,
    })
}

/// Files that are made to end or block whoever reads them. The website before it and the one after it have their news all the same, and
/// the page stays open.
#[test]
fn hostile_files() {
    let entities: String = (1..10).map(|i| format!("<!ENTITY a{i} \"{}\">", format!("&a{};", i - 1).repeat(10))).collect();
    // What the page says about the website: nothing, or something with these words in it.
    let cases = [
        ("harmless", good("harmless", 1), None), // Without this one the others prove nothing.
        ("deep", Text("<a>".repeat(900_000)), Some("")),
        ("closed", Text(channel("x", &format!("{}{}", "<a>".repeat(500_000), "</a>".repeat(500_000)))), Some("")),
        (
            "entities",
            Text(format!("<!DOCTYPE rss [<!ENTITY a0 \"lol\">{entities}]>{}", channel("&a9;", &article("x", "https://x.example.org/x")))),
            Some("not a feed"),
        ),
        ("many", Text(channel("x", &article("x", "y").repeat(90_000))), Some("")),
        ("fewer", Text(channel("x", &article("x", "y").repeat(5_000))), None),
        ("long", Text(channel("x", &article(&"&lt;b&gt;x".repeat(400_000), "https://x.example.org/long"))), None),
        ("bytes", Text("\u{0}\u{1}\u{2}".into()), Some("not a feed")),
        ("empty", Text(" ".into()), Some("not a feed")),
        ("page", Text("<html><body>Hello</body></html>".into()), Some("not a feed")),
        ("large", Text(channel("x", &" ".repeat(5 << 20))), Some("more than 4 MB")),
    ];
    for (name, answer, problem) in cases {
        let (l, websites) = launcher(5);
        let host = format!("{name}.example.org");
        follow(&l, &websites, vec![("before.example.org", good("Before", 1)), (&host, answer), ("after.example.org", good("After", 1))]);
        let start = Instant::now();
        let p = look(&l, &open(&l), "After 1");
        assert!(rows(&p).iter().any(|r| r.title == "Before 1"), "{name}: {p:?}");
        assert_eq!(websites.asked(&host), 1, "{name}: nobody read the hostile file");
        let says = about(&l, &p, &host);
        println!("{name}: {:?}, {says}", start.elapsed());
        let (error, _) = says.split_once(&format!("https://{host}")).unwrap_or_else(|| panic!("{says}"));
        assert!(problem.map_or(error.is_empty(), |p| !error.is_empty() && error.contains(p)), "{name}: {says}");
        assert_eq!(l.text("plugin log feeds"), "Nothing yet from Feeds", "{name}");
    }
}

/// One website says nothing, another one sends a byte now and then. The good one after them still has its news.
#[test]
fn slow_websites() {
    let (l, websites) = launcher(1); // No test can wait as long as a person.
    let Text(news) = good("Drip", 1) else { unreachable!() };
    follow(&l, &websites, vec![("silent.example.org", Silent), ("drip.example.org", Drip(news)), ("after.example.org", good("After", 1))]);
    let start = Instant::now();
    let p = look(&l, &open(&l), "After 1");
    let took = start.elapsed();
    assert!((2.0..8.0).contains(&took.as_secs_f64()), "{took:?} for two websites that get a second each");
    for host in ["silent.example.org", "drip.example.org"] {
        assert_eq!(websites.asked(host), 1, "{host}");
        let says = about(&l, &p, host);
        assert!(says.contains("didn't answer in time"), "{says}");
    }
}

/// While the page looks for news, it says so and still answers. At the end it names the websites that didn't.
#[test]
fn a_page_that_answers() {
    let (l, websites) = launcher(1);
    follow(&l, &websites, vec![("silent.example.org", Silent), ("quiet.example.org", Silent), ("after.example.org", good("After", 1))]);
    let p = open(&l);
    let start = Instant::now();
    l.engine.page_event(&p, PageEvent::Button("fetch".into()));
    let p = page(&l);
    assert_eq!((p.buttons[0].id.as_str(), p.buttons[0].label.as_str(), rows(&p).len()), ("busy", "Looking at website 1 of 3", 3));
    l.engine.page_event(&p, PageEvent::Button("busy".into())); // Does nothing.
    l.engine.page_event(&p, PageEvent::Tab(WEBSITES));
    let p = l.wait(|e| {
        if let Event::Page(p) = e
            && p.tab == WEBSITES
        {
            Some(p.clone())
        } else {
            None
        }
    });
    assert_eq!(p.buttons[0].id, "busy", "the other tab came only at the end, after {:?}", start.elapsed());
    l.engine.page_event(&p, PageEvent::Tab(0));
    let p = l.wait(|e| {
        if let Event::Page(p) = e
            && p.buttons[0].id == "fetch"
        {
            Some(p.clone())
        } else {
            None
        }
    });
    let Body::Text(note) = &p.cards[0].body else { panic!("{p:?}") };
    assert_eq!(note[0].text(), "No news from silent.example.org, quiet.example.org. The tab “Websites” says why");
    assert!(rows(&p).iter().any(|r| r.title == "After 1"));
}

/// `Event::Open` is all that reaches the browser. So whatever comes here is what a made-up browser would have opened.
#[test]
fn links_that_lead_nowhere() {
    let (l, websites) = launcher(5);
    let bad = ["javascript:alert(1)", "JavaScript:alert(1)", "file:///etc/passwd", "data:text/html,x", "https:", "//x.example.org/a"];
    let items: String = bad.iter().enumerate().map(|(i, link)| article(&format!("Bad {i}"), link)).collect();
    let fine = "https://x.example.org/fine";
    follow(&l, &websites, vec![("links.example.org", Text(channel("Links", &(items + &article("Fine", fine)))))]);
    let p = look(&l, &open(&l), "Fine");
    let all = rows(&p);
    for i in 0..bad.len() {
        assert!(all.iter().any(|r| r.title == format!("Bad {i}")), "{all:?}");
    }
    let opened = |l: &Launcher| {
        let mut others = l.others.lock().unwrap();
        std::mem::take(&mut *others)
            .into_iter()
            .filter_map(|e| if let Event::Open { url, .. } = e { Some(url) } else { None })
            .collect::<Vec<_>>()
    };
    // Enter on every row, and at last on the good one: what a page is told, it does in this order.
    for r in all.iter().filter(|r| r.title.starts_with("Bad")).chain(all.iter().filter(|r| r.title == "Fine")) {
        l.engine.page_event(&p, PageEvent::Row { card: "news".into(), row: r.id.clone(), button: None });
    }
    l.wait(|e| matches!(e, Event::Open { url, .. } if url == fine).then_some(()));
    assert_eq!(opened(&l), [""; 0], "opened before the good one");
    // The same from the prompt.
    for (i, link) in bad.iter().enumerate() {
        let found = l.search(&format!("f bad {i}"));
        assert_eq!(found[0].title, format!("Bad {i}"));
        l.activate(&found[0]);
        let e = l.wait(|e| match e {
            Event::Entry(e) if matches!(e.state, State::Failed(_)) => Some(e.text()),
            Event::Open { url, .. } => panic!("opened {url}"),
            _ => None,
        });
        println!("{link}: {e}");
    }
    l.activate(&l.search("f fine")[0]);
    l.wait(|e| matches!(e, Event::Open { url, .. } if url == fine).then_some(()));
    assert_eq!(opened(&l), [""; 0], "opened before the good one");
}

fn database(l: &Launcher) -> rusqlite::Connection {
    rusqlite::Connection::open(l.dir.join("launcher/plugins.sqlite")).unwrap()
}
fn stored(l: &Launcher, key: &str) -> Value {
    let text = database(l).query_row("SELECT value FROM store WHERE plugin = 'feeds' AND key = ?1", [key], |r| r.get::<_, String>(0));
    text.map_or(Value::Null, |t| serde_json::from_str(&t).unwrap())
}
/// As if the plugin had stored it.
fn store(l: &Launcher, key: &str, value: &Value) {
    let sql = "INSERT INTO store (plugin, key, value) VALUES ('feeds', ?1, ?2) ON CONFLICT DO UPDATE SET value = ?2";
    database(l).execute(sql, [key, &value.to_string()]).unwrap();
}
/// Let the timer ask this feed now, whatever it was told before. Returns what is stored about it afterwards.
fn fetch(l: &Launcher, key: &str) -> Value {
    let mut feed = stored(l, key);
    feed["next"] = json!(0);
    store(l, key, &feed);
    l.text("fetch");
    stored(l, key)
}
const FIRST: &str = "feed/000000000001";

/// How long until the next question, in minutes.
fn pause(feed: &Value) -> i64 {
    ((feed["next"].as_f64().unwrap() - feed["checked"].as_f64().unwrap()) / 60.).round() as i64
}
fn send(l: &Launcher, p: &Page, event: PageEvent) -> Arc<Page> {
    l.engine.page_event(p, event);
    page(l)
}
fn press(l: &Launcher, p: &Page, card: &str, title: &str, button: &str) -> Arc<Page> {
    let row = rows(p).into_iter().find(|r| r.title == title).unwrap_or_else(|| panic!("no {title} in {p:?}"));
    send(l, p, PageEvent::Row { card: card.into(), row: row.id, button: Some(button.into()) })
}
/// All lines of the first card with a text.
fn said(p: &Page) -> Option<String> {
    let text = |c: &Card| if let Body::Text(t) = &c.body { Some(t.iter().map(|l| l.text()).collect::<Vec<_>>().join("\n")) } else { None };
    p.cards.iter().find_map(text)
}
/// Brings the list of another reader. The answer is the page after it has looked for news.
fn import(l: &Launcher, list: &str) -> Arc<Page> {
    let p = open(l);
    let p = send(l, &p, PageEvent::Tab(WEBSITES));
    let p = send(l, &p, PageEvent::Button("import".into()));
    l.engine.page_event(&p, submit("import", &[("opml", json!(format!("<opml>{list}</opml>")))]));
    l.wait(|e| if let Event::Page(p) = e { (said(p).is_some() && p.buttons[0].id == "fetch").then(|| p.clone()) } else { None })
}
fn titles(p: &Page) -> Vec<String> {
    rows(p).into_iter().map(|r| r.title).collect()
}
fn submit(card: &str, values: &[(&str, Value)]) -> PageEvent {
    PageEvent::Submit { card: card.into(), values: values.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() }
}
fn told(l: &Launcher) -> Vec<(String, String)> {
    let others = std::mem::take(&mut *l.others.lock().unwrap());
    others.into_iter().filter_map(|e| if let Event::Notify { title, text, .. } = e { Some((title, text)) } else { None }).collect()
}

#[test]
fn a_website_is_asked_only_for_what_is_new() {
    let (l, websites) = launcher(5);
    let host = "a.example.org";
    let marks = "ETag: \"v1\"\r\nLast-Modified: Thu, 24 Dec 2026 18:30:00 GMT\r\n";
    let Text(text) = good("A", 1) else { unreachable!() };
    follow(&l, &websites, vec![(host, Full("200 OK", marks, text))]);
    assert_eq!(l.text("fetch"), "", "it was added a moment ago");
    assert_eq!(websites.asked(host), 0);
    fetch(&l, FIRST);
    assert!(!websites.head(host).contains("if-"), "{}", websites.head(host));
    websites.set(host, Full("304 Not Modified", "", String::new()));
    let feed = fetch(&l, FIRST);
    let head = websites.head(host);
    assert!(head.contains("if-none-match: \"v1\"") && head.contains("if-modified-since: thu, 24 dec 2026 18:30:00 gmt"), "{head}");
    assert_eq!((&feed["error"], &feed["reading"], pause(&feed)), (&Value::Null, &json!(false), 27));
    assert_eq!(titles(&open(&l)).len(), 2);
}

#[test]
fn a_website_that_fails_is_asked_less_and_less_often() {
    let (l, websites) = launcher(5);
    let host = "a.example.org";
    follow(&l, &websites, vec![(host, Full("500 Oops", "", String::new()))]);
    let pauses: Vec<i64> = (0..7).map(|_| pause(&fetch(&l, FIRST))).collect();
    assert_eq!(pauses, [54, 108, 216, 432, 864, 1296, 1296]); // A day at most, and a little sooner as always.
    let says = about(&l, &open(&l), host);
    assert!(says.starts_with("the website answered with 500, 7 times. Next try "), "{says}");
    websites.set(host, good("A", 2));
    let feed = fetch(&l, FIRST);
    assert_eq!((&feed["error"], pause(&feed)), (&Value::Null, 27));
    websites.set(host, Full("429 Too Many", "Retry-After: 7200\r\n", String::new()));
    assert_eq!(pause(&fetch(&l, FIRST)), 108);
}

/// “Every day”, or not at all.
#[test]
fn each_feed_has_its_own_settings() {
    let (l, websites) = launcher(5);
    websites.set("a.example.org", good("A", 1));
    websites.set("b.example.org", good("B", 1));
    assert_eq!(l.text("feeds add a.example.org #Tech 6h"), "Added A");
    assert_eq!(l.text("feeds add b.example.org"), "Added B");
    assert_eq!(l.text("feeds add https://b.example.org"), "You follow B already");
    let feed = stored(&l, FIRST);
    assert_eq!((&feed["tags"], &feed["every"], pause(&feed)), (&json!(["tech"]), &json!(21600), 324));
    let p = open(&l);
    let p = send(&l, &p, PageEvent::Tab(WEBSITES));
    let p = press(&l, &p, "feeds", "A", "settings");
    let values = |url: &str, every: &str| {
        let on = json!(true);
        let fields = [("name", json!("Mine")), ("url", json!(url)), ("tags", json!("news, #Web")), ("every", json!(every))];
        submit("settings", &[&fields[..], &[("notify", on.clone()), ("loud", on)]].concat())
    };
    websites.set("c.example.org", Text("nothing".into()));
    let p = send(&l, &p, values("c.example.org", "Every day"));
    assert!(matches!(&p.cards[0].body, Body::Text(t) if t[0].text().starts_with("not a feed")), "{p:?}");
    let p = send(&l, &p, values("https://a.example.org", "Every day"));
    assert_eq!(titles(&p), ["Mine", "B"]);
    let feed = stored(&l, FIRST);
    assert_eq!((&feed["tags"], &feed["every"], &feed["notify"]), (&json!(["news", "web"]), &json!(86400), &json!(true)));
    let p = press(&l, &p, "feeds", "Mine", "settings");
    let p = send(&l, &p, values("https://a.example.org", "Never"));
    assert_eq!(p.tabs[0], "New (1)"); // Only B counts.
    let asked = websites.asked("a.example.org");
    fetch(&l, FIRST);
    assert_eq!(websites.asked("a.example.org"), asked);
}

#[test]
fn what_is_unread() {
    let (l, websites) = launcher(5);
    for (host, n) in [("a.example.org", 3), ("b.example.org", 2)] {
        let items: String = (0..n).map(|i| article(&format!("{} {i}", &host[..1]), &format!("https://{host}/{i}"))).collect();
        websites.set(host, Text(channel(host, &items)));
        l.text(&format!("feeds add {host} #{}", if n == 3 { "tech" } else { "fun" }));
    }
    let p = open(&l);
    assert_eq!((p.tabs[0].as_str(), rows(&p).len()), ("New (5)", 5));
    // What was read stays where it is until the user looks at something else.
    let p = press(&l, &p, "news", "a 1", "mark");
    assert_eq!((p.tabs[0].as_str(), rows(&p).len()), ("New (4)", 5));
    let p = send(&l, &p, PageEvent::Tab(1));
    assert_eq!(rows(&p).len(), 5);
    let p = send(&l, &p, PageEvent::Tab(0));
    assert_eq!(rows(&p).len(), 4);
    let p = send(&l, &p, PageEvent::Row { card: "news".into(), row: rows(&p)[0].id.clone(), button: None });
    assert_eq!(p.tabs[0], "New (3)");
    // Reading the website again changes nothing of that.
    fetch(&l, FIRST);
    let p = open(&l);
    assert_eq!((p.tabs[0].as_str(), rows(&p).len()), ("New (3)", 3));

    // Only the ones with this tag, and back again.
    let p = send(&l, &p, PageEvent::Change { card: "find".into(), field: "from".into(), value: json!("#fun") });
    let fun = rows(&p).len();
    let p = send(&l, &p, PageEvent::Button("all".into()));
    assert_eq!((p.tabs[0].clone(), rows(&p).len()), (format!("New ({})", 3 - fun), 0));
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    assert_eq!((p.tabs[0].as_str(), rows(&p).len()), ("New (3)", fun));
    assert_eq!(l.text("feeds read"), "Marked 3 articles as read");
    assert_eq!(l.text("feeds read"), "You have read everything");
    assert_eq!(open(&l).tabs[0], "New");
    // The key of an article is what others read, too.
    assert_eq!(stored(&l, &format!("read:{FIRST}")).as_object().unwrap().len(), 3);

    // A few in the browser.
    let mut feed = stored(&l, &format!("read:{FIRST}"));
    feed.as_object_mut().unwrap().remove("https://a.example.org/0");
    store(&l, &format!("read:{FIRST}"), &feed);
    assert_eq!(l.text("feeds open"), "Opened 1 article");
    assert_eq!(l.text("feeds open"), "You have read everything");
    assert!(l.others.lock().unwrap().iter().any(|e| matches!(e, Event::Open { url, .. } if url == "https://a.example.org/0")));

    l.engine.submit("feeds #fun b 1");
    assert_eq!(titles(&page(&l)), ["b 1"]);
    assert!(l.error("feeds #nothing").contains("No website has this tag"));
    // Opened from the search is read as well.
    websites.set("a.example.org", Text(channel("a", &article("Fresh", "https://a.example.org/9"))));
    fetch(&l, FIRST);
    assert_eq!(open(&l).tabs[0], "New (1)");
    l.activate(&l.search("f fresh")[0]);
    l.wait(|e| matches!(e, Event::Open { url, .. } if url == "https://a.example.org/9").then_some(()));
    common::wait("still unread", || stored(&l, &format!("read:{FIRST}"))["https://a.example.org/9"] == json!(1));
}

#[test]
fn saved_and_removed() {
    let (l, websites) = launcher(5);
    follow(&l, &websites, vec![("a.example.org", good("A", 1)), ("b.example.org", good("B", 1))]);
    let p = open(&l);
    let p = press(&l, &p, "news", "b.example.org 0", "save");
    let p = send(&l, &p, PageEvent::Tab(WEBSITES));
    let p = press(&l, &p, "feeds", "b.example.org", "delete");
    assert_eq!(titles(&p), ["a.example.org"]);
    assert_eq!(stored(&l, "news:feed/000000000002"), Value::Null);
    let p = send(&l, &p, PageEvent::Tab(2));
    assert_eq!(titles(&p), ["b.example.org 0"]);
    // Another one has taken its key meanwhile.
    websites.set("c.example.org", good("C", 1));
    l.text("feeds add c.example.org");
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    let p = send(&l, &p, PageEvent::Tab(WEBSITES));
    assert_eq!(titles(&p), ["a.example.org", "C", "b.example.org"]);
    assert_eq!(p.tabs[0], "New (3)");
}

#[test]
fn new_articles_are_announced_only_where_the_user_wants_it() {
    let (l, websites) = launcher(5);
    follow(&l, &websites, vec![("a.example.org", good("A", 1)), ("b.example.org", good("B", 1))]);
    let mut feed = stored(&l, FIRST);
    feed["notify"] = json!(true);
    store(&l, FIRST, &feed);
    fetch(&l, FIRST);
    fetch(&l, "feed/000000000002");
    assert_eq!(told(&l), [("Feeds (plugin): 1 new article".to_string(), "a.example.org: A 1".to_string())]);
    fetch(&l, FIRST);
    assert_eq!(told(&l), []); // Once is enough.
}

/// The list goes to another reader and comes back.
#[test]
fn opml() {
    let (l, websites) = launcher(5);
    for host in ["a.example.org", "b.example.org"] {
        websites.set(host, good(&host[..1], 1));
    }
    let once = l.run("feeds show a.example.org").text();
    assert!(once.starts_with("a\n") && once.contains("a 1") && stored(&l, FIRST).is_null(), "{once}");
    l.text("feeds add a.example.org #tech #fun");
    let list = l.text("feeds export");
    assert!(list.contains(r#"xmlUrl="https://a.example.org" category="tech,fun"/>"#), "{list}");
    let more = r#"<outline text="Tech &amp; More"><outline text="B" xmlUrl="http://b.example.org"/></outline>
        <outline text="Bad" xmlUrl="file:///etc/passwd"/><outline xmlUrl="javascript:x"/><outline text="No feed"/>"#;
    let p = open(&l);
    let p = send(&l, &p, PageEvent::Tab(WEBSITES));
    let p = send(&l, &p, PageEvent::Button("import".into()));
    let p = send(&l, &p, submit("import", &[("opml", json!("Hello"))]));
    assert!(matches!(&p.cards[0].body, Body::Text(t) if t[0].text().contains("no websites in it")), "{p:?}");
    // From a file: the plugin gets what is in it, and nothing about where it is.
    let Body::Form { fields, .. } = &p.cards[1].body else { panic!("{p:?}") };
    let file = l.dir.join("feeds.opml");
    std::fs::write(&file, list.replace("  </body>", more)).unwrap();
    l.engine.page_event(&p, submit("import", &[(&fields[0].id, json!(file)), ("opml", json!(""))]));
    let p = l.wait(|e| match e {
        Event::Page(p) if p.buttons[0].id == "fetch" && p.cards.iter().any(|c| c.id == "feeds") => Some(p.clone()),
        _ => None,
    });
    // It looks for their news at once.
    assert_eq!((titles(&p), p.tabs[0].as_str()), (vec!["a".to_string(), "b".into()], "New (2)"));
    let feed = stored(&l, "feed/000000000002");
    assert_eq!((&feed["url"], &feed["tags"]), (&json!("https://b.example.org"), &json!(["tech-more"])));
}

/// The list of websites is in every backup, and every program of the user can read it. So no password gets there, by none of the ways in.
#[test]
fn an_address_with_a_password() {
    let (l, websites) = launcher(5);
    websites.set("a.example.org", good("A", 1));
    let word = "hunter2";
    let has = |what: &str| {
        let sql = "SELECT count(*) FROM store WHERE instr(value, ?1) OR instr(key, ?1)";
        assert_eq!(database(&l).query_row(sql, [word], |r| r.get::<_, i64>(0)).unwrap(), 0, "it is stored after {what}");
    };
    let refused = |e: &str| assert!(e.contains("can't follow an address with a name or password") && !e.contains(word), "{e}");
    for address in [
        "https://ada:hunter2@a.example.org/feed", "ada:hunter2@a.example.org", "http://hunter2@a.example.org",
        "feed://ada:hunter2@a.example.org",
    ] {
        for line in ["feeds add", "feeds show", "feeds import"] {
            if line != "feeds import" || address.starts_with("https:") {
                refused(&l.error(&format!("{line} {address}")));
            }
        }
        has(address);
    }
    // One that can't be read as an address at all.
    for address in ["https://ada:hun/ter2@a.example.org", "https:/ada:hunter2@a.example.org", "https:///ada:hunter2@a.example.org"] {
        let e = l.error(&format!("feeds add {address}"));
        assert!(!e.contains("hunter2") && !e.contains("ter2"), "{e}");
    }
    // In the list of another reader, also as its name. The others are taken.
    let list = [
        "https://ada:hunter2@a.example.org/feed", "http://ada:hunter2@a.example.org", "https://ada:h/hunter2@a.example.org",
        "https:///ada:hunter2@a.example.org",
    ];
    let list: String = list.iter().map(|a| format!(r#"<outline text="{a}" xmlUrl="{a}"/>"#)).collect();
    let good = r#"<outline text="A" xmlUrl="https://a.example.org"/><outline text="B" xmlUrl="https://b.example.org:443/@ada.rss"/>"#;
    let p = import(&l, &format!("{list}{good}"));
    let said = said(&p).unwrap();
    assert_eq!(
        said.lines().take(3).collect::<Vec<_>>(),
        [
            "Added 2 websites",
            "2 not added, a name or password is in the address, and every backup has this list: one without a name, one without a name",
            "2 not added, the address isn't right: one without a name, one without a name",
        ]
    );
    assert!(!said.contains(word));
    has("the list");
    assert!(!l.text("feeds export").contains(word));
    // In the settings of a website. The news of A and B may come at any moment, and draw the page again.
    let next = |right: &dyn Fn(&Page) -> bool| l.wait(|e| if let Event::Page(p) = e { Some(p.clone()).filter(|p| right(p)) } else { None });
    let before = p.id;
    l.engine.submit("feeds");
    let p = next(&|p| p.id != before);
    l.engine.page_event(&p, PageEvent::Tab(WEBSITES));
    let p = next(&|p| p.tab == WEBSITES);
    let row = rows(&p).into_iter().find(|r| r.title == "A").unwrap().id;
    l.engine.page_event(&p, PageEvent::Row { card: "feeds".into(), row, button: Some("settings".into()) });
    let p = next(&|p| p.cards.iter().any(|c| c.id == "settings"));
    assert_eq!(p.back.as_deref(), Some("close"), "Escape leads back to the list");
    let values = ["name", "tags"].map(|n| (n, json!(""))).into_iter().chain([
        ("url", json!("https://ada:hunter2@a.example.org")),
        ("every", json!("Every hour")),
        ("notify", json!(false)),
        ("loud", json!(true)),
    ]);
    l.engine.page_event(&p, submit("settings", &values.collect::<Vec<_>>()));
    let p = next(&|p| matches!(&p.cards[0].body, Body::Text(t) if !t[0].text().starts_with("No news")));
    let Body::Text(said) = &p.cards[0].body else { panic!("{p:?}") };
    refused(&said[0].text());
    has("the settings");

    // One that is in the store all the same, as from a backup, loses it with the next look for news.
    let old = "https://ada:hunter2@a.example.org/x";
    store(&l, "feed/000000000009", &json!({ "url": old, "title": old, "tags": [], "error": null }));
    l.text("fetch");
    has("the next look");
    let feed = stored(&l, "feed/000000000009");
    assert_eq!((&feed["url"], feed["title"].as_str().unwrap().contains('@')), (&json!("https://a.example.org/x"), false));
}

/// The same rule as that of the launcher for a line that somebody types. Such an address isn't followed, and it is nobody's name.
#[test]
fn names_and_addresses_with_a_password() {
    let (l, websites) = launcher(5);
    // Without what it says about the news.
    let import = |list: &str| said(&import(&l, list)).unwrap().lines().filter(|l| !l.starts_with("No news")).collect::<Vec<_>>().join("\n");
    let written = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let addresses = include_str!("../../core/tests/addresses.txt");
    let all: Vec<(bool, &str)> = addresses.lines().filter_map(|l| Some((l.starts_with('+'), l.strip_prefix(['+', '-'])?.trim()))).collect();
    assert!(all.len() > 40 && all.iter().any(|a| a.0) && all.iter().any(|a| !a.0));
    let site = |i: usize| format!("https://s{i}.example.org/");
    let named: String =
        all.iter().enumerate().map(|(i, a)| format!(r#"<outline text="{}" xmlUrl="{}"/>"#, written(a.1), site(i))).collect();
    assert_eq!(import(&named), format!("Added {} websites", all.len()));
    for (i, (secret, text)) in all.iter().enumerate() {
        let title = &stored(&l, &format!("feed/{:012}", i + 1))["title"];
        assert_eq!(title, &json!(if *secret { site(i) } else { text.to_string() }), "{text}");
    }

    let secret: Vec<&str> = all.iter().filter(|a| a.0).map(|a| a.1).collect();
    let addressed: String = secret.iter().map(|a| format!(r#"<outline text="A" xmlUrl="{}"/>"#, written(a))).collect();
    let said = import(&(addressed + r#"<outline text="A" xmlUrl="https://ada%3Ahunter2%40a.example.org/x"/>"#));
    println!("{said}");
    let reason = "not added, a name or password is in the address, and every backup has this list: “A”, “A”, “A” and";
    assert!(said.starts_with("Added 0 websites\n") && said.contains(reason) && !said.contains("hunter2"), "{said}");
    // Not as a tag either, from a folder or from the list of tags.
    let address = "https://a:hunter2@b.example";
    let said = import(&format!(
        r#"<outline text="{address}"><outline text="Tech"><outline text="C" category="fun,{address}" xmlUrl="https://c.example.org"/>
        <outline text="D" category="fun" xmlUrl="https://d.example.org"/></outline></outline>"#
    ));
    assert_eq!(said, "Added 2 websites");
    let tags = |i: usize| stored(&l, &format!("feed/{:012}", all.len() + i))["tags"].clone();
    assert_eq!((tags(1), tags(2)), (json!(["tech"]), json!(["tech", "fun"])));
    for line in
        ["feeds add https://ada%3Ahunter2%40a.example.org", "feeds add https://a.example.org/?to=https%3A%2F%2Fada%3Ahunter2%40b.example"]
    {
        let e = l.error(line);
        assert!(e.contains("can't follow an address with a name or password") && !e.contains("hunter2"), "{e}");
    }
    // The user writes it into the settings.
    let p = open(&l);
    let p = send(&l, &p, PageEvent::Tab(WEBSITES));
    let p = press(&l, &p, "feeds", "C", "settings");
    for (name, tags) in [(address, ""), ("", address)] {
        let values = [
            ("name", json!(name)),
            ("tags", json!(tags)),
            ("url", json!("https://c.example.org")),
            ("every", json!("Every hour")),
            ("notify", json!(false)),
            ("loud", json!(true)),
        ];
        let p = send(&l, &p, submit("settings", &values));
        let Body::Text(said) = &p.cards[0].body else { panic!("{p:?}") };
        assert!(said[0].text().contains("no place for a password"), "{said:?}");
    }
    let kept = |word: &str| {
        let sql = "SELECT count(*) FROM store WHERE instr(value, ?1)";
        database(&l).query_row(sql, [word], |r| r.get::<_, i64>(0)).unwrap()
    };
    assert_eq!((kept("hunter2"), kept("made0up1made2up3made4@")), (0, 0));

    // What an older version or a backup has kept.
    let old = json!({ "url": "https://ada%3Ahunter2%40a.example.org/x", "title": address, "name": address, "tags": [] });
    store(&l, "feed/000000000900", &old);
    store(&l, "feed/000000000901", &json!({ "url": "https://e.example.org", "title": address, "tags": [] }));
    ["a.example.org", "e.example.org"].into_iter().for_each(|host| websites.set(host, good(host, 1)));
    l.text("fetch");
    assert_eq!(kept("hunter2"), 0);
    let feed = |i: usize| stored(&l, &format!("feed/{i:012}"));
    assert_eq!((&feed(900)["url"], &feed(900)["name"]), (&json!("https://a.example.org/x"), &json!("")));
    assert_eq!((&feed(901)["url"], &feed(901)["title"]), (&json!("https://e.example.org"), &json!("e.example.org")));
}

/// It looks for news at once, and what that brings comes below. Before, only this was left on the page.
#[test]
fn what_a_list_has_brought_stays_on_the_page() {
    let (l, websites) = launcher(5);
    websites.set("harbour.example.org", good("Harbour", 1));
    let list = r#"<outline text="Tides" xmlUrl="https://ada:hunter2@tides.example.org"/><outline text="Harbour" xmlUrl="https://harbour.example.org"/>
        <outline text="ada:hunter2@tides.example.org" xmlUrl="https://ada:hunter2@tides.example.org/2"/>"#;
    let brought =
        "Added 1 website\n2 not added, a name or password is in the address, and every backup has this list: “Tides”, one without a name";
    let p = import(&l, list);
    assert_eq!((said(&p).as_deref(), titles(&p)), (Some(brought), vec!["Harbour".to_string()]));
    // Until the user does something else.
    assert_eq!(said(&send(&l, &p, PageEvent::Tab(0))), None);
    let p = import(&l, r#"<outline text="Bad" xmlUrl="ftp://x.example.org"/><outline text="Gone" xmlUrl="https://gone.example.org"/>"#);
    let text = said(&p).unwrap();
    assert!(text.starts_with("Added 1 website\n1 not added, the address isn't right: “Bad”\nNo news from Gone."), "{text}");
    let p = send(&l, &p, PageEvent::Button("fetch".into()));
    assert!(said(&p).is_none_or(|text| !text.contains("Added")), "{p:?}");
    // In the log.
    let text =
        l.text("feeds import <outline text='Bad' xmlUrl='ftp://x.example.org'/><outline text='New' xmlUrl='https://new.example.org'/>");
    assert_eq!(text, "Added 1 website. The next look for news reads them\n1 not added, the address isn't right: “Bad”");
}

/// Puts a line into the code of the plugin, behind the first `after` that follows `from`.
fn patch(l: &Launcher, from: &str, after: &str, line: &str) {
    let file = l.dir.join("launcher/plugins/feeds/kept.js");
    let code = std::fs::read_to_string(&file).unwrap();
    let start = code.find(from).unwrap();
    let at = start + code[start..].find(after).unwrap() + after.len();
    let (before, rest) = code.split_at(at + code[at..].find('\n').unwrap() + 1);
    std::fs::write(&file, format!("{before}{line}\n{rest}")).unwrap();
    l.run("plugin reload");
}

/// The timer can come at any moment, also in the middle of a visit.
#[test]
fn nothing_becomes_read_by_itself() {
    let (l, websites) = launcher(5);
    follow(&l, &websites, vec![("a.example.org", good("A", 1))]);
    assert_eq!(titles(&open(&l)).len(), 1);
    fetch(&l, FIRST);
    // The next visit, which ends after its first step.
    patch(&l, "function visit()", "  store.set(", "  if (store.get(\"stop\")) throw new Error(\"stopped\");");
    store(&l, "stop", &json!(true));
    assert!(l.error("feeds").contains("stopped"));
    database(&l).execute("DELETE FROM store WHERE key = 'stop'", []).unwrap();
    fetch(&l, FIRST);
    let p = open(&l);
    assert_eq!((titles(&p).len(), p.tabs[0].as_str()), (2, "New (2)"));
}

/// The timer brings over what version 1.0 has kept, and the user opens the page before it is done.
#[test]
fn a_visit_during_the_upgrade() {
    let (l, websites) = launcher(5);
    follow(&l, &websites, vec![("a.example.org", good("A", 1))]);
    patch(&l, "function upgrade()", "  const all = ", "  visit();");
    store(&l, "visited", &json!(1_000.5));
    store(&l, "marked", &json!(0));
    fetch(&l, FIRST);
    assert!(stored(&l, "marked").as_f64() > Some(2_000.0));
    assert_eq!(titles(&open(&l)).len(), 2);
}

/// The list of another reader can be of any length and broken in any way. Each case ends with a sentence, soon, and has what is good in it.
#[test]
fn long_and_broken_lists() {
    let row = |i: usize, name: &str| format!("<outline text=\"{name}\" xmlUrl=\"https://s{i}.example.org/\"/>\n");
    let rows = |n: usize| -> String { (0..n).map(|i| row(i, &format!("Site {i}"))).collect() };
    let long = |n: usize| "a".repeat(n);
    let good = row(0, "Good");
    const MANY: &str = "Added 200 websites\n4800 not added, 200 websites are the most: “Site 200”, “Site 201”, “Site 202” and 4797 more\n\
        Only the beginning of this list was read. 5000 entries and 2 million letters are the most";
    const PART: &str = "Added 1 website\nOnly the beginning of this list was read. 5000 entries and 2 million letters are the most";
    const LONG: &str = "Added 200 websites and more with long names";
    let cases = [
        ("harmless", rows(3), "Added 3 websites"),
        ("many", rows(40_000), MANY),
        ("many of one", good.repeat(40_000), PART),
        ("not closed", rows(30_000).replace("/>", ">"), MANY),
        ("deep", format!("{good}{}", "<outline text=\"Tech\">".repeat(100_000)), PART),
        ("deep, with a feed at the end", format!("{}{good}", "<outline text=\"Tech\">".repeat(4_999)), "Added 1 website"),
        ("a long name", row(1, &long(1_900_000)) + &good, "Added 2 websites"),
        ("long names", (0..300).map(|i| row(i, &long(5_000))).collect(), LONG),
        (
            "a folder with a long name",
            format!("<outline text=\"{}\">{}</outline>", "a b ".repeat(100_000), rows(5_000)),
            "Added 200 websites\n4799 not added, 200 websites are the most: “Site 200”, “Site 201”, “Site 202” and 4796 more\nOnly the beginning of this list was read. 5000 entries and 2 million letters are the most",
        ),
        (
            "a long address",
            format!("<outline xmlUrl=\"https://{}\"/>{good}", long(1_900_000)),
            "Added 1 website\n1 not added, the address is too long: one without a name",
        ),
        ("more letters than are read", good.clone() + &row(1, &long(3_000_000)), PART),
        ("other letters", row(1, &"\u{1f600}".repeat(900_000)) + &good, "Added 2 websites"),
        ("a long word", format!("<outline {}>{good}", long(1_000_000)), "Added 1 website"),
        ("words without end", format!("{good}{}", format!("<outline {}", long(100)).repeat(10_000)), PART),
        ("quotes without end", format!("{good}{}", "<outline \"".repeat(100_000)), PART),
        ("both quotes without end", format!("{good}{}", "<outline \"'\"\"'".repeat(60_000)), PART),
        (
            "one quote too many",
            format!(
                "<outline text=\"6\" screen\" xmlUrl=\"https://x.example.org\"/>\n{}<outline text=\"7\" screen\" xmlUrl=\"https://y.example.org\"/>\n{good}",
                row(1, "Between")
            ),
            "Added 2 websites",
        ),
        ("comments without end", format!("{good}{}", "<!--".repeat(400_000)), "Added 1 website"),
        ("backslashes", row(1, &"\\".repeat(1_000_000)) + &good, "Added 2 websites"),
        ("percents", row(1, &"%3A%2F%2F".repeat(200_000)) + &good, "Added 2 websites"),
        (
            "many tags",
            format!("<outline xmlUrl=\"https://t.example.org\" category=\"{}\"/>{good}", "a b,".repeat(300_000)),
            "Added 2 websites",
        ),
        // Letters that are none, or only the half of one.
        (
            "half letters",
            row(1, "&#xD800;a") + &row(2, "b&#56320;") + &row(3, "&#xDE00;&#xD83D;") + &row(4, "&#0;&#x110000;&#xFFFF;") + &good,
            "Added 5 websites",
        ),
        ("half a letter at the end", row(1, &format!("{}\u{1f600}\u{1f600}", long(199))) + &good, "Added 2 websites"),
    ];
    for (what, list, says) in cases {
        let (l, _) = launcher(1);
        let file = l.dir.join("feeds.opml");
        std::fs::write(&file, format!("<opml><body>{list}</body></opml>")).unwrap();
        let p = open(&l);
        let p = send(&l, &p, PageEvent::Tab(WEBSITES));
        let p = send(&l, &p, PageEvent::Button("import".into()));
        let Body::Form { fields, .. } = &p.cards.last().unwrap().body else { panic!("{p:?}") };
        let start = Instant::now();
        l.engine.page_event(&p, submit("import", &[(&fields[0].id, json!(file)), ("opml", json!(""))]));
        // The page again, or what ended the work.
        let said = l.wait(|e| {
            match e {
                Event::Page(p) => said(p),
                // The page is gone, and the log says why.
                Event::Entry(e) if e.state != State::Running => Some(format!("{} {:?}", e.text(), e.state)),
                _ => None,
            }
        });
        let took = start.elapsed();
        println!("{what}: {took:?} {}", said.chars().take(200).collect::<String>());
        if std::env::var("LOOK").is_ok() {
            continue;
        }
        assert!(
            (said == says || says == LONG && said.contains("100 not added")) && said.len() < 1000 && took.as_secs() < 5,
            "{what}: {took:?} {said}"
        );
    }
}

/// What version 1.0 has stored. It knew only when the user looked the last time.
#[test]
fn the_feeds_of_the_first_version() {
    let (l, websites) = launcher(5);
    websites.set("old.example.org", good("Old", 3));
    let news = |n: i64, seen: i64| {
        let link = format!("https://x.example.org/Old/{n}");
        json!({ "id": link, "title": format!("Old {n}"), "link": link, "text": "", "date": 1_000 + n, "seen": seen })
    };
    store(&l, "visited", &json!(2_000.5));
    store(&l, FIRST, &json!({ "url": "https://old.example.org", "title": "Old", "checked": 2_100, "error": null, "reading": false }));
    store(&l, &format!("news:{FIRST}"), &json!([news(2, 2_050), news(1, 1_500)]));
    let p = open(&l);
    assert_eq!((titles(&p), p.tabs[0].as_str()), (vec!["Old 2".to_string()], "New (1)"));
    assert_eq!(l.search("f old 1")[0].title, "Old 1");
    let p = send(&l, &p, PageEvent::Tab(WEBSITES));
    assert!(rows(&p)[0].subtitle.contains("every 30 minutes"), "{p:?}");
    l.text("fetch");
    assert_eq!(titles(&open(&l)), ["Old 3", "Old 2"]);
}

/// 50 websites with 100 articles each: what the timer, the page and the search have to manage. All of it must stay below 5 MB.
#[test]
fn many_feeds() {
    let (l, websites) = launcher(5);
    let words = "Something has happened in a place that is far away, and somebody has written about it";
    let news = |host: &str, from: usize| {
        let items = (from..from + 100).map(|i| {
            let link = format!("https://{host}/2026/12/a-long-name-for-an-article-that-is-new-{i}");
            let date = format!("Thu, {:02} Dec 2026 {:02}:{:02}:00 +0100", i % 24 + 1, i % 23, i % 60);
            let text = format!("{words}. ").repeat(5);
            format!("<item><title>{words} {i}</title><link>{link}</link><description>{text}</description><pubDate>{date}</pubDate></item>")
        });
        Text(channel(host, &items.collect::<String>()))
    };
    let hosts: Vec<String> = (0..50).map(|i| format!("site{i}.example.org")).collect();
    for host in &hosts {
        websites.set(host, news(host, 0));
    }
    let timed = |what: &str, f: &dyn Fn()| {
        let start = Instant::now();
        f();
        println!("{what}: {:?}", start.elapsed());
    };
    let list: String = hosts.iter().map(|h| format!(r#"<outline text="{h}" xmlUrl="https://{h}" category="tag{}"/>"#, h.len())).collect();
    websites.set("list.example.org", Text(format!("<opml><body>{list}</body></opml>")));
    timed("the list", &|| assert!(l.text("feeds import https://list.example.org").starts_with("Added 50 websites")));
    timed("the first 45", &|| assert_eq!(l.text("fetch"), ""));
    timed("the last 5", &|| assert_eq!(l.text("fetch"), ""));
    timed("nothing to do", &|| assert_eq!(l.text("fetch"), ""));
    let size = || {
        let sql = "SELECT sum(length(CAST(value AS BLOB)) + length(CAST(key AS BLOB)) + 64) FROM store WHERE plugin = 'feeds'";
        database(&l).query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as f64 / (1 << 20) as f64
    };
    println!("{:.2} MB", size());
    timed("the page", &|| assert_eq!(open(&l).tabs[0], "New (5000)"));
    timed("the page with a search", &|| {
        l.engine.submit("feeds happened 77 site31");
        assert_eq!(rows(&page(&l)).len(), 1);
    });
    timed("the search", &|| assert_eq!(l.search("f happened 95").len(), 8));
    timed("all is read", &|| assert_eq!(l.text("feeds read"), "Marked 5000 articles as read"));
    println!("{:.2} MB", size());
    // Other articles at all of them, 100 new ones each.
    for (i, host) in hosts.iter().enumerate() {
        websites.set(host, news(host, 1000));
        let mut feed = stored(&l, &format!("feed/{:012}", i + 1));
        feed["next"] = json!(0);
        store(&l, &format!("feed/{:012}", i + 1), &feed);
    }
    timed("new ones from 45", &|| assert_eq!(l.text("fetch"), ""));
    assert!(size() < 5., "{} MB", size());
}

/// This version may notify, the first one didn't ask for that. So it asks again, and has lost nothing when the user agrees.
#[test]
fn an_update_that_asks_for_more() {
    let (websites, at) = Websites::open();
    websites.set("a.example.org", good("A", 1));
    let (dir, from) = (folder(), common::shipped().join("feeds"));
    let to = dir.join("shipped/feeds");
    std::fs::create_dir_all(&to).unwrap();
    for file in std::fs::read_dir(&from).unwrap().flatten() {
        std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    let toml = std::fs::read_to_string(from.join("plugin.toml")).unwrap();
    let old: Vec<&str> = toml.lines().filter(|l| !l.starts_with("notify = ")).collect();
    assert_eq!(old.len() + 1, toml.lines().count());
    std::fs::write(to.join("plugin.toml"), old.join("\n").replace("version = \"1.2.0\"", "version = \"1.0.0\"")).unwrap();
    let patience = Duration::from_secs(5);
    let l = Launcher::beside(Some(dir.join("shipped")), dir, Http::with_server(at), common::worker(), patience);
    l.text("plugin add feeds");
    l.text("plugin allow feeds");
    assert_eq!(l.text("feeds add a.example.org"), "Added A");
    let l = l.again(|dir| std::fs::write(dir.join("shipped/feeds/plugin.toml"), &toml).unwrap());
    assert!(l.asks("feeds"));
    l.text("plugin allow feeds");
    l.others.lock().unwrap().clear(); // The page with the question.
    assert_eq!(titles(&open(&l)), ["A 1"]);
}
