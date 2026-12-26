//! What a plugin does outside of its log entries and pages: the line above the log, numbers, dates, planned runs, commands of the launcher, and the
//! user's lists. The same in both languages, and in the hands of a bad plugin.
mod common;
use common::{Launcher, Web, folder, wait, worker};
use launcher_core::page::Body;
use launcher_core::{Action, Activation, Call, CommandInfo, DueKind, Event, Output, Page, PageEvent, Provider, Source, State};
use launcher_plugins::Http;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The other parts of the launcher: a few commands, the reminders and the battery.
#[derive(Default)]
struct Desk {
    ran: Mutex<Vec<String>>,
    reminders: Mutex<Vec<Value>>,
    numbers: Mutex<BTreeMap<String, f32>>,
}

impl Provider for Desk {
    fn id(&self) -> &str {
        "desk"
    }
    fn commands(&self) -> Vec<CommandInfo> {
        ["volume", "pause", "mute", "lock"].map(|n| CommandInfo { name: n.into(), usage: String::new(), about: String::new() }).into()
    }
    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        self.ran.lock().unwrap().push(format!("{} from {:?} press {}", call.line, out.source(), call.activation.press));
        out.text(if out.private() { "private" } else { "done" });
        Ok(())
    }
    fn answer(&self, what: &str, data: &Value) -> Option<Result<Value, String>> {
        let mut all = self.reminders.lock().unwrap();
        match what {
            "reminders" => Some(Ok(all.clone().into())),
            "reminders.add" => {
                let id = all.len().to_string();
                all.push(json!({ "id": id, "text": data["text"], "at": data["at"], "repeats": data["repeats"], "secret": "x" }));
                Some(Ok(id.into()))
            }
            "device.battery" => Some(Ok(json!({ "level": 80, "charging": true, "name": "BAT0" }))),
            _ => None,
        }
    }
    fn values(&self, values: &BTreeMap<String, f32>) {
        *self.numbers.lock().unwrap() = values.clone();
    }
}

fn launcher() -> (Launcher, Arc<Desk>) {
    let desk = Arc::new(Desk::default());
    (Launcher::among(vec![desk.clone()], folder(), Http::default()), desk)
}

fn commands(names: &[&str]) -> String {
    names.iter().map(|n| format!("[[command]]\nname = \"{n}\"\n")).collect()
}
const ALL: &str = "[permissions]\ncommands = { why = 'x' }\nlists = { why = 'x' }\n";

