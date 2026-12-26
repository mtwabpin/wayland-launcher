//! The plugins that come with the launcher, with a small server in place of the internet.
mod common;
use common::{Launcher, Web, folder, server, wait};
use launcher_core::page::{Body, Input, Row};
use launcher_core::{Entry, Event, Page, PageEvent, State, Store};
use launcher_plugins::Http;
use serde_json::{Value, json};
use std::path::Path;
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
/// The same code, with its timer as a command: no test can wait for a timer, and none should have it come in between, because a new one
/// runs at once.
fn by_hand(id: &str, main: &str, timer: &str, l: &Launcher, change: impl Fn(String) -> String, more: &str) {
    let from = common::shipped().join(id);
    assert!(std::fs::read_to_string(from.join(main)).unwrap().contains(&format!("timer(\"{timer}\"")));
    place(&from, id, l, change, more);
}
/// The files of a plugin instead of those that are there. The folder stays the same one, or the data would be gone.
fn place(from: &Path, id: &str, l: &Launcher, change: impl Fn(String) -> String, more: &str) {
    let to = l.dir.join("launcher/plugins").join(id);
    std::fs::create_dir_all(&to).unwrap();
    std::fs::read_dir(&to).unwrap().flatten().for_each(|old| std::fs::remove_file(old.path()).unwrap());
    for file in std::fs::read_dir(from).unwrap().flatten() {
        let text = std::fs::read_to_string(file.path()).unwrap();
        let text = if file.file_name() == "plugin.toml" {
            text.replace("[[timer]]", "[[command]]").replace("every = \"30m\"\n", "").replace("at = \"09:00\"\n", "") + more
        } else {
            change(text.replace("timer(\"", "command(\""))
        };
        std::fs::write(to.join(file.file_name()), text).unwrap();
    }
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

fn database(l: &Launcher) -> rusqlite::Connection {
    rusqlite::Connection::open(l.dir.join("launcher/plugins.sqlite")).unwrap()
}
/// What the plugin has stored under this key.
fn stored(l: &Launcher, id: &str, key: &str) -> Value {
    let text = database(l).query_row("SELECT value FROM store WHERE plugin = ?1 AND key = ?2", [id, key], |r| r.get::<_, String>(0));
    text.map_or(Value::Null, |t| serde_json::from_str(&t).unwrap())
}

#[test]
fn todo() {
    let l = launcher("todo");
    let added = |line: &str, says: &str| assert_eq!(l.text(line), format!("Added {says}. “todo undo” takes it back"));
    added("todo Water the plants later", "“Water the plants” for later");
    added("todo Buy a cable tomorrow #shop", "“Buy a cable” for tomorrow #shop");
    added("todo Tomorrow", "“Tomorrow” for today");
    added("todo Pay the rent 2020-01-31", "“Pay the rent”, overdue since 31 Jan 2020");
    assert!(l.error("todo x 2026-02-30").contains("isn't a date"));
    let p = open(&l, "todo");
    assert_eq!(titles(&p), ["Pay the rent", "Tomorrow", "Buy a cable", "Water the plants"]);
    let p = send(&l, &p, submit("new", &[("text", " Call "), ("due", "Today")]));
    assert_eq!(rows(&p)[2].title, "Call");
    let p = send(&l, &p, PageEvent::Check { card: "list".into(), row: rows(&p)[0].id.clone(), on: true });
    assert_eq!(titles(&p), ["Tomorrow", "Call", "Buy a cable", "Water the plants"]);
    let p = send(&l, &p, row("list", &rows(&p)[0].id, Some("delete")));
    assert_eq!((rows(&p).len(), p.buttons[0].label.as_str()), (3, "Undo: Deleted “Tomorrow”"));
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    assert_eq!((titles(&p)[0].as_str(), rows(&p).len(), p.buttons.len()), ("Tomorrow", 4, 0));
    let p = send(&l, &p, PageEvent::Tab(2));
    assert_eq!((titles(&p), rows(&p)[0].check), (vec!["Pay the rent".to_string()], Some(true)));
    let p = send(&l, &p, PageEvent::Button("clear".into()));
    assert_eq!((rows(&p).len(), p.buttons.len()), (0, 1));
    // Escape leads from the page of one todo back to the list.
    let p = send(&l, &p, PageEvent::Tab(0));
    assert_eq!(p.back, None);
    let one = send(&l, &p, PageEvent::Row { card: "list".into(), row: rows(&p)[0].id.clone(), button: None });
    assert!(matches!(&one.cards[0].body, Body::Form { .. }));
    let list = send(&l, &one, PageEvent::Back(one.back.clone().unwrap()));
    assert_eq!((titles(&list), &list.back), (titles(&p), &None));
    let found = l.search("cable");
    assert_eq!((found[0].title.as_str(), found[0].subtitle.as_str()), ("Buy a cable", "Tomorrow · #shop · Todo"));
    // Enter on it leads to all that can be changed, and its other actions need no page.
    l.activate(&found[0]);
    let p = page(&l);
    assert!(matches!(&p.cards[0].body, Body::Form { fields, .. } if fields.len() == 5));
    l.engine.activate(&found[0], 1, Default::default());
    let said = l.wait(|e| if let Event::Entry(e) = e { Some(e.text()).filter(|t| t.contains("Ticked")) } else { None });
    assert_eq!(said, "Ticked “Buy a cable”. “todo undo” takes it back");
}

/// An emoji is two letters for JavaScript, and half of one is no text.
#[test]
fn a_todo_is_never_cut_in_an_emoji() {
    let l = launcher("todo");
    for (letters, cut) in [(39, 39), (38, 38), (40, 40)] {
        let text = format!("{}😀 and more", "x".repeat(letters));
        let short = if letters == 38 { format!("{}😀", "x".repeat(cut)) } else { "x".repeat(cut) };
        assert_eq!(l.text(&format!("todo {text} tomorrow")), format!("Added “{short}…” for tomorrow. “todo undo” takes it back"));
    }
    for letters in [199, 299] {
        l.text(&format!("todo {}😀 and more tomorrow", "x".repeat(letters)));
    }
    let rows = rows(&open(&l, "todo"));
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().any(|r| r.title == "x".repeat(299)));
}

