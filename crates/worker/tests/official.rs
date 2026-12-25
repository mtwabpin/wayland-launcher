//! The plugins that come with the launcher, with a small server in place of the internet.
mod common;
use common::{Launcher, Web, folder, server, wait};
use launcher_core::page::{Body, Input, Row};
use launcher_core::{Entry, Event, Page, PageEvent, State, Store};
use launcher_plugins::Http;
use serde_json::json;
use std::sync::{Arc, atomic::Ordering::SeqCst};

fn launcher(id: &str) -> Launcher {
    let l = Launcher::new(folder(), Http::with_server(server().0));
    assert!(l.text("plugin").contains(&format!("plugin add {id}")));
    l.text(&format!("plugin add {id}"));
    let asks = l.others.lock().unwrap().iter().any(|e| matches!(e, Event::Page(p) if p.by == "Permissions"));
    assert!(asks);
    l.text(&format!("plugin allow {id}"));
    l
}
/// The same code, with its timer as a command: no test can wait for a timer, and none should have it come in between, because a new one runs
/// at once.
fn by_hand(id: &str, main: &str, timer: &str, l: &Launcher, change: impl Fn(String) -> String, more: &str) {
    let from = common::shipped().join(id);
    let read = |name: &str| std::fs::read_to_string(from.join(name)).unwrap();
    let code = read(main);
    assert!(code.contains(&format!("timer(\"{timer}\"")));
    let toml = read("plugin.toml").replace("[[timer]]", "[[command]]").replace("every = \"30m\"\n", "").replace("at = \"09:00\"\n", "");
    let to = l.dir.join("launcher/plugins").join(id);
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join(main), change(code.replace(&format!("timer(\"{timer}\""), &format!("command(\"{timer}\"")))).unwrap();
    std::fs::write(to.join("plugin.toml"), toml + more).unwrap();
    l.text("plugin reload");
    l.text(&format!("plugin allow {id}"));
}
fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}
fn open(l: &Launcher, line: &str) -> Arc<Page> {
    l.engine.submit(line);
    page(l)
}
fn send(l: &Launcher, p: &Page, event: PageEvent) -> Arc<Page> {
    l.engine.page_event(p, event);
    page(l)
}
fn rows(p: &Page) -> Vec<Row> {
    p.cards
        .iter()
        .find_map(|c| if let Body::List { rows, .. } = &c.body { Some(rows.clone()) } else { None })
        .unwrap_or_else(|| panic!("{p:?}"))
}
fn titles(p: &Page) -> Vec<String> {
    rows(p).into_iter().map(|r| r.title).collect()
}
fn row(card: &str, row: &str, button: Option<&str>) -> PageEvent {
    PageEvent::Row { card: card.into(), row: row.into(), button: button.map(Into::into) }
}
fn submit(card: &str, values: &[(&str, &str)]) -> PageEvent {
    PageEvent::Submit { card: card.into(), values: values.iter().map(|(k, v)| (k.to_string(), json!(v))).collect() }
}

#[test]
fn todo() {
    let l = launcher("todo");
    assert_eq!(l.text("todo Water the plants later"), "Added to your list: later");
    assert_eq!(l.text("todo Buy a cable tomorrow"), "Added to your list: tomorrow");
    assert_eq!(l.text("todo Tomorrow"), "Added to your list: today");
    assert_eq!(l.text("todo Pay the rent 2020-01-31"), "Added to your list: overdue since 31 jan");
    assert!(l.error("todo x 2026-02-30").contains("isn't a date"));
    let p = open(&l, "todo");
    assert_eq!(titles(&p), ["Pay the rent", "Tomorrow", "Buy a cable", "Water the plants"]);
    let p = send(&l, &p, submit("new", &[("text", " Call "), ("due", "Today")]));
    assert_eq!(rows(&p)[2].title, "Call");
    let p = send(&l, &p, PageEvent::Check { card: "list".into(), row: rows(&p)[0].id.clone(), on: true });
    assert_eq!(titles(&p), ["Tomorrow", "Call", "Buy a cable", "Water the plants"]);
    let p = send(&l, &p, row("list", &rows(&p)[0].id, Some("delete")));
    assert_eq!((rows(&p).len(), p.buttons[0].label.as_str()), (3, "Bring back “Tomorrow”"));
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    assert_eq!((rows(&p).len(), p.buttons.len()), (4, 0));
    let p = send(&l, &p, PageEvent::Tab(1));
    assert_eq!((titles(&p), rows(&p)[0].check), (vec!["Pay the rent".to_string()], Some(true)));
    let found = l.search("cable");
    assert_eq!((found[0].title.as_str(), found[0].subtitle.as_str()), ("Buy a cable", "Tomorrow · Todo"));
}