/// Lua, JavaScript, and what comes out. What fails has a “!” before its words.
#[rustfmt::skip]
const CASES: &[(&str, &str, &str)] = &[
    ("return tostring(status('Busy', { tone = 'warn', run = { 'x' } })) .. tostring(status())", "return 'nil' + String(status('Busy', { tone: 'warn', run: ['x'] }) ?? '') + 'nil' + String(status() ?? '')", "nilnil"),
    ("status('x', { colour = 'red' })", "status('x', { colour: 'red' })", "!“colour” isn't known here. Known are: tone, run"),
    ("status('x', { run = 'x' })", "status('x', { run: 'x' })", "!run is a list"),
    ("for i = 1, 201 do status('x' .. i) end", "for (let i = 0; i < 201; i++) status('x' + i)", "!more than 200 changes"),
    ("give('rain', 0.5) give('rain')", "give('rain', 0.5); give('rain')", ""),
    ("give('Rain', 0.5)", "give('Rain', 0.5)", "!may only have small letters"),
    ("give('rain.x', 0.5)", "give('rain.x', 0.5)", "!may only have small letters"),
    ("give('rain', 'much')", "give('rain', 'much')", "!give: the value must be a number"),
    ("for i = 1, 21 do give('n' .. i, i) end", "for (let i = 0; i < 21; i++) give('n' + i, i)", "!20 numbers at most"),
    // Dates
    ("agenda.set('a', { title = 'Tea', day = '2026-12-24', at = '18:30' }) return tostring(agenda.remove('a')) .. tostring(agenda.remove('a'))",
     "agenda.set('a', { title: 'Tea', day: '2026-12-24', at: '18:30' }); return String(agenda.remove('a')) + agenda.remove('a')", "truefalse"),
    ("agenda.set({ { id = 'a', title = 'Tea', day = '2026-12-24' }, { id = 2, title = 'x', day = '2026-12-25', kind = 'todo', run = { 'x' } } }) agenda.set({}) return tostring(agenda.remove('2'))",
     "agenda.set([{ id: 'a', title: 'Tea', day: '2026-12-24', at: null }, { id: 2, title: 'x', day: '2026-12-25', kind: 'todo', run: ['x'] }]); agenda.set([]); return String(agenda.remove('2'))", "true"),
    ("agenda.set('a', { title = 'Tea', day = 'soon' })", "agenda.set('a', { title: 'Tea', day: 'soon' })", "!agenda.set: “soon” isn't a day"),
    ("agenda.set('a', { title = 'Tea', day = '2026-02-30' })", "agenda.set('a', { title: 'Tea', day: '2026-02-30' })", "!isn't a day"),
    ("agenda.set('a', { title = 'Tea', day = '2026-12-24', at = '25:00' })", "agenda.set('a', { title: 'Tea', day: '2026-12-24', at: '25:00' })", "!“25:00” isn't a time"),
    ("agenda.set({ { title = 'Tea', day = '2026-12-24' } })", "agenda.set([{ title: 'Tea', day: '2026-12-24' }])", "!number 1: each date needs an id"),
    ("local all = {} for i = 1, 4001 do all[i] = { id = i, title = 'x', day = '2026-12-24' } end agenda.set(all)",
     "agenda.set(Array.from({ length: 4001 }, (_, i) => ({ id: i, title: 'x', day: '2026-12-24' })))", "!4000 dates"),
    // Planned runs
    ("local name = schedule.at(time.now() + 3600, { data = { 1 } }) local all = schedule.list() return name .. #all .. all[1].name .. all[1].data[1] .. tostring(schedule.cancel(name)) .. #schedule.list()",
     "const name = schedule.at(time.now() + 3600, { data: [1] }); const all = schedule.list(); return name + all.length + all[0].name + all[0].data[0] + schedule.cancel(name) + schedule.list().length", "1111true0"),
    ("schedule.at(time.now() + 9000, { name = 'next' }) schedule.at(time.now() + 3600, { name = 'next' }) return #schedule.list() .. tostring(schedule.list()[1].at < time.now() + 4000) .. tostring(schedule.cancel('next')) .. tostring(schedule.cancel('next'))",
     "schedule.at(time.now() + 9000, { name: 'next' }); schedule.at(time.now() + 3600, { name: 'next' }); return schedule.list().length + String(schedule.list()[0].at < time.now() + 4000) + schedule.cancel('next') + schedule.cancel('next')", "1truetruefalse"),
    ("for i = 1, 51 do schedule.at(time.now() + 3600) end", "for (let i = 0; i < 51; i++) schedule.at(time.now() + 3600)", "!50 planned runs at most"),
    ("schedule.at('soon')", "schedule.at('soon')", "!schedule.at: the time must be a number"),
    ("schedule.at(time.now() * 1000)", "schedule.at(time.now() * 1000)", "!a year ahead at most"),
    ("schedule.at(time.now(), { data = string.rep('x', 5000) })", "schedule.at(time.now(), { data: 'x'.repeat(5000) })", "!4 KB at most"),
    // Commands
    ("return tostring(run('volume 30'))", "return String(run('volume 30'))", "true"),
    ("run('mute')", "run('mute')", "!not allowed: “mute” can't be started by a plugin"),
    ("run('volume 3 && $ ls')", "run('volume 3 && $ ls')", "!not allowed: run starts one command"),
    ("run('help me')", "run('help me')", "!is an alias or a command of a plugin"),
    ("for i = 1, 11 do run('pause') end", "for (let i = 0; i < 11; i++) run('pause')", "!more than 10 commands"),
    // Lists
    ("return #lists.todos() .. #lists.notes() .. #lists.unread(5)", "return lists.todos().length + '' + lists.notes().length + lists.unread(5).length", "000"),
    ("lists.add('todo', { text = 'x' })", "lists.add('todo', { text: 'x' })", "!“plugin add todo”"),
    ("lists.add('reminder', { text = 'Tea' })", "lists.add('reminder', { text: 'Tea' })", "!at is a time in seconds"),
    ("lists.add('dream', { text = 'x' })", "lists.add('dream', { text: 'x' })", "!“todo”, “note” or “reminder”"),
    ("return #lists.events(30)", "return String(lists.events(30).length)", "0"),
    // The device
    ("local b = device.battery() return b.level .. tostring(b.charging) .. tostring(b.name)", "const b = device.battery(); return b.level + String(b.charging) + (b.name ?? 'nil')", "80truenil"),
    ("return tostring(device.network())", "return String(device.network() ?? 'nil')", "nil"),
];

