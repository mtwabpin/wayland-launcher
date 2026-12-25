//! The plugins' own databases: the same in both languages, over runs, launchers and sessions, and in the hands of a bad plugin.
mod common;
use common::{Launcher, folder, wait, worker};
use launcher_core::{Event, State};
use launcher_plugins::Http;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Lua, JavaScript, and what comes out. What fails has a “!” before its words. Each has the table `t (n INTEGER PRIMARY KEY, a, b)`, empty.
#[rustfmt::skip]
const CASES: &[(&str, &str, &str)] = &[
    ("local r = db.exec('INSERT INTO t (a, b) VALUES (?, ?)', { 'x', 2.5 }) return r.changes .. '/' .. r.id",
     "const r = db.exec('INSERT INTO t (a, b) VALUES (?, ?)', ['x', 2.5]); return r.changes + '/' + r.id", "1/1"),
    ("db.exec('INSERT INTO t (a, b) VALUES (?, ?)', { nil, true }) return json.encode(db.query('SELECT a, b, typeof(b) AS c FROM t'))",
     "db.exec('INSERT INTO t (a, b) VALUES (?, ?)', [null, true]); return json.encode(db.query('SELECT a, b, typeof(b) AS c FROM t').map(({ b, c }) => ({ b, c })))",
     r#"[{"b":1,"c":"integer"}]"#),
    ("db.exec('INSERT INTO t (a, b) VALUES (?, ?)', { 'only' }) return tostring(db.query('SELECT b FROM t')[1].b)",
     "db.exec('INSERT INTO t (a, b) VALUES (?, ?)', ['only', undefined]); return String(db.query('SELECT b FROM t')[0].b ?? 'nil')", "nil"),
    ("db.exec('INSERT INTO t (a) VALUES (?)', { 1, 2 })", "db.exec('INSERT INTO t (a) VALUES (?)', [1, 2])", "!db.exec: there are 2 values for 1 places"),
    ("db.exec('INSERT INTO t (a) VALUES (?)', { {} })", "db.exec('INSERT INTO t (a) VALUES (?)', [{}])", "!value 1 is a list or a table"),
    ("db.exec('INSERT INTO t (a) VALUES (?)', 'x')", "db.exec('INSERT INTO t (a) VALUES (?)', 'x')", "!db.exec: the values must be"),
    ("local n = db.batch('INSERT INTO t (a) VALUES (?)', { { 'a' }, { 'b' }, { 'c' } }) return n .. #db.query('SELECT * FROM t')",
     "const n = db.batch('INSERT INTO t (a) VALUES (?)', [['a'], ['b'], ['c']]); return String(n) + db.query('SELECT * FROM t').length", "33"),
    // All of a batch or nothing.
    ("local ok = pcall(db.batch, 'INSERT INTO t (n) VALUES (?)', { { 1 }, { 1 } }) return tostring(ok) .. #db.query('SELECT * FROM t')",
     "let ok = true; try { db.batch('INSERT INTO t (n) VALUES (?)', [[1], [1]]) } catch (e) { ok = false } return String(ok) + db.query('SELECT * FROM t').length", "false0"),
    ("db.batch('INSERT INTO t (n) VALUES (?)', { { 1 }, { 1 } })", "db.batch('INSERT INTO t (n) VALUES (?)', [[1], [1]])", "!db.batch: row 2: UNIQUE"),
    ("return db.transaction(function() db.exec('INSERT INTO t (a) VALUES (1)') db.exec('INSERT INTO t (a) VALUES (2)') return db.query('SELECT SUM(a) AS s FROM t')[1].s end)",
     "return String(db.transaction(() => { db.exec('INSERT INTO t (a) VALUES (1)'); db.exec('INSERT INTO t (a) VALUES (2)'); return db.query('SELECT SUM(a) AS s FROM t')[0].s }))", "3"),
    ("local ok, e = pcall(db.transaction, function() db.exec('INSERT INTO t (a) VALUES (1)') error('boom', 0) end) return e .. #db.query('SELECT * FROM t')",
     "let e; try { db.transaction(() => { db.exec('INSERT INTO t (a) VALUES (1)'); throw new Error('boom') }) } catch (x) { e = x } return e.message + db.query('SELECT * FROM t').length", "boom0"),
    // One step in a transaction that fails takes back only itself.
    ("db.transaction(function() db.exec('INSERT INTO t (n) VALUES (1)') pcall(db.batch, 'INSERT INTO t (n) VALUES (?)', { { 2 }, { 1 } }) end) return #db.query('SELECT * FROM t')",
     "db.transaction(() => { db.exec('INSERT INTO t (n) VALUES (1)'); try { db.batch('INSERT INTO t (n) VALUES (?)', [[2], [1]]) } catch (e) {} }); return String(db.query('SELECT * FROM t').length)", "1"),
    ("db.transaction(function() db.transaction(function() end) end)", "db.transaction(() => db.transaction(() => {}))", "!can't be inside another one"),
    ("db.transaction('x')", "db.transaction('x')", "!needs a function"),
    ("return #db.query('INSERT INTO t (a) VALUES (1), (2) RETURNING n') .. #db.query('SELECT * FROM t')",
     "return db.query('INSERT INTO t (a) VALUES (1), (2) RETURNING n').length + '' + db.query('SELECT * FROM t').length", "22"),
    ("db.exec('PRAGMA user_version = 7') return db.query('PRAGMA user_version')[1].user_version",
     "db.exec('PRAGMA user_version = 7'); return String(db.query('PRAGMA user_version')[0].user_version)", "7"),
    // Foreign keys are off, as everywhere, until the plugin wants them.
    ("db.exec('CREATE TABLE c (t REFERENCES t (n))') db.exec('INSERT INTO c VALUES (9)') db.exec('PRAGMA foreign_keys = ON') db.exec('INSERT INTO c VALUES (8)')",
     "db.exec('CREATE TABLE c (t REFERENCES t (n))'); db.exec('INSERT INTO c VALUES (9)'); db.exec('PRAGMA foreign_keys = ON'); db.exec('INSERT INTO c VALUES (8)')", "!FOREIGN KEY"),
    ("db.exec('CREATE VIRTUAL TABLE f USING fts5(x)') db.exec('INSERT INTO f VALUES (?)', { 'some words here' }) return #db.query('SELECT * FROM f WHERE f MATCH ?', { 'words' })",
     "db.exec('CREATE VIRTUAL TABLE f USING fts5(x)'); db.exec('INSERT INTO f VALUES (?)', ['some words here']); return String(db.query('SELECT * FROM f WHERE f MATCH ?', ['words']).length)", "1"),
    ("return db.query('SELECT 9007199254740991 AS n')[1].n", "return db.query('SELECT 9007199254740991 AS n')[0].n", "9007199254740991"),
    ("error('too long for JavaScript')", "db.query('SELECT 9007199254740993 AS n')", "!too long for JavaScript"),
    ("db.query(\"SELECT x'00ff' AS raw\")", "db.query(\"SELECT x'00ff' AS raw\")", "!db.query: “raw” holds bytes"),
    ("db.query('SELECT 1 AS a, 2 AS a')", "db.query('SELECT 1 AS a, 2 AS a')", "!two columns are called “a”"),
    ("db.query('SELEC 1')", "db.query('SELEC 1')", "!db.query: near \"SELEC\": syntax error"),
    ("db.query('SELECT 1; SELECT 2')", "db.query('SELECT 1; SELECT 2')", "!one statement at a time"),
    ("db.query(1)", "db.query(1)", "!the SQL must be text"),
    ("db.exec('BEGIN')", "db.exec('BEGIN')", "!there is db.transaction"),
    ("db.exec('VACUUM')", "db.exec('VACUUM')", "!can't be used here"),
    ("db.exec(\"ATTACH '/etc/hostname' AS x\")", "db.exec(\"ATTACH '/etc/hostname' AS x\")", "!can't be used here"),
    ("db.exec(\"VACUUM INTO '/tmp/x'\")", "db.exec(\"VACUUM INTO '/tmp/x'\")", "!can't be used here"),
    ("db.exec('PRAGMA journal_mode = WAL')", "db.exec('PRAGMA journal_mode = WAL')", "!can't be used here"),
    ("db.exec('PRAGMA hard_heap_limit = 0')", "db.exec('PRAGMA hard_heap_limit = 0')", "!can't be used here"),
    ("db.query(\"SELECT load_extension('/x')\")", "db.query(\"SELECT load_extension('/x')\")", "!db.query: "),
    ("db.query('WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c) SELECT n FROM c LIMIT 10001')",
     "db.query('WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c) SELECT n FROM c LIMIT 10001')", "!more than 10000 rows"),
    ("db.query('SELECT randomblob(2000000000)')", "db.query('SELECT randomblob(2000000000)')", "!db.query: "),
    ("return tostring(db.query('SELECT random() AS r')[1].r ~= db.query('SELECT random() AS r')[1].r)",
     "return String(db.query('SELECT random() % 1000000000 AS r')[0].r !== db.query('SELECT random() % 1000000000 AS r')[0].r)", "true"),
    // It is empty for the next one, because this ends by itself.
    ("coroutine.wrap(function() db.transaction(function() db.exec('INSERT INTO t (a) VALUES (1)') coroutine.yield() end) end)() return 'left'",
     "return 'left'", "left"),
];

fn commands(names: impl Iterator<Item = String>) -> String {
    names.map(|n| format!("[[command]]\nname = \"{n}\"\n")).collect()
}

#[test]
fn the_same_in_both_languages() {
    let l = Launcher::bare(folder(), Http::default());
    let start = "DROP TABLE IF EXISTS c|DROP TABLE IF EXISTS f|DROP TABLE IF EXISTS t|PRAGMA user_version = 0|CREATE TABLE t (n INTEGER PRIMARY KEY, a, b)";
    let list: Vec<String> = start.split('|').map(|s| format!("'{s}'")).collect();
    let list = list.join(", ");
    let body = |i: usize, c: &(&str, &str, &str)| {
        (
            format!("command('lua-{i}', function() for _, s in ipairs {{ {list} }} do db.exec(s) end\n{}\nend)\n", c.0),
            format!("command('js-{i}', () => {{ for (const s of [{list}]) db.exec(s);\n{}\n}})\n", c.1),
        )
    };
    let (lua, js): (String, String) = CASES.iter().enumerate().map(|(i, c)| body(i, c)).unzip();
    let mut wrong = vec![];
    for (lang, main, code) in [("lua", "main.lua", lua), ("js", "main.js", js)] {
        l.install(lang, &commands((0..CASES.len()).map(|i| format!("{lang}-{i}"))), &[(main, &code)]);
        l.text(&format!("plugin allow {lang}"));
        for (i, (lua, js, want)) in CASES.iter().enumerate() {
            let e = l.run(&format!("{lang}-{i}"));
            let good = match (&e.state, want.strip_prefix('!')) {
                (State::Done, None) => e.text() == *want,
                (State::Failed(e), Some(words)) => e.contains(words) && e.lines().count() == 1,
                _ => false,
            };
            if !good {
                wrong.push(format!("{lang} {}\n    {:?} {:?}", if lang == "lua" { lua } else { js }, e.state, e.text()));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

const COUNTER: &str = "local function table() db.exec('CREATE TABLE IF NOT EXISTS t (n INTEGER PRIMARY KEY, x)') end
    command('add', function(args) table() for i = 1, tonumber(args[1]) do db.exec('INSERT INTO t (x) VALUES (?)', { string.rep('x', 3000) }) end end)
    command('count', function() table() return db.query('SELECT COUNT(*) AS n FROM t')[1].n .. ' ' .. db.query('PRAGMA integrity_check')[1].integrity_check end)
    command('size', function() return db.size() end)
    command('fill', function(args) db.exec('CREATE TABLE f AS WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c LIMIT ' .. args[1] .. ') SELECT hex(randomblob(500000)) AS x FROM c') end)
    command('more', function(args) for i = 1, tonumber(args[1]) do db.exec('INSERT INTO f SELECT hex(randomblob(500000))') end end)
    command('open', function() db.exec('DELETE FROM t') log('there') while not store.get('go') do end end)";

fn counter(l: &Launcher) {
    let names = ["add", "count", "size", "fill", "more", "open"].map(String::from);
    l.install("counter", &commands(names.into_iter()), &[("main.lua", COUNTER)]);
    l.text("plugin allow counter");
}

/// It stays over runs and a new start, and goes with the plugin.
#[test]
fn it_stays() {
    let l = Launcher::bare(folder(), Http::default());
    counter(&l);
    assert_eq!(l.text("size"), "0");
    l.text("add 40");
    assert_eq!(l.text("count"), "40 ok");
    let l = l.again(|_| {});
    assert_eq!(l.text("count"), "40 ok");
    assert!(l.text("size").parse::<usize>().unwrap() > 120_000);
    l.text("plugin forget counter yes");
    assert!(l.asks("counter"));
    l.text("plugin allow counter");
    assert_eq!(l.text("size"), "0");
}

/// 16 MB at most, 8 MB at a time. What didn't fit leaves nothing behind.
#[test]
fn it_has_an_end() {
    let l = Launcher::bare(folder(), Http::default());
    counter(&l);
    assert!(l.error("fill 9").contains("one change can write 8 MB at most"));
    assert_eq!(l.text("size"), "0");
    l.text("fill 7");
    l.text("more 7");
    assert!(l.error("more 7").contains("the database is full: it may have 16 MB"));
    let size: usize = l.text("size").parse().unwrap();
    assert!((14_000_000..=16 << 20).contains(&size), "{size}");
    assert_eq!(l.text("count"), "0 ok");
}

/// Two launchers of one user, and in each of them two runs that add. No row is lost, and the file is whole.
#[test]
fn many_at_once() {
    let l = Launcher::bare(folder(), Http::default());
    counter(&l);
    l.text("add 1");
    let two = beside(&l);
    std::thread::scope(|s| {
        for l in [&l, &two] {
            s.spawn(|| {
                let ids: Vec<i64> = (0..3).map(|_| l.engine.submit("add 20").unwrap()).collect();
                wait("all have ended", || {
                    ids.iter().all(|id| l.engine.log(Some(id + 1), 1).iter().all(|e| e.id != *id || e.state != State::Running))
                });
                for id in ids {
                    let e = l.engine.log(Some(id + 1), 1).remove(0);
                    assert_eq!(e.state, State::Done, "{}", e.text());
                }
            });
        }
    });
    assert_eq!((l.text("count"), two.text("count")), ("121 ok".into(), "121 ok".into()));
}

/// A launcher in another session, with the same files.
fn beside(l: &Launcher) -> Launcher {
    let mut two = Launcher::beside(None, l.dir.clone(), Http::default(), worker(), Duration::from_secs(5));
    two.dir = Default::default(); // The other one removes it.
    two
}

/// Somebody changes the version all the time, and rests only while a launcher has asked for its turn, as one in a third session would. Both of these
/// get all of their changes in.
#[test]
fn both_get_their_turn() {
    let l = Launcher::bare(folder(), Http::default());
    counter(&l);
    l.text("add 1");
    let (two, over) = (beside(&l), AtomicBool::new(false));
    let file = rusqlite::Connection::open(l.dir.join("launcher/plugins.sqlite")).unwrap();
    file.busy_timeout(Duration::from_secs(5)).unwrap();
    let (start, over) = (Instant::now(), &over);
    std::thread::scope(|s| {
        s.spawn(move || {
            while !over.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(60) {
                file.execute("UPDATE base SET version = version + 1 WHERE NOT EXISTS (SELECT 1 FROM turn)", []).unwrap();
                std::thread::sleep(Duration::from_micros(50));
            }
        });
        let runs = [&l, &two].map(|l| (l, l.engine.submit("add 5").unwrap()));
        let ends = runs.map(|(l, id)| l.finished(id));
        over.store(true, Ordering::Relaxed);
        ends.iter().for_each(|e| assert_eq!(e.state, State::Done, "{}", e.text()));
    });
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    assert_eq!((l.text("count"), two.text("count")), ("11 ok".into(), "11 ok".into()));
}

/// A launcher in another session asked for its turn and was killed. Nobody waits for it for ever, and whoever has waited too long reads why.
#[test]
fn a_turn_that_nobody_ends() {
    let l = Launcher::bare(folder(), Http::default());
    counter(&l);
    let file = rusqlite::Connection::open(l.dir.join("launcher/plugins.sqlite")).unwrap();
    file.busy_timeout(Duration::from_secs(5)).unwrap();
    let asked = |plugin: &str, ms: i64| {
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
        file.execute("INSERT OR REPLACE INTO turn VALUES (?1, 1, ?2)", rusqlite::params![plugin, now + ms]).unwrap();
    };
    let start = Instant::now();
    asked("counter", 1900);
    l.text("add 1");
    assert!((Duration::from_millis(1800)..Duration::from_secs(5)).contains(&start.elapsed()), "{:?}", start.elapsed());
    // The clock was set back since.
    asked("counter", 3_600_000);
    l.text("add 1");
    assert_eq!(l.text("count"), "2 ok");
    // Others ask again and again. The reason isn't that the plugin is slow.
    asked("counter", 1900);
    let run = l.engine.submit("add 1").unwrap();
    let start = Instant::now();
    while l.engine.log(Some(run + 1), 1).iter().any(|e| e.id == run && e.state == State::Running) {
        asked("counter", 1900);
        std::thread::sleep(Duration::from_millis(20));
    }
    let State::Failed(e) = l.finished(run).state else { panic!("it didn't wait") };
    assert!(e.contains("this plugin is changing the database in another session") && start.elapsed() < Duration::from_secs(10), "{e}");
}

/// Forgotten in one session while a run in the other one has it open: nothing of it comes back.
#[test]
fn forgotten_meanwhile() {
    let l = Launcher::bare(folder(), Http::default());
    counter(&l);
    l.text("add 5");
    let two = beside(&l);
    let id = two.engine.submit("open").unwrap();
    two.wait(|e| matches!(e, Event::Entry(e) if e.id == id && e.text().contains("there")).then_some(()));
    l.text("plugin forget counter yes");
    let e = two.finished(id);
    assert!(matches!(e.state, State::Stopped | State::Failed(_)), "{:?}", e.state);
    l.text("plugin allow counter");
    assert_eq!(l.text("size"), "0");
    assert_eq!(l.text("count"), "0 ok");
}

/// The worker itself is in other hands, and says what no plugin can make it say. Nothing of that is stored, and it ends the run.
#[test]
fn a_worker_that_lies() {
    use launcher_wire::{self as wire, pages};
    use std::io::Write;
    let dir = folder();
    let program = dir.join("worker");
    let l = Launcher::with(dir, Http::default(), program.clone(), Duration::from_secs(5));
    l.install("liar", &commands(["go".to_string()].into_iter()), &[("main.lua", "")]);
    let page = |n: u32| [&n.to_le_bytes()[..], &[7; pages::SIZE]].concat();
    let head = |what: u8, version: u64, n: u32| [&[what][..], &version.to_le_bytes(), &n.to_le_bytes()].concat();
    let turn = head(pages::TURN, 0, 0);
    let keep = |version, count, all: &[Vec<u8>]| [head(pages::KEEP, version, count), all.concat()].concat();
    let far = |n: u32| vec![turn.clone(), keep(0, pages::MOST, &[page(n)])];
    let many = || [&[pages::WRITE][..], &vec![page(1); pages::TO_HOST].concat()].concat();
    let cases: Vec<(&str, Vec<Vec<u8>>, bool)> = vec![
        ("a page far away", far(4_000_000_000), true),
        ("one behind the last", far(pages::MOST + 1), true),
        ("page 0", far(0), true),
        ("more pages than it says", vec![turn.clone(), keep(0, 1, &[page(1), page(2)])], true),
        ("too long a file", vec![turn.clone(), keep(0, 4_000_000_000, &[page(1)])], true),
        ("half a page", vec![turn.clone(), keep(0, 1, &[page(1)[..999].to_vec()])], true),
        ("without a turn", vec![keep(0, 1, &[page(1)])], true),
        ("nothing", vec![vec![]], true),
        ("something else", vec![vec![99, 1, 2, 3]], true),
        ("too short", vec![vec![pages::TURN, 1]], true),
        // These get an answer, and still nothing is there.
        ("another version", vec![turn.clone(), keep(u64::MAX, 1, &[page(1)])], false),
        ("without an end", vec![turn.clone(), [&[pages::WRITE][..], &page(1)].concat()], false),
        ("the same page again and again", vec![many()], false),
    ];
    for (what, says, ends) in cases {
        let mut file = std::io::BufWriter::new(std::fs::File::create(l.dir.join("says")).unwrap());
        let mut say = |kind, parts: &[&[u8]]| file.write_all(&wire::frame(kind, parts, wire::MAX_TO_HOST).unwrap()).unwrap();
        say(wire::READY, &[]);
        for _ in 0..if what.ends_with("again") { 70 } else { 1 } {
            says.iter().for_each(|body| say(wire::PAGES, &[body]));
        }
        // After the plugin's file, and after the command.
        (0..2).for_each(|_| say(wire::DONE, &[&[wire::DONE_OK], b"null"]));
        drop(file);
        let (cat, says) = (tool("cat"), l.dir.join("says"));
        std::fs::write(&program, format!("#!/bin/sh\n{cat} {} >&3\nexec {cat} <&3 >/dev/null\n", says.display())).unwrap();
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        if what == "a page far away" {
            l.text("plugin allow liar");
        }
        let e = l.run("go");
        match &e.state {
            State::Failed(e) => assert!(ends && e.contains("wrong message"), "{what}: {e}"),
            state => assert!(!ends && *state == State::Done, "{what}: {state:?}"),
        }
        let db = rusqlite::Connection::open(l.dir.join("launcher/plugins.sqlite")).unwrap();
        let rows: i64 = db.query_row("SELECT (SELECT COUNT(*) FROM page) + (SELECT COUNT(*) FROM base)", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "{what}");
    }
}

/// Where a program of the system is.
fn tool(name: &str) -> String {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path).map(|p| p.join(name)).find(|p| p.exists()).unwrap().display().to_string()
}
