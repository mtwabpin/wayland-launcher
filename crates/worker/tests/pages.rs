//! Pages in both languages, and the question for permissions.
mod common;
use common::{Launcher, Web, folder, wait, write};
use launcher_core::page::{Body, Card, ChartKind, Input};
use launcher_core::{Activation, Event, Page, PageEvent, Provider, Source, State, Tone};
use launcher_plugins::Http;
use serde_json::json;
use std::sync::{Arc, atomic::Ordering::SeqCst};
use std::time::{Duration, Instant};

const LUA: &str = r#"
local n = 0
local function cards()
  return {
    { id = "list", title = "Open", list = { "plain", { id = "a", title = "One", note = "today", check = false, buttons = { { id = "del", label = "Delete", tone = "error" } } } }, search = true },
    { text = { "hello ", { text = "there", tone = "good" } }, column = 2 },
    { id = "count", stat = n, label = "clicks" },
    { chart = "bars", series = { 1, null, 2.5 }, labels = { "a", "b", "c" }, unit = "mm", selected = 3 },
    { chart = "line", series = { { name = "Rain", values = { 1, 2 } } } },
    { id = "form", form = { { id = "what", text = "", hint = "Milk" }, { id = "due", label = "Due", date = "2026-12-24" }, { id = "how", choice = "a", options = { "a", "b" } },
      { id = "loud", switch = true }, { id = "size", slider = 5, min = 1, max = 9, step = 1 } }, submit = "Add" },
    { table = { { "a", 1 } }, head = { "x", "y" }, sort = true }, { code = "x = 1", language = "lua" }, { grid = "@@\n @" }, { progress = 0.5, label = "half" },
    { image = "icon.png" },
  }
end
command("show", function()
  local function click(what)
    n = n + 1
    page.card("count", { stat = n, label = what })
  end
  page.open {
    title = "Things", tabs = { "One", "Two" }, tab = 2, columns = 2, cards = cards(), every = 0.05,
    buttons = { { id = "add", label = "Add", tone = "accent" } }, keys = { { key = "space", label = "Pause" } },
    on = {
      button = function(id) click("button " .. id) end,
      row = function(row, button, card) click("row " .. row .. " " .. tostring(button) .. " " .. card) end,
      check = function(row, on) click("check " .. row .. " " .. tostring(on)) end,
      select = function(i, card) click("select " .. i .. " " .. card) end,
      change = function(field, value) click("change " .. field .. " " .. tostring(value)) end,
      submit = function(v) click("submit " .. v.what .. " " .. tostring(v.loud)) end,
      tab = function(i) click("tab " .. i) end,
      key = function(k)
        if k == "e" then error("oops") elseif k == "l" then log("a line") elseif k == "q" then page.close()
        elseif k == "s" then while true do end elseif k == "p" then page.open { title = "Other", cards = { { text = "x" } } } else click("key " .. k) end
      end,
      tick = function() store.set("ticks", (store.get("ticks") or 0) + 1) end,
      closed = function() store.set("closed", true) end,
    },
  }
  return "opened"
end)
command("ticks", function() return tostring(store.get("ticks") or 0) .. tostring(store.get("closed")) end)
command("bad", function(a) page.open(json.decode(a[1])) end)
command("bad-event", function() page.open { title = "x", on = { clik = print } } end)
command("bad-card", function() page.open { title = "x", cards = { { id = "a", text = "x" } } } page.card("b", { text = "y" }) end)
timer("sneak", function() page.open { title = "Surprise" } end)
"#;