#[test]
fn notes() {
    let l = launcher("notes");
    assert!(l.text("note Wifi code is 1234").contains("Kept"));
    l.text("note Second");
    let p = open(&l, "notes");
    assert_eq!(rows(&p).len(), 2);
    let wifi = rows(&p).into_iter().find(|r| r.title.starts_with("Wifi")).unwrap();
    let text = |p: &Page| {
        if let Body::Form { fields, .. } = &p.cards[1].body
            && let Input::Text { value, .. } = &fields[0].input
        {
            value.clone()
        } else {
            panic!("{p:?}")
        }
    };
    let card = || l.wait(|e| if let Event::Card { card, .. } = e { Some(card.clone()) } else { None });
    let p = send(&l, &p, row("list", &wifi.id, None));
    assert_eq!(text(&p), "Wifi code is 1234");
    // While the user writes only the list changes.
    l.engine.page_event(&p, PageEvent::Change { card: "note".into(), field: "text".into(), value: json!("Wifi\n5678") });
    assert!(matches!(card().body, Body::List { rows, .. } if rows[0].title == "Wifi"));
    let p = send(&l, &p, PageEvent::Button("new".into()));
    assert_eq!(text(&p), "");
    l.engine.page_event(&p, submit("note", &[("text", "Third")]));
    assert!(matches!(card().body, Body::List { rows, .. } if rows.len() == 3));
    let p = send(&l, &p, row("list", &wifi.id, Some("delete")));
    assert_eq!(rows(&p).len(), 2);
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    assert_eq!((rows(&p).len(), text(&p)), (3, "Wifi\n5678".into()));
    assert_eq!(l.search("n WIFI")[0].title, "Wifi");
}

#[test]
fn weather() {
    let l = launcher("weather");
    let p = open(&l, "weather");
    let wrong = send(&l, &p, submit("city", &[("name", "Nowhere")]));
    assert!(matches!(&wrong.cards[0].body, Body::Text(t) if t[0].text().contains("no place called “Nowhere”")));
    let e = l.error("weather Broken");
    assert!(e.starts_with("Weather: https://geocoding-api.open-meteo.com"), "{e}"); // Without the place in the plugin's code.
    let p = send(&l, &p, submit("city", &[("name", "New York")]));
    assert_eq!((p.title.as_str(), p.buttons.len()), ("New York, The Netherlands", 1));
    assert!(
        matches!(&p.cards[0].body, Body::Stat { value, label, .. } if value == "11°" && label == "Light rain, feels like 9°, wind 18 km/h"),
        "{:?}",
        p.cards[0]
    );
    let Body::Text(rain) = &p.cards[1].body else { panic!("{p:?}") };
    assert!(rain[0].text().starts_with("Rain from ") && rain[0].text().contains("heaviest around"), "{}", rain[0].text());
    let Body::Chart { series, labels, selected, .. } = &p.cards[2].body else { panic!("{p:?}") };
    assert_eq!(
        (&series[0].values[..5], labels.len(), *selected),
        (&[Some(0.0), Some(0.0), Some(0.5), Some(2.5), Some(1.0)][..], 24, Some(0))
    );
    let p = send(&l, &p, PageEvent::Select { card: "rain".into(), index: 3 });
    assert!(matches!(&p.cards[3].body, Body::Text(t) if t[0].text().ends_with("11°, overcast, 2.5 mm")), "{:?}", p.cards[3]);
    let p = send(&l, &p, PageEvent::Tab(1));
    assert!(matches!(&p.cards[1].body, Body::Table { rows, .. } if rows.len() == 2 && rows[1][2] == "?"));
    assert_eq!(open(&l, "weather").title, "New York, The Netherlands"); // The city is remembered.
}

