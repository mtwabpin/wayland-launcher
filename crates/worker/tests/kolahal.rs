//! Shared plugins of Kolahal, which have a header of comments and no plugin.toml. The ones here are written for these tests.
mod common;
use common::{Launcher, Web, folder};
use launcher_core::page::{Body, Button, Field, Input};
use launcher_core::{Action, Block, Call, CommandInfo, Due, DueKind, Entry, Event, Output, Page, PageEvent, Provider, State};
use launcher_plugins::{Http, kolahal};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Puts the plugin into the folder, as it comes from Kolahal: only its own file. It has to be allowed.
fn install(l: &Launcher, name: &str, source: &str) {
    install_as(l, name.split('.').next().unwrap(), name, source)
}
fn install_as(l: &Launcher, id: &str, name: &str, source: &str) {
    let folder = l.dir.join("launcher/plugins").join(id);
    std::fs::create_dir_all(folder.join("modules")).unwrap();
    std::fs::write(folder.join(name), source).unwrap();
    l.run("plugin reload");
}
/// The other parts of the launcher, with an invented day.
struct Desk;
impl Provider for Desk {
    fn id(&self) -> &str {
        "desk"
    }
    fn answer(&self, what: &str, _: &Value) -> Option<Result<Value, String>> {
        let in_hours = |h: u64| now() + h * 3600;
        Some(Ok(match what {
            "reminders" => json!([
                { "id": "late-1", "text": "Call Ada", "at": in_hours(5) },
                { "id": "8", "text": "Take out the bins", "at": in_hours(2), "repeats": "every week" },
            ]),
            "reminders.add" => "9".into(),
            "device.battery" => json!({ "level": 64, "charging": false }),
            "device.network" => json!({ "online": true, "metered": false }),
            _ => return None,
        }))
    }
    fn due(&self, _: i64, _: i64) -> Vec<Due> {
        let event = |id: &str, title: &str, hours: u64, whole_day| Due {
            id: id.into(),
            title: title.into(),
            kind: DueKind::Event,
            from: (now() + hours * 3600) as i64 * 1000,
            to: Some((now() + (hours + 1) * 3600) as i64 * 1000),
            whole_day,
            note: "Room 4".into(),
            source: "Work".into(),
            provider: String::new(),
            action: None,
        };
        vec![event("a", "Meeting", 0, false), event("b", "Fair", 0, true), event("c", "Far away", 24 * 5, false)]
    }
}
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

fn allowed(name: &str, source: &str, http: Http) -> Launcher {
    let l = Launcher::new(folder(), http);
    install(&l, name, source);
    l.text(&format!("plugin allow {}", name.split('.').next().unwrap()));
    l
}
fn page(l: &Launcher) -> Page {
    l.wait(|e| match e {
        Event::Page(page) => Some(Page::clone(page)),
        _ => None,
    })
}
/// All buttons: of the cards, then those of the page.
fn buttons(p: &Page) -> Vec<&Button> {
    let of_cards = p.cards.iter().filter_map(|c| if let Body::Buttons(all) = &c.body { Some(all) } else { None });
    of_cards.flatten().chain(&p.buttons).collect()
}
/// The words on a page, line by line.
fn words(p: &Page) -> Vec<String> {
    let mut all = vec![p.title.clone()];
    for c in &p.cards {
        all.extend(Some(c.title.clone()).filter(|t| !t.is_empty()));
        match &c.body {
            Body::Text(l) | Body::Grid(l) => all.extend(l.iter().map(|l| l.text())),
            Body::Stat { value, label, .. } => all.push(format!("{value} / {label}")),
            Body::Progress { value, label } => all.push(format!("{value} {label}")),
            Body::List { rows, empty, .. } => {
                let check = |c: Option<bool>| c.map(|c| if c { "[x] " } else { "[ ] " }).unwrap_or_default();
                all.extend(rows.iter().map(|r| format!("{}{} / {} / {}", check(r.check), r.title, r.subtitle, r.note)));
                all.extend(Some(empty.clone()).filter(|e| rows.is_empty() && !e.is_empty()));
            }
            Body::Table { head, rows, .. } => all.extend([head].into_iter().chain(rows).map(|r| r.join(" | "))),
            Body::Form { fields, submit } => {
                let said = |f: &Field| format!("{}: {}", f.label, if f.warn.is_empty() { &f.help } else { &f.warn });
                all.extend(fields.iter().map(said).chain([submit.clone()]))
            }
            Body::Buttons(buttons) => all.extend(buttons.iter().map(|b| format!("({})", b.label))),
            Body::Chart { series, labels, .. } => all.extend(series.iter().map(|s| format!("{} {:?} {labels:?}", s.name, s.values))),
            other => all.push(format!("{other:?}")),
        }
    }
    all.extend(p.buttons.iter().map(|b| format!("({})", b.label)));
    all
}
fn button(l: &Launcher, p: &Page, label: &str) {
    let b = buttons(p).into_iter().find(|b| b.label == label).unwrap_or_else(|| panic!("{label}: {:?}", words(p)));
    l.engine.page_event(p, PageEvent::Button(b.id.clone()));
}
fn row(l: &Launcher, p: &Page, title: &str, button: Option<&str>) {
    let find = |c: &launcher_core::page::Card| match &c.body {
        Body::List { rows, .. } => rows.iter().find(|r| r.title == title).map(|r| (c.id.clone(), r.clone())),
        _ => None,
    };
    let (card, r) = p.cards.iter().find_map(find).unwrap_or_else(|| panic!("{title}: {:?}", words(p)));
    let button = button.map(|b| r.buttons.iter().find(|r| r.label == b).unwrap().id.clone());
    l.engine.page_event(p, PageEvent::Row { card, row: r.id, button });
}
fn submit(l: &Launcher, p: &Page, values: Value) {
    let values: BTreeMap<String, Value> = serde_json::from_value(values).unwrap();
    let card = p.cards.iter().find(|c| matches!(c.body, Body::Form { .. })).unwrap().id.clone();
    l.engine.page_event(p, PageEvent::Submit { card, values: values.into_iter().collect() });
}

const HABITS_LUA: &str = r#"-- @title Habits
-- @desc Ticks off what you do each day
-- @usage habits [add <name>]
-- @widget list 4x2
-- @page all
-- @option goal 3 [number 1..9 times] How often
-- @option tone good [good|warn] The color

local list = json.decode(store.get("list") or "[]")
local function save() store.set("list", json.encode(list)) end
local v = event and event.values