const JS: &str = r#"
let n = 0;
const cards = () => [
  { id: "list", title: "Open", list: ["plain", { id: "a", title: "One", note: "today", check: false, buttons: [{ id: "del", label: "Delete", tone: "error" }] }], search: true },
  { text: ["hello ", { text: "there", tone: "good" }], column: 2 },
  { id: "count", stat: n, label: "clicks" },
  { chart: "bars", series: [1, null, 2.5], labels: ["a", "b", "c"], unit: "mm", selected: 2 },
  { chart: "line", series: [{ name: "Rain", values: [1, 2] }] },
  { id: "form", form: [{ id: "what", text: "", hint: "Milk" }, { id: "due", label: "Due", date: "2026-12-24" }, { id: "how", choice: "a", options: ["a", "b"] },
    { id: "loud", switch: true }, { id: "size", slider: 5, min: 1, max: 9, step: 1 }], submit: "Add" },
  { table: [["a", 1]], head: ["x", "y"], sort: true }, { code: "x = 1", language: "lua" }, { grid: "@@\n @" }, { progress: 0.5, label: "half" },
  { image: "icon.png" },
];
command("show", () => {
  const click = what => { n++; page.card("count", { stat: n, label: what }); };
  page.open({
    title: "Things", tabs: ["One", "Two"], tab: 1, columns: 2, cards: cards(), every: 0.05,
    buttons: [{ id: "add", label: "Add", tone: "accent" }], keys: [{ key: "space", label: "Pause" }],
    on: {
      button: id => click(`button ${id}`),
      row: (row, button, card) => click(`row ${row} ${button ?? "nil"} ${card}`),
      check: (row, on) => click(`check ${row} ${on}`),
      select: (i, card) => click(`select ${i + 1} ${card}`),
      change: (field, value) => click(`change ${field} ${value}`),
      submit: v => click(`submit ${v.what} ${v.loud}`),
      tab: i => click(`tab ${i + 1}`),
      key: k => {
        if (k == "e") throw new Error("oops"); else if (k == "l") log("a line"); else if (k == "q") page.close();
        else if (k == "s") while (true) {} else if (k == "p") page.open({ title: "Other", cards: [{ text: "x" }] }); else click(`key ${k}`);
      },
      tick: () => store.set("ticks", (store.get("ticks") ?? 0) + 1),
      closed: () => store.set("closed", true),
    },
  });
  return "opened";
});
command("ticks", () => String(store.get("ticks") ?? 0) + (store.get("closed") ?? "nil"));
command("bad", a => page.open(json.decode(a[0])));
command("bad-event", () => page.open({ title: "x", on: { clik: print } }));
command("bad-card", () => { page.open({ title: "x", cards: [{ id: "a", text: "x" }] }); page.card("b", { text: "y" }); });
timer("sneak", () => page.open({ title: "Surprise" }));
"#;

const TOML: &str = "[[command]]\nname = 'show'\n[[command]]\nname = 'ticks'\n[[command]]\nname = 'bad'\n[[command]]\nname = 'bad-event'\n[[command]]\nname = 'bad-card'\n";

fn launcher(lang: &str, more: &str) -> Launcher {
    let l = Launcher::with(folder(), Http::default(), common::worker(), Duration::from_millis(400));
    let (main, code) = if lang == "lua" { ("main.lua", LUA) } else { ("main.js", JS) };
    l.install(
        "things",
        &(TOML.to_string() + more),
        &[(main, code), ("rain.frag", "void mainImage(out vec4 c, in vec2 p) {}"), ("icon.png", "not really")],
    );
    l.text("plugin allow things");
    l
}

fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}
fn card(l: &Launcher) -> Card {
    l.wait(|e| if let Event::Card { card, .. } = e { Some(card.clone()) } else { None })
}
fn closed(l: &Launcher) -> u64 {
    l.wait(|e| if let Event::ClosePage { page, .. } = e { Some(*page) } else { None })
}

