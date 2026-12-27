//! Made-up apps and commands for `check.sh`, so that the window can be tried without the other parts. Not in release builds.
mod grids;
mod pages;

use launcher_core::{
    Action, Activation, After, Block, Call, Choice, Engine, Event, Icon, Item, Kind, Line, Output, Page, PageEvent, Provider, Query,
    Source, Span, Tone,
    config::{Apps, Config, Lines, Window},
    page::Body,
    secrets::{Secret, Secrets},
    settings::keys,
    store::Memory,
    theme::Theme,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::{path::PathBuf, process::Command, time::Duration};

pub fn start(icons: PathBuf) -> (Arc<Engine>, async_channel::Receiver<Event>) {
    let wanted = std::env::var("SAMPLE_THEME").unwrap_or_default();
    let theme = Theme::built_in().into_iter().find(|t| t.name == wanted).unwrap_or_default();
    let key = icons.join("toggle");
    let providers: Vec<Arc<dyn Provider>> = vec![
        Arc::new(Sample(icons, OnceLock::new(), AtomicBool::new(false))),
        Arc::new(launcher_core::find::Find::default()),
        Arc::new(Late),
    ];
    let glass = std::env::var("SAMPLE_GLASS").ok().and_then(|g| g.parse().ok()).unwrap_or(Config::default().glass);
    // Everything that the window can show, as it was before there were settings for it.
    let window = Window { apps: Apps::Used, lines: Lines::Log, hints: true, ..Config::default().window };
    let mut config = Config { theme, glass, window, ..Config::default() };
    set_window(&mut config, &std::env::var("SAMPLE_WINDOW").unwrap_or_default());
    let started = Engine::new(config, Arc::new(Memory::default()), providers);
    // There is no socket. Whoever makes this file presses the launcher's key.
    let engine = Arc::downgrade(&started.0);
    std::thread::spawn(move || {
        while let Some(engine) = engine.upgrade() {
            if std::fs::remove_file(&key).is_ok() {
                engine.send(Event::Toggle { token: None });
            }
            drop(engine);
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    started
}

/// Settings of the window, as in config.toml but in one line: "apps=off log=last".
fn set_window(config: &mut Config, line: &str) {
    for (name, value) in line.split_whitespace().filter_map(|word| word.split_once('=')) {
        let key = keys::find(&format!("window.{name}")).expect("no such setting");
        assert!(key.put(config, &[], &key.typed(value)), "{value} doesn't fit {name}");
    }
}

/// Finds something as a plugin does, and only after a while.
struct Late;
impl Provider for Late {
    fn id(&self) -> &str {
        "late"
    }
    fn finds(&self) -> &'static [&'static str] {
        &["plugins"]
    }
    fn slow(&self) -> bool {
        true
    }
    fn search(&self, query: &Query) -> Vec<Item> {
        if query.text != "firef" {
            return vec![];
        }
        std::thread::sleep(Duration::from_millis(900));
        vec![Item {
            id: "firefly".into(),
            title: "Firefly".into(),
            subtitle: "From a plugin".into(),
            icon: Icon::None,
            kind: Kind::Plugin,
            matched: vec![],
            score: 950, // Better than an app.
            action: Action::Copy("firefly".into()),
            more: vec![],
            choice: Default::default(),
            provider: String::new(),
        }]
    }
}

/// A keyring that asks before it does anything, and has nothing.
struct Asks;
impl Secrets for Asks {
    fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str, _: &Secret) -> Result<(), String> {
        Ok(())
    }
    fn remove(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn names(&self, _: &str) -> Result<Vec<String>, String> {
        Ok(vec![])
    }
    fn confirms(&self) -> bool {
        true
    }
}

/// The last one: the window has hidden, and with it ended the page `once`.
struct Sample(PathBuf, OnceLock<Weak<Engine>>, AtomicBool);

const APPS: [(&str, &str); 12] = [
    ("Firefox", "Web browser"),
    ("Terminal", "Command line"),
    ("Files", "Browse folders"),
    ("Code editor", "Write programs"),
    ("Notes", "Write things down"),
    ("Music", "Play songs"),
    ("Messages", "Chat"),
    ("Photos", "Look at pictures"),
    ("Video player", "Watch films"),
    ("Blender", "3D modelling"),
    ("Font viewer", "Look at fonts"),
    ("Settings", "System settings"),
];

impl Sample {
    fn app(&self, name: &str, about: &str, matched: Vec<u32>, score: i32) -> Item {
        let file = ["svg", "png"].map(|e| self.0.join(format!("{name}.{e}"))).into_iter().find(|p| p.exists());
        Item {
            id: format!("{name}.desktop"),
            title: name.into(),
            subtitle: about.into(),
            icon: file.map_or(Icon::None, Icon::File),
            kind: Kind::App,
            matched,
            score,
            action: Action::Activate(json!(name)),
            more: vec![],
            choice: Default::default(),
            provider: String::new(),
        }
    }
}

impl Provider for Sample {
    fn id(&self) -> &str {
        "sample"
    }
    fn start(&self, engine: Weak<Engine>) {
        let _ = self.1.set(engine);
    }
    fn closed(&self) {
        println!("closed");
        self.2.store(true, Ordering::Relaxed);
    }
    fn page_event(&self, page: u64, event: PageEvent, activation: &Activation) {
        if page == pages::id("once") && self.2.load(Ordering::Relaxed) {
            return println!("nobody knows this page any more: {event:?}");
        }
        println!("page {event:?}");
        if let (Some(card), Some(engine)) = (pages::answer(&event), self.1.get().and_then(Weak::upgrade)) {
            engine.card("sample", page, card);
        }
        if let (Some(next), Some(engine)) = (pages::next(page, &event), self.1.get().and_then(Weak::upgrade)) {
            engine.page("sample", Page { press: activation.press, ..next });
        }
        if let (PageEvent::Button(button), Some(engine)) = (event, self.1.get().and_then(Weak::upgrade))
            && button == "clear"
        {
            engine.send(Event::Hide);
            std::thread::sleep(Duration::from_secs(1));
            engine.send(Event::Show { token: None, text: None });
        }
    }
    fn search(&self, query: &Query) -> Vec<Item> {
        let text = query.text.trim().to_lowercase();
        let mut out: Vec<Item> = vec![];
        for (i, (name, about)) in APPS.iter().enumerate() {
            let Some(at) = name.to_lowercase().find(&text) else { continue };
            let score = if at == 0 { 900 } else { 500 };
            out.push(self.app(name, about, (at..at + text.len()).map(|i| i as u32).collect(), score - i as i32));
        }
        let own = |title: &str, about: &str, kind, icon: &str, score| Item {
            id: format!("own:{title}"),
            title: title.into(),
            subtitle: about.into(),
            icon: Icon::Builtin(icon.into()),
            kind,
            matched: vec![],
            score,
            action: Action::Run(query.text.clone()),
            more: vec![],
            choice: Default::default(),
            provider: String::new(),
        };
        if text == "12 * 7.5" {
            out.push(own("90", "Sum", Kind::Answer, "sum", 2000));
        }
        if text == "off now" {
            out.push(Item { choice: Choice::Careful, ..own("Switch it off now?", "Not really", Kind::Command, "command", 2000) });
        }
        if text == "hand" {
            out.push(Item { choice: Choice::ByHand, ..self.app("By hand", "Fits only somehow", vec![], 100) });
        }
        if let Some(line) = text.strip_prefix('$') {
            out.push(own(line.trim(), "Output goes in the log", Kind::Command, "terminal", 2000));
        }
        out
    }
    fn accepts(&self, line: &str) -> bool {
        line.starts_with('$')
            || ["page ", "later ", "slow ", "again "].iter().any(|p| line.starts_with(p))
            || ["12 * 7.5", "off", "off now"].contains(&line)
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        println!("ran {}", call.line);
        let span = |text: &str, tone| Span { text: text.into(), tone, bold: false };
        let (later, line) = call.line.strip_prefix("later ").map_or((false, call.line.as_str()), |l| (true, l));
        // "slow page todo" takes a while, as something from the internet does.
        let line = line.strip_prefix("slow ").inspect(|_| std::thread::sleep(Duration::from_millis(1500))).unwrap_or(line);
        // "again page todo" opens it and closes it, eight times.
        let (again, line) = line.strip_prefix("again ").map_or((false, line), |l| (true, l));
        // "page busy todo" sends all its cards again and again, as a clock does.
        let name = line.strip_prefix("page ").unwrap_or_default();
        let (busy, name) = name.strip_prefix("busy ").map_or((false, name), |name| (true, name));
        if let Some(page) = pages::page(name, &self.0) {
            self.2.store(false, Ordering::Relaxed);
            let engine = self.1.get().and_then(Weak::upgrade).ok_or("too late")?;
            if later {
                engine.send(Event::Hide);
                std::thread::sleep(Duration::from_secs(1));
            }
            let (id, cards) = (page.id, page.cards.clone());
            let page = Page { press: call.activation.press, ..page };
            if again {
                for _ in 0..8 {
                    engine.page("sample", page.clone());
                    std::thread::sleep(Duration::from_millis(150));
                    engine.close_page("sample", id);
                    std::thread::sleep(Duration::from_millis(50));
                }
                return Ok(());
            }
            engine.page("sample", page);
            engine.send(Event::Show { token: None, text: None });
            if busy && name == "screen" {
                for step in 0..300 {
                    std::thread::sleep(Duration::from_micros(33_333));
                    engine.card("sample", id, launcher_core::page::Card { body: Body::Grid(pages::rain(step)), ..cards[0].clone() });
                }
                return Ok(());
            }
            if name == "news" {
                std::thread::sleep(Duration::from_secs(3));
                engine.card("sample", id, pages::jobs(6, Some("job3")));
                println!("news");
            }
            for _ in 0..if busy { 40 } else { 0 } {
                std::thread::sleep(Duration::from_millis(100));
                cards.iter().for_each(|c| engine.card("sample", id, c.clone()));
            }
            return Ok(());
        }
        match call.line.as_str() {
            "12 * 7.5" => out.big("90"),
            // Asks first, by putting the answer into the prompt.
            "off" => self.1.get().and_then(Weak::upgrade).ok_or("too late")?.send(Event::Fill("off now".into())),
            "$ many" => {
                let b = out.block(Block::Output(vec![]));
                for i in 0..400 {
                    out.append(b, vec![Line(vec![span(&format!("{i:>4} "), Tone::Dim), span("some output of a program", Tone::Normal)])]);
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            // So many lines above the log. Two of them do something.
            line if line.strip_prefix("$ status ").is_some_and(|n| n.parse::<usize>().is_ok()) => {
                let engine = self.1.get().and_then(Weak::upgrade).ok_or("too late")?;
                let all = [
                    ("backup", "Backup is running, 3 of 12 GB", false),
                    ("mail", "4 new messages", true),
                    ("updates", "12 updates, one of them for the kernel", true),
                    ("weather", "Rain from 14:00", false),
                    ("battery", "The mouse needs a new battery", false),
                ];
                let shown = line.trim_start_matches("$ status ").parse().unwrap_or(0);
                for (i, (id, text, does)) in all.into_iter().enumerate() {
                    let action = does.then(|| Action::Run(format!("$ {id}")));
                    engine.status("sample", id, (i < shown).then(|| (Line::plain(text), action)));
                }
            }
            // Something that has failed: "$ trouble backup The backup of today failed". Without words it is over.
            line if line.starts_with("$ trouble ") => {
                let engine = self.1.get().and_then(Weak::upgrade).ok_or("too late")?;
                let (id, text) = line["$ trouble ".len()..].split_once(' ').unwrap_or((&line["$ trouble ".len()..], ""));
                engine.trouble(id, (!text.is_empty()).then(|| Line::plain(text)));
            }
            // "$ window apps=off log=last"
            line if line.starts_with("$ window ") => {
                let engine = self.1.get().and_then(Weak::upgrade).ok_or("too late")?;
                let mut config = (*engine.config()).clone();
                set_window(&mut config, &line["$ window ".len()..]);
                engine.set_config(config);
            }
            // Other letters: "$ letters 1.5", "$ letters 1 FreeSerif".
            line if line.starts_with("$ letters ") => {
                let mut words = line.splitn(4, ' ').skip(2);
                let size = words.next().and_then(|w| w.parse().ok()).unwrap_or(1.);
                let name = words.next().unwrap_or_default().to_string();
                let engine = self.1.get().and_then(Weak::upgrade).ok_or("too late")?;
                let font = launcher_core::config::Font { size, sans: name.clone(), mono: name };
                engine.set_config(Config { font, ..(*engine.config()).clone() });
            }
            // A notification of another app. Its text looks like a command, and must never get into the prompt.
            "$ notify" => {
                let engine = self.1.get().and_then(Weak::upgrade).ok_or("too late")?;
                let source = Source::App { id: "mail".into(), name: "Mail".into() };
                let text = ["Ada: lunch at one?", "$ echo from strangers"].map(Line::plain).to_vec();
                engine.post(None, "", source, vec![Block::Text(text)], false);
            }
            // The keyring asks in a window of its own, which is the program `ask` here. After a yes there is a page.
            "$ keyring" => {
                let engine = self.1.get().and_then(Weak::upgrade).ok_or("too late")?;
                let ask = || match Command::new(self.0.join("ask")).status() {
                    Ok(status) if status.success() => Ok(()),
                    other => Err(format!("nobody said yes: {other:?}")),
                };
                let (answer, press) = engine.out_of_keyring(&Asks, "sample", call.activation.press, ask);
                println!("the keyring says {answer:?}, and the window is back: {}", press.is_some());
                if let (Ok(()), Some(press), Some(page)) = (&answer, press, pages::page("form", &self.0)) {
                    engine.page("sample", Page { press, ..page });
                }
                return answer;
            }
            "$ wait" => {
                let (tx, rx) = std::sync::mpsc::channel();
                out.on_stop(move || {
                    let _ = tx.send(());
                });
                let stopped = rx.recv_timeout(Duration::from_secs(20)).is_ok();
                println!("stopped {stopped}");
            }
            "$ everything" => {
                out.text("Rain from 14:00, heaviest around 18:00. Take an umbrella, because this line is long enough to be wrapped onto a second one in the log.");
                out.block(Block::Output(vec![
                    Line::plain("On branch main"),
                    Line(vec![span("nothing to commit", Tone::Good), span(", ", Tone::Normal), span("working tree clean", Tone::Info)]),
                ]));
                out.block(Block::Progress { value: 0.72, label: "72%, about 4 h 10 min left".into() });
                let row = |a: &str, b: &str, c: &str| vec![a.to_string(), b.into(), c.into()];
                out.block(Block::Table {
                    head: row("Name", "Size", "Changed"),
                    rows: vec![row("Cargo.toml", "1.2 KB", "today"), row("target", "4.8 GB", "yesterday")],
                });
                out.block(Block::List(vec![
                    self.app("Firefox", "Web browser", vec![], 0),
                    self.app("Notes", "Write things down", vec![], 0),
                ]));
                return Err("and one error".into());
            }
            _ => out.text("Done."),
        }
        Ok(())
    }
    fn activate(&self, data: &Value, activation: &Activation) -> Result<After, String> {
        println!(
            "activated {} with a token of {} characters",
            data.as_str().unwrap_or_default(),
            activation.token.as_ref().map_or(0, String::len)
        );
        Ok(After::Hide)
    }
}