#[test]
fn todos_by_their_numbers() {
    let l = launcher("todo");
    for line in ["one today", "two tomorrow", "three later #home", "four later"] {
        l.text(&format!("todo {line}"));
    }
    let list = |line: &str| {
        let all: Vec<_> = l.text(line).lines().map(String::from).collect();
        all[..all.len() - 1].join("\n") // Without the line about the commands.
    };
    let first = list("todo list");
    assert!(first.contains("1  one") && first.contains("2  two") && first.contains("3  three") && first.contains("4  four"), "{first}");
    let home = list("todo list #home"); // The numbers are the same.
    assert!(home.contains("3  three") && !home.contains("one"), "{home}");
    let takes = |line: &str, says: &str| assert_eq!(l.text(line), format!("{says}. “todo undo” takes it back"));
    takes("todo pin 4", "Pinned “four”");
    takes("todo done 1 3", "Ticked “four” and “two”");
    assert!(l.error("todo done 2 9").contains("There is no todo 9"));
    let left = list("todo list");
    assert!(left.contains("1  one") && left.contains("2  three") && !left.contains("four"), "{left}");
    assert_eq!(l.text("todo undo"), "Taken back: Ticked “four” and “two”");
    assert!(l.error("todo undo").contains("nothing to take back"));
    takes("todo edit 2 The first #work #home", "Changed “one” to “The first”");
    takes("todo tag 2 #x urgent", "Tagged “The first” #x #urgent");
    takes("todo untag 2 home x", "Took #home #x away from “The first”");
    takes("todo due 2 2020-01-31 18:30", "Changed “The first”: overdue since 31 Jan 2020 18:30");
    assert!(l.error("todo due 2 nonsense").contains("isn't a day"));
    let one = stored(&l, "todo", "todo/000000000001");
    assert_eq!(
        one,
        json!({ "text": "The first", "due": "2020-01-31", "at": "18:30", "done": null, "tags": ["work", "urgent"], "pin": false })
    );
    takes("todo rm 1 2 3 4", "Deleted 4 todos");
    assert_eq!(l.text("todo list"), "Nothing to do");
    l.text("todo undo");
    takes("todo done 1 2", "Ticked “four” and “The first”");
    let all = list("todo all");
    assert!(all.contains("3  four") && all.contains("4  The first") && !list("todo list").contains("four"), "{all}");
    takes("todo undo 3 4", "Opened again “four” and “The first”");
    l.text("todo done 2");
    takes("todo clear", "Deleted “The first”");
    assert_eq!(l.text("todo clear"), "Nothing is done yet");
    // Words that are commands only with a number behind them.
    for line in ["done with work", "pin up the poster", "clear out the garage", "undo the knot", "list the guests", "rm 2 files"] {
        assert_eq!(l.text(&format!("todo {line}")), format!("Added “{line}” for today. “todo undo” takes it back"));
    }
    takes("todo add undo", "Added “undo” for today");
    // From a pipe, one in each line.
    l.text("todo rm 1 2 3 4 5 6 7 8 9");
    takes("todo clear | todo", "Added “Nothing is done yet” for today");
}

/// Its key is free again, and the next todo gets it.
#[test]
fn a_deleted_todo_comes_back_beside_a_new_one() {
    let l = launcher("todo");
    l.text("todo First");
    let p = open(&l, "todo");
    let p = send(&l, &p, row("list", &rows(&p)[0].id, Some("delete")));
    // Another program adds one, while the page still offers to take the last change back.
    let file = l.dir.join("launcher/plugins.sqlite");
    let add = "INSERT INTO store VALUES ('todo', 'todo/000000000001', '{\"text\":\"Second\",\"note\":\"kept\"}')";
    rusqlite::Connection::open(file).unwrap().execute(add, []).unwrap();
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    let mut both = titles(&p);
    both.sort();
    assert_eq!(both, ["First", "Second"]);
    // One that has no more than a text can be changed, and what isn't known here stays.
    let second = rows(&p).into_iter().find(|r| r.title == "Second").unwrap();
    assert_eq!(second.note, "Later");
    send(&l, &p, PageEvent::Check { card: "list".into(), row: second.id.clone(), on: true });
    assert_eq!(stored(&l, "todo", &second.id)["note"], "kept");
}

#[test]
fn todos_on_the_page() {
    let l = launcher("todo");
    l.text("todo Milk #shop #home");
    l.text("todo Paint #home");
    let p = open(&l, "todo #SHOP");
    assert_eq!((&p.tabs[..], p.tab, titles(&p)), (&["Open", "#home", "#shop", "Done"].map(String::from)[..], 2, vec!["Milk".to_string()]));
    // What is added here has this tag, and the day in the text counts.
    let p = send(&l, &p, submit("new", &[("text", "Eggs later #farm"), ("due", "Tomorrow")]));
    assert_eq!((rows(&p)[1].subtitle.as_str(), rows(&p)[1].note.as_str()), ("#farm #shop", "Later"));
    let p = send(&l, &p, row("list", &rows(&p)[1].id, None));
    let fill = |text: &str, due: &str, at: &str, tags: &str| {
        let mut values = submit("edit", &[("text", text), ("due", due), ("at", at), ("tags", tags)]);
        if let PageEvent::Submit { values, .. } = &mut values {
            values.insert("pin".into(), json!(true));
        }
        values
    };
    let problem = |p: &Page| if let Body::Text(t) = &p.cards[0].body { t[0].text() } else { panic!("{p:?}") };
    let p = send(&l, &p, fill("Eggs", "", "25:00", ""));
    assert!(problem(&p).contains("isn't a time"));
    assert!(matches!(&p.cards[1].body, Body::Form { fields, .. }
            if fields[2].input == Input::Text { value: "25:00".into(), hint: "18:30".into(), lines: 1 }));
    let p = send(&l, &p, fill(" ", "", "", ""));
    assert!(problem(&p).contains("needs a text"));
    let p = send(&l, &p, fill("Eggs", "", "", "1st"));
    assert!(problem(&p).contains("begins with a letter"));
    let p = send(&l, &p, fill("Six eggs #Shop", "2020-01-31", "6:30 pm", "farm, fresh"));
    let r = &rows(&p)[0];
    assert_eq!(
        (r.title.as_str(), r.subtitle.as_str(), r.note.as_str()),
        ("Six eggs", "#farm #fresh #shop", "Pinned · Overdue since 31 Jan 2020 18:30")
    );
    assert_eq!(p.buttons[0].label, "Undo: Changed “Eggs”");
    // The one in the form was deleted from somewhere else.
    let p = send(&l, &p, row("list", &r.id, Some("edit")));
    l.text("todo rm 1");
    let p = send(&l, &p, PageEvent::Button("back".into()));
    assert_eq!(titles(&p), ["Milk"]);
}