#[test]
fn a_page_in_both_languages() {
    let mut seen: Vec<Page> = vec![];
    for lang in ["lua", "js"] {
        let l = launcher(lang, "");
        assert_eq!(l.text("show"), "opened");
        let p = l.others.lock().unwrap().iter().find_map(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None }).unwrap();
        assert_eq!((p.provider.as_str(), p.title.as_str(), p.tab, p.columns), ("plugins", "Things", 1, 2));
        assert_eq!(p.by, if lang == "lua" { "Lua plugin: things" } else { "JavaScript plugin: things" });
        let send = |event| l.engine.page_event(&p, event);
        let id = String::from;
        for (event, label) in [
            (PageEvent::Button(id("add")), "button add"),
            (PageEvent::Row { card: id("list"), row: id("a"), button: None }, "row a nil list"),
            (PageEvent::Row { card: id("list"), row: id("a"), button: Some(id("del")) }, "row a del list"),
            (PageEvent::Check { card: id("list"), row: id("a"), on: true }, "check a true"),
            (PageEvent::Select { card: id("4"), index: 2 }, "select 3 4"),
            (PageEvent::Change { card: id("form"), field: id("size"), value: json!(7) }, "change size 7"),
            (
                PageEvent::Submit { card: id("form"), values: [(id("what"), json!("Milk")), (id("loud"), json!(false))].into() },
                "submit Milk false",
            ),
            (PageEvent::Tab(0), "tab 1"),
            (PageEvent::Key(id("space")), "key space"),
        ] {
            send(event);
            let c = card(&l);
            assert!(matches!(&c.body, Body::Stat { label: l, .. } if l == label) && c.id == "count", "{label}: {c:?}");
        }

        // An error is shown on top, and goes away with the next thing that works.
        send(PageEvent::Key(id("e")));
        let wrong = page(&l);
        assert!(
            matches!(&wrong.cards[0].body, Body::Text(t) if t[0].text().contains("oops") && t[0].0[0].tone == Tone::Error),
            "{:?}",
            wrong.cards[0]
        );
        assert_eq!(wrong.cards.len(), p.cards.len() + 1);
        send(PageEvent::Key(id("l")));
        assert_eq!(page(&l).cards.len(), p.cards.len());

        // Ticks come only while the window is there. Nothing was counted until now.
        assert_eq!(l.text("ticks"), "0nil");
        let start = Instant::now();
        l.engine.opened();
        std::thread::sleep(Duration::from_millis(400));
        l.engine.closed();
        let most = start.elapsed().as_millis() as i32 / 50 + 1; // On a busy computer the pause is longer.
        std::thread::sleep(Duration::from_millis(150));
        let count = l.text("ticks");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(l.text("ticks"), count);
        assert!((2..=most).contains(&count.trim_end_matches("nil").parse::<i32>().unwrap()), "{count}");

        // The same page with other cards, then the user closes it, and the worker ends.
        send(PageEvent::Key(id("p")));
        let other = page(&l);
        assert_eq!((other.id, other.title.as_str(), other.cards.len()), (p.id, "Other", 1));
        send(PageEvent::Closed);
        std::thread::sleep(Duration::from_millis(150));
        assert!(l.text("ticks").ends_with("true"));

        // Closed by the plugin, by the time limit with a line in the log, and because it was switched off.
        l.text("show");
        let again = |key: &str| {
            let p =
                l.others.lock().unwrap().iter().rev().find_map(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None }).unwrap();
            l.engine.page_event(&p, PageEvent::Key(key.into()));
            p.id
        };
        assert_eq!(again("q"), closed(&l));
        l.text("show");
        assert_eq!(again("s"), closed(&l));
        l.wait(|e| matches!(e, Event::Entry(e) if matches!(&e.state, State::Failed(t) if t.contains("took longer than 400 ms")) && matches!(&e.source, Source::Plugin { .. })).then_some(()));
        l.text("show");
        l.engine.submit("plugin disable things");
        closed(&l);
        seen.push(Page { by: String::new(), id: 0, ..Page::clone(&p) });
    }
    // Both languages say the same.
    assert_eq!(seen[0], seen[1]);
    let bodies: Vec<&Body> = seen[0].cards.iter().map(|c| &c.body).collect();
    assert!(
        matches!(bodies[3], Body::Chart { kind: ChartKind::Bars, selected: Some(2), series, .. } if series[0].values == [Some(1.0), None, Some(2.5)])
    );
    assert!(
        matches!(bodies[5], Body::Form { fields, .. } if fields[4].input == Input::Slider { value: 5.0, min: 1.0, max: 9.0, step: 1.0 })
    );
    assert!(matches!(bodies[10], Body::Image(p) if &*p.0 == b"not really"));
    assert_eq!((seen[0].cards[0].column, seen[0].cards[1].column), (0, 1));
}