#[test]
fn feeds() {
    let l = launcher("feeds");
    let e = l.error("feeds add news.example.org/json");
    assert!(e.starts_with("Feeds: not a feed"), "{e}");
    assert!(l.error("feeds add nonsense").contains("isn't the address of a website"));
    assert!(l.error("feeds add http://192.168.1.1/feed").contains("your own network"));
    assert_eq!(l.text("feeds add news.example.org/website"), "Added News");
    let p = open(&l, "feeds");
    assert_eq!((titles(&p), rows(&p)[0].note.as_str()), (vec!["Second".to_string(), "First & best".into()], "new"));
    l.engine.page_event(&p, row("news", &rows(&p)[1].id, None));
    l.wait(|e| matches!(e, Event::Open { url, .. } if url == "https://news.example.org/1").then_some(()));
    let p = send(&l, &p, PageEvent::Tab(1));
    assert_eq!(rows(&p)[0].subtitle, "https://news.example.org/feed");
    let p = send(&l, &p, submit("add", &[("address", "news.example.org/json")]));
    assert!(matches!(&p.cards[0].body, Body::Text(t) if t[0].text().contains("not a feed")));
    assert_eq!(l.search("f best")[0].title, "First & best");
    let p = send(&l, &p, row("feeds", &rows(&p)[0].id, Some("delete")));
    assert!(rows(&p).is_empty());
    l.text("plugin remove feeds yes");
    assert!(l.text("plugin").contains("plugin add feeds"));
}

#[test]
fn a_plugin_is_found_by_its_name() {
    let l = Launcher::new(folder(), Http::with_server(server().0));
    assert!(l.text("plugin info weather").contains("Type “plugin add weather”"));
    let found = l.search("weather");
    assert_eq!((found.len(), found[0].title.as_str()), (1, "Add Weather"));
    l.activate(&found[0]);
    let p = page(&l);
    assert_eq!((p.by.as_str(), p.title.as_str()), ("Permissions", "Allow Weather?"));
    assert!(matches!(&p.cards[0].body, Body::Text(t) if t.iter().any(|l| l.text() == "weather 1.0.0, comes with the launcher")));
    l.engine.page_event(&p, PageEvent::Button("later".into()));
    l.engine.submit("plugin add weather"); // The second time leads to the same place.
    let p = page(&l);
    l.engine.page_event(
        &p,
        PageEvent::Submit {
            card: "permissions".into(),
            values: [("internet".to_string(), json!(true)), ("notify".into(), json!(false))].into(),
        },
    );
    assert_eq!(page(&l).title, "Weather"); // It asks for the city.
    let list = l.text("plugin");
    assert!(list.contains("plugin add todo") && !list.contains("plugin add weather"));
}

/// In the window the page says what a plugin wants, so the log doesn't, or somebody who agreed would read “not allowed” there.
#[test]
fn what_the_log_says_about_the_question() {
    let l = Launcher::new(folder(), Http::with_server(server().0));
    assert!(l.text("plugin add todo").contains("not allowed")); // For “run --wait”: nobody sees the page.
    l.engine.opened();
    for (line, name, may) in [("plugin add weather", "Weather", "Internet"), (" plugin add notes", "Notes", "Search")] {
        let entry = l.engine.submit(line).unwrap();
        let p = page(&l);
        let said = l.finished(entry).text();
        assert!(said.ends_with("asks for permission") && !said.contains('\n'), "{said}");
        l.engine.page_event(
            &p,
            PageEvent::Submit {
                card: "permissions".into(),
                values: [(may.to_lowercase(), json!(true)), ("notify".into(), json!(false))].into(),
            },
        );
        // Not the next entry: the page of the plugin before may end now too.
        let said = l.wait(|e| {
            if let Event::Entry(e) = e
                && e.state == State::Done
                && e.text().contains(" may use: ")
            {
                Some(e.text())
            } else {
                None
            }
        });
        assert_eq!(said, format!("{name} is on and may use: {may}"));
        let said =
            |e: &&Entry| e.text().starts_with(name) && [" asks for permission", " may use: "].iter().any(|part| e.text().contains(part));
        let kept = l.log.load(None, 100).iter().filter(said).count();
        assert_eq!(kept, if line.starts_with(' ') { 0 } else { 2 }, "{line}"); // It asked, and the user agreed.
    }
}