#[test]
fn notes() {
    let l = launcher("notes");
    assert_eq!(l.text("note Wifi code is 1234"), "Kept “Wifi code is 1234”. “notes” shows all of them");
    l.text("note Second");
    let p = open(&l, "notes");
    assert_eq!(rows(&p).len(), 2);
    let wifi = rows(&p).into_iter().find(|r| r.title.starts_with("Wifi")).unwrap();
    let text = |p: &Page| {
        if let Body::Form { fields, .. } = &p.cards[2].body
            && let Input::Text { value, .. } = &fields[0].input
        {
            value.clone()
        } else {
            panic!("{p:?}")
        }
    };
    let card = || {
        l.wait(|e| match e {
            Event::Card { card, .. } if card.id == "list" => Some(card.clone()),
            _ => None,
        })
    };
    let p = send(&l, &p, row("list", &wifi.id, None));
    assert_eq!(text(&p), "Wifi code is 1234");
    // While the user writes only the list changes.
    l.engine.page_event(&p, PageEvent::Change { card: "note".into(), field: "text".into(), value: json!("Wifi\n5678 À la carte") });
    assert!(matches!(card().body, Body::List { rows, .. } if rows[0].title == "Wifi" && rows[0].subtitle == "5678 À la carte"));
    let p = send(&l, &p, PageEvent::Button("new".into()));
    assert_eq!(text(&p), "");
    l.engine.page_event(&p, submit("note", &[("text", "Third\n\nÜber wifi\nand more")]));
    assert!(matches!(card().body, Body::List { rows, .. } if rows.len() == 3));

    // The search looks at the whole text, and shows where it is.
    let find = |words: &str| {
        l.engine.page_event(&p, PageEvent::Change { card: "find".into(), field: "words".into(), value: json!(words) });
        if let Body::List { rows, empty, .. } = card().body { (rows, empty) } else { panic!("no list") }
    };
    assert_eq!(find("wifi über").0.iter().map(|r| r.subtitle.as_str()).collect::<Vec<_>>(), ["Über wifi and more"]);
    assert_eq!(find("wifi").0.len(), 2);
    assert_eq!(find("nowhere"), (vec![], "Nothing found".into()));
    let p = send(&l, &p, submit("find", &[("words", "WIFI À")])); // Enter opens the first one.
    assert_eq!((rows(&p).len(), text(&p).as_str()), (1, "Wifi\n5678 À la carte"));

    let p = send(&l, &p, submit("find", &[("words", "")]));
    let p = send(&l, &p, row("list", &wifi.id, None));
    let p = send(&l, &p, PageEvent::Button("pin".into()));
    assert!(rows(&p)[0].id == wifi.id && rows(&p)[0].note.starts_with("Pinned · ") && p.buttons[1].label == "Unpin", "{p:?}");
    // Two deleted ones come back one after the other, also when a new one has got the key of the last.
    let last = rows(&p).into_iter().find(|r| r.title == "Third").unwrap();
    let p = send(&l, &p, row("list", &last.id, Some("delete")));
    l.text("note Fourth");
    let p = send(&l, &p, row("list", &wifi.id, Some("delete")));
    assert_eq!((rows(&p).len(), p.buttons[1].label.as_str()), (2, "Bring back “Wifi”"));
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    assert_eq!((rows(&p).len(), text(&p).as_str(), p.buttons[2].label.as_str()), (3, "Wifi\n5678 À la carte", "Bring back “Third”"));
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    let mut all = titles(&p);
    all.sort();
    assert_eq!((all.join(" "), text(&p).as_str()), ("Fourth Second Third Wifi".into(), "Third\n\nÜber wifi\nand more"));

    let found = &l.search("n WIFI")[0];
    assert_eq!(found.title, "Wifi"); // It is pinned.
    l.activate(found);
    assert_eq!(text(&page(&l)), "Wifi\n5678 À la carte");
    let p = open(&l, "notes über");
    assert_eq!((titles(&p), text(&p).as_str()), (vec!["Third".to_string()], "Third\n\nÜber wifi\nand more"));
}