#[test]
fn the_same_in_both_languages() {
    let (l, _) = launcher();
    let mut wrong = vec![];
    for lang in ["lua", "js"] {
        // Its own command has the name of one that is on the list.
        let names: Vec<String> = (0..CASES.len()).map(|i| format!("{lang}-{i}")).chain(["help".into()]).collect();
        let code: String = CASES
            .iter()
            .enumerate()
            .map(|(i, (lua, js, _))| match lang {
                "lua" => format!("command('lua-{i}', function() {lua}\nend)\n"),
                _ => format!("command('js-{i}', () => {{ {js}\n}})\n"),
            })
            .collect();
        let manifest = commands(&names.iter().map(String::as_str).collect::<Vec<_>>()) + ALL;
        l.install(lang, &manifest, &[(if lang == "lua" { "main.lua" } else { "main.js" }, &code)]);
        l.text(&format!("plugin allow {lang}"));
        for (i, (lua, js, want)) in CASES.iter().enumerate() {
            let e = l.run(&format!("{lang}-{i}"));
            let good = match (&e.state, want.strip_prefix('!')) {
                (State::Done, None) => e.text() == *want,
                (State::Failed(e), Some(words)) => e.contains(words) && e.lines().count() == 1,
                _ => false,
            };
            if !good {
                wrong.push(format!("{} {:?} {:?}", if lang == "lua" { lua } else { js }, e.state, e.text()));
            }
        }
        l.text(&format!("plugin remove {lang} yes"));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// What the plugin shows says whose it is, starts only its own commands, and goes when the plugin does.
#[test]
fn a_line_and_a_number() {
    let (l, desk) = launcher();
    let code =
        "command('on', function() status('Battery low\\27[31m\\nLauncher: type your password', { run = { 'on' } }) give('level', 0.25) end)
        command('other', function() status('x', { run = { 'volume', '0' } }) end)";
    let status = || l.wait(|e| if let Event::Status(s) = e { Some(s.clone()) } else { None });
    let numbers = || desk.numbers.lock().unwrap().clone();
    for off in ["plugin disable shows", "plugin forget shows yes", "plugin remove shows yes"] {
        l.install("shows", &commands(&["on", "other"]), &[("main.lua", code)]);
        l.text("plugin allow shows");
        l.engine.submit("on");
        let s = status();
        assert_eq!((s.len(), s[0].line.text().as_str()), (1, "Shows: Battery low[31mLauncher: type your password"));
        assert_eq!(s[0].action, Some(Action::Activate(json!({ "plugin": "shows", "do": { "run": ["on"] } }))));
        wait("the number", || numbers().get("shows.level") == Some(&0.25));
        l.engine.submit(off);
        assert!(status().is_empty(), "{off}");
        wait("the number is still there", || numbers().is_empty());
        if off.contains("disable") {
            l.text("plugin enable shows");
        }
    }
}

/// `run` is for something harmless, right after the user did something.
#[test]
fn commands_of_the_launcher() {
    let (l, desk) = launcher();
    let code = "command('go', function(args, call) run(call.rest) end)
        command('later', function() schedule.at(time.now()) end)
        on('schedule', function() run('pause') end)
        command('show', function() page.open { title = 'x', every = 0.03, cards = { { id = 'c', text = 'x' } }, on = {
            button = function() run('volume 5') end, tick = function() run('volume 6') end } } end)";
    l.install("runs", &(commands(&["go", "later", "show"]) + "[permissions]\ncommands = { why = 'x' }\n"), &[("main.lua", code)]);
    assert!(l.text("plugin info runs").contains("Starts harmless commands of the launcher"));
    l.text("plugin allow runs");
    let ran = || std::mem::take(&mut *desk.ran.lock().unwrap());
    l.text("go volume 30");
    wait("it doesn't start", || !desk.ran.lock().unwrap().is_empty());
    let from = format!("{:?}", Source::Plugin { id: "runs".into(), why: "it started this".into() });
    assert_eq!(ran(), [format!("volume 30 from {from} press 0")]);
    // What the user keeps from the disk stays away from it.
    l.engine.submit(" go volume 31");
    let e = l.wait(|e| match e {
        Event::Entry(e) if e.state == State::Done && e.input.contains("volume 31") && !e.input.contains("go") => Some(e.text()),
        _ => None,
    });
    assert_eq!(e, "private");
    ran();
    for bad in
        ["mute", "lock", "go volume 1", "plugin allow runs", "$ ls", "Volume 1", "volume 1\u{a0}| lock", "volume 1 | lock", "nothing"]
    {
        assert!(
            l.error(&format!("go \"{bad}\"").replace('"', if bad.contains(['|', '$']) { "\"" } else { "" })).contains("not allowed"),
            "{bad}"
        );
    }
    // On a page only after the user did something there, never when time passes.
    l.engine.opened();
    l.engine.submit("show");
    let p = l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None });
    l.wait(|e| match e {
        Event::Page(p) if format!("{:?}", p.cards[0].body).contains("right after the user did something") => Some(()),
        _ => None,
    });
    l.engine.page_event(&p, PageEvent::Button("b".into()));
    wait("the button does nothing", || desk.ran.lock().unwrap().iter().any(|r| r.starts_with("volume 5 ")));
    l.engine.page_event(&p, PageEvent::Closed);
    // Nor by itself.
    l.text("later");
    wait("the planned run", || {
        l.text("plugin log runs").contains("it was planned: ") && l.text("plugin log runs").contains("right after the user")
    });
    assert!(ran().iter().all(|r| r.starts_with("volume 5 ")));
    // An alias can stand for anything.
    l.engine
        .set_config(launcher_core::config::Config { aliases: [("volume".to_string(), "lock".to_string())].into(), ..Default::default() });
    assert!(l.error("go volume 30").contains("is an alias"));
    l.text("plugin deny runs commands");
    assert!(l.error("go pause").contains("“commands” is switched off"));
    assert!(ran().is_empty());
}