/// Nobody can know that “plugin add” comes first.
#[test]
fn a_line_for_a_plugin_that_does_not_run() {
    let l = Launcher::new(folder(), Http::with_server(server().0));
    for (line, id) in [("weather tokyo", "weather"), ("20 usd to eur", "currency"), ("todo milk", "todo")] {
        let e = l.error(line);
        assert!(e.contains(&format!("“plugin add {id}”")), "{line}: {e}");
    }
    assert!(l.error("wether tokyo").contains("isn't a command"));
    l.engine.submit("plugin add currency");
    page(&l);
    assert!(l.error("20 usd to eur").contains("needs your permission first"));
    l.text("plugin allow currency");
    assert!(l.error("20 usd to eur").contains("“currency 20 usd to eur”"));
    l.text("plugin disable currency");
    for line in ["20 usd to eur", "currency 20 usd to eur"] {
        assert!(l.error(line).contains("“plugin enable currency”"), "{line}");
    }
}

#[test]
fn reminders() {
    let l = Launcher::bare(folder(), Http::with_server(server().0));
    by_hand("weather", "main.lua", "rain", &l, |c| c, "");
    by_hand("todo", "main.js", "remind", &l, |c| c, "");
    let told = || {
        std::mem::take(&mut *l.others.lock().unwrap())
            .into_iter()
            .find_map(|e| if let Event::Notify { title, text, .. } = e { Some((title, text)) } else { None })
    };
    assert_eq!(l.text("rain"), ""); // No city yet.
    let p = open(&l, "weather");
    send(&l, &p, submit("city", &[("name", "Utrecht")]));
    assert!(l.text("rain").starts_with("Utrecht, The Netherlands: Rain from "));
    assert!(told().unwrap().1.starts_with("Rain from "));
    assert_eq!((l.text("rain"), told()), (String::new(), None)); // Once is enough.

    l.text("remind");
    assert_eq!(told(), None);
    l.text("todo Read later");
    l.text("todo Call");
    l.text("todo Pay 2020-01-31");
    l.text("remind");
    assert_eq!(told().unwrap(), ("Todo: 2 for today".into(), "Pay\nCall".into()));
}

/// One website sends something that ends the whole program. The others go on, and the plugin isn't paused.
#[test]
fn one_bad_website() {
    let l = Launcher::bare(folder(), Http::with_server(server().0));
    // A reader that runs until it is stopped.
    let endless = |code: String| {
        let code = code.replace("fetch(cache = \"10m\")", "fetch(cache = null)");
        code.replace(
            "const now = feed.parse(text);",
            "while (settings.bad && feed_.url.includes('bad')); const now = feed.parse(text); log(feed_.url);",
        )
    };
    by_hand("feeds", "main.js", "fetch", &l, endless, "[[setting]]\nname = 'bad'\ndefault = false\n");
    for site in ["bad.example.org", "good.example.org"] {
        l.text(&format!("feeds add {site}/feed"));
    }
    l.text("plugin set feeds bad on");
    assert!(l.error("fetch").contains("longer than"));
    for _ in 0..2 {
        assert_eq!(l.text("fetch"), "https://good.example.org/feed");
    }
}