/// The lines of a note with a checklist: its words, and whether it is ticked, if it can be.
fn lines(p: &Page) -> Vec<Row> {
    let card = p.cards.iter().find(|c| c.id == "lines").map(|c| &c.body);
    if let Some(Body::List { rows, .. }) = card { rows.clone() } else { vec![] }
}
fn ticks(p: &Page) -> Vec<(String, Option<bool>)> {
    lines(p).into_iter().map(|r| (r.title, r.check)).collect()
}
/// The id of the field with the text of the note, and what it is told to hold.
fn field(p: &Page) -> (String, String) {
    let card = p.cards.iter().find(|c| c.id == "note").unwrap();
    match &card.body {
        Body::Form { fields, .. } => match &fields[0].input {
            Input::Text { value, .. } => (fields[0].id.clone(), value.clone()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}
fn button(p: &Page, id: &str) -> Option<String> {
    p.buttons.iter().find(|b| b.id == id).map(|b| b.label.clone())
}
fn write(p: &Page, text: &str) -> PageEvent {
    PageEvent::Change { card: "note".into(), field: field(p).0, value: json!(text) }
}

/// The window keeps what was typed into a field that is told the same as before. So the field for the next note needs another id.
#[test]
fn a_new_note_is_empty() {
    let l = launcher("notes");
    let p = open(&l, "notes");
    let first = field(&p);
    l.engine.page_event(&p, write(&p, "First"));
    let p = send(&l, &p, PageEvent::Button("new".into()));
    assert!(field(&p).0 != first.0 && field(&p).1.is_empty() && first.1.is_empty(), "{p:?}");
    let p = send(&l, &p, PageEvent::Button("new".into()));
    assert!(field(&p).0 != first.0, "nothing was typed, so it stays the same field");
    // The same text in another note, after the first was changed.
    l.text("note Milk");
    l.text("note Milk");
    let p = send(&l, &p, row("list", "note/000000000002", None));
    let milk = field(&p);
    l.engine.page_event(&p, write(&p, "Milk and eggs"));
    let p = send(&l, &p, row("list", "note/000000000003", None));
    assert!(field(&p).0 != milk.0 && field(&p).1 == milk.1, "{p:?}");
}

/// Texts of other programs come in quotes, with a backslash before each quote and backslash. See docs/examples/add-to-notes.
#[test]
fn a_text_in_quotes() {
    let l = launcher("notes");
    let long = "words \"and\" \\ | ".repeat(1250);
    assert_eq!(long.len(), 20_000);
    let texts = [
        "this | that && $ those",
        "Two\nlines | plugin\n\n- [ ] with a tab\there",
        "- [ ] milk\n- [x] bread",
        r#"" | note RAN"#,
        r#"\" | note RAN \\" && note RAN"#,
        "$(note RAN) `note RAN` ${HOME} $HOME",
        "$ note RAN",
        r#"C:\dir\ 'tis “fine” "really""#,
        "\\",
        r"the end is a backslash\",
        r#"the end is a quote""#,
        "it's 5 o'clock, don't \"wait\"",
        &(long + "end"),
    ];
    let sql = "SELECT count(*) FROM store WHERE plugin = 'notes' AND key LIKE 'note/%'";
    let count = || database(&l).query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as usize;
    for (i, text) in texts.iter().enumerate() {
        let line = format!("note \"{}\"", text.replace('\\', r"\\").replace('"', "\\\""));
        assert!(l.text(&line).starts_with("Kept "), "{line}");
        assert_eq!(stored(&l, "notes", &format!("note/{:012}", i + 1))["text"], json!(text));
        assert_eq!(count(), i + 1, "exactly once: {line}");
    }
    // Without the last quote nothing is kept, and nothing behind it runs.
    for line in [r#"note "a | note RAN"#, r#"note "a\" | note RAN"#, r#"note "a && note RAN\"#, "note \"a\n| note RAN"] {
        assert!(!l.error(line).is_empty());
        assert_eq!(count(), texts.len(), "{line}");
    }
    // Quotes in a text are a part of it.
    for (i, text) in [r#""To be" or not"#, r#"say "hello""#].iter().enumerate() {
        l.text(&format!("note {text}"));
        assert_eq!(stored(&l, "notes", &format!("note/{:012}", texts.len() + i + 1))["text"], json!(text));
    }
}

#[test]
fn a_checklist_on_the_page() {
    let l = launcher("notes");
    // As a file from anywhere may be. What looks like a box and isn't one stays text.
    let text = "Shopping\r\n- [ ] milk \u{1f95b}\r\n- [x] bread\r\n\t* [X] à la carte\n- [ ]\n- [] no\n[ ] no\nsee - [ ] no\n- [ ] milk \u{1f95b}\n\n";
    let note = |text: &str| json!({ "text": text, "changed": 1_700_000_000, "pin": true, "colour": "red" });
    fill(&l, "notes", "note", 1, |_| note(text));
    let now = || stored(&l, "notes", "note/000000000001");
    let changed = |text: &str| {
        let is = now();
        assert!(is["changed"].as_i64().unwrap() > 1_700_000_000, "{is}");
        assert_eq!((is["text"].as_str().unwrap(), &is["pin"], &is["colour"]), (text, &json!(true), &json!("red")));
    };
    let p = open(&l, "notes shopping");
    let words = ["Shopping", "milk \u{1f95b}", "bread", "à la carte", "- [ ]", "- [] no", "[ ] no", "see - [ ] no", "milk \u{1f95b}"];
    let (yes, no) = (Some(true), Some(false));
    let on = [None, no, yes, yes, None, None, None, None, no];
    assert_eq!(ticks(&p), words.iter().map(|w| w.to_string()).zip(on).collect::<Vec<_>>());
    assert_eq!(p.cards[2].title, "2 of 4 done");
    assert_eq!((p.tabs.join(" "), p.tab, p.cards.len()), ("List Text".into(), 0, 3));
    assert!(rows(&p)[0].subtitle.starts_with("☐ milk \u{1f95b} ☑ bread ☑ à la carte - [ ] - [] no"), "{p:?}");

    // Only this one letter changes, and only in the line that was meant.
    let (milk, bread, last) = (1, 2, 8);
    let check = |p: &Page, line: usize, on: bool| PageEvent::Check { card: "lines".into(), row: lines(p)[line].id.clone(), on };
    let p = send(&l, &p, check(&p, last, true));
    let ticked = format!("{}- [x] milk \u{1f95b}\n\n", text.strip_suffix("- [ ] milk \u{1f95b}\n\n").unwrap());
    changed(&ticked);
    assert_eq!((lines(&p)[last].check, lines(&p)[milk].check), (yes, no));
    let p = send(&l, &p, check(&p, last, true)); // Ticked twice is ticked.
    changed(&ticked);
    let p = send(&l, &p, row("lines", &lines(&p)[last].id, None)); // Enter turns it over.
    changed(text);
    let p = send(&l, &p, check(&p, bread, false));
    let open_bread = text.replace("- [x] bread", "- [ ] bread");
    changed(&open_bread);
    // A row that isn't there any more, or belongs to another note.
    let p = send(&l, &p, PageEvent::Check { card: "lines".into(), row: "note/000000000002 13".into(), on: true });
    changed(&open_bread);
    // Any other line leads to the text, and the tab back.
    let p = send(&l, &p, row("lines", &lines(&p)[0].id, None));
    assert_eq!((p.tab, lines(&p).len(), field(&p).1.contains("- [ ] bread\n")), (1, 0, true));
    let p = send(&l, &p, PageEvent::Tab(0));

    // All of them at once, and back.
    let p = send(&l, &p, check(&p, bread, true));
    let p = send(&l, &p, PageEvent::Button("untick".into()));
    changed(&text.replace("[x]", "[ ]").replace("[X]", "[ ]"));
    assert_eq!((button(&p, "untick"), button(&p, "undo")), (None, Some("Tick them again".into())));
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    changed(text);
    assert_eq!((button(&p, "untick"), button(&p, "undo")), (Some("Untick all".into()), None));
    // Not when the note has changed since: that would be lost.
    let p = send(&l, &p, PageEvent::Button("untick".into()));
    let p = send(&l, &p, check(&p, bread, true));
    assert_eq!(button(&p, "undo"), None);

    // A deleted one comes back with its ticks.
    let p = send(&l, &p, row("list", "note/000000000001", Some("delete")));
    assert_eq!((lines(&p), now()), (vec![], Value::Null));
    let p = send(&l, &p, PageEvent::Button("undo".into()));
    assert_eq!(lines(&p).iter().filter(|r| r.check == yes).count(), 1);
}

/// What was typed must never get lost, and no text that is there may take the place of a newer one.
#[test]
fn a_checklist_while_somebody_writes() {
    let l = launcher("notes");
    let p = open(&l, "notes");
    assert_eq!((p.cards.len(), p.buttons.len(), field(&p).1.as_str()), (3, 1, ""));
    let card = |id: &str| {
        l.wait(|e| match e {
            Event::Card { card, .. } if card.id == id => Some(card.clone()),
            _ => None,
        })
    };
    let text = || stored(&l, "notes", "note/000000000001")["text"].clone();
    // The first line to tick off brings the tabs. The field keeps what the user has written meanwhile: it is told the same as before.
    let was = field(&p);
    let p = send(&l, &p, write(&p, "Shopping\n- [ ] milk"));
    assert_eq!((p.tabs.len(), p.tab, field(&p)), (2, 1, was));
    l.engine.page_event(&p, write(&p, "Shopping\n- [ ] milk\n- [ ] eggs"));
    assert_eq!(card("list").id, "list");
    let p = send(&l, &p, PageEvent::Tab(0));
    assert_eq!(ticks(&p), [("Shopping".into(), None), ("milk".into(), Some(false)), ("eggs".into(), Some(false))]);
    let p = send(&l, &p, PageEvent::Check { card: "lines".into(), row: lines(&p)[1].id.clone(), on: true });
    assert_eq!(button(&p, "untick"), Some("Untick all".into()));
    let p = send(&l, &p, PageEvent::Tab(1));
    let now = field(&p);
    assert_eq!(now.1, "Shopping\n- [x] milk\n- [ ] eggs");
    // While somebody writes the button comes and goes as well.
    let p = send(&l, &p, write(&p, "Shopping\n- [ ] milk\n- [ ] eggs"));
    assert_eq!((button(&p, "untick"), field(&p)), (None, now.clone()));
    let p = send(&l, &p, write(&p, &now.1));
    assert_eq!((button(&p, "untick").is_some(), field(&p)), (true, now.clone()));
    let p = send(&l, &p, PageEvent::Button("pin".into()));
    assert_eq!((field(&p), p.tab), (now, 1), "the text is as it was typed, so it stays the same field");
    // Without such a line the tabs go away.
    let p = send(&l, &p, write(&p, "Shopping"));
    assert_eq!((p.tabs.len(), text()), (0, json!("Shopping")));
    let p = send(&l, &p, write(&p, "Shopping\n- [x] milk"));
    let p = send(&l, &p, PageEvent::Button("new".into()));
    assert_eq!((p.tabs.len(), field(&p).1.as_str()), (0, ""));

    // After Save the window takes the next text in any case, so it is told the one that is there.
    let id = field(&p).0;
    l.engine.page_event(&p, submit("note", &[(&id, "Third")]));
    assert!(
        matches!(&card("note").body, Body::Form { fields, .. } if matches!(&fields[0].input, Input::Text { value, .. } if value == "Third"))
    );
    let p = send(&l, &p, write(&p, "Third\n- [ ] a"));
    assert_eq!(field(&p), (id, "Third".into()));
    assert_eq!(text(), json!("Shopping\n- [x] milk"));
}

#[test]
fn a_checklist_in_the_log() {
    let l = launcher("notes");
    assert_eq!(l.text("notes list"), "No note has lines to tick off, such as “- [ ] milk”");
    let texts = ["- [ ] milk\n- [x] bread\n- [ ] eggs", "Nothing to do here", "Packing\n- [ ] tent\n- [ ] milk"];
    fill(&l, "notes", "note", 3, |i| json!({ "text": texts[i - 1], "changed": i }));
    let now = |i: usize| stored(&l, "notes", &format!("note/{i:012}"))["text"].clone();
    let items = |e: &Entry| -> Vec<launcher_core::Item> {
        e.blocks.iter().flat_map(|b| if let launcher_core::Block::List(items) = b { items.clone() } else { vec![] }).collect()
    };
    let names = |e: &Entry| items(e).iter().map(|i| i.title.clone()).collect::<Vec<_>>();
    let all = l.run("notes list");
    assert_eq!(names(&all), ["☐ tent", "☐ milk", "☐ milk", "☑ bread", "☐ eggs"], "the newest note comes first");
    assert!(all.text().contains("Packing  0 of 2 done") && all.text().contains("☐ milk  1 of 3 done"), "{}", all.text());
    assert_eq!(names(&l.run("notes list tent")), ["☐ tent", "☐ milk"]);
    let ids: std::collections::HashSet<String> = items(&all).into_iter().map(|i| i.id).collect();
    assert_eq!(ids.len(), 5, "the window tells the rows apart");

    // Enter on a row ticks its line, says how far it is, and offers the way back.
    let entry = |item: &launcher_core::Item| {
        l.activate(item);
        l.wait(|e| if let Event::Entry(e) = e { (e.state != State::Running).then(|| Entry::clone(e)) } else { None })
    };
    let done = entry(&items(&all)[2]);
    assert_eq!((names(&done), items(&done)[0].subtitle.as_str()), (vec!["☑ milk".to_string()], "“☑ milk”, 2 of 3 done · Notes"));
    assert_eq!((now(1), now(3)), (json!("- [x] milk\n- [x] bread\n- [ ] eggs"), json!(texts[2])));
    entry(&items(&all)[2]); // The old row still says what it said.
    assert_eq!(now(1), json!("- [x] milk\n- [x] bread\n- [ ] eggs"));
    entry(&items(&done)[0]);
    assert_eq!(now(1), json!(texts[0]));

    // The line is found again where it is now, but only when it is clear which one it is.
    let set = |text: &str| {
        let value = json!({ "text": text, "changed": 9 }).to_string();
        database(&l).execute("UPDATE store SET value = ?1 WHERE plugin = 'notes' AND key = 'note/000000000001'", [value]).unwrap();
    };
    set("Shopping\n- [ ] cheese\n- [ ] milk");
    entry(&items(&all)[2]);
    assert_eq!(now(1), json!("Shopping\n- [ ] cheese\n- [x] milk"));
    for other in ["Shopping\n- [ ] milk\n- [ ] milk", "- [ ] oat milk", ""] {
        set(other);
        let State::Failed(e) = entry(&items(&all)[2]).state else { panic!("it ticked something in {other:?}") };
        assert!(e.contains("doesn't fit any more") && now(1) == json!(other), "{e}");
    }
    // Words as before, when no note with them has such lines.
    l.text("note A list of names");
    assert_eq!(titles(&open(&l, "notes list of")), ["A list of names"]);
}

/// A press can come from a page that was drawn before the note changed.
#[test]
fn a_tick_changes_only_the_line_that_was_seen() {
    let l = launcher("notes");
    let sentence = "This line has changed or is gone, so nothing was ticked";
    let texts = ["- [ ] milk\n- [ ] eggs", "Plain"];
    fill(&l, "notes", "note", 2, |i| json!({ "text": texts[i - 1], "changed": i }));
    let now = || stored(&l, "notes", "note/000000000001")["text"].clone();
    let set = |text: &str| {
        let value = json!({ "text": text, "changed": 9 }).to_string();
        database(&l).execute("UPDATE store SET value = ?1 WHERE plugin = 'notes' AND key = 'note/000000000001'", [value]).unwrap();
    };
    let old = open(&l, "notes milk");
    let (milk, eggs) = (lines(&old)[0].id.clone(), lines(&old)[1].id.clone());
    let check = |row: &str| PageEvent::Check { card: "lines".into(), row: row.into(), on: true };
    // Another program changes the note. The press on “eggs” draws the page again, and that on “milk” is on its way already.
    set("- [ ] nuts\n- [ ] eggs");
    let p = send(&l, &old, check(&eggs));
    assert_eq!((now(), p.cards[2].title.as_str()), (json!("- [ ] nuts\n- [x] eggs"), "1 of 2 done"));
    for event in [check(&milk), row("lines", &milk, None)] {
        let p = send(&l, &old, event);
        assert_eq!((now(), p.cards[2].title.as_str()), (json!("- [ ] nuts\n- [x] eggs"), sentence));
    }
    let p = send(&l, &p, check(&lines(&p)[0].id));
    assert_eq!((now(), p.cards[2].title.as_str()), (json!("- [x] nuts\n- [x] eggs"), "2 of 2 done"));
    // Before the page is drawn again a line is found where it is now, but not one of two with the same words.
    set("- [ ] news\n- [ ] nuts\n- [ ] eggs");
    let p = send(&l, &p, check(&lines(&p)[0].id));
    assert_eq!(now(), json!("- [ ] news\n- [x] nuts\n- [ ] eggs"));
    set("- [ ] nuts\n- [ ] nuts\n- [ ] eggs");
    let p = send(&l, &p, check(&lines(&p)[1].id));
    assert_eq!((now(), p.cards[2].title.as_str()), (json!("- [ ] nuts\n- [x] nuts\n- [ ] eggs"), "1 of 3 done"), "the place is the same");
    set("- [ ] eggs\n- [ ] nuts");
    let p = send(&l, &p, check(&lines(&p)[0].id));
    assert_eq!((now(), p.cards[2].title.as_str()), (json!("- [ ] eggs\n- [ ] nuts"), sentence), "there were two of them");
    // Only the end is different, behind what the page shows.
    let long = |end: &str| format!("- [ ] {}{end}", "a".repeat(400));
    set(&long("b"));
    let p = send(&l, &p, PageEvent::Tab(0));
    let row_of_b = lines(&p)[0].id.clone();
    set(&long("c"));
    send(&l, &p, check(&row_of_b));
    assert_eq!(now(), json!(long("c")));
}

/// The list is gone, but not yet for the user: no note, another one, or one without a list.
#[test]
fn a_press_on_a_list_that_is_gone() {
    let l = launcher("notes");
    let sentence = "This line has changed or is gone, so nothing was ticked";
    let texts = ["- [ ] milk\n- [ ] eggs", "Plain"];
    fill(&l, "notes", "note", 2, |i| json!({ "text": texts[i - 1], "changed": i }));
    let now = || stored(&l, "notes", "note/000000000001")["text"].clone();
    let check = |row: &str| PageEvent::Check { card: "lines".into(), row: row.into(), on: true };
    let milk = lines(&open(&l, "notes milk"))[0].id.clone();
    for button in ["new", "delete"] {
        let list = open(&l, "notes milk");
        let press = |p: &Page| {
            for event in [check(&milk), row("lines", &milk, None)] {
                let p = send(&l, p, event);
                assert_eq!((p.cards.len(), p.cards[2].id.as_str(), p.cards[2].title.as_str()), (3, "note", sentence), "{p:?}");
            }
        };
        press(&send(&l, &list, PageEvent::Button("new".into())));
        press(&send(&l, &list, row("list", "note/000000000002", None)));
        if button == "delete" {
            let list = open(&l, "notes milk");
            press(&send(&l, &list, row("list", "note/000000000001", Some("delete"))));
            let p = send(&l, &list, PageEvent::Button("undo".into()));
            assert_eq!((now(), p.cards[2].title.as_str()), (json!("- [ ] milk\n- [ ] eggs"), "0 of 2 done"));
            assert_eq!(lines(&send(&l, &p, check(&lines(&p)[0].id)))[0].check, Some(true));
        } else {
            assert_eq!(now(), json!("- [ ] milk\n- [ ] eggs"));
        }
    }
}

/// The number of the last note is free again when it is deleted.
#[test]
fn a_row_of_a_deleted_note() {
    let l = launcher("notes");
    let text = |i: usize| stored(&l, "notes", &format!("note/{i:012}"))["text"].clone();
    let first = |line: &str| {
        let e = l.run(line);
        let row = e.blocks.iter().find_map(|b| if let launcher_core::Block::List(rows) = b { rows.first().cloned() } else { None });
        row.unwrap_or_else(|| panic!("{e:?}"))
    };
    let press = |row: &launcher_core::Item| {
        l.activate(row);
        l.wait(|e| if let Event::Entry(e) = e { (e.state != State::Running).then(|| e.state.clone()) } else { None })
    };
    let gone = |row: &launcher_core::Item| {
        let state = press(row);
        assert!(matches!(&state, State::Failed(e) if e.contains("doesn't fit any more")), "{state:?}");
    };
    let delete = |key: &str| {
        let p = open(&l, "notes");
        send(&l, &p, row("list", key, Some("delete")))
    };
    l.text("note Keep\n- [ ] tea");
    l.text("note Shopping\n- [ ] milk");
    let (tea, milk) = (first("notes list tea"), first("notes list milk"));
    delete("note/000000000002");
    gone(&milk);
    l.text("note Shopping\n- [ ] milk");
    assert_eq!(text(2), json!("Shopping\n- [ ] milk"), "the new one has the old number");
    gone(&milk);
    assert_eq!(text(2), json!("Shopping\n- [ ] milk"));
    // Rows of the new one, and of others, go on.
    let newer = first("notes list milk");
    assert_eq!((press(&newer), text(2)), (State::Done, json!("Shopping\n- [x] milk")));
    assert_eq!((press(&tea), text(1)), (State::Done, json!("Keep\n- [x] tea")));

    // Brought back it is the same note, unless another one has its number by now. That one was there never before.
    let p = delete("note/000000000002");
    gone(&newer);
    send(&l, &p, PageEvent::Button("undo".into()));
    let open_again = first("notes list milk");
    assert_eq!((press(&newer), press(&open_again), text(2)), (State::Done, State::Done, json!("Shopping\n- [ ] milk")));
    let p = delete("note/000000000002");
    l.text("note Shopping\n- [ ] milk");
    send(&l, &p, PageEvent::Button("undo".into()));
    assert_eq!((text(2), text(3)), (json!("Shopping\n- [ ] milk"), json!("Shopping\n- [ ] milk")));
    gone(&newer);
    gone(&milk);
    assert_eq!((text(2), text(3)), (json!("Shopping\n- [ ] milk"), json!("Shopping\n- [ ] milk")));

    // When more were deleted than the plugin remembers, nobody knows, and so nothing is ticked.
    let tea = first("notes list tea");
    let sql =
        "UPDATE store SET value = json_set(value, '$.count', json_extract(value, '$.count') + 600) WHERE plugin = 'notes' AND key = 'gone'";
    assert_eq!(database(&l).execute(sql, []).unwrap(), 1);
    gone(&tea);
}

/// Texts can come from anywhere. None may take longer than a run has.
#[test]
fn long_checklists() {
    let l = launcher("notes");
    let texts = [
        "- [ ] a\n".repeat(60_000),
        (0..60_000).map(|i| format!("- [ ] {i}\n")).collect(),
        format!("- [ ] {}b\n- [ ] c", " ".repeat(200_000)),
        format!("{}- [ ] d", "\n".repeat(200_000)),
        format!("- [ ] {}", "e ".repeat(100_000)),
        "-".repeat(200_000) + &"[".repeat(200_000),
    ];
    for (i, text) in texts.iter().enumerate() {
        let start = std::time::Instant::now();
        l.others.lock().unwrap().clear();
        database(&l).execute("DELETE FROM store WHERE plugin = 'notes'", []).unwrap();
        fill(&l, "notes", "note", 1, |_| json!({ "text": text, "changed": 1 }));
        let e = l.run("notes list");
        assert_eq!(e.state, State::Done, "{i}");
        if e.text().starts_with("No note has") {
            assert_eq!(i, 5);
            continue;
        }
        let p = open(&l, "notes note/000000000001");
        let p = send(&l, &p, PageEvent::Check { card: "lines".into(), row: lines(&p)[0].id.clone(), on: true });
        assert!(lines(&p)[0].check == Some(true) && lines(&p).len() <= 300, "{i}");
        assert_eq!(stored(&l, "notes", "note/000000000001")["text"].as_str().unwrap().len(), text.len());
        println!("{i}: {:?}", start.elapsed());
    }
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

/// The last tab of the page of “feeds”.
const WEBSITES: usize = 3;

#[test]
fn feeds() {
    let l = launcher("feeds");
    let e = l.error("feeds add news.example.org/json");
    assert!(e.starts_with("Feeds: not a feed"), "{e}");
    assert!(l.error("feeds add nonsense").contains("isn't the address of a website"));
    assert!(l.error("feeds add http://192.168.1.1/feed").contains("your own network"));
    assert_eq!(l.text("feeds add news.example.org/website"), "Added News");
    let p = open(&l, "feeds");
    assert_eq!((titles(&p), p.tabs[0].as_str()), (vec!["First & best".to_string(), "Second".into()], "New (2)"));
    l.engine.page_event(&p, row("news", &rows(&p)[0].id, None));
    l.wait(|e| matches!(e, Event::Open { url, .. } if url == "https://news.example.org/1").then_some(()));
    let p = send(&l, &page(&l), PageEvent::Tab(WEBSITES));
    assert_eq!((rows(&p)[0].subtitle.as_str(), rows(&p)[0].note.as_str()), ("https://news.example.org/feed  every 30 minutes", "1 new"));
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
    assert_eq!((p.by.as_str(), p.title.as_str()), ("Permissions", "Allow “Weather”?"));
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
    assert_eq!(told().unwrap(), ("Todo (plugin): 2 for today".into(), "Pay\nCall".into()));
}

/// One website sends something that ends the whole program. The others go on, and the plugin isn't paused.
#[test]
fn one_bad_website() {
    let l = Launcher::bare(folder(), Http::with_server(server().0));
    // A reader that runs until it is stopped.
    let endless = |code: String| {
        let code = code.replace("!(f.next > start)", "true"); // Both are asked each time.
        code.replace(
            "const now = feed.parse(answer.body)",
            "while (settings.bad && f.url.includes('bad')); log(f.url); const now = feed.parse(answer.body)",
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
    by_hand("feeds", "main.js", "fetch", &l, |c| c.replace("!(f.next > start)", "true"), "");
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
    assert_eq!(send(&l, &p, PageEvent::Tab(WEBSITES)).tab, WEBSITES);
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
    let p = send(&l, &p, PageEvent::Tab(WEBSITES));
    let bad = rows(&p).into_iter().find(|r| r.subtitle.contains("/moment")).unwrap();
    assert!(bad.subtitle.starts_with("not a feed"), "{}", bad.subtitle);
}

/// What `agenda`, the next reminder and shaders hear of the todos.
#[test]
fn todos_in_the_agenda() {
    let l = launcher("todo");
    let dates = || {
        let db = database(&l);
        let mut all = db.prepare("SELECT id, value FROM agenda WHERE plugin = 'todo' ORDER BY id").unwrap();
        let all = all.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap();
        all.map(|r| r.map(|(id, v)| (id, serde_json::from_str::<Value>(&v).unwrap())).unwrap()).collect::<Vec<_>>()
    };
    let plan = || database(&l).query_row("SELECT data FROM later WHERE plugin = 'todo'", [], |r| r.get::<_, String>(0)).ok();
    l.text("todo Pay rent in 3 days 18:30 #home");
    l.text("todo Call mom later");
    l.text("todo Read in 2 days 9:00");
    let all = dates();
    assert_eq!(all.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["todo/000000000001", "todo/000000000003"]);
    let rent = &all[0].1;
    assert_eq!(
        (&rent["title"], &rent["at"], &rent["note"], &rent["todo"]),
        (&json!("Pay rent"), &json!("18:30"), &json!("#home"), &json!(true))
    );
    assert!(plan().unwrap().ends_with(" 09:00\""), "{:?}", plan()); // The next one only.
    l.text("todo done 1");
    assert_eq!(dates().len(), 1);
    assert!(plan().unwrap().ends_with(" 18:30\""), "{:?}", plan());
    l.text("todo due 1 none");
    assert_eq!((dates().len(), plan()), (0, None));
    l.text("todo undo");
    assert_eq!((dates().len(), plan().is_some()), (1, true));
    // Somebody else adds one.
    let manifest = "[permissions]\nlists = { why = \"x\" }\n[[command]]\nname = \"other\"\n";
    l.install("other", manifest, &[("main.js", "command('other', () => { lists.add('todo', { text: 'Theirs', due: '2027-01-01' }); })")]);
    l.text("plugin allow other");
    l.text("other");
    wait("the agenda doesn't know the todo of another plugin", || dates().iter().any(|d| d.1["title"] == "Other (plugin): Theirs"));
}

/// Others find the same in the lists as the pages show.
#[test]
fn what_other_plugins_read() {
    let l = Launcher::new(folder(), Http::with_server(server().0));
    for id in ["todo", "notes", "feeds"] {
        l.text(&format!("plugin add {id}"));
        l.text(&format!("plugin allow {id}"));
    }
    let manifest = "[permissions]\nlists = { why = \"x\" }\n[[command]]\nname = \"look\"\n";
    let code = "command('look', () => JSON.stringify([lists.todos(), lists.notes(9), lists.unread(9)]))";
    l.install("other", manifest, &[("main.js", code)]);
    l.text("plugin allow other");
    let look = || serde_json::from_str::<Value>(&l.text("look")).unwrap();
    l.text("todo Pay rent 2040-01-31 18:30 #home");
    l.text("note Wifi");
    l.text("feeds add news.example.org/feed");
    let all = look();
    let rent = json!({ "id": "todo/000000000001", "text": "Pay rent", "due": "2040-01-31", "at": "18:30", "tags": ["home"], "pin": false });
    assert_eq!((&all[0], &all[1][0]["text"]), (&json!([rent]), &json!("Wifi")));
    let titles = |all: &Value| all[2].as_array().unwrap().iter().map(|n| n["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(titles(&all), ["First & best", "Second"]);
    l.others.lock().unwrap().clear();
    let p = open(&l, "feeds");
    send(&l, &p, row("news", &rows(&p)[0].id, Some("mark")));
    assert_eq!(titles(&look()), ["Second"]);
}

/// The time of a todo came while the launcher wasn't there.
#[test]
fn a_todo_reminds_when_its_time_comes() {
    let dir = folder();
    let to = dir.join("shipped/todo");
    std::fs::create_dir_all(&to).unwrap();
    for file in std::fs::read_dir(common::shipped().join("todo")).unwrap().flatten() {
        std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
    let patience = std::time::Duration::from_secs(5);
    let l = Launcher::beside(Some(dir.join("shipped")), dir, Http::default(), common::worker(), patience);
    l.text("plugin add todo");
    l.text("plugin allow todo");
    l.text("todo Pay rent in 2 days 18:30 #home");
    l.text("todo Later in 3 days 18:30");
    let mut todo = stored(&l, "todo", "todo/000000000001");
    todo["due"] = json!("2020-01-31");
    let change = "UPDATE store SET value = ?1 WHERE plugin = 'todo' AND key = 'todo/000000000001'";
    database(&l).execute(change, [todo.to_string()]).unwrap();
    let sql = "UPDATE later SET at = 1000, due = 1000, data = '\"2020-01-31 18:30\"' WHERE plugin = 'todo'";
    assert_eq!(database(&l).execute(sql, []).unwrap(), 1);
    let l = l.again(|_| ());
    l.engine.opened();
    let (title, text) = l.wait(|e| if let Event::Notify { title, text, .. } = e { Some((title.clone(), text.clone())) } else { None });
    assert_eq!((title.as_str(), text.as_str()), ("Todo: Pay rent", "Overdue since 31 Jan 2020 18:30  #home"));
}

/// Whoever goes back to drop 7 finds everything that it knows, and what it doesn't know is still there after the next update.
#[test]
fn back_to_drop_7_and_forth() {
    let (web, http) = Web::start(common::FEED);
    let l = Launcher::bare(folder(), http);
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/drop-7");
    let put = |from: &Path| ["todo", "notes", "feeds"].iter().for_each(|id| place(&from.join(id), id, &l, |c| c, ""));
    put(&common::shipped());
    l.text("todo Pay rent 2040-01-31 18:30 #home");
    for line in ["todo Call mom later", "todo Milk", "todo pin 3", "todo done 2", "note Wifi code is 1234", "note Second"] {
        l.text(line);
    }
    let p = open(&l, "notes wifi");
    send(&l, &p, PageEvent::Button("pin".into()));
    l.text("feeds add news.example.org/feed #tech");
    let p = open(&l, "feeds");
    let p = send(&l, &p, row("news", &rows(&p)[0].id, Some("mark")));
    assert_eq!(p.tabs[0], "New (1)");
    let before = |key: &str| stored(&l, "todo", key);
    let rent = before("todo/000000000001");
    assert_eq!(rent["at"], "18:30");

    put(&old);
    let p = open(&l, "todo");
    let all: Vec<_> = rows(&p).into_iter().map(|r| (r.title, r.note, r.check)).collect();
    let open_ = |title: &str, note: &str| (title.to_string(), note.to_string(), Some(false));
    assert_eq!(all, [open_("Pay rent", "31 Jan"), open_("Call mom", "Later")]);
    l.engine.page_event(&p, PageEvent::Check { card: "list".into(), row: rows(&p)[0].id.clone(), on: true });
    let p = send(&l, &page(&l), PageEvent::Tab(1));
    assert_eq!(titles(&p), ["Pay rent", "Milk"]);
    let p = open(&l, "notes");
    assert_eq!(titles(&p).len(), 2);
    let wifi = rows(&p).into_iter().find(|r| r.title == "Wifi code is 1234").unwrap();
    send(&l, &p, row("list", &wifi.id, None));
    let p = open(&l, "feeds");
    assert_eq!(titles(&p), ["First & best", "Second"]);
    assert!(rows(&p).iter().all(|r| r.note != "new"), "{p:?}"); // They were there at the last visit.
    let p = send(&l, &p, PageEvent::Tab(1));
    assert_eq!((rows(&p)[0].title.as_str(), rows(&p)[0].subtitle.as_str()), ("News", "https://news.example.org/feed"));
    let third = "<item><title>Third</title><link>https://news.example.org/3</link></item></channel>";
    *web.answer.lock().unwrap() = common::FEED.replace("</channel>", third).leak();
    l.text("fetch");
    let p = open(&l, "feeds");
    assert!(rows(&p).iter().any(|r| r.title == "Third" && r.note == "new"), "{p:?}");
    // Its last word, or the next version could take over before the visit is stored.
    wait("drop 7 forgets the visit", || stored(&l, "feeds", "visited") != stored(&l, "feeds", "marked"));

    put(&common::shipped());
    let mut now = before("todo/000000000001");
    assert!(now["done"].is_number());
    now["done"] = Value::Null;
    assert_eq!(now, rent);
    let p = open(&l, "notes");
    assert_eq!((titles(&p)[0].as_str(), rows(&p)[0].note.starts_with("Pinned")), ("Wifi code is 1234", true));
    let p = open(&l, "feeds");
    assert_eq!((p.tabs[0].as_str(), rows(&p).len()), ("New (1)", 1)); // The third one was seen.
    assert_eq!(l.search("f third")[0].title, "Third");
    let feed = stored(&l, "feeds", "feed/000000000001");
    assert_eq!(feed["tags"], json!(["tech"]));
}

/// As if the plugin had stored a list of so many.
fn fill(l: &Launcher, id: &str, list: &str, many: usize, value: impl Fn(usize) -> Value) {
    let mut db = database(l);
    let all = db.transaction().unwrap();
    for i in 1..=many {
        let (key, value) = (format!("{list}/{i:012}"), value(i).to_string());
        all.execute("INSERT INTO store (plugin, key, value) VALUES (?1, ?2, ?3)", [id, &key, &value]).unwrap();
    }
    all.commit().unwrap();
}

/// Much more than most people will ever have. It must not only work, but keep to the limits: 150 ms for a search.
#[test]
fn a_life_full_of_todos_and_notes() {
    let l = launcher("todo");
    let words = "Call the plumber about the kitchen sink and ask what a new tap would cost";
    fill(&l, "todo", "todo", 2000, |i| {
        let due = (i % 3 > 0).then(|| format!("2027-{:02}-{:02}", i % 12 + 1, i % 28 + 1));
        let tag = ["home", "work", "errands"][i % 3];
        json!({ "text": format!("{words} {i}"), "due": due, "at": null, "done": null, "tags": [tag], "pin": i == 7 })
    });
    let timed = |what: &str, f: &dyn Fn()| {
        let start = std::time::Instant::now();
        f();
        println!("{what}: {:?}", start.elapsed());
    };
    timed("add one of 2001 todos", &|| assert!(l.text("todo one more").starts_with("Added")));
    timed("tick a todo", &|| assert!(l.text("todo done 1").starts_with("Ticked")));
    timed("search the todos", &|| assert_eq!(l.search("t plumber 1999")[0].title, format!("{words} 1999")));
    timed("the page with todos", &|| assert_eq!(rows(&open(&l, "todo")).len(), 1000));
    timed("clear", &|| assert!(l.text("todo clear").contains("Deleted")));

    l.text("plugin add notes");
    l.text("plugin allow notes");
    l.others.lock().unwrap().clear();
    let text = format!("A note about something\n{}", format!("{words}. ").repeat(30));
    fill(&l, "notes", "note", 1000, |i| json!({ "text": format!("{i} {text}"), "changed": 1_700_000_000 + i, "pin": i == 7 }));
    timed("search the notes", &|| assert!(l.search("n plumber 999")[0].title.starts_with("999 ")));
    timed("the page with notes", &|| assert_eq!(rows(&open(&l, "notes")).len(), 300));
    timed("the page with a search", &|| assert_eq!(rows(&open(&l, "notes 1000 plumber")).len(), 1));
    timed("a new note", &|| assert!(l.text("note Something else").starts_with("Kept")));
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