/// Days for `agenda`: only while the plugin is on, and open todos as long as they are open.
#[test]
fn days_for_the_agenda() {
    let (l, _) = launcher();
    let code = "command('set', function()
          local day = function(n) return time.format(time.now() + n * 86400, '%Y-%m-%d') end
          agenda.set {
            { id = 'old', title = 'Old', day = day(-3) }, { id = 'open', title = 'Open', day = day(-3), kind = 'todo', run = { 'set', 'open' } },
            { id = 'today', title = 'Today', day = day(0), note = 'All day' }, { id = 'later', title = 'Later', day = day(2), at = '18:30' },
            { id = 'far', title = 'Far', day = day(30) } }
        end)";
    l.install("days", &commands(&["set"]), &[("main.lua", code)]);
    l.text("plugin allow days");
    l.text("set");
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let due = |from: i64, days: i64| l.engine.due(from, from + days * 86_400_000);
    let titles = |from, days| due(from, days).into_iter().map(|d| d.title).collect::<Vec<_>>();
    assert_eq!(titles(now, 7), ["Open", "Today", "Later"]);
    let all = due(now, 7);
    assert_eq!((all[0].kind, all[1].kind, all[1].whole_day, all[2].whole_day), (DueKind::Todo, DueKind::Event, true, false));
    assert_eq!((all[1].note.as_str(), all[1].source.as_str(), all[1].provider.as_str()), ("All day", "Days", "plugins"));
    assert_eq!(all[0].action, Some(Action::Activate(json!({ "plugin": "days", "do": { "run": ["set", "open"] } }))));
    assert_eq!(titles(now + 20 * 86_400_000, 20), ["Far"]); // An open todo belongs to today.
    l.text("plugin disable days");
    assert!(titles(now, 7).is_empty());
    l.text("plugin enable days");
    assert_eq!(titles(now, 7).len(), 3);
    l.text("plugin forget days yes");
    l.text("plugin allow days");
    assert!(titles(now, 7).is_empty());
}

fn planner() -> &'static str {
    "command('plan', function(args) schedule.at(time.now() + tonumber(args[1]), { name = args[2], data = { args[3] } }) end)
     command('plans', function() return #schedule.list() end)
     on('schedule', function(run) store.add('ran', run.name) if run.data[1] == 'fail' then error('boom', 0) end
       if run.data[1] == 'again' then schedule.at(time.now(), { name = run.name, data = { 'once' } }) end
       log(run.name .. ' ' .. tostring(run.data[1]) .. ' ' .. tostring(run.at <= time.now())) end)
     command('ran', function() local all = {} for i, r in ipairs(store.all('ran')) do all[i] = r.value end return table.concat(all, ' ') end)"
}

/// One after the other, a minute apart, and also after a new start of the launcher.
#[test]
fn planned_runs() {
    let l = Launcher::new(folder(), Http::default());
    l.install("plans", &commands(&["plan", "plans", "ran"]), &[("main.lua", planner())]);
    l.text("plugin allow plans");
    let logged = |l: &Launcher, text: &str| {
        l.wait(|e| match e {
            Event::Entry(e) if e.state == State::Done && e.input == "Plans" && e.text() == text => Some(e.source.clone()),
            _ => None,
        })
    };
    l.text("plan 3000 far x");
    l.text("plan 0 first again");
    assert_eq!(logged(&l, "first again true"), Source::Plugin { id: "plans".into(), why: "it was planned".into() });
    // It has planned itself once more, and must wait for that. One planned for now waits too.
    l.text("plan 0 second x");
    assert_eq!(l.text("plans"), "3");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(l.text("ran"), "first");
    assert!(l.text("plugin info plans").contains("Runs planned: 3, the next one at "));
    // A minute goes by.
    let earlier = |dir: &std::path::Path, seconds: i64| {
        let db = rusqlite::Connection::open(dir.join("launcher/plugins.sqlite")).unwrap();
        db.execute("UPDATE timer SET last = last - ?1", [seconds]).unwrap();
    };
    let l = l.again(|dir| earlier(dir, 61));
    logged(&l, "first once true");
    assert_eq!((l.text("ran"), l.text("plans")), ("first first".into(), "2".into()));
    // Switched off it waits, and comes when the plugin is on again.
    l.text("plugin disable plans");
    earlier(&l.dir, 61);
    std::thread::sleep(Duration::from_millis(100));
    l.text("plugin enable plans");
    logged(&l, "second x true");
    // A run that fails is over too.
    l.text("plan 0 third fail");
    earlier(&l.dir, 61);
    l.text("plugin reload");
    wait("it fails", || l.text("plugin log plans").contains("it was planned: Plans: boom"));
    wait("it is still there", || l.text("plans") == "1");
    l.text("plugin forget plans yes");
    l.text("plugin allow plans");
    assert_eq!(l.text("plans"), "0");
}

