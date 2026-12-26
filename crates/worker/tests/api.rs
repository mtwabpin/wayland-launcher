//! One set of cases for both languages: the same calls, the same answers, the same errors.
mod common;
use common::{Launcher, folder, server};
use launcher_core::{Action, Block, Event, State, Tone};
use launcher_plugins::Http;
use std::sync::atomic::Ordering;

enum Want {
    /// Exactly this text in the log.
    Text(&'static str),
    /// It fails, with these words in its line.
    Error(&'static str),
}
use Want::{Error, Text};

/// The body of a command in Lua, the same in JavaScript, and what comes out. `args` holds "one" and "2".
#[rustfmt::skip]
const CASES: &[(&str, &str, Want)] = &[
    // Arguments and results
    ("return args[1] .. #args", "return args[0] + args.length", Text("one2")),
    ("return call.rest", "return call.rest", Text("one 2")),
    ("return tostring(call.input)", "return String(call.input ?? 'nil')", Text("nil")),
    ("", "", Text("")),
    // Output
    ("log('a') log('b', 'dim') print('c', 1, true)", "log('a'); log('b', 'dim'); print('c', 1, true)", Text("a\nb\nc    1    true")),
    ("out.text({ 'a ', { text = 'b', tone = 'good', bold = true } })", "out.text(['a ', { text: 'b', tone: 'good', bold: true }])", Text("a b")),
    ("out.big(42)", "out.big(42)", Text("42")),
    ("out.table({ 'x', 'y' }, { { 1, 'a' }, { 2.5, true } })", "out.table(['x', 'y'], [[1, 'a'], [2.5, true]])", Text("x\ty\n1\ta\n2.5\ttrue")),
    ("out.table({}, {})", "out.table([], [])", Text("")),
    ("local p = out.progress(0, 'wait') p.set(1, 'done')", "const p = out.progress(0, 'wait'); p.set(1, 'done')", Text("done")),
    ("local t = out.text('old') log('between') t.set('new', 'good')", "const t = out.text('old'); log('between'); t.set('new', 'good')", Text("new\nbetween")),
    ("out.list({ 'plain', { title = 'row', subtitle = 'x' } })", "out.list(['plain', { title: 'row', subtitle: 'x' }])", Text("plain\nrow")),
    ("out.text('x', 'loud')", "out.text('x', 'loud')", Error("a tone is")),
    ("out.table({ 'x' }, { 1 })", "out.table(['x'], [1])", Error("the rows must be a list")),
    ("out.list({ { titel = 'x' } })", "out.list([{ titel: 'x' }])", Error("“titel” isn't known here. Known are: title, subtitle")),
    ("out.progress('much')", "out.progress('much')", Error("the value must be a number")),
    ("for i = 1, 201 do out.big(i) end", "for (let i = 0; i < 201; i++) out.big(i)", Error("can make 200 blocks")),
    // Storage
    ("store.set('k', { a = { 1, 2 }, b = 'x' }) return store.get('k').b .. store.get('k').a[2]",
     "store.set('k', { a: [1, 2], b: 'x' }); return store.get('k').b + store.get('k').a[1]", Text("x2")),
    ("return tostring(store.get('nothing'))", "return String(store.get('nothing') ?? 'nil')", Text("nil")),
    ("local a = store.add('l', 'x') store.add('l', 'y') local all = store.all('l') store.remove(a) return #all .. all[1].value .. #store.keys('l/')",
     "const a = store.add('l', 'x'); store.add('l', 'y'); const all = store.all('l'); store.remove(a); return all.length + all[0].value + store.keys('l/').length",
     Text("2x1")),
    ("store.set('big', string.rep('x', 900000)) for i = 1, 6 do store.set('big' .. i, store.get('big')) end",
     "store.set('big', 'x'.repeat(900000)); for (let i = 0; i < 6; i++) store.set('big' + i, store.get('big'))", Error("storage is full")),
    ("store.set('x', print)", "store.set('x', undefined); throw Error(`a function can't be stored`)", Error("a function can't be stored")),
    // JSON
    ("local v = json.decode('{\"a\":[1,null,2.5],\"b\":null}') return tostring(v.b) .. #v.a .. tostring(v.a[2] == null) .. v.a[3]",
     "const v = json.decode('{\"a\":[1,null,2.5],\"b\":null}'); return 'nil' + v.a.length + (v.a[1] === null) + v.a[2]", Text("nil3true2.5")),
    ("return json.encode({ 1, 2.0, 'x', { a = true } })", "return json.encode([1, 2.0, 'x', { a: true }])", Text("[1,2,\"x\",{\"a\":true}]")),
    ("json.decode('{')", "json.decode('{')", Error("JSON")),
    ("local t = {} t.t = t json.encode(t)", "const t = {}; t.t = t; json.encode(t)", Error("c")),
    // Time
    ("return time.format(1798133400, '%Y-%m-%d %H:%M', 'Europe/Amsterdam')", "return time.format(1798133400, '%Y-%m-%d %H:%M', 'Europe/Amsterdam')", Text("2026-12-24 18:30")),
    ("return time.parse('Thu, 24 Dec 2026 17:30:00 +0000')", "return time.parse('Thu, 24 Dec 2026 17:30:00 +0000')", Text("1798133400")),
    ("local p = time.parts(1798133400, 'UTC') return p.year .. '/' .. p.month .. '/' .. p.weekday", "const p = time.parts(1798133400, 'UTC'); return p.year + '/' + p.month + '/' + p.weekday", Text("2026/12/4")),
    ("return time.from({ year = 2026, month = 12, day = 24 }, 'UTC')", "return time.from({ year: 2026, month: 12, day: 24 }, 'UTC')", Text("1798070400")),
    ("return tostring(time.now() > 1.7e9 and time.parts().year > 2025)", "return String(time.now() > 1.7e9 && time.parts().year > 2025)", Text("true")),
    ("time.parse('soon')", "time.parse('soon')", Error("“soon” isn't a date")),
    // The web
    ("local w = http.json('http://api.example.org/json') return w.rain[3]", "const w = http.json('http://api.example.org/json'); return String(w.rain[2])", Text("2.5")),
    ("local r = http.get('http://api.example.org/nothing') return r.status .. tostring(r.ok) .. r.body",
     "const r = http.get('http://api.example.org/nothing'); return r.status + String(r.ok) + r.body", Text("404falsenothing here")),
    ("return http.get('http://a.b.example.net/echo', { headers = { ['X-Key'] = 5 } }).body", "return http.get('http://a.b.example.net/echo', { headers: { 'X-Key': 5 } }).body",
     Text("GET\naccept-encoding: identity\naccept: */*\nconnection: close\nhost: a.b.example.net\nuser-agent: launcher/0.1.0\nx-key: 5")),
    ("local r = http.post('http://api.example.org/echo', { a = 1 }) return r.body:match('content%-type: %S+') .. r.body:match('{.*')",
     "const r = http.post('http://api.example.org/echo', { a: 1 }); return r.body.match(/content-type: \\S+/)[0] + r.body.match(/{.*/)[0]", Text("content-type: application/json{\"a\":1}")),
    ("return http.request({ method = 'put', url = 'http://api.example.org/echo', body = 'x' }).body:sub(1, 3)", "return http.request({ method: 'put', url: 'http://api.example.org/echo', body: 'x' }).body.slice(0, 3)", Text("PUT")),
    ("return http.get('http://api.example.org/to?http://x.example.net/json').status", "return String(http.get('http://api.example.org/to?http://x.example.net/json').status)", Text("200")),
    ("return http.get('http://api.example.org/chunked').body", "return http.get('http://api.example.org/chunked').body", Text("hello, world")),
    ("return http.get('http://api.example.org/until-close').body", "return http.get('http://api.example.org/until-close').body", Text("all of it")),
    ("return http.get('http://api.example.org/empty').body", "return http.get('http://api.example.org/empty').body", Text("")),
    ("http.get('http://api.example.org/cut')", "http.get('http://api.example.org/cut')", Error("in the middle of the answer")),
    ("http.get('http://api.example.org/cut-chunk')", "http.get('http://api.example.org/cut-chunk')", Error("in the middle of the answer")),
    ("http.get('http://api.example.org/endless-chunk')", "http.get('http://api.example.org/endless-chunk')", Error("makes no sense")),
    ("http.get('http://api.example.org/headers')", "http.get('http://api.example.org/headers')", Error("too many headers")),
    ("http.get('http://api.example.org/packed')", "http.get('http://api.example.org/packed')", Error("compressed answer")),
    ("local r = http.request({ url = 'http://api.example.org/json', method = 'HEAD' }) return r.status .. r.body .. r.headers['content-type']",
     "const r = http.request({ url: 'http://api.example.org/json', method: 'HEAD' }); return r.status + r.body + r.headers['content-type']", Text("200application/json")),
    ("return http.request({ url = 'http://api.example.org/echo', method = 'DELETE', body = 'x' }).body:sub(-1)",
     "return http.request({ url: 'http://api.example.org/echo', method: 'DELETE', body: 'x' }).body.slice(-1)", Text("x")),
    ("return http.request({ url = 'http://api.example.org/echo', method = 'POST' }).body:match('content%-length: %d')",
     "return http.request({ url: 'http://api.example.org/echo', method: 'POST' }).body.match(/content-length: \\d/)[0]", Text("content-length: 0")),
    ("http.request({ url = 'http://api.example.org/echo', body = 'x' })", "http.request({ url: 'http://api.example.org/echo', body: 'x' })", Error("GET has no body")),
    // A key goes to the host it was meant for, not to where that one points.
    ("return tostring(http.get('http://api.example.org/to?http://x.example.net/echo', { headers = { key = 'secret' } }).body:find('secret'))",
     "return http.get('http://api.example.org/to?http://x.example.net/echo', { headers: { key: 'secret' } }).body.includes('secret') ? 'leaked' : 'nil'", Text("nil")),
    ("return http.get('http://api.example.org/keep?/echo', {}).body:sub(1, 3)", "return http.get('http://api.example.org/keep?/echo', {}).body.slice(0, 3)", Text("GET")),
    ("http.get('http://evil.example/json')", "http.get('http://evil.example/json')", Error("evil.example isn't among the hosts")),
    ("http.get('http://api.example.org/to?http://evil.example/json')", "http.get('http://api.example.org/to?http://evil.example/json')", Error("evil.example isn't among the hosts")),
    ("http.get('http://api.example.org/to?http://127.0.0.1/json')", "http.get('http://api.example.org/to?http://127.0.0.1/json')", Error("127.0.0.1 is a number")),
    ("http.get('http://api.example.org/to?file:///etc/hostname')", "http.get('http://api.example.org/to?file:///etc/hostname')", Error("not allowed: file:")),
    ("http.get('http://api.example.org/loop')", "http.get('http://api.example.org/loop')", Error("too many redirects")),
    ("http.get('http://api.example.org/big')", "http.get('http://api.example.org/big')", Error("more than 4 MB")),
    ("http.get('http://api.example.org/slow', { timeout = 0.2 })", "http.get('http://api.example.org/slow', { timeout: 0.2 })", Error("didn't answer in time")),
    ("http.get('http://api.example.org/drip', { timeout = 0.3 })", "http.get('http://api.example.org/drip', { timeout: 0.3 })", Error("didn't answer in time")),
    ("http.get('http://api.example.org/broken')", "http.get('http://api.example.org/broken')", Error("api.example.org: ")),
    ("http.json('http://api.example.org/nothing')", "http.json('http://api.example.org/nothing')", Error("the answer was 404")),
    ("http.get('http://api.example.org/json', { headers = { Host = 'x' } })", "http.get('http://api.example.org/json', { headers: { Host: 'x' } })", Error("not allowed: the header Host")),
    ("http.get('http://api.example.org/json', { headers = { a = 'x\\r\\nb: c' } })", "http.get('http://api.example.org/json', { headers: { a: 'x\\r\\nb: c' } })", Error("api.example.org: ")),
    ("http.get('http://api.example.org/json', { cash = '1h' })", "http.get('http://api.example.org/json', { cash: '1h' })", Error("“cash” isn't known here")),
    ("for i = 1, 51 do http.get('http://api.example.org/json') end", "for (let i = 0; i < 51; i++) http.get('http://api.example.org/json')", Error("more than 50 requests")),
    // Files
    ("files.write('a.txt', 'hi') return files.read('a.txt') .. files.list()[1].name", "files.write('a.txt', 'hi'); return files.read('a.txt') + files.list()[0].name", Text("hia.txt")),
    ("return files.read(files.folders()[1] .. '/given.txt')", "return files.read(files.folders()[0] + '/given.txt')", Text("given")),
    ("files.read('../secret.txt')", "files.read('../secret.txt')", Error("outside the folders")),
    ("files.read('link')", "files.read('link')", Error("outside the folders")),
    ("files.write('../secret.txt', 'x')", "files.write('../secret.txt', 'x')", Error("outside the folders")),
    // Programs
    ("local r = exec('echo', { 'a b', 3 }) return r.out .. r.code", "const r = exec('echo', ['a b', 3]); return r.out + r.code", Text("a b 3\n0")),
    ("return exec('cat', {}, { input = 'through' }).out", "return exec('cat', [], { input: 'through' }).out", Text("through")),
    ("exec('id')", "exec('id')", Error("id isn't among the programs")),
    ("exec('/usr/bin/echo')", "exec('/usr/bin/echo')", Error("isn't among the programs")),
    ("exec('echo a')", "exec('echo a')", Error("isn't among the programs")),
    // Settings and modules
    ("return settings.city .. settings.count .. tostring(settings.on)", "return settings.city + settings.count + settings.on", Text("Utrecht3true")),
    ("return require('lib').double(21)", "return String(require('lib').double(21))", Text("42")),
    ("return tostring(require('lib') == require('lib'))", "return String(require('lib') === require('lib'))", Text("true")),
    ("require('../lib')", "require('../lib')", Error("isn't the name of a file")),
    ("require('plugin.toml')", "require('plugin.toml')", Error("isn't the name of a file")),
    ("require('nothing')", "require('nothing')", Error("no such file")),
    // Errors name the place in the plugin
    ("\nerror('boom')", "\nthrow new Error('boom')", Error("boom")),
    ("\nlocal x = nil\nx.y = 1", "\nlet x\nx.y = 1", Error("main.")),
    ("open('file:///etc/passwd')", "open('file:///etc/passwd')", Error("only http and https")),
    ("open('https://example.org/')", "open('https://example.org/')", Text("")),
    ("copy('text\\27[31m')", "copy('text\\x1b[31m')", Text("")),
    ("for i = 1, 6 do notify('Rain', 'at 14:00') end", "for (let i = 0; i < 6; i++) notify('Rain', 'at 14:00')", Error("more than 5 notifications")),
];

const RIGHTS: &str = r#"
[[setting]]
name = "city"
default = "Amsterdam"
[[setting]]
name = "count"
default = 3
[[setting]]
name = "on"
default = false
[permissions]
internet = { hosts = ["api.example.org", "*.example.net"], why = "x" }
copy = { why = "x" }
open = { why = "x" }
notify = { why = "x" }
files = { write = true, why = "x" }
exec = { programs = ["echo", "cat"], why = "x" }
"#;

fn both(l: &Launcher, manifest: &str, body: impl Fn(&(&str, &str, Want), usize) -> (String, String)) {
    let commands: String = (0..CASES.len()).map(|i| format!("[[command]]\nname = \"lua-{i}\"\n")).collect();
    let (lua, js): (Vec<String>, Vec<String>) = CASES.iter().enumerate().map(|(i, c)| body(c, i)).unzip();
    let lib = [("lib.lua", "return { double = function(x) return 2 * x end }"), ("lib.js", "exports.double = x => 2 * x")];
    l.install("lua", &(commands.clone() + manifest), &[("main.lua", &lua.join("\n")), lib[0]]);
    l.install("js", &(commands.replace("lua-", "js-") + manifest), &[("main.js", &js.join("\n")), lib[1]]);
}

#[test]
fn the_same_in_both_languages() {
    let (at, _) = server();
    let l = Launcher::new(folder(), Http::with_server(at));
    let body = |(lua, js, _): &(&str, &str, Want), i| {
        (format!("command('lua-{i}', function(args, call) {lua}\nend)"), format!("command('js-{i}', (args, call) => {{ {js}\n}})"))
    };
    both(&l, RIGHTS, body);
    std::fs::write(l.dir.join("secret.txt"), "planted").unwrap();
    let mut wrong = vec![];
    for lang in ["lua", "js"] {
        let given = l.dir.join(format!("given-{lang}"));
        std::fs::create_dir(&given).unwrap();
        assert!(l.asks(lang) && l.error(&format!("{lang}-0")).contains("needs your permission first"));
        l.text(&format!("plugin allow {lang}"));
        l.text(&format!("plugin allow {lang} exec"));
        l.text(&format!("plugin allow {lang} files {}", given.display()));
        l.text(&format!("plugin set {lang} city Utrecht"));
        l.text(&format!("plugin set {lang} on yes"));
        for (i, (.., want)) in CASES.iter().enumerate() {
            let start = std::time::Instant::now();
            let e = l.run(&format!("{lang}-{i} one 2"));
            if start.elapsed().as_millis() > 100 {
                println!("{lang} {} took {:?}", CASES[i].0, start.elapsed());
            }
            let good = match (want, &e.state) {
                (Text(t), State::Done) => e.text() == *t,
                (Error(t), State::Failed(e)) => e.contains(t) && e.lines().count() == 1,
                _ => false,
            };
            if !good {
                wrong.push(format!("{lang} {}: {:?} {:?}", if lang == "lua" { CASES[i].0 } else { CASES[i].1 }, e.state, e.text()));
            }
            if i == 0 {
                std::fs::write(given.join("given.txt"), "given").unwrap();
                std::os::unix::fs::symlink("../secret.txt", given.join("link")).unwrap();
            }
        }
        let others = l.others.lock().unwrap();
        let has = |want: &Event| others.iter().any(|e| format!("{e:?}") == format!("{want:?}"));
        assert!(
            has(&Event::Open { url: "https://example.org/".into(), activation: Default::default() })
                && has(&Event::Copy("text[31m".into()))
        );
        let name = if lang == "lua" { "Lua" } else { "Js" };
        assert!(has(&Event::Notify { title: format!("{name} (plugin): Rain"), text: "at 14:00".into(), buttons: vec![] }));
    }
    assert_eq!(std::fs::read_to_string(l.dir.join("secret.txt")).unwrap(), "planted");
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Nothing works before the user has agreed, and each permission can be switched off again.
#[test]
fn permissions() {
    let (at, count) = server();
    let l = Launcher::new(folder(), Http::with_server(at));
    let lua = "command('get', function() return http.get('http://api.example.org/json').status end)
        command('cached', function() return http.get('http://api.example.org/json', { cache = '1h' }).status end)
        command('copy', function() copy('x') end)";
    let toml = "[[command]]\nname = 'get'\n[[command]]\nname = 'cached'\n[[command]]\nname = 'copy'\n[permissions.internet]\nhosts = ['api.example.org']\nwhy = 'Gets it'\n";
    l.install("web", toml, &[("main.lua", lua)]);
    assert!(l.asks("web") && l.error("get").contains("needs your permission first"));
    assert!(l.text("plugin info web").contains("Only api.example.org. Its reason: Gets it"));
    assert!(l.text("plugin allow web").contains("may use: Internet"));
    assert_eq!(l.text("get"), "200");
    assert_eq!((l.text("cached"), l.text("cached")), ("200".into(), "200".into()));
    assert_eq!(count.load(Ordering::Relaxed), 2); // The second answer was saved.
    assert!(l.error("copy").contains("plugin.toml has no [permissions.copy]"));
    l.text("plugin deny web internet");
    assert!(l.error("get").contains("“internet” is switched off"));
    l.text("plugin allow web internet");
    assert_eq!(l.text("get"), "200");

    // An update that wants more asks again, and says what is new. One with other words only doesn't.
    l.install("web", &toml.replace("Gets it", "Gets more"), &[("main.lua", lua)]);
    assert_eq!(l.text("get"), "200");
    l.install("web", &toml.replace("['api", "['evil.example', 'api"), &[("main.lua", lua)]);
    assert!(l.error("get").contains("needs your permission first"));
    l.text("plugin allow web");
    assert_eq!(l.text("get"), "200");

    // The launcher's own folder, or one around it, is not for plugins.
    l.install(
        "disk",
        "[[command]]\nname = 'disk'\n[permissions.files]\nwhy = 'x'\n",
        &[("main.lua", "command('disk', function() files.write('x', 'x') end)")],
    );
    l.text("plugin allow disk");
    for bad in [l.dir.clone(), l.dir.join("launcher"), l.dir.join("launcher/plugins/disk")] {
        assert!(l.error(&format!("plugin allow disk files {}", bad.display())).contains("itself"));
    }
    std::fs::create_dir(l.dir.join("fine")).unwrap();
    l.text(&format!("plugin allow disk files {}", l.dir.join("fine").display()));
    assert!(l.error("disk").contains("write = true"));
    l.text("plugin disable web");
    assert!(l.error("get").contains("is switched off"));
}

#[test]
fn search_results() {
    let (at, _) = server();
    let l = Launcher::new(folder(), Http::with_server(at));
    let toml = "[search]\nwhy = 'Finds things'\n[[command]]\nname = 'pick'\n[permissions.open]\nwhy = 'x'\n";
    let lua = "search(function(text)
          if text == 'slow' then while true do end end
          return { { title = text .. '!', run = { 'pick', 'a b', '&&' }, more = { { title = 'Page', open = 'https://example.org/' } } }, { title = 'data', data = { 1 } } }
        end)
        command('pick', function(args) return args[1] .. args[2] end)
        on('activate', function(data) return log('got ' .. data[1]) end)";
    let js = "search(text => [{ title: text + '?', run: ['other'] }])";
    l.install("find", toml, &[("main.lua", lua)]);
    l.install("more", "[search]\nprefix = 'm'\nmin = 1\n", &[("main.js", js)]);
    l.engine.opened();
    l.engine.search("hello");
    std::thread::sleep(std::time::Duration::from_millis(50));
    l.text("plugin allow find");
    l.text("plugin allow more");
    let items = l.search("hello");
    assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["hello!", "data"]);
    assert_eq!((items[0].subtitle.as_str(), items[0].provider.as_str()), ("find", "plugins"));
    assert!(matches!(items[0].action, Action::Activate(_)));
    l.activate(&items[0]);
    let e = l.wait(|e| match e {
        Event::Entry(e) if e.state == State::Done && e.input.starts_with("pick") => Some(e.clone()),
        _ => None,
    });
    assert_eq!((e.input.as_str(), e.text().as_str()), ("pick a b &&", "a b&&"));
    l.activate(&items[1]);
    l.wait(|e| matches!(e, Event::Entry(e) if e.text() == "got 1" && e.state == State::Done).then_some(()));
    l.engine.activate(&items[0], 1, Default::default());
    l.wait(|e| matches!(e, Event::Open { url, .. } if url == "https://example.org/").then_some(()));

    let titles: Vec<String> = l.search("m x").into_iter().map(|i| i.title).collect();
    assert_eq!(titles, ["m x!", "data", "x?"]);
    // Another plugin's command is out of reach.
    let mut items = l.search("m x");
    items.retain(|i| i.title == "x?");
    l.activate(&items[0]);
    l.wait(|e| matches!(e, Event::Entry(e) if matches!(&e.state, State::Failed(t) if t.contains("no command"))).then_some(()));
    // Shell commands are nobody's business. A new key ends a search that hangs.
    l.engine.search("$ hello");
    l.engine.search("slow");
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert_eq!(l.search("after").len(), 2);
}

/// Commands to manage plugins, and the template in both languages.
#[test]
fn managing() {
    let l = Launcher::new(folder(), Http::default());
    assert!(l.text("plugin").contains("These come with the launcher"));
    for lang in ["lua", "js"] {
        l.text(&format!("plugin new hello-{lang} {lang}"));
        let e = l.run(&format!("hello-{lang} world"));
        assert_eq!(e.state, State::Done, "{}", e.text());
        assert!(e.text().starts_with("Hello world!\nRun 1, at 20"), "{}", e.text());
        let Block::Text(lines) = &e.blocks[0] else { panic!() };
        assert_eq!(lines[0].0[1].tone, Tone::Accent);
        assert!(l.text(&format!("hello-{lang}")).starts_with("Hello you!\nRun 2"));
    }
    // A folder somewhere else, which stays when the plugin goes.
    let away = l.dir.join("away");
    l.text(&format!("plugin new linked js {}", away.display()));
    assert!(l.text("linked").starts_with("Hello you!"));
    assert!(l.text("plugin remove linked").contains("its folder stays"));
    l.text("plugin remove linked yes");
    assert!(away.join("main.js").exists() && l.error("linked").contains("isn't a command"));
    assert!(l.text(&format!("plugin add {}", away.display())).contains("Needs no permissions"));
    assert!(l.asks("linked") && l.error("linked").contains("needs your permission first"));
    l.text("plugin allow linked");
    assert!(l.text("linked").contains("Run 1,")); // Its old data is gone.

    l.text("plugin remove hello-js yes");
    assert!(!l.dir.join("launcher/plugins/hello-js").exists());
    for (line, words) in [
        ("plugin new hello-lua", "already"),
        ("plugin new ../x", "small letters"),
        ("plugin info nobody", "no plugin"),
        ("plugin boom", "isn't known"),
        ("plugin set hello-lua x 1", "no setting"),
        ("plugin allow hello-lua exec", "doesn't ask for"),
        ("plugin new x lua here", "whole path"),
    ] {
        assert!(l.error(line).contains(words), "{line}: {}", l.error(line));
    }
    // A broken manifest says where, and doesn't hide the others.
    std::fs::write(l.dir.join("launcher/plugins/hello-lua/plugin.toml"), "id = \"hello-lua\"\nnam = 1").unwrap();
    assert!(l.text("plugin reload").contains("plugin.toml, line 2: “nam” isn't known here. Known are: id, name"));
    assert!(l.error("plugin info hello-lua").contains("line 2"));
}
