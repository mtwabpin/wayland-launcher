// What a plugin of Kolahal finds in JavaScript. prelude.lua does the same for Lua: change both together. All the work is in Rust, in
// calls.rs: native(name, arguments as JSON) returns JSON, or throws. Requests return a promise there, so they do here, although the answer
// is there already.
(function (native, compile) {
  const g = globalThis;
  const plain = (_, value) => typeof value === "function" ? undefined : typeof value === "bigint" ? Number(value) : value;
  const ask = (name, args) => JSON.parse(native(name, JSON.stringify(args, plain)));
  // The error is made here, so that its stack has the line in the plugin.
  const call = name => (...args) => {
    let answer;
    try { answer = ask(name, args); } catch (e) { throw new Error(e.message); }
    return answer;
  };
  const later = name => async (...args) => {
    try { return ask(name, args); } catch (e) { throw new Error(e.message); }
  };

  const spaces = {
    rss: "parse", store: "get set", secrets: "get", md: "escape", http: "base64",
    fmt: "bold italic underline strike mono code color tag link list table plain bar bars ranges stats clock day ago duration",
    page: "show log", widget: "show clear", form: "error", web: "open", clipboard: "get set", launcher: "run",
    device: "battery network vpn unlocks unlockLimit dnd setDnd work setWork", apps: "list", notifications: "recent",
    todos: "list setDone add", notes: "list add", reminders: "list add", calendar: "events", feeds: "unread",
    usage: "today days data unused summary", wallpaper: "set", files: "list read write delete zip",
    db: "query exec batch size export", schedule: "at list cancel", shader: "give play redraw picture",
  };
  const waiting = { http: "get cached request", rss: "fetch fresh", termux: "run", backup: "text zip files" };
  for (const [all, make] of [[spaces, call], [waiting, later]]) {
    for (const [space, names] of Object.entries(all)) {
      g[space] ??= {};
      for (const name of names.split(" ")) g[space][name] = make(space + "." + name);
    }
  }
  for (const name of ["logs", "status", "allowed", "notify"]) g[name] = call(name);
  g.sleep = later("sleep");

  // log and md.log return the line, which can change while the plugin runs: line.set(title, body, ctx).
  const lines = new WeakSet();
  const logs = (name, markdown) => (...args) => {
    const number = call(name)(...args);
    const line = Object.freeze({ set: (...args) => { call("line.set")(number, markdown, ...args); return line; } });
    lines.add(line);
    return line;
  };
  g.log = logs("log", false);
  g.md.log = logs("md.log", true);
  const show = v => typeof v === "object" && v !== null && !(v instanceof Error) ? JSON.stringify(v) : String(v);
  const print = (...parts) => { g.log(parts.map(show).join(" ")); };
  g.print = print;
  g.console = { log: print, info: print, warn: print, error: print, debug: print };

  // Keeps all that f changes, or nothing of it after an error.
  g.db.transaction = f => {
    if (typeof f !== "function") throw new TypeError("db.transaction expects a function\nSuch as db.transaction(() => { … })");
    call("db.transaction")("begin");
    let result;
    try {
      result = f();
      if (result instanceof Promise) throw new TypeError("db.transaction takes a plain function, not an async one\nMake requests before it");
    } catch (e) {
      ask("db.transaction", ["rollback"]);
      throw e;
    }
    call("db.transaction")("commit");
    return result;
  };

  // Its functions stay here. g is the grid.
  let spec;
  const grid = { cols: 80, rows: 25 };
  for (const name of ["put", "fill", "clear", "box", "bar"]) grid[name] = (...args) => { call("tty." + name)(...args); };
  g.tty = {
    screen(s) {
      if (typeof s !== "object" || s === null) throw new TypeError("tty.screen expects an object\nSuch as tty.screen({ start(g) { … } })");
      if (typeof s.start !== "function" && typeof s.frame !== "function") throw new TypeError("tty.screen needs a start or a frame function");
      call("tty.screen")({ fps: s.fps, title: s.title });
      spec = s;
    },
  };

  // For the plugin's own files that its @modules line names.
  const loaded = new Map();
  g.require = name => {
    if (loaded.has(name)) return loaded.get(name).exports;
    let source;
    try { source = ask("module", [String(name)]); } catch (e) { throw new Error(`no module named '${name}'\n${e.message}`); }
    const module = { exports: {} };
    loaded.set(name, module);
    compile(`(function (module, exports) {${source}\n})`, name + ".js")(module, module.exports);
    return module.exports;
  };

  const run = async f => {
    const value = await f();
    if (value === undefined || value === null || lines.has(value)) return undefined;
    return show(value);
  };
  const screen = async (name, args) => {
    const f = spec?.[name];
    // Any key or click closes a screen that has no function for it.
    const input = name === "key" || name === "tap";
    if (typeof f !== "function") return input ? "close" : undefined;
    const answer = await f.apply(spec, input ? args : [grid, ...args]);
    return answer === false ? "close" : undefined;
  };
  return (what, args) => what === "run" ? run(args[0]) : screen(args[0], args[1]);
})