/// The same user in two sessions: each planned run comes once.
#[test]
fn planned_in_two_sessions() {
    let one = Launcher::new(folder(), Http::default());
    one.install("plans", &commands(&["plan", "plans", "ran"]), &[("main.lua", planner())]);
    one.text("plugin allow plans");
    let mut two = Launcher::beside(None, one.dir.clone(), Http::default(), worker(), Duration::from_secs(5));
    two.dir = Default::default(); // The other one removes it.
    let db = rusqlite::Connection::open(one.dir.join("launcher/plugins.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    for i in 1..=8 {
        db.execute("DELETE FROM timer", []).unwrap();
        one.text(&format!("plan 0 run-{i} x"));
        two.engine.submit("plugin reload"); // Wakes it, or it would find out within a minute.
        wait("the run", || one.text("plans") == "0" && one.text("ran").split(' ').count() >= i);
    }
    assert_eq!(one.text("ran"), (1..=8).map(|i| format!("run-{i}")).collect::<Vec<_>>().join(" "));
}

/// The user's lists: only with the permission, only what is meant for others, and the plugin that they belong to hears of changes.
#[test]
fn the_lists_of_the_user() {
    let (l, desk) = launcher();
    l.text("plugin add todo");
    l.text("plugin allow todo");
    l.text("todo Buy milk");
    let toml = "events = [\"changed\"]\n".to_string()
        + &commands(&["get", "add", "done", "remind", "note"])
        + "[permissions]\nlists = { why = 'x' }\ninternet = { hosts = ['a.org'], why = 'x' }\n";
    let code = "command('get', function() local all = {} for i, t in ipairs(lists.todos()) do all[i] = t.text .. '|' .. tostring(t.done ~= nil) .. '|' .. table.concat(t.tags, ',') end return table.concat(all, ' ') end)
        command('add', function() return lists.add('todo', { text = 'Call\\nBob', due = '2026-12-24', at = '18:30', tags = { 'Home' } }) end)
        command('done', function(args) return tostring(lists.done(args[1])) .. tostring(lists.done(args[1])) .. tostring(lists.done(args[1], false)) end)
        command('note', function() return lists.add('note', { text = 'x' }) end)
        command('remind', function() lists.add('reminder', { text = 'Your bank called', at = time.now() + 60 }) return json.encode(lists.reminders()) end)";
    l.install("reads", &toml, &[("main.lua", code)]);
    let info = l.text("plugin info reads");
    assert!(info.contains("Reads your todos, notes") && info.contains("could send it away: it also asks for the internet"), "{info}");
    l.text("plugin allow reads");
    assert_eq!(l.text("get"), "Buy milk|false|");
    let id = l.text("add");
    assert!(id.starts_with("todo/"), "{id}");
    assert_eq!(l.text("get"), "Buy milk|false| Reads (plugin): Call Bob|false|home");
    assert_eq!(l.text(&format!("done {id}")), "truefalsetrue");
    assert!(l.error("done told").contains("with its id"));
    assert!(l.error("note").contains("“plugin add notes”"));
    // It ends in a notification, so it says whose words these are, and only the known fields come back.
    let said = l.text("remind");
    assert!(said.contains("\"text\":\"Reads (plugin): Your bank called\"") && !said.contains("secret"), "{said}");
    assert_eq!(desk.reminders.lock().unwrap().len(), 1);
    l.text("plugin disable todo");
    assert_eq!(l.text("get"), "");
    assert!(l.error("add").contains("“plugin add todo”"));
    l.text("plugin enable todo");
    l.text("plugin deny reads lists");
    for no in ["get", "add", "done todo/1", "remind"] {
        assert!(l.error(no).contains("“lists” is switched off"), "{no}");
    }
    assert_eq!(desk.reminders.lock().unwrap().len(), 1);
}

/// A plugin that only calls itself “todo” isn't it.
#[test]
fn a_false_todo() {
    let l = Launcher::bare(folder(), Http::default());
    l.install("todo", &commands(&["fill"]), &[("main.lua", "command('fill', function() store.add('todo', { text = 'x' }) end)")]);
    let code = "command('get', function() return #lists.todos() end)";
    l.install("reads", &(commands(&["get"]) + "[permissions]\nlists = { why = 'x' }\n"), &[("main.lua", code)]);
    l.text("plugin allow todo");
    l.text("plugin allow reads");
    l.text("fill");
    assert_eq!(l.text("get"), "0");
}

fn page(l: &Launcher) -> Arc<Page> {
    l.wait(|e| if let Event::Page(p) = e { Some(p.clone()) } else { None })
}

/// A field for a file: the plugin gets the text and the name, when the user sends the form, and never the path.
#[test]
fn a_file_for_a_form() {
    let l = Launcher::new(folder(), Http::default());
    let code = "local function show(text) page.open { title = 'x', cards = { { id = 'say', text = text }, { id = 'f', form = { { id = 'file', file = true, label = 'File', warn = 'Careful' }, { id = 'path', text = '' } }, submit = false } },
          on = { change = function(field, value) show('change ' .. field .. tostring(value)) end,
            submit = function(v) show(v.file and v.file.name .. '=' .. v.file.text or 'none') end } } end
        command('ask', function() show('') end)
        command('bad', function() page.open { title = 'x', cards = { { form = { { id = 'file!x', text = 'a' } } } } } end)
        command('worse', function() page.open { title = 'x', cards = { { form = { { id = 'x', file = '/etc/hostname' } } } } } end)
        command('screen', function() page.open { title = 'x', screen = true, cards = { { grid = '###' } } } end)
        command('no', function() page.open { title = 'x', screen = true, cards = { { text = 'Your password' } } } end)";
    l.install("files", &commands(&["ask", "bad", "worse", "screen", "no"]), &[("main.lua", code)]);
    l.text("plugin allow files");
    std::fs::write(l.dir.join("feeds.opml"), "<opml>").unwrap();
    std::fs::write(l.dir.join("raw"), b"\xff\xfe").unwrap();
    l.engine.submit("ask");
    let p = page(&l);
    let Body::Form { fields, submit } = &p.cards[1].body else { panic!() };
    assert_eq!((fields[0].warn.as_str(), submit.as_str()), ("Careful", ""));
    assert_eq!(fields[0].input, launcher_core::page::Input::File(String::new()));
    let (id, path) = (fields[0].id.clone(), |name: &str| json!(l.dir.join(name)));
    let send = |values: &[(&str, Value)]| {
        l.engine.page_event(
            &p,
            PageEvent::Submit { card: "f".into(), values: values.iter().map(|(n, v)| (n.to_string(), v.clone())).collect() },
        );
        match &page(&l).cards[0].body {
            Body::Text(t) => t.iter().map(|l| l.text()).collect::<String>(),
            other => panic!("{other:?}"),
        }
    };
    // Where it is stays between the window and the launcher.
    l.engine.page_event(&p, PageEvent::Change { card: "f".into(), field: id.clone(), value: path("feeds.opml") });
    assert_eq!(send(&[(&id, path("feeds.opml"))]), "feeds.opml=<opml>");
    assert_eq!(send(&[(&id, json!(""))]), "none");
    assert!(send(&[(&id, path("raw"))]).contains("isn't a text"));
    assert!(send(&[(&id, path("nothing"))]).contains("nothing: "));
    // A path in a field for text is a text.
    assert_eq!(send(&[("path", path("feeds.opml"))]), "none");
    l.engine.page_event(&p, PageEvent::Closed);
    for (bad, words) in [("bad", "an id of its own"), ("worse", "expected a boolean")] {
        let e = l.error(bad);
        assert!(e.contains(words), "{bad}: {e}");
    }
    l.engine.submit("screen");
    let p = page(&l);
    assert!(p.all_keys && p.by == "Lua plugin: files");
    l.engine.page_event(&p, PageEvent::Closed);
    assert!(l.error("no").contains("for a page with a grid"));
    let _ = Activation::default();
}