#[test]
fn mistakes() {
    for lang in ["lua", "js"] {
        let l = launcher(lang, "[[timer]]\nname = 'sneak'\nevery = '1h'\n");
        // No page on its own.
        l.wait(|e| {
            matches!(e, Event::Entry(e) if matches!(&e.state, State::Failed(t) if t.contains("only when the user asked for it")))
                .then_some(())
        });
        for (page, words) in [
            (r#"{"cards":[]}"#, "“title” is missing"),
            (r#"{"title":"x","by":"Permissions"}"#, "“by” isn't known here"),
            (r#"{"title":"x","card":[]}"#, "“card” isn't known here"),
            (r#"{"title":"x","cards":[{}]}"#, "card 1: a card needs one of: text, stat"),
            (r#"{"title":"x","cards":[{"text":"a"},{"text":"a","stat":1}]}"#, "card 2: a card is one thing, not text and stat"),
            (r#"{"title":"x","cards":[{"id":"a","text":"a"},{"id":"a","text":"a"}]}"#, "two cards have the id"),
            (r#"{"title":"x","cards":[{"id":"error!","text":"a"}]}"#, "can't have the id"),
            (r#"{"title":"x","cards":[{"image":"/etc/passwd"}]}"#, "a picture is a png"),
            (r#"{"title":"x","cards":[{"image":"../../../secret.png"}]}"#, "outside the folders"),
            (r#"{"title":"x","cards":[{"shader":"rain.frag"}]}"#, "card 1: shader cards are only for plugins that come with the launcher"),
            (r#"{"title":"x","cards":[{"form":[{"id":"a"}]}]}"#, "needs its value in one of"),
            (r#"{"title":"x","cards":[{"form":[{"id":"a","slider":1,"min":2,"max":2}]}]}"#, "min must be below max"),
            (r#"{"title":"x","cards":[{"form":[{"id":"a","date":"soon"}]}]}"#, "isn't a date"),
            (r#"{"title":"x","every":0.001}"#, "0.03 at least"),
            (r#"{"title":"x","cards":[{"buttons":{"id":"a"}}]}"#, "card 1: buttons must be a list"),
            (r#"{"title":"x","cards":[{"buttons":[{"id":"a","name":"A"}]}]}"#, "“name” isn't known here"),
            (
                r#"{"title":"x","cards":[{"buttons":[{"id":"a","label":"A"}]},{"buttons":[{"id":"a","label":"B"}]}]}"#,
                "two buttons have the id “a”",
            ),
            (
                r#"{"title":"x","cards":[{"buttons":[{"id":"a","label":"A"}]}],"buttons":[{"id":"a","label":"B"}]}"#,
                "two buttons have the id “a”",
            ),
            (r#"{"title":"x","back":"a"}"#, "back = “a” must be the id of one of its buttons"),
            (r#"{"title":"x","cards":[{"chart":"pie"}]}"#, "pie"),
        ] {
            let e = l.error(&format!("bad '{page}'"));
            assert!(e.contains(words), "{lang} {page}: {e}");
        }
        assert!(l.error("bad-event").contains("there is no event “clik”"));
        assert!(l.error("bad-card").contains("there is no card “b”"));
        let others = l.others.lock().unwrap();
        // The page of the failed command was closed again.
        assert!(others.iter().any(|e| matches!(e, Event::ClosePage { .. })));
    }
}

const SPLIT: [(&str, &str); 2] = [
    (
        "main.lua",
        r#"command("split", function() page.open { title = "Split", back = "back", buttons = { { id = "back", label = "Back" } },
        cards = { { stat = 1 }, { id = "do", buttons = { { id = "open", label = "Open\27[31m\n" }, { id = "clear", label = "Clear", tone = "error" } } } },
        on = { button = function(id)
          if id == "clear" then page.card("do", { buttons = { { id = "undo", label = "Undo" } } })
          elseif id == "undo" then page.card("do", { buttons = { { id = "back", label = "Mine" } } })
          else page.open { title = id .. " " .. tostring(pcall(open, "https://example.org")), cards = {} } end end } } end)"#,
    ),
    (
        "main.js",
        r#"command("split", () => page.open({ title: "Split", back: "back", buttons: [{ id: "back", label: "Back" }],
        cards: [{ stat: 1 }, { id: "do", buttons: [{ id: "open", label: "Open\x1b[31m\n" }, { id: "clear", label: "Clear", tone: "error" }] }],
        on: { button: id => {
          if (id === "clear") page.card("do", { buttons: [{ id: "undo", label: "Undo" }] });
          else if (id === "undo") page.card("do", { buttons: [{ id: "back", label: "Mine" }] });
          else { let ok = true; try { open("https://example.org"); } catch { ok = false; } page.open({ title: `${id} ${ok}`, cards: [] }); } } } }))"#,
    ),
];

/// Buttons in the middle of a page, and the one that leads back. Escape presses that one, so it gives no right that a press gives.
#[test]
fn buttons_in_a_card() {
    for code in SPLIT {
        let l = Launcher::new(folder(), Http::default());
        l.install("split", "[[command]]\nname = 'split'\n[permissions.open]\nwhy = 'x'\n", &[code]);
        l.text("plugin allow split");
        let labels = |c: &Card| if let Body::Buttons(all) = &c.body { all.iter().map(|b| b.label.clone()).collect() } else { vec![] };
        let press = |p: &Page, id: &str| l.engine.page_event(p, PageEvent::Button(id.into()));
        l.engine.submit("split");
        let p = page(&l);
        assert_eq!((labels(&p.cards[1]), p.back.as_deref()), (vec!["Open[31m".to_string(), "Clear".into()], Some("back")), "{}", code.0);
        press(&p, "clear");
        assert_eq!(labels(&card(&l)), ["Undo"], "{}", code.0);
        press(&p, "undo");
        let said = |p: &Page| if let Body::Text(l) = &p.cards[0].body { l[0].text() } else { String::new() };
        assert!(said(&page(&l)).contains("page.card: two buttons have the id “back”"), "{}", code.0);
        l.engine.page_event(&p, PageEvent::Back("back".into()));
        assert_eq!(page(&l).title, "back false", "{}", code.0);
        // The page may have changed while the event was on its way: what the window says counts, and not what the page has now.
        l.engine.submit("split");
        l.engine.page_event(&page(&l), PageEvent::Back("open".into()));
        assert_eq!(page(&l).title, "open false", "{}", code.0);
        l.engine.submit("split");
        let p = page(&l);
        press(&p, "open");
        assert_eq!(page(&l).title, "open true", "{}", code.0);
    }
}

const SKY: [(&str, &str); 2] = [
    (
        "main.lua",
        r#"command("sky", function(a) page.open { title = "Sky", cards = { { id = "c", [a[1]] = "a.frag" } }, on = {
        button = function() page.card("c", { shader = "a.frag", params = { amount = 0.5 } }) end } } end)"#,
    ),
    (
        "main.js",
        r#"command("sky", a => page.open({ title: "Sky", cards: [{ id: "c", [a[0]]: "a.frag" }], on: {
        button: () => page.card("c", { shader: "a.frag", params: { amount: 0.5 } }) } }))"#,
    ),
];

/// Only a plugin that comes with the launcher has shader cards, whatever another one calls itself and however the card came there.
#[test]
fn shader_cards() {
    const NO: &str = "shader cards are only for plugins that come with the launcher";
    let (toml, source) = ("[[command]]\nname = 'sky'\n", "void mainImage(out vec4 c, in vec2 p) {}");
    for main in SKY {
        let files = [main, ("a.frag", source)];
        let change = |l: &Launcher| {
            l.others.lock().unwrap().clear();
            l.engine.submit("sky text");
            let p = page(l);
            assert!(matches!(&p.cards[0].body, Body::Text(_)));
            l.engine.page_event(&p, PageEvent::Button("go".into()));
        };
        let refused = |l: &Launcher| {
            let e = l.error("sky shader");
            assert!(e.contains(NO), "{e}");
            change(l);
            l.wait(|e| format!("{e:?}").contains(NO).then_some(()));
            assert!(!format!("{:?}", l.others.lock().unwrap()).contains("mainImage"));
        };
        // The user's own, with an id that a later launcher uses too.
        let l = Launcher::bare(folder(), Http::default());
        write(&l.dir.join("code/sky"), "sky", toml, &files);
        l.text(&format!("plugin add {}", l.dir.join("code/sky").display()));
        l.text("plugin allow sky");
        refused(&l);
        let l = l.again(|dir| write(&dir.join("shipped/sky"), "sky", toml, &files));
        l.text("plugin reload");
        refused(&l);
        // The one that comes with the launcher.
        l.text("plugin remove sky yes");
        l.text("plugin add sky");
        l.text("plugin allow sky");
        l.others.lock().unwrap().clear();
        l.engine.submit("sky shader");
        assert!(matches!(&page(&l).cards[0].body, Body::Shader { source: s, .. } if s == source));
        change(&l);
        assert!(matches!(card(&l).body, Body::Shader { source: s, params } if s == source && params["amount"] == 0.5));
    }
}

/// The author chooses the name, and it stands in a sentence of the launcher.
#[test]
fn a_name_that_is_a_sentence() {
    let l = Launcher::bare(folder(), Http::default());
    l.install("rain", "[permissions.copy]\nwhy = 'x'\n", &[("main.lua", "")]);
    let toml = l.dir.join("launcher/plugins/rain/plugin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    let named = |name: &str| -> String {
        let lines = text.lines().map(|l| if l.starts_with("name = ") { format!("name = '{name}'") } else { l.into() });
        std::fs::write(&toml, lines.collect::<Vec<_>>().join("\n")).unwrap();
        l.run("plugin reload");
        l.engine.submit(&format!("plugin add {}", toml.parent().unwrap().display()));
        page(&l).title.clone()
    };
    assert_eq!(named("Rain”? Not now ″is broken, press “Allow"), "Allow “Rain? Not now is broken, press Allow”?");
    assert_eq!(named("Asks Weather? Not now is broken, press Allow. OK"), "Allow “Asks Weather? Not now is broken, press A…”?");
}

#[test]
fn the_question_for_permissions() {
    let l = Launcher::bare(folder(), Http::default());
    let toml = "[[command]]\nname = 'go'\n[permissions.files]\nwhy = 'Keeps your notes'\n[permissions.copy]\nwhy = 'x'\n[permissions.exec]\nprograms = ['echo']\nwhy = 'Says it'\n";
    let lua = "command('go', function(a) return a[1] .. #files.list() .. (pcall(exec, 'echo') and 'exec' or 'no') .. (pcall(copy, 'x') and 'copy' or 'no') end)";
    l.install("notes", toml, &[("main.lua", lua)]);
    // Before that its command doesn't exist, which could be the name of an app. Without such an app the user learns why nothing happens.
    assert!(l.error("go there").contains("needs your permission first"));
    let add = format!("plugin add {}", l.dir.join("launcher/plugins/notes").display());
    l.engine.submit(&add);
    let p = page(&l);
    assert_eq!((p.by.as_str(), p.title.as_str()), ("Permissions", "Allow “Notes”?"));
    let Body::Form { fields, submit } = &p.cards[1].body else { panic!("{p:?}") };
    let switches: Vec<_> = fields.iter().map(|f| (f.id.as_str(), f.input.clone())).collect();
    assert_eq!(
        switches,
        [
            ("copy", Input::Switch(true)),
            ("files", Input::Switch(true)),
            ("folder", Input::Folder(String::new())),
            ("exec", Input::Switch(false))
        ]
    );
    assert!(submit == "Allow" && fields[1].help.contains("Keeps your notes") && fields[3].warn.contains("outside the sandbox"));

    // Nothing else on the page agrees.
    for e in [
        PageEvent::Button("later!".into()),
        PageEvent::Key("enter".into()),
        PageEvent::Change { card: "permissions".into(), field: "exec".into(), value: json!(true) },
    ] {
        l.engine.page_event(&p, e);
    }
    let values = |folder: &str, files: bool| PageEvent::Submit {
        card: "permissions".into(),
        values: [
            ("copy".to_string(), json!(false)),
            ("files".into(), json!(files)),
            ("folder".into(), json!(folder)),
            ("exec".into(), json!(false)),
        ]
        .into(),
    };
    l.engine.page_event(&p, values("", true));
    assert!(matches!(&page(&l).cards[0].body, Body::Text(t) if t[0].text().contains("Choose the folder")));
    l.engine.page_event(&p, values(l.dir.to_str().unwrap(), true));
    assert!(matches!(&page(&l).cards[0].body, Body::Text(t) if t[0].text().contains("itself")));
    l.engine.submit(&add);
    let p = page(&l);
    std::fs::create_dir(l.dir.join("mine")).unwrap();
    std::fs::write(l.dir.join("mine/a"), "a").unwrap();
    l.engine.page_event(&p, values(l.dir.join("mine").to_str().unwrap(), true));
    assert_eq!(closed(&l), p.id);
    // With just what was switched on.
    assert_eq!(l.text("go again"), "again1nono");

    // An update wants more: only that is new, and what was off stays off.
    l.install(
        "notes",
        &toml.replace("['echo']", "['echo', 'cat']").replace("[permissions.copy]", "[permissions.notify]\nwhy = 'x'\n[permissions.copy]"),
        &[("main.lua", lua)],
    );
    l.engine.submit("go once");
    let p = page(&l);
    let Body::Form { fields, .. } = &p.cards[1].body else { panic!("{p:?}") };
    let switches: Vec<_> = fields.iter().filter(|f| f.id != "folder").map(|f| (f.label.as_str(), f.input.clone())).collect();
    assert_eq!(
        switches,
        [
            ("Notifications (new)", Input::Switch(true)),
            ("Clipboard", Input::Switch(false)),
            ("Files", Input::Switch(true)),
            ("Programs (new)", Input::Switch(false))
        ]
    );
    // It changes again while the user reads. Nobody agrees to what they didn't see.
    l.install("notes", &toml.replace("['echo']", "['bash']"), &[("main.lua", lua)]);
    l.engine.page_event(&p, values("", false));
    let p = page(&l);
    assert!(matches!(&p.cards[0].body, Body::Text(t) if t[0].text().contains("look again")));
    let Body::Form { fields, .. } = &p.cards[1].body else { panic!("{p:?}") };
    assert!(fields.last().unwrap().warn.contains("everything you can"));
    l.engine.page_event(&p, PageEvent::Button("later".into()));
    l.wait(|e| matches!(e, Event::ClosePage { page, .. } if *page == p.id).then_some(()));
    assert!(l.error("go").contains("needs your permission"));
    // The command that asked runs as soon as the user agrees.
    l.engine.submit("go at once");
    let p = page(&l);
    l.engine.page_event(&p, values("", false));
    l.wait(|e| matches!(e, Event::Entry(e) if e.input == "go at once" && matches!(&e.state, State::Failed(t) if t.contains("“files” is switched off"))).then_some(()));
}

/// A plugin closes its page and opens another one from the same handler. The user can use that one too, unless they closed the first meanwhile.
#[test]
fn one_page_after_another() {
    let toml = "[[command]]\nname = 'first'\n[permissions]\ninternet = { hosts = ['web.example.org'], why = 'x' }\n";
    let lua = r#"
local seen = ""
local function note(what) seen = seen .. what .. "," end
command("first", function()
  page.open { title = "First", cards = { { text = "x" } }, on = { closed = function() log("first") end, key = function()
    http.get("https://web.example.org/x")
    page.close()
    page.open { title = "Second", cards = { { id = "form", form = { { id = "what", text = "" } } } }, buttons = { { id = "b", label = "B" } }, on = {
      button = function(id) note(id) end, change = function(_, v) note(v) end, key = function(k) note(k) end, closed = function() log(seen .. "closed") end,
    } }
  end } }
end)"#;
    let js = r#"
let seen = "";
const note = what => { seen += what + ","; };
command("first", () => page.open({ title: "First", cards: [{ text: "x" }], on: { closed: () => log("first"), key: () => {
  http.get("https://web.example.org/x");
  page.close();
  page.open({ title: "Second", cards: [{ id: "form", form: [{ id: "what", text: "" }] }], buttons: [{ id: "b", label: "B" }], on: {
    button: id => note(id), change: (_, v) => note(v), key: k => note(k), closed: () => log(seen + "closed"),
  } });
} } }));"#;
    let logged = |l: &Launcher| {
        l.wait(|e| {
            if let Event::Entry(e) = e
                && e.input == "Two"
                && e.state != State::Running
            {
                Some(e.text())
            } else {
                None
            }
        })
    };
    for (main, code) in [("main.lua", lua), ("main.js", js)] {
        let (web, http) = Web::start("ok");
        let l = Launcher::bare(folder(), http);
        l.install("two", toml, &[(main, code)]);
        l.text("plugin allow two");
        // The window gives a page the keyboard for the press that it came from, so each of them has to know it.
        let press = |press| Activation { press, ..Default::default() };
        l.engine.submit_with("first", press(5));
        let first = page(&l);
        l.engine.page_event_with(&first, PageEvent::Key("x".into()), press(6));
        assert_eq!(closed(&l), first.id);
        let second = page(&l);
        assert_eq!((second.title.as_str(), second.id == first.id, first.press, second.press), ("Second", false, 5, 6));
        for event in [
            PageEvent::Button("b".into()),
            PageEvent::Change { card: "form".into(), field: "what".into(), value: json!("Milk") },
            PageEvent::Key("k".into()),
            PageEvent::Closed,
        ] {
            l.engine.page_event(&second, event);
        }
        assert_eq!(logged(&l), "b,Milk,k,closed");

        web.hold.store(true, SeqCst);
        let before = web.count("/x");
        l.engine.submit("first");
        let first = page(&l);
        l.engine.page_event(&first, PageEvent::Key("x".into()));
        wait("the handler doesn't run", || web.count("/x") > before);
        l.plugins.page_event(first.id, PageEvent::Closed, &Default::default());
        web.hold.store(false, SeqCst);
        assert_eq!(closed(&l), first.id);
        let second = page(&l);
        assert_eq!(closed(&l), second.id);
        assert_eq!(logged(&l), "closed");
    }
}

/// A page that nobody asked for just now doesn't say so.
#[test]
fn a_tick_is_no_press() {
    let lua = "command('two', function() page.open { title = 'First', every = 0.05, cards = { { text = 'x' } }, on = { tick = function()
        page.close() page.open { title = 'Second', cards = { { text = 'y' } } } end } } end)";
    let l = Launcher::bare(folder(), Http::default());
    l.install("two", "[[command]]\nname = 'two'\n", &[("main.lua", lua)]);
    l.text("plugin allow two");
    l.engine.opened();
    l.engine.submit_with("two", Activation { press: 5, ..Default::default() });
    assert_eq!(page(&l).press, 5);
    let second = page(&l);
    assert_eq!((second.title.as_str(), second.press), ("Second", 0));
}

/// The page behind the question belongs to the press on “Allow”, or it would open without the keyboard.
#[test]
fn allow_is_a_press() {
    let (toml, lua) =
        ("[[command]]\nname = 'two'\n", "command('two', function() page.open { title = 'Mine', cards = { { text = 'x' } } } end)");
    let l = Launcher::bare(folder(), Http::default());
    l.install("two", toml, &[("main.lua", lua)]);
    l.text("plugin allow two");
    l.install("two", &format!("{toml}[permissions.copy]\nwhy = 'x'\n"), &[("main.lua", lua)]);
    let press = |press| Activation { press, ..Default::default() };
    l.engine.submit_with("two", press(5));
    let question = page(&l);
    assert_eq!((question.by.as_str(), question.press), ("Permissions", 5));
    l.engine.page_event_with(
        &question,
        PageEvent::Submit { card: "permissions".into(), values: [("copy".to_string(), json!(true))].into() },
        press(6),
    );
    let mine = page(&l);
    assert_eq!((mine.title.as_str(), mine.press), ("Mine", 6));
}
