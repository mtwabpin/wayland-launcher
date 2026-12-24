// What a plugin finds when it starts. prelude.lua does the same for Lua: change both together.
// ask(json) sends a request to the launcher. It returns the answer as JSON, or throws.
(ask, evaluate, names) => {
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
  for (const kind of ["text", "big", "table", "list", "progress"]) {
    out[kind] = (...args) => {
      const number = call("out." + kind, args);
      return { set: (...args) => call("out.set", [number, kind, ...args]) };
    };
  }

  g.print = (...values) => call("log", [values.map(String).join("\t")]);
  g.console = { log: g.print, info: g.print, warn: g.print, error: g.print };
  g.json = { encode: value => JSON.stringify(value) ?? "null", decode: text => JSON.parse(text) };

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
    throw `no handler for the ${kind} “${name}”`;
  };
}