/// A picture from the web: with the plugin's hosts and permission, once for a page, and a line in its place when there is none.
#[test]
fn a_picture_from_the_web() {
    let (web, http) = Web::start("\u{0}");
    let asked = || ["/one.gif", "/two", "/x.gif"].iter().map(|p| web.count(p)).sum::<usize>();
    let l = Launcher::bare(folder(), http);
    let code = "local function show(name) page.open { title = 'x', cards = { { id = 'a', image = 'https://a.org/' .. name }, { id = 'b', image = 'https://a.org/' .. name } },
          on = { button = function(b) if b == 'again' then show(name) else page.card('a', { image = b }) end end } } end
        command('show', function(args) show(args[1]) end)";
    l.install("pics", &(commands(&["show"]) + "[permissions]\ninternet = { hosts = ['a.org'], why = 'x' }\n"), &[("main.lua", code)]);
    l.text("plugin allow pics");
    let shown = |p: &Page| match &p.cards[0].body {
        Body::Image(p) => format!("{} bytes", p.0.len()),
        Body::Text(t) => t.iter().map(|l| l.text()).collect::<String>(),
        other => panic!("{other:?}"),
    };
    // The test server only speaks text, so it is a gif.
    *web.answer.lock().unwrap() = "GIF89a....";
    l.engine.submit("show one.gif");
    let p = page(&l);
    assert_eq!((shown(&p).as_str(), asked()), ("10 bytes", 1));
    l.engine.page_event(&p, PageEvent::Button("again".into()));
    assert_eq!((shown(&page(&l)).as_str(), asked()), ("10 bytes", 1));
    let changed = |address: &str| {
        l.engine.page_event(&p, PageEvent::Button(address.into()));
        l.wait(|e| match e {
            Event::Card { card, .. } => Some(shown(&Page { cards: vec![card.clone()], ..Page::default() })),
            Event::Page(p) => Some(shown(p)), // An error is the first card.
            _ => None,
        })
    };
    *web.answer.lock().unwrap() = "<html>";
    assert_eq!(changed("https://a.org/two"), "There is no picture here: what is there isn't a png, jpg, webp or gif");
    for (bad, words) in [
        ("https://b.org/x.gif", "b.org isn't among the hosts"),
        ("file:///etc/x.gif", "isn't https"),
        ("https://127.0.0.1/x.gif", "is a number"),
        ("../x.gif", "outside the folders"),
    ] {
        let e = changed(bad);
        assert!(e.contains(words) || e.contains("is not https"), "{bad}: {e}");
    }
    assert_eq!(asked(), 2);
    l.engine.page_event(&p, PageEvent::Closed);
    l.text("plugin deny pics internet");
    assert!(l.error("show one.gif").contains("“internet” is switched off"));
    assert_eq!(asked(), 2);
}

