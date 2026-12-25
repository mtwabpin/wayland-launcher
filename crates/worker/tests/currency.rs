//! The official plugin “currency”, with a server on this computer that answers like frankfurter.dev.
mod common;
use common::{Launcher, folder};
use launcher_core::page::{Body, Card};
use launcher_core::{Event, Page, PageEvent};
use launcher_plugins::Http;
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};

/// What was asked for, and what to answer: None is a server with a problem.
#[derive(Clone, Default)]
struct Bank(Arc<Mutex<(Vec<String>, Option<String>)>>);

const RATES: &str = r#"[{"date":"2026-12-23","base":"EUR","quote":"BTC","rate":0.00001},{"date":"2026-12-24","base":"EUR","quote":"USD","rate":1.25},
{"date":"2026-12-24","base":"EUR","quote":"GBP","rate":0.8},{"date":"2026-12-24","base":"EUR","quote":"JPY","rate":160},{"date":"2026-12-24","base":"EUR","quote":"CUP","rate":30}]"#;

impl Bank {
    fn open() -> (Bank, SocketAddr) {
        let bank = Bank::default();
        bank.says(Some(RATES));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (at, b) = (listener.local_addr().unwrap(), bank.clone());
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let head: Vec<String> =
                    BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let Some(path) = head.first().and_then(|l| l.split(' ').nth(1)) else { continue };
                let mut b = b.0.lock().unwrap();
                b.0.push(path.to_string());
                let (status, body) = match &b.1 {
                    Some(_) if path.contains("from=") => ("200 OK", r#"[{"date":"2026-12-22","base":"USD","quote":"GBP","rate":0.62},{"date":"2026-12-23","base":"USD","quote":"GBP","rate":0.64}]"#.to_string()),
                    Some(text) => ("200 OK", text.clone()),
                    None => ("503 Service Unavailable", "{}".into()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (bank, at)
    }
    fn says(&self, answer: Option<&str>) {
        self.0.lock().unwrap().1 = answer.map(String::from);
    }
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().0)
    }
}

fn launcher() -> (Launcher, Bank) {
    let (bank, at) = Bank::open();
    let l = Launcher::new(folder(), Http::with_server(at));
    l.text("plugin add currency");
    (l, bank)
}

#[test]
fn converts() {
    let (l, bank) = launcher();
    assert!(l.asks("currency"));
    l.error("currency 20 usd to eur"); // Before the user agrees, it has no commands.
    l.engine.opened();
    l.engine.closed();
    assert_eq!(bank.asked(), [""; 0]);
    l.text("plugin allow currency");
    for (line, answer) in [
        ("20 usd to eur", "16.00 EUR\n1 USD = 0.80000 EUR, 24 December 2026"),
        ("20 usd", "16.00 EUR"),
        ("€1,000 in dollars", "1,250.00 USD"),
        ("1.234,60 eur in usd", "1,543.25 USD"),
        ("2,5 € to £", "2.00 GBP"),
        ("usd gbp", "0.64 GBP"),
        ("20usd=eur", "16.00 EUR"),
        ("5 pounds into yen", "1,000 JPY"),
        ("1 yen to euros", "0.00625 EUR"),
        ("1 eur to bitcoin", "0.0000100 BTC\n1 EUR = 0.000010000 BTC"),
        ("1000000 btc to usd", "125,000,000,000.00 USD"),
        ("0 usd", "0.00 EUR"),
        ("3 cup to cup", "3.00 CUP"),
    ] {
        let text = l.text(&format!("currency {line}"));
        assert!(text.starts_with(answer), "{line}: {text}");
    }
    for (line, error) in [
        ("20 usd to xyz", "“xyz” isn't"),
        ("20", "Write it like this"),
        ("20 30 usd", "“30”"),
        ("1 usd eur gbp", "“gbp”"),
        ("99999999999999999999 usd", "“99999999999999999999”"),
        ("to in", "Write it like this"),
    ] {
        let said = l.error(&format!("currency {line}"));
        assert!(said.contains(error) && !said.contains("main.lua"), "{line}: {said}");
    }
    // All of that with one request, which says nothing about what was converted.
    assert_eq!(bank.asked(), ["/v2/rates?base=eur"]);

    let table = l.text("currency 20 eur");
    assert!(table.contains("20.00 EUR") && table.contains("25.00") && table.contains("3,200"), "{table}");
    l.text("plugin set currency home dollars");
    assert!(l.text("currency 20 eur").starts_with("25.00 USD"));
}

#[test]
fn while_typing() {
    let (l, bank) = launcher();
    l.text("plugin allow currency");
    let item = l.search("20 usd to eur")[0].clone();
    assert_eq!((item.title.as_str(), item.subtitle.as_str()), ("16.00 EUR", "1 USD = 0.80000 EUR, 24 December 2026 · Currency"));
    let much = l.search("1000 eur to usd")[0].clone();
    assert_eq!(much.title, "1,250.00 USD");
    l.activate(&much);
    assert_eq!(l.wait(|e| if let Event::Copy(text) = e { Some(text.clone()) } else { None }), "1250.00");
    assert!(l.search("5 cup")[0].score < item.score);
    assert_eq!(bank.asked().len(), 1);
}

#[test]
fn bad_answers() {
    let (l, bank) = launcher();
    l.text("plugin allow currency");
    for answer in [
        None,
        Some("[]"),
        Some("{}"),
        Some("7"),
        Some("nonsense"),
        Some(r#"[{"quote": 5, "rate": "x"}, 3, null, {"quote": "USD", "rate": -1}]"#),
    ] {
        bank.says(answer);
        let said = l.error("currency 20 usd");
        assert!(!said.contains("main.lua"), "{said}");
        println!("{answer:?}: {said}");
    }
}

fn page(l: &Launcher) -> Page {
    l.wait(|e| if let Event::Page(p) = e { Some(Page::clone(p)) } else { None })
}
fn card<'a>(p: &'a Page, id: &str) -> &'a Card {
    p.cards.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no card {id}: {p:?}"))
}

#[test]
fn on_a_page() {
    let (l, bank) = launcher();
    l.text("plugin allow currency");
    l.engine.submit("currency");
    let p = page(&l);
    assert!(matches!(&card(&p, "form").body, Body::Form { .. }), "{p:?}");
    let asked = bank.asked();
    assert!(asked.len() == 2 && ["base=usd", "quotes=eur", "from=20"].iter().all(|q| asked[1].contains(q)), "{asked:?}");
    let next = |id: &str| {
        l.wait(|e| {
            if let Event::Card { card, .. } = e
                && card.id == id
            {
                Some(format!("{:?}", card.body))
            } else {
                None
            }
        })
    };
    let change = |field: &str, value: &str| {
        l.engine.page_event(&p, PageEvent::Change { card: "form".into(), field: field.into(), value: json!(value) });
        next("result")
    };
    assert!(change("amount", "20").contains("16.00 EUR"));
    assert!(change("to", "g").contains("isn't a currency"));
    assert!(change("to", "gbp").contains("12.80 GBP"));
    assert_eq!(bank.asked().len(), 0);
    l.engine.page_event(
        &p,
        PageEvent::Submit {
            card: "form".into(),
            values: [("amount", "5"), ("from", "usd"), ("to", "gbp")].map(|(k, v)| (k.to_string(), json!(v))).into(),
        },
    );
    assert!(next("result").contains("3.20 GBP"));
    let chart = next("chart");
    assert!(["0.62", "\"22 Dec\"", "\"23 Dec\""].iter().all(|part| chart.contains(part)), "{chart}");
}
