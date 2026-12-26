// What a plugin finds when it starts. prelude.lua does the same for Lua: change both together.
// ask(json) sends a request to the launcher. It returns the answer as JSON, or throws.
(ask, evaluate, readFeed, base, names) => {
  const g = globalThis, handlers = { command: {}, timer: {}, event: {}, page: {} };
  const call = (name, args) => {
    const answer = ask(JSON.stringify([name, ...args], (k, v) => v === undefined ? null : v));
    return answer === "null" ? undefined : JSON.parse(answer);
  };

  for (const name of names) {
    const [space, key] = name.split("."), f = (...args) => call(name, args);
    if (key) (g[space] ??= {})[key] = f; else g[space] = f;
  }

  // A block in the log that can change later: const p = out.progress(0, "Loading"); p.set(1, "Done")
  for (const kind of ["text", "grid", "big", "table", "list", "progress"]) {
    out[kind] = (...args) => {
      const number = call("out." + kind, args);
      return { set: (...args) => call("out.set", [number, kind, ...args]) };
    };
  }

  const events = ["tab", "button", "row", "check", "select", "change", "submit", "key", "tick", "closed"];
  page.open = p => {
    const { on, ...rest } = Object(p);
    if (on) {
      const other = Object.keys(on).find(name => !events.includes(name));
      if (other) throw new Error(`page.open: there is no event “${other}”. There are: ${events.join(", ")}`);
      handlers.page = { ...on };
    }
    return call("page.open", [rest]);
  };

  g.print = (...values) => call("log", [values.map(String).join("\t")]);
  g.console = { log: g.print, info: g.print, warn: g.print, error: g.print };
  g.json = { encode: value => JSON.stringify(value) ?? "null", decode: text => JSON.parse(text) };

  // The plugin's database. It is in this process, and only its pages go to the launcher.
  const inBase = (what, sql, lists) => {
    try {
      return JSON.parse(base(what, sql, JSON.stringify(lists)));
    } catch (e) {
      throw new Error(`db.${{ begin: "transaction", commit: "transaction" }[what] ?? what}: ${e.message}`);
    }
  };
  for (const what of ["query", "exec", "batch"]) {
    db[what] = (sql, values) => {
      if (typeof sql !== "string") throw new TypeError(`db.${what}: the SQL must be text`);
      if (values == null && what !== "batch") return inBase(what, sql, []);
      if (!Array.isArray(values)) throw new TypeError(`db.${what}: the values must be a list`);
      return inBase(what, sql, what === "batch" ? values : [values]);
    };
  }
  db.size = () => inBase("size", "", []);
  // Keeps all that f changes, or nothing of it after an error.
  db.transaction = f => {
    if (typeof f !== "function") throw new TypeError("db.transaction: this needs a function");
    inBase("begin", "", []);
    let value;
    try {
      value = f();
      // What comes after an “await” would run when the transaction is over.
      if (value instanceof Promise) throw new TypeError("db.transaction: the function can't be async");
    } catch (e) {
      base("rollback", "", "[]");
      throw e;
    }
    inBase("commit", "", []);
    return value;
  };

  g.feed = { parse: text => {
    try { return JSON.parse(readFeed(String(text))); } catch (e) { throw new Error("feed.parse: " + e.message); }
  } };

  const handler = (kind, name, f) => {
    if (typeof name !== "string" || typeof f !== "function") throw new TypeError("this needs a name and a function");
    handlers[kind][name] = f;
  };
  g.command = (name, f) => handler("command", name, f);
  g.timer = (name, f) => handler("timer", name, f);
  g.on = (name, f) => handler("event", name, f);
  g.search = f => handler("event", "search", f);

  const loaded = {};
  g.require = name => {
    if (!Object.hasOwn(loaded, name)) {
      const module = { exports: {} }, source = call("source", [name]);
      const f = evaluate("(function (module, exports) {" + source + "\n})", name + ".js");
      loaded[name] = module;
      f(module, module.exports);
    }
    return loaded[name].exports;
  };

  return (kind, name, args) => {
    const f = Object.hasOwn(handlers[kind], name) && handlers[kind][name];
    if (f) return f(...JSON.parse(args));
    if (kind === "page") return;
    throw `no handler for the ${kind} “${name}”`;
  };
}