if args[1] == "add" then
  local name = v and v.name or table.concat(args, " ", 2)
  if name == "x" then return form.error("Too short", "name") end
  list[#list + 1] = { name = name, done = 0, often = v and v.often }
  save()
elseif args[1] == "tick" then
  local h = list[tonumber(args[2])]
  h.done = h.done + 1
  save()
elseif args[1] == "rm" then
  table.remove(list, tonumber(args[2]))
  save()
elseif args[1] == "one" then
  page.show { title = "One", cards = { { kind = "text", text = fmt.bold(list[tonumber(args[2])].name) .. " alone", caption = argline } } }
  return
elseif args[1] == "quiet" then
  log("Nothing changed", "really")
  return
elseif args[1] == "fail" then
  error("this went wrong")
end

local rows = {}
for i, h in ipairs(list) do
  rows[i] = {
    title = h.name, detail = fmt.color(options.tone, h.done .. " of " .. options.goal), trailing = h.often and h.often .. "x",
    done = h.done >= tonumber(options.goal), tap = { args = "tick " .. i, label = "Tick" },
    menu = { { label = "Look", args = "one " .. i, page = "plugin" }, { label = "Remove", args = "rm " .. i, danger = true, form = { title = "Remove it?", button = "Remove" } } },
  }
end
local p = {
  title = "Habits", subtitle = "December",
  cards = { { kind = "stat", value = #list, label = "habits", progress = 0.25 }, { kind = "list", title = "Today", badge = tostring(#list), items = rows, empty = "None yet" } },
  buttons = { { label = "Add", args = "add", form = { title = "A new habit", button = "Add", fields = {
    { name = "name", kind = "text", label = "Name", max = 20 }, { name = "often", kind = "number", label = "Times", min = 1, max = 9, optional = true } } } } },
  next = { label = "January", args = "quiet" },
}
if not page.show(p) then page.log(p) end
return event and event.name .. " " .. tostring(event.label)
"#;

const HABITS_JS: &str = r#"// @title Habits
// @desc Ticks off what you do each day
// @usage habits [add <name>]
// @widget list 4x2
// @page all
// @option goal 3 [number 1..9 times] How often
// @option tone good [good|warn] The color

const list = JSON.parse(store.get("list") ?? "[]");
const save = () => store.set("list", JSON.stringify(list));
const v = event && event.values;
await sleep(0);

if (args[0] === "add") {
  const name = v ? v.name : args.slice(1).join(" ");
  if (name === "x") return form.error("Too short", "name");
  list.push({ name, done: 0, often: v?.often });
  save();
} else if (args[0] === "tick") {
  list[Number(args[1]) - 1].done += 1;
  save();
} else if (args[0] === "rm") {
  list.splice(Number(args[1]) - 1, 1);
  save();
} else if (args[0] === "one") {
  page.show({ title: "One", cards: [{ kind: "text", text: fmt.bold(list[args[1] - 1].name) + " alone", caption: argline }] });
  return;
} else if (args[0] === "quiet") {
  log("Nothing changed", "really");
  return;
} else if (args[0] === "fail") {
  throw new Error("this went wrong");
}

const p = {
  title: "Habits", subtitle: "December",
  cards: [{ kind: "stat", value: list.length, label: "habits", progress: 0.25 }, { kind: "list", title: "Today", badge: String(list.length), empty: "None yet", items: list.map((h, i) => ({
    title: h.name, detail: fmt.color(options.tone, `${h.done} of ${options.goal}`), trailing: h.often && h.often + "x",
    done: h.done >= Number(options.goal), tap: { args: `tick ${i + 1}`, label: "Tick" },
    menu: [{ label: "Look", args: `one ${i + 1}`, page: "plugin" }, { label: "Remove", args: `rm ${i + 1}`, danger: true, form: { title: "Remove it?", button: "Remove" } }],
  })) }],
  buttons: [{ label: "Add", args: "add", form: { title: "A new habit", button: "Add", fields: [
    { name: "name", kind: "text", label: "Name", max: 20 }, { name: "often", kind: "number", label: "Times", min: 1, max: 9, optional: true }] } }],
  next: { label: "January", args: "quiet" },
};
if (!page.show(p)) page.log(p);
return event ? `${event.name} ${event.label ?? "nil"}` : undefined;
"#;

/// The same steps in both languages: a page, a form with a mistake in it, a row that is ticked, a page over the page, and back.
#[test]
fn a_page_is_drawn_again_by_each_tap() {
    for (name, source) in [("habits.lua", HABITS_LUA), ("habits.js", HABITS_JS)] {
        let l = allowed(name, source, Http::default());
        // Typed, it writes to the log.
        let text = l.text("habits add Drink water");
        assert!(text.contains("Habits · December") && text.contains("Drink water") && text.contains("0 of 3"), "{name}: {text}");
        l.engine.submit("gui habits").unwrap();
        let p = page(&l);
        let first = ["Habits · December", "1 / habits", "0.25 25%", "Today (1)", "[ ] Drink water / 0 of 3 / ", "(January ›)", "(Add)"];
        assert_eq!(words(&p), first, "{name}");

        button(&l, &p, "Add");
        let form = page(&l);
        assert_eq!(words(&form), ["A new habit", "Name: ", "Times: Optional", "Add", "(Cancel)"], "{name}");
        submit(&l, &form, json!({ "name": "", "often": "11" }));
        let form = page(&l);
        assert_eq!(words(&form)[1..3], ["Name: Required", "Times: From 1 to 9"], "{name}");
        // The plugin has a word too, and what was typed stays.
        submit(&l, &form, json!({ "name": "x", "often": "2" }));
        let form = page(&l);
        assert_eq!(words(&form)[1..3], ["Name: Too short", "Times: Optional"], "{name}");
        submit(&l, &form, json!({ "name": "Read", "often": "2" }));
        let p = page(&l);
        assert_eq!(words(&p)[4..6], ["[ ] Drink water / 0 of 3 / ", "[ ] Read / 0 of 3 / 2x"], "{name}");

        row(&l, &p, "Read", None);
        let p = page(&l);
        assert_eq!(words(&p)[5], "[ ] Read / 1 of 3 / 2x", "{name}");
        // A question first, and it can be left.
        row(&l, &p, "Drink water", Some("Remove"));
        let form = page(&l);
        assert_eq!(words(&form), ["Remove it?", "(Remove)", "(Cancel)"], "{name}");
        button(&l, &form, "Cancel");
        let p = page(&l);
        row(&l, &p, "Drink water", Some("Remove"));
        button(&l, &page(&l), "Remove");
        let p = page(&l);
        assert_eq!(words(&p)[3..5], ["Today (1)", "[ ] Read / 1 of 3 / 2x"], "{name}");

        row(&l, &p, "Read", Some("Look"));
        let one = page(&l);
        assert_eq!(words(&one), ["One", "Read alone", "one 1", "(Back)"], "{name}");
        button(&l, &one, "Back");
        let p = page(&l);
        // A run that shows nothing leaves the page, with what it wrote on top.
        button(&l, &p, "January ›");
        assert_eq!(words(&page(&l))[..3], ["Habits · December", "Nothing changed: really", "1 / habits"], "{name}");
    }
}

/// Each card has its own buttons directly below it, on the page and in the log, also when all of them say the same.
#[test]
fn buttons_stand_below_their_card() {
    let source = r#"-- @title Days
-- @page all
-- @uses internet
if event then log(event.name .. ": " .. argline) return end
local cards = {}
for i, year in ipairs { "1903", "1969", "1989" } do
  cards[i] = { kind = "text", title = year, text = "Something new", note = "In December",
    button = { tap = { label = "Open the article", url = "https://example.org/" .. year } }, menu = { { label = "Keep", args = "keep" }, { label = "Hide", args = "hide " .. year } } }
end
local p = { title = "Days", cards = cards, buttons = { { label = "Another day", args = "other" }, { label = "Keep", args = "keep" } }, refresh = { args = "" } }
if args[1] == "log" then page.log(p) else page.show(p) end
"#;
    let l = allowed("days.lua", source, Http::default());
    l.engine.submit("gui days").unwrap();
    let p = page(&l);
    let of = |year: &str| [year, "Something new", "In December", "(Open the article)", "(Keep)", "(Hide)"].map(String::from);
    let mut all = vec!["Days".to_string()];
    all.extend(["1903", "1969", "1989"].iter().flat_map(|y| of(y)));
    all.extend(["(Another day)", "(Keep)", "(Refresh)"].map(String::from));
    assert_eq!(words(&p), all);
    let named = |label: &str| buttons(&p).into_iter().filter(|b| b.label == label).map(|b| b.id.clone()).collect::<Vec<_>>();
    let ids: BTreeSet<String> = buttons(&p).into_iter().map(|b| b.id.clone()).collect();
    assert_eq!((ids.len(), named("Open the article").len(), named("Keep").len()), (12, 3, 4), "each has an id of its own");
    assert_eq!(p.back, None);
    l.engine.page_event(&p, PageEvent::Button(named("Open the article")[1].clone()));
    let url = l.wait(|e| if let Event::Open { url, .. } = e { Some(url.clone()) } else { None });
    assert_eq!(url, "https://example.org/1969");
    let mut now = p.clone();
    for (label, n, said) in [("Hide", 2, "page: hide 1989"), ("Keep", 0, "page: keep"), ("Keep", 3, "page: keep")] {
        let id = buttons(&now).into_iter().filter(|b| b.label == label).nth(n).unwrap().id.clone();
        l.engine.page_event(&now, PageEvent::Button(id));
        now = page(&l);
        assert_eq!(words(&now)[1], said, "{label} {n}");
        assert_eq!(buttons(&now), buttons(&p), "the same names when it is drawn again");
    }

    // In the log the ones that run the plugin are rows, in the same places.
    let e = l.run("days log");
    let kinds: Vec<&str> = e.blocks.iter().map(|b| if let Block::List(_) = b { "list" } else { "text" }).collect();
    let lists = e.blocks.iter().filter_map(|b| if let Block::List(rows) = b { Some(rows) } else { None });
    let lists: Vec<Vec<&str>> = lists.map(|rows| rows.iter().map(|r| r.title.as_str()).collect()).collect();
    assert_eq!(lists, [vec!["Keep", "Hide"], vec!["Keep", "Hide"], vec!["Keep", "Hide"], vec!["Another day", "Keep"]], "{kinds:?}");
    assert!(kinds[0] == "text" && kinds.windows(2).filter(|k| k == &["list", "text"]).count() == 2, "{kinds:?}");
}

/// However a plugin mixes text, tables and tabs: there is a page with all of it.
#[test]
fn nothing_is_lost_for_columns() {
    let source = r#"-- @title Rooms
-- @page all
local text = {}
for i = 1, 30 do
  text[#text + 1] = "Room " .. i
  text[#text + 1] = fmt.table({ { "warm", tostring(i) } })
end
page.show { title = "Rooms", cards = {
  { kind = "text", text = table.concat(text, "\n") }, { kind = "text", mono = true, text = "a" .. ("\t"):rep(80) .. "b\nc" },
  { kind = "stat", value = "the end" } } }
"#;
    let l = allowed("rooms.lua", source, Http::default());
    l.engine.submit("gui rooms").unwrap();
    let p = page(&l);
    let all = words(&p).join("\n");
    assert!((1..=30).all(|i| all.contains(&format!("Room {i}\n"))) && all.contains("the end") && p.cards.len() == 3, "{all}");
}

/// Bars, tables and what is written with spaces have their columns below each other, on a page and in the log: the letters there have different widths.
#[test]
fn columns_start_below_each_other() {
    let source = r#"-- @title Money
-- @page all
local bars = fmt.bars({ { "Home", 3, "$30" }, { "Illness", 1, "$10" } })
local rows = fmt.table({ { "Tea", "2" }, { "Bread", "1" } })
if args[1] == "log" then
  log("By kind", bars)
  log("Bought", rows .. "\nall of it")
  log("Board", "a b\nWW ii", { mono = "1" })
  return
end
page.show { title = "Money", cards = {
  { kind = "share", title = "By kind", items = { { label = "Home", value = 3 }, { label = "Illness", value = 1 } } },
  { kind = "text", title = "Bought", text = "Today\n" .. rows .. "\n" .. bars, caption = "Until now" },
  { kind = "text", text = fmt.bars({ { "Alone", 1, "all" } }) } } }
"#;
    let l = allowed("money.lua", source, Http::default());
    l.engine.submit("gui money").unwrap();
    let p = page(&l);
    let table = |c: &launcher_core::page::Card| if let Body::Table { rows, .. } = &c.body { rows.clone() } else { vec![] };
    let (home, illness) = (&table(&p.cards[0])[0], &table(&p.cards[0])[1]);
    assert_eq!((p.cards[0].title.as_str(), home[0].as_str(), illness[0].as_str()), ("By kind", "Home", "Illness"));
    let full = |row: &[String]| row[1].chars().filter(|c| *c == '█').count();
    assert_eq!((full(home), full(illness), home[1].chars().count(), illness[1].chars().count()), (18, 6, 24, 24));
    assert!(home[2].contains("75%") && illness[2].contains("25%"), "{home:?}");
    let kinds: Vec<&str> = p.cards[1..].iter().map(|c| if let Body::Table { .. } = c.body { "table" } else { "text" }).collect();
    assert_eq!(kinds, ["text", "table", "table", "text", "text"], "{:?}", words(&p));
    assert_eq!(
        (table(&p.cards[2]), table(&p.cards[3])[1][2].as_str()),
        (vec![vec!["Tea".into(), "2".into()], vec!["Bread".into(), "1".into()]], "$10")
    );

    let e = l.run("money log");
    let kinds: Vec<&str> = e
        .blocks
        .iter()
        .map(|b| match b {
            Block::Table { .. } => "table",
            Block::Output(_) => "even",
            Block::Text(_) => "text",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["text", "table", "text", "table", "text", "even"], "{}", e.text());
    assert!(matches!(&e.blocks[1], Block::Table { rows, .. } if rows[1][0] == "Illness" && rows[1][2] == "$10"));
    assert!(matches!(&e.blocks[5], Block::Output(all) if all.iter().map(|l| l.text()).collect::<Vec<_>>() == ["a b", "WW ii"]));
}

/// Escape goes back from a form, a question and a page over another one, as the button does. It isn't one of the plugin's own buttons.
#[test]
fn the_button_that_leads_back() {
    let source = r#"-- @title Tides
-- @page all
if args[1] == "one" then page.show { title = "One", cards = { { kind = "text", text = "x" } }, buttons = { { label = "Back", args = "never" } } } return end
page.show { title = "Tides", cards = { { kind = "text", text = "All" } }, buttons = {
  { label = "One", args = "one", page = "plugin" }, { label = "Clear", args = "clear", form = { title = "All of them?" } },
  { label = "Add", args = "add", form = { title = "New", fields = { { name = "n", kind = "text" } } } } } }
"#;
    let l = allowed("tides.lua", source, Http::default());
    l.engine.submit("gui tides").unwrap();
    let mut first = page(&l);
    for (label, title, leads) in [("One", "One", "Back"), ("Clear", "All of them?", "Cancel"), ("Add", "New", "Cancel")] {
        assert_eq!((first.title.as_str(), &first.back), ("Tides", &None));
        button(&l, &first, label);
        let p = page(&l);
        assert_eq!(p.title, title);
        let back = p.back.clone().unwrap();
        let named: Vec<&str> = buttons(&p).into_iter().filter(|b| b.id == back).map(|b| b.label.as_str()).collect();
        assert_eq!((named, &p.buttons.last().unwrap().id), (vec![leads], &back), "{:?}", words(&p));
        l.engine.page_event(&p, PageEvent::Back(back));
        first = page(&l);
    }
}

/// What the header doesn't say is refused when it runs, and what it says is asked before.
#[test]
fn the_header_is_what_the_user_agrees_to() {
    let (web, http) = Web::start("hello");
    let l = Launcher::new(folder(), http);
    let source = "-- @title Sky\n-- @desc The sky\n-- @uses internet, usage\n-- @connects api.example.org\n-- @service Example Weather\n\
        local ok, e = pcall(http.get, 'https://other.example.org/x')\nlog('other', tostring(ok) .. ' ' .. tostring(e))\n\
        log('sky', http.get('https://api.example.org/sky').body)\nlog('copy', select(2, pcall(clipboard.set, 'x')))\n\
        log('usage', select(2, pcall(usage.today)))\nlog('may', tostring(allowed('internet')) .. tostring(allowed('usage')) .. tostring(allowed('clipboard')))";
    install(&l, "sky.lua", source);
    let info = l.text("plugin info sky");
    for part in [
        "api.example.org", "It gets its data from Example Weather", "Made for Kolahal", "It can't use: how long you use your apps",
        "not allowed",
    ] {
        assert!(info.contains(part), "{part}: {info}");
    }
    assert!(l.asks("sky") && matches!(l.run("sky").state, State::Failed(_)) && web.count("/sky") == 0);
    l.text("plugin allow sky");
    let text = l.text("sky");
    assert!(text.contains("other\nfalse") && text.contains("sky\nhello"), "{text}");
    assert!(text.contains("clipboard.set needs a `-- @uses clipboard` line"), "{text}");
    assert!(text.contains("usage.today doesn't work here") && text.contains("truefalsefalse"), "{text}");
    assert_eq!((web.count("/sky"), web.count("/x")), (1, 0));

    // More in the header: the user is asked again. Less isn't a question.
    install(&l, "sky.lua", &source.replace("-- @connects api.example.org", "-- @connects api.example.org, other.example.org"));
    assert!(l.asks("sky") && matches!(l.run("sky").state, State::Failed(_)));
    install(&l, "sky.lua", source);
    assert!(l.text("sky").contains("sky\nhello"));
    // Beside a plugin.toml the header is only a comment.
    std::fs::write(l.dir.join("launcher/plugins/sky/plugin.toml"), "id = 'sky'\nname = 'Sky'\nversion = '1'\napi = 1\nmain = 'sky.lua'\n")
        .unwrap();
    l.run("plugin reload");
    assert!(!l.text("plugin info sky").contains("Kolahal"));
}

/// A header can't make a plugin look like one of ours, and `gui` is there only when it is of use.
#[test]
fn names_that_belong_to_others() {
    let l = Launcher::new(folder(), Http::default());
    let commands = |l: &Launcher| l.engine.commands().iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    l.text("plugin add todo");
    assert!(!commands(&l).contains(&"gui".to_string()));
    install(&l, "mine.lua", "-- @title Todo\nlog('hi')");
    install_as(&l, "k-2048", "2048.lua", "-- @title 2048\nlog('a game')");
    install_as(&l, "weather", "weather.lua", "-- @title Rain\nlog('rain')");
    assert!(l.run("plugin").text().contains("its folder must have the name of its id, “k-weather”"));
    let list = l.text("plugin");
    assert!(list.contains("k-2048") && l.text("plugin allow k-2048").contains("2048 is on"), "{list}");
    assert_eq!(l.text("k-2048"), "a game");
    // “Todo” is ours, so this one goes by its id, also on its own page.
    assert!(!l.text("plugin info mine").contains("Todo") && !l.text("plugin allow mine").contains("Todo"));
    l.engine.submit("gui mine").unwrap();
    assert_eq!(words(&page(&l)), ["mine", "hi"]);
    assert!(commands(&l).contains(&"gui".to_string()) && !commands(&l).contains(&"2048".to_string()));
    assert!(l.error("gui todo").contains("made for Kolahal"));
    l.engine.submit("gui k-2048").unwrap();
    assert_eq!(words(&page(&l)), ["2048", "a game"]);
}

/// Its word belongs to the launcher, and the user reads that before and after the yes.
#[test]
fn a_word_that_is_taken() {
    struct Ships;
    impl Provider for Ships {
        fn id(&self) -> &str {
            "ships"
        }
        fn commands(&self) -> Vec<CommandInfo> {
            vec![CommandInfo { name: "harbor".into(), usage: String::new(), about: "Which ships are there".into() }]
        }
        fn run(&self, _: &Call, out: &Output) -> Result<(), String> {
            out.text("a ship");
            Ok(())
        }
    }
    let l = Launcher::among(vec![Arc::new(Ships)], folder(), Http::default());
    install(&l, "harbor.lua", "-- @title Harbor\nlog('the plugin')");
    let taken = "“harbor” is a command of the launcher, which comes first. “gui harbor” opens the plugin";
    assert!(l.text("plugin info harbor").contains(taken) && l.text("plugin allow harbor").contains(taken));
    assert_eq!(l.text("harbor"), "a ship");
    l.engine.submit("gui harbor").unwrap();
    assert_eq!(words(&page(&l)), ["Harbor", "the plugin"]);
    // One of our own kind, and one with a word of its own.
    let toml = "[[command]]\nname = \"harbor\"\n[[command]]\nname = \"lens\"\n";
    l.install("lens", toml, &[("main.lua", "command('lens', function() return 'sharp' end)")]);
    let info = l.text("plugin info lens");
    assert!(info.contains("“harbor” is a command of the launcher, which comes first") && !info.contains("“lens” is a command"), "{info}");
    // `gui` opens the pages of plugins like these, so nobody else can have it.
    l.install("shapes", "[[command]]\nname = \"gui\"\n", &[("main.lua", "")]);
    assert!(l.run("plugin").text().contains("“gui” belongs to the launcher"), "{}", l.run("plugin").text());
}

/// Most of them end so, and what `page.show` says is for the plugin alone. Any other result is still for the log.
#[test]
fn a_page_as_the_result() {
    let l = Launcher::new(folder(), Http::default());
    let page_of = "{ title = 'Tides', cards = { { kind = 'text', text = 'High at six' } } }";
    let source = format!(
        "-- @title Tides\nif args[1] == 'high' then return true end\nif args[1] then return page.show{page_of}, 1 end\nreturn page.show{page_of}"
    );
    install(&l, "tides.lua", &source);
    install(&l, "ebb.js", "// @title Ebb\nreturn page.show({ title: 'Ebb', cards: [{ kind: 'text', text: 'Low at noon' }] });");
    l.text("plugin allow tides");
    l.text("plugin allow ebb");
    assert_eq!((l.text("tides"), l.text("ebb")), (String::new(), String::new()));
    assert_eq!((l.text("tides high").as_str(), l.text("tides both").as_str()), ("true", "false    1"));
    for (name, title) in [("tides", "Tides"), ("ebb", "Ebb")] {
        l.engine.submit(&format!("gui {name}")).unwrap();
        assert_eq!(words(&page(&l))[0], title);
    }
    std::thread::sleep(Duration::from_millis(300));
    let log: Vec<_> = l.engine.log(None, 50).iter().map(|e| e.text()).filter(|t| t.trim() == "true" || t.trim() == "false").collect();
    assert_eq!(log, ["true"], "only what was asked for");
}

/// Hears what plugins give to shaders.
#[derive(Default)]
struct Listens(Mutex<BTreeMap<String, f32>>);
impl Provider for Listens {
    fn id(&self) -> &str {
        "listens"
    }
    fn values(&self, values: &BTreeMap<String, f32>) {
        *self.0.lock().unwrap() = values.clone();
    }
}
impl Listens {
    fn now(&self) -> String {
        self.0.lock().unwrap().iter().map(|(name, v)| format!("{name} {v}")).collect::<Vec<_>>().join(", ")
    }
}
const GIVES: &str = "-- @title Weather\n-- @gives rain, snow\nif args[1] then shader.give('snow', nil) return end\n\
    shader.give('rain', 0.6) shader.give('snow', 0.25) log('given')";

/// Shaders made for Kolahal follow “weather.rain”, so that is its name here too, although that plugin is “k-weather” beside our own.
#[test]
fn numbers_for_shaders() {
    let heard = Arc::new(Listens::default());
    let l = Launcher::among(vec![heard.clone()], folder(), Http::default());
    install_as(&l, "k-weather", "weather.lua", GIVES);
    install(&l, "k-tides.lua", "-- @title Tides\n-- @gives high\nshader.give('high', 1) log('given')");
    for plugin in ["k-weather", "k-tides"] {
        l.text(&format!("plugin allow {plugin}"));
        assert_eq!(l.text(plugin), "given");
    }
    // The other one has this name in Kolahal as well.
    assert_eq!(heard.now(), "k-tides.high 1, weather.rain 0.6, weather.snow 0.25");
    l.text("k-weather dry");
    assert_eq!(heard.now(), "k-tides.high 1, weather.rain 0.6");
    l.text("plugin disable k-weather");
    assert_eq!(heard.now(), "k-tides.high 1");
}

/// Our own “weather” gives “rain” as well. Its number is its own, whoever comes first and whoever goes first.
#[test]
fn a_number_belongs_to_one_plugin() {
    let both = "k-weather.rain 0.6, weather.rain 0.9, weather.snow 0.25";
    for (order, off) in
        [(["weather", "k-weather"], "weather"), (["k-weather", "weather"], "k-weather"), (["k-weather", "weather"], "weather")]
    {
        let heard = Arc::new(Listens::default());
        let l = Launcher::among_all(None, vec![heard.clone()], folder(), Http::default());
        install_as(&l, "k-weather", "weather.lua", GIVES);
        let sky = "command('sky', function(args) if args[1] then give('rain', tonumber(args[1])) else give('rain') end return 'given' end)";
        l.install("weather", "[[command]]\nname = \"sky\"\n", &[("main.lua", sky)]);
        for plugin in order {
            l.text(&format!("plugin allow {plugin}"));
            assert_eq!(l.text(if plugin == "weather" { "sky 0.9" } else { plugin }), "given");
        }
        assert_eq!(heard.now(), both, "{order:?}");
        // Neither moves the other one.
        l.text("k-weather");
        assert_eq!(heard.now(), both, "{order:?}");
        l.text("sky 0.3");
        assert_eq!(heard.now(), both.replace("0.9", "0.3"), "{order:?}");
        l.text("sky"); // Without a value it is taken back, and the name is free.
        assert_eq!(heard.now(), "weather.rain 0.6, weather.snow 0.25", "{order:?}");
        l.text("sky 0.9");
        l.text(&format!("plugin disable {off}"));
        let left = if off == "weather" { "weather.rain 0.6, weather.snow 0.25" } else { "weather.rain 0.9" };
        assert_eq!(heard.now(), left, "{order:?}, {off} is off");
    }
}

/// In milliseconds, as in Kolahal. A run that only waits ends as one whose server says nothing: after 25 seconds.
#[test]
fn waiting() {
    let l = allowed("nap.lua", "-- @title Nap\nsleep(args[1])\nlog('awake')", Http::default());
    install(&l, "doze.js", "// @title Doze\nawait sleep(Number(args[0]));\nlog('awake')");
    l.text("plugin allow doze");
    for id in ["nap", "doze"] {
        for (time, least) in [("0", 0), ("0.5", 0), ("-7", 0), ("x", 0), ("300", 300), ("300.9", 300)] {
            let start = Instant::now();
            assert_eq!(l.text(&format!("{id} {time}")), "awake", "{id} {time}");
            assert!(start.elapsed() >= Duration::from_millis(least), "{id} {time}: {:?}", start.elapsed());
        }
    }
    // Nobody waits for a run that was stopped.
    let (start, id) = (Instant::now(), l.engine.submit("nap 5000").unwrap());
    std::thread::sleep(Duration::from_millis(300));
    l.engine.stop(id);
    assert_eq!(l.finished(id).state, State::Stopped);
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
}

/// The files of a plugin are read in the same way from memory, as `plugin get` has them, and from its folder.
#[test]
fn the_same_file_from_memory_and_from_the_disk() {
    let l = Launcher::new(folder(), Http::default());
    let (one, two, js) = ("-- @title One\nlog('one')", "-- @title Two\nlog('two')", "// @title Three\nlog('three')");
    let large = |text: &str| format!("{text}\n{}", "-- xxxxx\n".repeat(150_000));
    let cases = [
        ("weather", vec![("weather.lua", one.to_string()), ("k-weather.lua", two.into())]),
        ("weather", vec![("weather.js", js.into()), ("k-weather.lua", two.into())]),
        ("sky", vec![("sky.lua", one.into()), ("sky.js", js.into())]),
        ("sky", vec![("sky.lua", "log('no header')".into()), ("sky.js", js.into())]),
        ("sky", vec![("sky.lua", format!("\u{feff}{}", one.replace('\n', "\r\n")))]),
        ("sky", vec![("sky.lua", large(two)), ("sky.js", js.into())]),
    ];
    for (name, files) in cases {
        let mut memory: BTreeMap<String, String> = files.iter().map(|(n, t)| (n.to_string(), t.clone())).collect();
        let m = kolahal::prepare(name, &mut memory).unwrap();
        let place = l.dir.join("launcher/plugins").join(&m.id);
        std::fs::create_dir_all(&place).unwrap();
        files.iter().for_each(|(n, t)| std::fs::write(place.join(n), t).unwrap());
        l.run("plugin reload");
        let info = l.text(&format!("plugin info {}", m.id));
        assert!(info.starts_with(&format!("{} ", m.name)), "{name}: {} from memory, but {info}", m.name);
        std::fs::remove_dir_all(&place).unwrap();
        l.run("plugin reload");
    }
}

/// A plugin.toml that can't be read isn't the same as none: its author meant something else than the header says.
#[test]
fn a_plugin_toml_that_nobody_can_read() {
    let l = Launcher::new(folder(), Http::default());
    let at = l.dir.join("launcher/plugins/sky/plugin.toml");
    let bad: [(&str, &dyn Fn()); 3] = [
        ("no text", &|| std::fs::write(&at, b"id = 'sky'\n# \xff\xfe").unwrap()),
        ("too large", &|| std::fs::write(&at, format!("id = 'sky'\n{}", "#".repeat(200_000))).unwrap()),
        ("a link to nothing", &|| std::os::unix::fs::symlink(l.dir.join("nowhere"), &at).unwrap()),
    ];
    for (what, make) in bad {
        install(&l, "sky.lua", "-- @title Sky\n-- @uses clipboard\nlog('hi')");
        assert!(l.text("plugin info sky").contains("Made for Kolahal"));
        make();
        l.run("plugin reload");
        let state = l.run("plugin info sky").state;
        assert!(matches!(&state, State::Failed(why) if why.contains("plugin.toml")), "{what}: {state:?}");
        std::fs::remove_dir_all(at.parent().unwrap()).unwrap();
        l.run("plugin reload");
    }
}

/// The plugin only reads false. The user reads why.
#[test]
fn links_that_are_not_opened() {
    let source = "-- @title Sky\n-- @uses internet\n-- @connects a.example.org\nlocal t = {}\n\
        for i = 1, tonumber(args[1]) do t[i] = tostring(web.open('https://b.example.org/' .. i)) end\nlog(table.concat(t, ' '))";
    let l = allowed("sky.lua", source, Http::default());
    assert_eq!(l.text("sky 2"), "true true");
    let text = l.text("sky 5");
    assert!(
        text.starts_with("true true true false false") && text.contains("Not every link was opened: not allowed: more than 3"),
        "{text}"
    );
    l.text("plugin deny sky open");
    let text = l.text("sky 1");
    assert!(text.starts_with("false") && text.contains("Not every link was opened: "), "{text}");
}

fn rows(e: &Entry) -> Vec<launcher_core::Item> {
    e.blocks.iter().filter_map(|b| if let Block::List(rows) = b { Some(rows.clone()) } else { None }).flatten().collect()
}

/// Lines with buttons, lines that change, tables, and what a plugin returns.
#[test]
fn the_log() {
    let source = r#"-- @title Log
-- @uses internet
if event then
  log(event.name .. " " .. event.label, argline)
  if event.values then log("got", event.values.n + 1) end
  return
end
local line = log("Fetching")
logs({ "one", "two" })
line:set("Done", fmt.table({ { "Day", "km" }, { "Mon", 5.0 } }, { header = true }))
log("A story", "12 points", { url = "https://example.org/1", actions = { { "Save", "save 1" } } })
log("A question", { actions = { { label = "Later", args = "later 'x y' \"a b\"", form = { fields = { { name = "n", kind = "number" } } } } } })
print("a", nil, 2.5, os.date("!%Y", 0))
-- The file of the zone is out of reach, so none of these may look at it.
local t = os.date("*t", os.time { year = 2026, month = 12, day = 33 })
log(t.day .. "." .. t.month .. " " .. os.date("!%d", 0) .. " " .. tostring(#os.date("%c %Z", 0) > 20) .. " " .. fmt.day(os.time()) .. " " .. #fmt.clock(0))
return { a = 1, 2 }, nil, "end"
"#;
    let l = allowed("logs.lua", source, Http::default());
    let e = l.run("logs");
    let text = e.text();
    assert!(text.starts_with("Done\n") && text.contains("one\ntwo") && text.contains("a    nil    2.5    1970"), "{text}");
    assert!(text.ends_with("{\"1\":2,\"a\":1}    nil    end"), "{text}");
    assert!(text.contains("\n2.1 01 true Today 5\n"), "{text}");
    assert!(
        e.blocks.iter().any(|b| matches!(b, Block::Table { head, rows } if head == &["Day", "km"] && rows == &[vec!["Mon", "5"]])),
        "{text}"
    );
    let rows = rows(&e);
    assert_eq!((rows[0].title.as_str(), rows[0].more[0].0.as_str(), rows[1].title.as_str()), ("A story", "Save", "A question"));
    assert!(matches!(&rows[0].action, Action::Activate(v) if v["do"]["open"] == "https://example.org/1"));

    // A button of a line runs the plugin again, after its form.
    l.activate(&rows[1]);
    let form = page(&l);
    assert_eq!(words(&form)[0], "Later");
    submit(&l, &form, json!({ "n": "4" }));
    let id = l.wait(|e| match e {
        Event::Entry(e) if e.text().contains("got") => Some(e.id),
        _ => None,
    });
    let text = l.engine.log(Some(id + 1), 1)[0].text();
    assert!(text.contains("action Later\nlater 'x y' a b") && text.contains("got\n5"), "{text}");
}

/// Its own files, and only those that its header names.
#[test]
fn modules_of_the_plugin() {
    for (name, main, module) in [
        (
            "tides.lua",
            "-- @title T\n-- @modules moon\nlog(require('moon').name(2), tostring(require('moon') == require('moon')))\nlog(select(2, pcall(require, 'other')))\nlog(select(2, pcall(require, '../../x')))",
            "local m = {}\nfunction m.name(n) return 'moon ' .. n end\nreturn m",
        ),
        (
            "tides.js",
            "// @title T\n// @modules moon\nlog(require('moon').name(2), String(require('moon') === require('moon')));\nfor (const n of ['other', '../../x']) try { require(n) } catch (e) { log(e.message) }",
            "exports.name = n => 'moon ' + n;",
        ),
    ] {
        let l = Launcher::new(folder(), Http::default());
        let folder = l.dir.join("launcher/plugins/tides/modules");
        std::fs::create_dir_all(&folder).unwrap();
        let ending = name.split('.').nth(1).unwrap();
        for file in ["moon", "other"] {
            std::fs::write(folder.join(format!("{file}.{ending}")), module).unwrap();
        }
        install(&l, name, main);
        l.text("plugin allow tides");
        let text = l.text("tides");
        assert!(text.starts_with("moon 2\ntrue\nno module named 'other'") && text.contains("no module named '../../x'"), "{name}: {text}");
    }
}

/// The limits are those of every plugin, and each run has its own memory.
#[test]
fn a_run_can_not_go_on_or_grow_for_ever() {
    let source = "-- @title Heavy\nif args[1] == 'loop' then while true do pcall(function() while true do end end) end end\n\
        if args[1] == 'eat' then local t = {} while true do t[#t + 1] = ('x'):rep(1000000) end end\n\
        if args[1] == 'deep' then local t = {} t.t = t page.log(t) end\n\
        if args[1] == 'load' then log(tostring(load('\\27Lua')) .. tostring(io) .. tostring(debug) .. tostring(package) .. tostring(os.execute) .. tostring(os.getenv)) return end\n\
        x = (x or 0) + 1\nlocal keep = ('x'):rep(30000000)\nlog(x)";
    let l = Launcher::with(folder(), Http::default(), common::worker(), std::time::Duration::from_millis(400));
    install(&l, "heavy.lua", source);
    l.text("plugin allow heavy");
    assert!(l.error("heavy loop").contains("took longer than"));
    // With the usual time: a busy computer needs more than 400 ms for 64 MB.
    let l = allowed("heavy.lua", source, Http::default());
    let error = l.error("heavy eat");
    assert!(error.contains("memory"), "{error}");
    assert!(l.error("heavy deep").contains("nested too deeply"));
    assert_eq!(l.text("heavy load"), "nilnilnilnilnilnil");
    // Each run starts from nothing, with room for 30 MB of its own.
    for _ in 0..5 {
        assert_eq!(l.text("heavy"), "1");
    }
}

/// An error of the plugin alone would be a riddle when the reason is that this isn't a phone.
#[test]
fn an_error_says_what_is_not_here() {
    let source = "-- @title Days\nlocal days = device.unlocks(7)\nlog(days[7] .. ' ' .. days[6])";
    let error = allowed("days.lua", source, Http::default()).error("days");
    assert!(
        error.starts_with("Days: days.lua:3: ")
            && error.ends_with(". device.unlocks doesn't work here: a computer doesn't count how often it is unlocked"),
        "{error}"
    );
}

/// Its own name for the browser is left out, however it asks. Such a request isn't refused.
#[test]
fn a_user_agent_is_left_out() {
    let source = "// @title Asks\n// @uses internet\nconst own = { 'User-Agent': 'one', Accept: 'text/plain' }, url = 'https://example.org/';\n\
        log((await http.get(url, own)).body + (await http.request({ url, headers: { 'user-agent': 'two' }, method: 'POST', body: 'x' })).body)";
    let (web, http) = Web::start("hello ");
    assert_eq!(allowed("asks.js", source, http).text("asks").trim(), "hello hello");
    assert_eq!(web.count("/"), 2);
}

/// On some computers asking for the time is a system call. See `the_time` in hostile.rs.
#[test]
fn dates_in_javascript() {
    let source = "// @title When\nlog(`${new Date(2026, 11, 24, 18, 30).getHours()} ${Date.now() > 1.7e12} ${fmt.day(Date.now() / 1000)}`)";
    assert_eq!(allowed("when.js", source, Http::default()).text("when"), "18 true Today");
}

/// The user's own lists come with the numbers, the order and the fields that Kolahal's plugins expect.
#[test]
fn the_lists_of_the_user() {
    let l = Launcher::among(vec![Arc::new(Desk)], folder(), Http::default());
    let source = "-- @title Day\n-- @uses todos, notes, reminders, calendar, feeds, add\n
local id = todos.add('Buy tea', { due = os.time(), allDay = true, tags = { 'home' } })
todos.add('Later')
todos.add('First', { pinned = true, description = 'or second' })
notes.add('text', { title = 'Title' })
notes.add('top', { pinned = true })
log('added', math.type(math.floor(id)) .. ' ' .. math.floor(reminders.add('Tea', os.time() + 60)))
log('ticked', tostring(todos.setDone(tostring(math.floor(id)), true)) .. ' ' .. tostring(todos.setDone(id, true)) .. ' ' .. tostring(todos.setDone(999, true)))
for _, t in ipairs(todos.list()) do log('todo', t.text .. ' ' .. tostring(t.done) .. ' ' .. tostring(t.allDay) .. ' ' .. #t.tags) end
for _, n in ipairs(notes.list()) do log('note', n.text:gsub('\\n', '/') .. ' ' .. math.floor(os.time() - n.created) // 60) end
for _, r in ipairs(reminders.list()) do log('reminder', r.text .. ' ' .. tostring(r.repeats) .. ' ' .. math.floor(r.id) % 1) end
for _, e in ipairs(calendar.events()) do log('event', e.title .. ' ' .. tostring(e.allDay) .. ' ' .. tostring(e.ends > e.starts)) end
log('unread', #feeds.unread())
log('battery', device.battery().level .. ' ' .. device.network())";
    install(&l, "day.lua", source);
    for ours in ["todo", "notes", "feeds"] {
        l.text(&format!("plugin add {ours}"));
        l.text(&format!("plugin allow {ours}"));
    }
    let info = l.text("plugin info day");
    assert!(info.contains("Your lists") && info.contains("All of this is private"), "{info}");
    l.text("plugin allow day");
    let text = l.text("day").replace('\n', " ").replace(".0", "");
    for part in [
        "added integer 9",
        "ticked true false false",
        "todo First – or second false nil 0 todo Later false nil 0 todo Day (plugin): Buy tea true true 1",
        "note top 0 note Title/text 0",
        "reminder Take out the bins every week 0 reminder Call Ada nil 0",
        "event Fair true true event Meeting false true",
        "unread 0",
        "battery 64 eth",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("Far away"), "{text}");
}

/// A screen of characters: `start`, frames, keys and the end.
#[test]
fn a_screen_of_its_own() {
    for (name, source) in [
        (
            "rain.lua",
            "-- @title Rain\n-- @uses tty\nlocal n = 0\ntty.screen { fps = 20, start = function(g) g:put(1, 0, 'hello', 'accent') end,\n  frame = function(g, t, dt) n = n + 1 g.put(0, 1, 'frame ' .. (n > 2 and 'more' or n), { color = 'good', bold = true }) end,\n  key = function(k) log('key ' .. k) if k == 'q' then return false end end, stop = function() store.set('end', 'yes') end }",
        ),
        (
            "rain.js",
            "// @title Rain\n// @uses tty\ntty.screen({ fps: 20, n: 0, start(g) { g.put(1, 0, 'hello', 'accent') },\n  frame(g, t, dt) { this.n++; g.put(0, 1, 'frame ' + (this.n > 2 ? 'more' : this.n), { color: 'good', bold: true }) },\n  key(k) { log('key ' + k); return k !== 'q' }, stop() { store.set('end', 'yes') } });",
        ),
    ] {
        let l = allowed(name, source, Http::default());
        l.engine.opened(); // No frames while nobody sees them.
        l.engine.submit("rain").unwrap();
        let p = page(&l);
        assert_eq!((p.title.as_str(), words(&p)[1].trim_end()), ("Rain", " hello"), "{name}");
        l.wait(|e| match e {
            Event::Card { card, .. } => matches!(&card.body, Body::Grid(g) if g[1].text().starts_with("frame more")).then_some(()),
            _ => None,
        });
        // What it writes meanwhile goes to an entry for each event, and the page stays as it is.
        for key in ["x", "q"] {
            l.engine.page_event(&p, PageEvent::Key(key.into()));
            l.wait(|e| match e {
                Event::Page(p) => panic!("{name}: {:?}", words(p)),
                Event::Entry(e) => (e.text() == format!("key {key}")).then_some(()),
                _ => None,
            });
        }
        l.wait(|e| matches!(e, Event::ClosePage { .. }).then_some(()));
    }
}

/// What the header doesn't say is refused with a line that names it, whoever calls.
#[test]
fn what_the_header_does_not_say() {
    // The call, and the line that is missing.
    let calls = [
        ("clipboard.set('x')", "uses clipboard"),
        ("http.get('https://example.org')", "uses internet"),
        ("files.list()", "uses files"),
        ("schedule.at(5)", "uses schedule"),
        ("todos.list()", "uses todos"),
        ("reminders.add('x', 5)", "uses add"),
        ("launcher.run('date')", "uses commands"),
        ("tty.screen(screen)", "uses tty"),
        ("secrets.get('API_KEY')", "secret API_KEY <website>"),
    ];
    let lua = "local screen = { start = print }
        local calls = { function() CALLS end }
        local f = calls[tonumber(args[1])]
        if args[2] == 'inside' then f = coroutine.wrap(f) end
        f()";
    let list = calls.map(|c| c.0).join(" end, function() ");
    let l = allowed("tides.lua", &format!("-- @title Tides\n{}", lua.replace("CALLS", &list)), Http::default());
    let list: Vec<String> = calls.iter().map(|c| format!("() => {}", c.0)).collect();
    let js = format!(
        "// @title Wind\nconst screen = {{ start() {{}} }};\nconst f = [{}][args[0] - 1];\nif (args[1] === 'inside') await Promise.resolve().then(f); else await f();",
        list.join(", ")
    );
    install(&l, "wind.js", &js);
    l.text("plugin allow wind");
    for (i, (call, line)) in calls.iter().enumerate() {
        for (plugin, mark) in [("tides", "--"), ("wind", "//")] {
            for how in ["", " inside"] {
                let e = l.error(&format!("{plugin} {}{how}", i + 1));
                assert!(e.contains(&format!("needs a `{mark} @{line}` line")), "{plugin} {call}{how}: {e}");
            }
        }
    }
    // Its timer runs as soon as the user agreed.
    let l = allowed("clock.lua", "-- @title Clock\n-- @every 1h\nif event then clipboard.set('x') end", Http::default());
    let by_itself = |e: &Event| match e {
        Event::Entry(e) => Some(e.state.clone()).filter(|s| matches!(s, State::Failed(_))),
        _ => None,
    };
    let e = l.wait(by_itself);
    assert!(matches!(&e, State::Failed(e) if e.contains("clipboard.set needs a `-- @uses clipboard` line")), "{e:?}");
}

/// A header without `@connects` may ask every website. That is no computer at home, whatever its name is.
#[test]
fn nobody_gets_into_the_home_network() {
    let source = "-- @title Tides\n-- @uses internet\nreturn http.get(args[1]).body";
    let home = ["127.0.0.1:443", "[::1]:443", "192.168.1.1:443"].map(|a| a.parse().unwrap()).to_vec();
    let l = allowed("tides.lua", source, Http::with_addresses(home));
    let info = l.text("plugin info tides");
    assert!(info.contains("Any website") && info.contains("It can't reach computers in your own network"), "{info}");
    for (address, why) in [
        ("https://127.0.0.1/", "is a number"),
        ("https://[::1]/", "is a number"),
        ("https://192.168.1.1/", "is a number"),
        ("https://2130706433/", "is a number"),
        ("https://printer.example.org/", "is an address in the local network"),
        ("https://localhost/", "local network"),
        ("http://example.org/", "is not https"),
    ] {
        let e = l.error(&format!("tides {address}"));
        assert!(e.contains(why), "{address}: {e}");
    }
}

/// The plugin's own database, in both languages.
#[test]
fn the_database() {
    let lua = "-- @title Tides
        db.exec('CREATE TABLE IF NOT EXISTS t (day TEXT, high REAL)')
        db.batch('INSERT INTO t VALUES (?, ?)', { { 'Mon', 1.5 }, { 'Tue' } })
        local ok = pcall(db.transaction, function() db.exec('DELETE FROM t') error('no') end)
        local sum = db.transaction(function() return db.exec('UPDATE t SET high = 2 WHERE day = ?', { 'Mon' }).changes end)
        local rows = db.query('SELECT * FROM t ORDER BY day')
        return tostring(ok) .. ' ' .. sum .. ' ' .. #rows .. ' ' .. rows[1].high .. ' ' .. tostring(rows[2].high) .. ' ' .. tostring(db.size() > 0)";
    let js = "// @title Wind
        db.exec('CREATE TABLE IF NOT EXISTS t (day TEXT, high REAL)');
        db.batch('INSERT INTO t VALUES (?, ?)', [['Mon', 1.5], ['Tue', null]]);
        let ok = true;
        try { db.transaction(() => { db.exec('DELETE FROM t'); throw new Error('no'); }); } catch (e) { ok = false; }
        const sum = db.transaction(() => db.exec('UPDATE t SET high = 2 WHERE day = ?', ['Mon']).changes);
        const rows = db.query('SELECT * FROM t ORDER BY day');
        return [ok, sum, rows.length, rows[0].high, rows[1].high, db.size() > 0].join(' ');";
    let l = allowed("tides.lua", lua, Http::default());
    assert_eq!(l.text("tides"), "false 1 2 2.0 nil true");
    let l = allowed("wind.js", js, Http::default());
    assert_eq!(l.text("wind"), "false 1 2 2  true");
}

/// Nothing in a description can do harm: it is an error, or cut.
#[test]
fn hostile_descriptions() {
    let source = r##"// @title Odd
const cards = [
  { kind: "stat" }, { kind: "stat", value: { a: 1 }, points: ["x", null, 1e308, NaN], more: 5, progress: "a" },
  { kind: "list", items: Array(5000).fill({ title: "x".repeat(5000), menu: Array(50).fill({ label: "m", args: "x" }) }) },
  { kind: "chart", points: Array(9999).fill(1), labels: 7, marks: [{ at: -5 }, { at: 1e99 }], goal: { value: "x" } }, { kind: "chart", style: "dots", points: Array(60).fill(1), last: "x" },
  { kind: "progress", items: [{ value: 1, max: 0 }] }, { kind: "progress", stages: ["a"], stage: -1 }, { kind: "progress", min: 5, max: 5, value: 5 },
  { kind: "countdown", to: 1e300 }, { kind: "countdown", since: -1e300, style: "clock" }, { kind: "sky", rises: 1e18, sets: -1e18, phases: [{ at: 1e300 }] },
  { kind: "clock", zones: [{ zone: "../../etc/passwd" }] }, { kind: "agenda", events: [{ starts: -1e300, ends: 1e300 }, {}], days: 1e9 },
  { kind: "versus", sides: 4, score: "–––" }, { kind: "share", items: [{ value: -1 }, { value: 1 }] }, { kind: "trip", from: {}, to: { at: 5 } }, { kind: "counter", value: 1e300, step: 1e300, tap: { args: "x" } },
  { kind: "deck", items: [{ back: "x" }] }, { kind: "terminal", lines: Array(999).fill("y".repeat(9999)) }, { kind: "table", rows: Array(9999).fill(Array(99).fill("z")) }, { kind: "sky" }, { kind: "tiles" }, { kind: "nothing" },
  { kind: "text", text: "\u001b[31mred \u{10F120}open \u{10F119}1,2,3\u{10F114}" }, { kind: "image" }, { kind: "web", html: "<b>" }, { kind: "shader" }, { kind: "code", value: 5 }, { kind: "columns", items: [{ level: "x" }] },
];
const i = Number(args[0]);
if (args[0] === "count") return cards.length;
page.show({ title: "Card \u001b[2J " + i, cards: [cards[i]], buttons: Array(99).fill(0).map((_, n) => ({ label: "b" + n, args: "x" })), views: [{ label: "v", args: "" }] });
"##;
    let l = allowed("odd.js", source, Http::default());
    let count: usize = l.text("odd count").parse().unwrap();
    for i in 0..count {
        let id = l.engine.submit(&format!("gui odd {i}")).unwrap();
        let shown = l.wait(|e| match e {
            Event::Page(page) => Some(Ok(words(page))),
            Event::Entry(e) if e.id == id && matches!(e.state, State::Failed(_)) => Some(Err(e.state.clone())),
            _ => None,
        });
        match shown {
            Ok(words) => {
                assert!(words.len() < 3000 && words.iter().all(|w| !w.contains('\u{1b}') && !w.contains('\u{10F120}')), "{i}: {words:?}")
            }
            Err(State::Failed(e)) => {
                assert!(["card", "zone", "page", "this is too large"].iter().any(|w| e.contains(w)), "{i}: {e}")
            }
            _ => unreachable!(),
        }
        assert!(l.text("odd count").parse::<usize>().is_ok(), "{i}");
    }
}

// ---------- the real ones ----------

/// Runs every plugin of a folder, with invented answers from the web, and writes down what came of it. By hand:
/// `KOLAHAL_SCRIPTS=<folder> KOLAHAL_ANSWERS=<file> cargo test -p launcher-worker --test kolahal -- --ignored --nocapture`.
/// The file is JSON: a part of an address, and the answer. `KOLAHAL_STEPS` is another one, with what to do with each plugin:
/// `{"tides": ["tides Rome", "gui tides", {"tap": "Next"}, {"submit": {"place": "Rome"}}, {"key": "q"}]}`, else its command and its page.
/// Nothing of those plugins is in this repository.
#[test]
#[ignore = "needs a copy of Kolahal's plugins"]
fn every_plugin_of_a_folder() {
    let read = |name: &str| {
        let file = std::env::var_os(name)?;
        Some(serde_json::from_str::<Value>(&std::fs::read_to_string(file).unwrap()).unwrap())
    };
    let from = std::env::var_os("KOLAHAL_SCRIPTS").expect("KOLAHAL_SCRIPTS");
    let answers = read("KOLAHAL_ANSWERS").unwrap_or_default();
    let said = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    let answers: Vec<_> = answers.as_array().into_iter().flatten().map(|a| (said(&a[0]), said(&a[1]))).collect();
    let steps = read("KOLAHAL_STEPS").unwrap_or_default();
    let only = std::env::var("KOLAHAL_ONLY").unwrap_or_default();
    let mut names: Vec<String> = std::fs::read_dir(&from).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    names.sort();
    for name in names.iter().filter(|n| only.is_empty() || only.split(',').any(|o| o == *n)) {
        let l = Launcher::among(vec![Arc::new(Desk)], folder(), answering(answers.clone()));
        l.engine.opened();
        let from = Path::new(&from).join(name);
        let mut files = BTreeMap::new();
        for ending in ["lua", "js"] {
            if let Ok(text) = std::fs::read_to_string(from.join(format!("{name}.{ending}"))) {
                files.insert(format!("{name}.{ending}"), text);
            }
        }
        println!("\n===== {name}");
        let id = match launcher_plugins::kolahal::prepare(name, &mut files) {
            Ok(m) => m.id,
            Err(e) => {
                println!("NOT READ: {e}");
                continue;
            }
        };
        copy(&from, &l.dir.join("launcher/plugins").join(&id));
        l.run("plugin reload");
        println!("{}", l.run(&format!("plugin info {id}")).text());
        println!("--- {}", l.run(&format!("plugin allow {id}")).text());
        let usual = vec![json!(id), json!(format!("gui {id}"))];
        let mut seen = (None, None);
        // FOLDER in a line is an empty folder, which it may be allowed to use.
        let own = l.dir.join("kept");
        std::fs::create_dir_all(&own).unwrap();
        for one in steps[name].as_array().unwrap_or(&usual) {
            println!("--- {one}");
            let line = one.as_str().map(|s| json!(s.replace("FOLDER", own.to_str().unwrap())));
            step(&l, &mut seen, line.as_ref().unwrap_or(one));
        }
        for f in std::fs::read_dir(&own).unwrap().flatten() {
            println!("--- the file {:?}\n{}", f.file_name(), std::fs::read_to_string(f.path()).unwrap_or_default());
        }
        // How much of the 5 seconds each run took.
        println!("--- its own log\n{}", l.run(&format!("plugin log {id}")).text());
    }
}

/// Does it, and prints what came of it. `{"do": "Show"}` is Enter on a row of the entry before, `{"wait": 3}`: what comes in 3 seconds, and the last picture of a page that moves.
fn step(l: &Launcher, (page, entry): &mut (Option<Page>, Option<Entry>), what: &Value) {
    let start = Instant::now();
    let line = what.as_str().map(|line| l.engine.submit(line).unwrap());
    let (wait, mut cards) = (what["wait"].as_u64(), (0, None));
    if let Some(label) = what["do"].as_str() {
        let all = entry.as_ref().map(rows).unwrap_or_default();
        let labels = || {
            all.iter()
                .map(|r| format!("{} / {} [{}]", r.title, r.subtitle, r.more.iter().map(|m| m.0.as_str()).collect::<Vec<_>>().join(", ")))
        };
        let Some(row) = all.iter().find(|r| r.title.contains(label) || r.subtitle.contains(label)) else {
            return println!("NOT IN THE LOG, there is: {}", labels().collect::<Vec<_>>().join(" | "));
        };
        l.activate(row);
    } else if line.is_none() && wait.is_none() {
        let Some(p) = &*page else { return println!("NO PAGE") };
        let Some(event) = event(p, what) else { return println!("NOT ON THE PAGE") };
        l.engine.page_event(p, event);
    }
    // A line has an end. After a tap nothing says so when nothing happens.
    let end = start + Duration::from_secs(wait.unwrap_or(if line.is_some() { 60 } else { 2 }));
    while Instant::now() < end {
        let Ok(e) = l.events.try_recv() else {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        let after = start.elapsed();
        match e {
            Event::Page(p) => {
                println!("PAGE after {after:?}: {}", words(&p).join("\n  "));
                *page = Some(Page::clone(&p));
                if line.is_none() && wait.is_none() {
                    return;
                }
            }
            Event::ClosePage { .. } => {
                println!("THE PAGE CLOSES");
                *page = None;
            }
            Event::Entry(e) if e.state != State::Running => {
                println!("{:?} after {after:?}\n{}", e.state, e.text());
                *entry = Some(Entry::clone(&e));
                if line == Some(e.id) {
                    return;
                }
            }
            Event::Card { card, .. } if wait.is_some() => cards = (cards.0 + 1, Some(card)),
            Event::Entry(_) | Event::Card { .. } | Event::Lines { .. } | Event::Config(_) | Event::Results { .. } => {}
            other => println!("{other:?}"),
        }
    }
    if let (n, Some(card)) = cards {
        let last = Page { cards: vec![card], ..Page::default() };
        println!("{n} new cards. The last one:{}", words(&last).join("\n  "));
    }
}
fn untouched(input: &Input) -> Value {
    match input {
        Input::Text { value, .. } | Input::Choice { value, .. } => json!(value),
        Input::Date(v) | Input::Folder(v) | Input::File(v) => json!(v),
        Input::Switch(on) => json!(on),
        Input::Slider { value, .. } => json!(value),
        Input::Secret { .. } => json!(""),
    }
}
fn event(p: &Page, what: &Value) -> Option<PageEvent> {
    if let Some(values) = what["submit"].as_object() {
        // As the window does it: all fields, and what nobody touched as it was.
        return p.cards.iter().find_map(|c| {
            let Body::Form { fields, .. } = &c.body else { return None };
            let mut all: BTreeMap<String, Value> = fields.iter().map(|f| (f.id.clone(), untouched(&f.input))).collect();
            all.extend(values.clone());
            Some(PageEvent::Submit { card: c.id.clone(), values: all })
        });
    }
    if let Some(key) = what["key"].as_str() {
        return Some(PageEvent::Key(key.into()));
    }
    // A button, a tab, a row, or “row/button”.
    let label = what["tap"].as_str()?;
    if let Some(b) = buttons(p).into_iter().find(|b| b.label == label) {
        return Some(PageEvent::Button(b.id.clone()));
    }
    if let Some(i) = p.tabs.iter().position(|t| t == label) {
        return Some(PageEvent::Tab(i));
    }
    let (title, button) = label.split_once('/').map_or((label, None), |(t, b)| (t, Some(b)));
    p.cards.iter().find_map(|c| {
        let Body::List { rows, .. } = &c.body else { return None };
        let r = rows.iter().find(|r| r.title.contains(title))?;
        let button = match button {
            Some(b) => Some(r.buttons.iter().find(|r| r.label == b)?.id.clone()),
            None => None,
        };
        Some(PageEvent::Row { card: c.id.clone(), row: r.id.clone(), button })
    })
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

/// A web server that gives the first answer whose words are in the address.
fn answering(answers: Vec<(String, String)>) -> Http {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let answers = Arc::new(answers);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answers = answers.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut line) = (String::new(), String::new());
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    head += &std::mem::take(&mut line);
                }
                let length = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let field =
                    |name: &str| head.lines().find_map(|l| l.to_lowercase().strip_prefix(name).map(String::from)).unwrap_or_default();
                let url = format!("{}{}", field("host: "), head.split(' ').nth(1).unwrap_or_default());
                let found = answers.iter().find(|(part, _)| url.contains(&part.to_lowercase()) || url.contains(part.as_str()));
                println!("  web: {} {url} {}", head.split(' ').next().unwrap_or_default(), if found.is_some() { "" } else { "NO ANSWER" });
                // The keys are invented too, so that they can be shown.
                let keys = ["authorization", "x-api-key", "x-goog-api-key"];
                let is_key = |l: &&str| l.split(':').next().is_some_and(|n| keys.contains(&n.to_lowercase().as_str()));
                head.lines().filter(is_key).for_each(|l| println!("  with {l}"));
                let (status, text) = found.map_or(("404 Not Found", ""), |a| ("200 OK", a.1.as_str()));
                // A picture is written as numbers.
                let two = |s: &[u8]| u8::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok();
                let body = text.strip_prefix("hex:").map_or(text.into(), |h| h.as_bytes().chunks(2).filter_map(two).collect::<Vec<u8>>());
                let _ = write!(&stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = (&stream).write_all(&body);
            });
        }
    });
    Http::with_server(at)
}