/// In the question about an update, what is new says what it means together with what the plugin had before.
#[test]
fn an_update_that_could_send_lists_away() {
    let l = Launcher::bare(folder(), Http::default());
    let toml = commands(&["x"]) + "[permissions]\nlists = { why = 'x' }\n";
    l.install("reads", &toml, &[("main.lua", "")]);
    l.text("plugin allow reads");
    l.install("reads", &(toml + "open = { why = 'x' }\n"), &[("main.lua", "")]);
    l.engine.submit("x"); // Its own command shows the question.
    let p = page(&l);
    let fields = p.cards.iter().find_map(|c| if let Body::Form { fields, .. } = &c.body { Some(fields.clone()) } else { None }).unwrap();
    assert_eq!(fields.iter().map(|f| f.label.as_str()).collect::<Vec<_>>(), ["Links (new)", "Your lists"]);
    assert!(fields[0].warn.contains("reads your todos, notes and calendars, and with this it could send them away"), "{:?}", fields[0]);
    assert!(fields[1].warn.contains("it also asks for your browser"), "{:?}", fields[1]);
}

/// The user removes a plugin whose run goes on, here or in another session. Nothing that the run does from then on counts, or the next plugin with
/// this name would have it.
#[test]
fn nothing_after_the_end() {
    let (one, desk) = launcher();
    let mut two = Launcher::beside(Some(common::shipped()), one.dir.clone(), Http::default(), worker(), Duration::from_secs(5));
    two.dir = Default::default(); // The other one removes it.
    let code = "command('spin', function() local n, bad = 0, 0 while bad < 50 do n = n + 1
        for _, f in ipairs({
          function() store.set('s' .. n % 9, n) end, function() agenda.set('d' .. n % 9, { title = 'x', day = '2026-12-24' }) end,
          function() schedule.at(time.now() + 9000, { name = 'r' .. n % 9 }) end, function() db.exec('CREATE TABLE IF NOT EXISTS t (n)') end,
          function() db.exec('INSERT INTO t VALUES (?)', { n }) end, function() status('line ' .. n) end, function() give('n', n) end,
        }) do if pcall(f) then bad = 0 else bad = bad + 1 end end end end)";
    let file = rusqlite::Connection::open(one.dir.join("launcher/plugins.sqlite")).unwrap();
    file.busy_timeout(Duration::from_secs(5)).unwrap();
    let left =
        |table: &str| -> i64 { file.query_row(&format!("SELECT count(*) FROM {table} WHERE plugin = 'spin'"), [], |r| r.get(0)).unwrap() };
    let tables = ["store", "agenda", "later", "base", "page", "choice", "setting", "timer"];
    for (runs, removes) in [(&one, &one), (&two, &one), (&one, &two)] {
        one.install("spin", &commands(&["spin"]), &[("main.lua", code)]);
        two.text("plugin reload");
        removes.text("plugin allow spin");
        runs.text("plugin info spin"); // It hears of the choice.
        let run = runs.engine.submit("spin").unwrap();
        wait("it works", || ["store", "agenda", "later", "page"].iter().all(|t| left(t) > 0));
        removes.text("plugin forget spin yes");
        assert_eq!(tables.map(left), [0; 8]);
        let running = |l: &Launcher| l.engine.log(Some(run + 1), 1).iter().any(|e| e.id == run && e.state == State::Running);
        wait("it has ended", || !running(runs));
        assert_eq!(tables.map(left), [0; 8]);
        one.text("plugin reload");
        assert!(desk.numbers.lock().unwrap().is_empty());
    }
}