/// The timer reads a website at the moment when the user looks for news. The page waits for it, and shows what it found.
#[test]
fn a_website_that_the_timer_reads() {
    let (web, http) = Web::start("<rss><channel><title>News</title></channel></rss>");
    let l = Launcher::bare(folder(), http);
    by_hand("feeds", "main.js", "fetch", &l, |c| c, "");
    l.text("feeds add news.example.org/feed");
    *web.answer.lock().unwrap() = common::FEED;
    l.engine.opened();
    let p = open(&l, "feeds");
    assert_eq!(rows(&p).len(), 0);
    let before = web.count("/feed");
    web.hold.store(true, SeqCst);
    l.engine.submit("fetch");
    wait("the timer asks nobody", || web.count("/feed") > before);
    let p = send(&l, &p, PageEvent::Button("fetch".into()));
    assert_eq!((p.buttons[0].id.as_str(), p.buttons[0].label.as_str()), ("busy", "Looking at website 1 of 1"));
    // The page answers meanwhile.
    assert_eq!(send(&l, &p, PageEvent::Tab(1)).tab, 1);
    assert_eq!(send(&l, &p, PageEvent::Tab(0)).tab, 0);
    web.hold.store(false, SeqCst);
    let p = l.wait(|e| {
        if let Event::Page(p) = e
            && p.buttons[0].id == "fetch"
        {
            Some(p.clone())
        } else {
            None
        }
    });
    assert_eq!((rows(&p).len(), web.count("/feed")), (2, before + 1));
}

#[test]
fn looking_for_news() {
    let l = Launcher::bare(folder(), Http::with_server(server().0));
    by_hand("feeds", "main.js", "fetch", &l, |c| c, "");
    l.text("feeds add news.example.org/moment");
    l.text("feeds add good.example.org/feed");
    l.engine.opened(); // It looks only while the window is there.
    let mut p = open(&l, "feeds");
    let line = |p: &Page| if let Body::Text(t) = &p.cards[0].body { Some(t[0].text()) } else { None };
    for problem in [None, Some("No news from Moment. The tab “Websites” says why")] {
        p = send(&l, &p, PageEvent::Button("fetch".into()));
        // The page says what it waits for, and shows what is there already.
        assert!(p.buttons[0].label.starts_with("Looking at website ") && rows(&p).len() == 4, "{p:?}");
        p = l.wait(|e| {
            if let Event::Page(p) = e
                && p.buttons[0].id == "fetch"
            {
                Some(p.clone())
            } else {
                None
            }
        });
        assert_eq!(rows(&p).len(), 4, "an empty feed took its articles away");
        assert_eq!(line(&p).as_deref(), problem);
    }
    // Between two websites the page answers.
    l.engine.page_event(&p, PageEvent::Button("fetch".into()));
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
    assert!(p.buttons[0].label.starts_with("Looking at website "), "{p:?}");
    let p = l.wait(|e| {
        if let Event::Page(p) = e
            && p.buttons[0].id == "fetch"
        {
            Some(p.clone())
        } else {
            None
        }
    });
    let p = send(&l, &p, PageEvent::Tab(1));
    let bad = rows(&p).into_iter().find(|r| r.subtitle.contains("/moment")).unwrap();
    assert!(bad.subtitle.starts_with("https://news.example.org/moment: not a feed"), "{}", bad.subtitle);
}

/// The real services still answer the way the plugins expect. Needs the internet.
#[test]
#[ignore]
fn on_the_internet() {
    let l = Launcher::new(folder(), Http::default());
    for id in ["weather", "feeds"] {
        l.text(&format!("plugin add {id}"));
        l.text(&format!("plugin allow {id}"));
    }
    l.others.lock().unwrap().clear();
    let p = open(&l, "weather New York");
    assert_eq!(p.title, "New York, United States");
    println!("{:?}\n{:?}\n{:?}", p.cards[0].body, p.cards[1].body, p.cards[3].body);
    assert!(matches!(&p.cards[2].body, Body::Chart { labels, .. } if labels.len() == 24));
    let p = send(&l, &p, PageEvent::Tab(1));
    assert!(matches!(&p.cards[1].body, Body::Table { rows, .. } if rows.len() == 7));
    println!("{}", l.text("feeds add blog.rust-lang.org"));
    println!("{}", l.text("feeds add https://nixos.org/blog/announcements-rss.xml"));
    let p = open(&l, "feeds");
    assert!(rows(&p).len() > 5);
    rows(&p).iter().take(4).for_each(|r| println!("{} | {} | {}", r.title, r.subtitle, r.note));
}
