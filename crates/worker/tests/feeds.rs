//! What websites can do to the feeds plugin, with a pretended one in place of the internet.
mod common;
use common::{Launcher, folder};
use launcher_core::page::{Body, Row};
use launcher_core::{Event, Page, PageEvent, State};
use launcher_plugins::Http;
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
}
use Answer::{Drip, Silent, Text};

/// What each website answers, by its name, and how often it was asked.
#[derive(Default)]
struct Websites(Mutex<HashMap<String, (Answer, usize)>>);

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
                    let host = head.filter_map(|l| l.to_lowercase().strip_prefix("host: ").map(str::to_string)).last().unwrap_or_default();
                    let Some(answer) = websites.0.lock().unwrap().get_mut(&host).map(|(answer, asked)| {
                        *asked += 1;
                        answer.clone()
                    }) else {
                        return;
                    };
                    let _ = send(&stream, answer); // The plugin may have gone.
                });
            }
        });
        (all, at)
    }
    fn set(&self, host: &str, answer: Answer) {
        self.0.lock().unwrap().insert(host.into(), (answer, 0));
    }
    fn asked(&self, host: &str) -> usize {
        self.0.lock().unwrap()[host].1
    }
}

fn send(mut out: impl Write, answer: Answer) -> std::io::Result<()> {
    let (text, now) = match &answer {
        Text(text) => (text, text.len()),
        Drip(text) => (text, text.len() / 2),
        Silent => {
            std::thread::sleep(Duration::from_secs(60));
            return Ok(());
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
    let read = |name: &str| std::fs::read_to_string(common::shipped().join("feeds").join(name)).unwrap();
    let change = |text: String, from: &str, to: &str| {
        assert!(text.contains(from), "there is no {from} in the plugin any more");
        text.replace(from, to)
    };
    let code = change(read("main.js"), "timer(\"fetch\"", "command(\"fetch\"");
    let code = change(code, PATIENCE.0, &format!("{}{patience}", PATIENCE.1));
    let toml = change(change(read("plugin.toml"), "[[timer]]", "[[command]]"), "every = \"30m\"\n", "");
    let to = l.dir.join("launcher/plugins/feeds");
    std::fs::create_dir_all(&to).unwrap();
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
    l.engine.page_event(p, PageEvent::Tab(1));
    l.wait(|e| match e {
        Event::Page(p) if p.tab == 1 => rows(p).into_iter().find(|r| r.subtitle.contains(host)).map(|r| r.subtitle),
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
        let error = says.strip_prefix(&format!("https://{host}")).unwrap_or_else(|| panic!("{says}"));
        assert!(problem.map_or(error.is_empty(), |p| error.starts_with(": ") && error.contains(p)), "{name}: {says}");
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
    l.engine.page_event(&p, PageEvent::Tab(1));
    let p = l.wait(|e| {
        if let Event::Page(p) = e
            && p.tab == 1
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
    for r in all.iter().filter(|r| r.title != "Fine").chain(all.iter().filter(|r| r.title == "Fine")) {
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