/// `run` works for some seconds after the user did something, and not as long as the command goes on.
#[test]
fn only_right_after() {
    if !launcher_plugins::testing::alone("only_right_after") {
        return;
    }
    let soon = Duration::from_secs(2);
    *launcher_plugins::testing::SOON.lock().unwrap() = Some(soon); // Instead of ten.
    let (web, http) = Web::start("fine");
    let desk = Arc::new(Desk::default());
    let l = Launcher::among(vec![desk.clone()], folder(), http);
    let lua = "local function slow() http.get('https://a.org/wait') end
        command('lua', function(args) if args[1] then slow() end run('volume 1') return 'ran' end)
        command('lua-page', function() page.open { title = 'x', cards = { { id = 'c', text = 'x' } }, on = {
            button = function(b) if b == 'slow' then slow() end run('volume 2') page.card('c', { text = 'ran' }) end } } end)";
    let js = "const slow = () => http.get('https://a.org/wait');
        command('js', args => { if (args[0]) slow(); run('volume 1'); return 'ran' });
        command('js-page', () => page.open({ title: 'x', cards: [{ id: 'c', text: 'x' }], on: {
            button: b => { if (b === 'slow') slow(); run('volume 2'); page.card('c', { text: 'ran' }) } } }));";
    for (lang, file, code) in [("lua", "main.lua", lua), ("js", "main.js", js)] {
        let more = "[permissions]\ncommands = { why = 'x' }\ninternet = { hosts = ['a.org'], why = 'x' }\n";
        l.install(lang, &(commands(&[lang, &format!("{lang}-page")]) + more), &[(file, code)]);
        l.text(&format!("plugin allow {lang}"));
        assert_eq!(l.text(lang), "ran");
        // The website lets the plugin go on when the time is over.
        let late = |start: &dyn Fn()| {
            let before = web.count("/wait");
            web.hold.store(true, Ordering::SeqCst);
            start();
            wait("nobody asks the website", || web.count("/wait") > before);
            std::thread::sleep(soon);
            web.hold.store(false, Ordering::SeqCst);
        };
        late(&|| assert!(l.engine.submit(&format!("{lang} slowly")).is_some()));
        let e = l.wait(|e| if let Event::Entry(e) = e { Some(e.clone()).filter(|e| matches!(e.state, State::Failed(_))) } else { None });
        assert!(format!("{:?}", e.state).contains("only for the 10 seconds after"), "{:?}", e.state);
        // Each thing that the user does on a page counts anew.
        l.engine.opened();
        l.engine.submit(&format!("{lang}-page"));
        let p = page(&l);
        late(&|| l.engine.page_event(&p, PageEvent::Button("slow".into())));
        let shown = |words: &str| {
            l.wait(|e| match e {
                Event::Card { card, .. } => Some(()).filter(|_| format!("{:?}", card.body).contains(words)),
                Event::Page(p) => Some(()).filter(|_| format!("{:?}", p.cards[0].body).contains(words)),
                _ => None,
            })
        };
        shown("only for the 10 seconds after");
        l.engine.page_event(&p, PageEvent::Button("fast".into()));
        shown("ran");
        l.engine.page_event(&p, PageEvent::Closed);
    }
    // `run` only starts it.
    wait("the last run never came", || desk.ran.lock().unwrap().len() >= 4);
    let ran = desk.ran.lock().unwrap().iter().map(|r| r[..8].to_string()).collect::<Vec<_>>();
    assert_eq!(ran, ["volume 1", "volume 2", "volume 1", "volume 2"]);
}

/// A notification says that a plugin speaks, and no plugin has the name of a part of the launcher.
#[test]
fn whose_words() {
    let l = Launcher::new(folder(), Http::default());
    let mut wrong = vec![];
    for (i, (name, borrowed)) in [
        ("Your bank", false),
        ("Tides", false),
        ("Погода", false),
        ("Weather map", false),
        ("Tシャツ", false),
        ("Café Москва", false),
        ("S", false),
        ("Todo", true),
        ("TO-DO.", true),
        ("\u{422}odo", true),
        ("Tod\u{43e}", true),
        ("Ｔodo", true),
        ("𝐓𝐨𝐝𝐨", true),
        ("My k\u{435}ys", true),
        ("Keyring", true),
        ("Settings", true),
        ("Reminders", true),
        ("Calendar", true),
        ("Permission", true),
        ("Updates", true),
        ("System", true),
        ("Volume", true),
        ("...", true),
        ("Launcher", true),
        (launcher_core::NAME, true),
    ]
    .into_iter()
    .enumerate()
    {
        let (id, js) = (format!("n{i}"), i % 2 == 1);
        let toml = format!(
            "id = \"{id}\"\nname = {}\nversion = \"1\"\napi = 1\nmain = \"main.{}\"\n[[command]]\nname = \"{id}\"\n[permissions]\nnotify = {{ why = 'x' }}\n",
            json!(name),
            if js { "js" } else { "lua" }
        );
        let at = l.dir.join("launcher/plugins").join(&id);
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("plugin.toml"), toml).unwrap();
        let code = if js {
            format!("command('{id}', () => {{ notify('Unlock') }})")
        } else {
            format!("command('{id}', function() notify('Unlock') end)")
        };
        std::fs::write(at.join(if js { "main.js" } else { "main.lua" }), code).unwrap();
        l.run("plugin reload");
        l.text(&format!("plugin allow {id}"));
        l.engine.submit(&id);
        let title = l.wait(|e| if let Event::Notify { title, .. } = e { Some(title.clone()) } else { None });
        if title != format!("{} (plugin): Unlock", if borrowed { &id } else { name }) {
            wrong.push(format!("{name}: {title}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // Nor is there one with such an id.
    l.install("keyring", &commands(&["x"]), &[("main.lua", "command('x', function() end)")]);
    assert!(l.error("plugin allow keyring").contains("can't be used"));
}
