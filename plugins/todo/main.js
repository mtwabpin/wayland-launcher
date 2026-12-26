// A todo is { text, due, at, done, tags, pin } in the list "todo". due is a day such as "2026-12-24" or null, at a time such as "18:30" or
// null, done the second when it was ticked or null. The launcher and other plugins read them too: what is missing has its default, and a
// field that isn't known here stays as it is.
const when = require("when");

const ROWS = 1000; // of a page. More are too much for one message.
const TAGS = 8;
const TAG = /^\p{L}[\p{L}\p{N}_-]{0,23}$/u;

const all = () => store.all("todo").map(({ key, value }) => ({ ...value, tags: value.tags ?? [], key }));
const tagged = (todos, tags) => todos.filter(t => tags.every(tag => t.tags.includes(tag)));
// The pinned ones first, then in the order of their days and times, those without a day last.
function ordered(todos) {
  const place = t => `${t.pin ? 0 : 1}${t.due ?? "9"} ${t.at ?? "99"}${t.key}`;
  return todos.map(t => [place(t), t]).sort(([a], [b]) => a < b ? -1 : 1).map(([, t]) => t);
}
const waiting = todos => ordered(todos.filter(t => !t.done));
// The last ones first. Those that were ticked together stay in the order in which they stood in the list.
const finished = todos => ordered(todos.filter(t => t.done)).sort((a, b) => b.done - a.done);

const hashes = tags => tags.map(t => "#" + t).join(" ");
// Never in the middle of an emoji: half of one is no text.
const cut = (text, most) => text.slice(0, most).replace(/[\uD800-\uDBFF]$/, "");
const short = text => `“${text.length > 40 ? cut(text, 40) + "…" : text}”`;
const names = todos => todos.length > 2 ? `${todos.length} todos` : todos.map(t => short(t.text)).join(" and ");
function label({ due, at }, today = when.now().due) {
  if (!due) return "Later";
  return (due < today ? "Overdue since " : "") + when.name(due, today) + (at ? " " + at : "");
}
const inside = text => text.replace(/^(Later|Overdue|Today|Tomorrow)/, w => w.toLowerCase()); // the middle of a sentence

// ---------- what others see of it ----------

const moment = t => `${t.due} ${t.at}`;
// The launcher keeps 4000 dates, and plans a year ahead at most. The timer below comes every day.
const DATES = 3000;
const AHEAD = 360 * 86400;

// The days for the agenda, the next reminder, and a number for shaders. Only what has changed is said again: that can be one of 2000.
// `anew`: all of it, because the todos may come from a backup, and then the agenda doesn't know them.
function tell(anew = false) {
  const todos = waiting(all()), told = store.get("told") ?? {}, now = {}, fresh = [];
  for (const t of todos.filter(t => t.due).slice(0, DATES)) {
    const date = { title: cut(t.text, 200), day: t.due, at: t.at ?? null, note: hashes(t.tags), kind: "todo", run: ["todo"] };
    now[t.key] = JSON.stringify(date);
    if (anew || told[t.key] !== now[t.key]) fresh.push({ id: t.key, ...date });
  }
  const gone = Object.keys(told).filter(key => !now[key]);
  gone.forEach(key => agenda.remove(key));
  while (fresh.length) agenda.set(fresh.splice(0, 500)); // One message has room for a megabyte.
  store.set("told", now);
  const next = todos.filter(t => t.due && t.at).map(moment).sort().find(m => m > moment(when.now()));
  const at = next && time.parse(next);
  if (at && at < time.now() + AHEAD) schedule.at(at, { name: "next", data: next }); else schedule.cancel("next");
  give("open", todos.length);
}

// ---------- changes ----------

// Every change goes through here, so that all of it can be taken back at once. `changes`: what each todo becomes. One without a key is new,
// and one that is `gone` is deleted. Returns the line for the log.
function commit(what, changes) {
  const list = changes.map(({ key, gone, ...value }) => {
    const before = key ? store.get(key) : null;
    if (gone) store.remove(key);
    else if (key) store.set(key, value);
    else key = store.add("todo", value);
    return { key, before, gone };
  });
  store.set("undo", { what, list });
  tell();
  return `${what}. “todo undo” takes it back`;
}

function undo() {
  const last = store.get("undo");
  if (!last) throw "There is nothing to take back";
  for (const { key, before, gone } of last.list) {
    if (!before) store.remove(key);
    else if (gone && store.get(key)) store.add("todo", before); // A new todo can have got the key of the last one.
    else store.set(key, before);
  }
  store.remove("undo");
  tell();
  return `Taken back: ${last.what}`;
}

const tick = (todos, on) => {
  const done = on ? Math.floor(time.now()) : null;
  return commit(`${on ? "Ticked" : "Opened again"} ${names(todos)}`, todos.map(t => ({ ...t, done })));
};
const pin = (todos, on) => commit(`${on ? "Pinned" : "Unpinned"} ${names(todos)}`, todos.map(t => ({ ...t, pin: on })));
const remove = todos => commit(`Deleted ${names(todos)}`, todos.map(t => ({ ...t, gone: true })));

function add(todos) {
  const [t] = todos, today = when.now().due, day = inside(label(t, today));
  const one = () => `Added ${short(t.text)}${t.due && t.due < today ? ", " : " for "}${day}${t.tags.map(tag => " #" + tag).join("")}`;
  return commit(todos.length > 1 ? `Added ${todos.length} todos` : one(), todos);
}

// ---------- what was typed ----------

// Whole words such as “#errands”, wherever they are. “#1” and “C#” stay in the text.
function take(words) {
  const is = w => w[0] === "#" && TAG.test(w.slice(1));
  const tags = [...new Set(words.filter(is).map(w => w.slice(1).toLowerCase()))];
  if (tags.length > TAGS) throw `A todo can have ${TAGS} tags at most`;
  return { words: words.filter(w => !is(w)), tags };
}
const split = text => text.split(/\s+/).filter(Boolean);

// “call mom tomorrow at 9 #family”. Without a day in it, it is for the one that `other` says.
function understand(words, other = when.now().due) {
  const { words: rest, tags } = take(words), found = when.end(rest);
  const { due, at } = found ?? { due: other, at: null };
  return { text: (found?.words ?? rest).join(" "), due, at, done: null, tags, pin: false };
}

// ---------- the page ----------

let view = "Open"; // or "Done", or the tags to show
let editing = null; // the key of a todo
let changed = false; // on this page, so that it offers to take that back

function show() {
  const todos = all(), todo = editing && todos.find(t => t.key === editing);
  if (todo) return edit(todo, todo);
  editing = null;
  const known = [...new Set(waiting(todos).flatMap(t => t.tags))].sort().slice(0, 15).map(t => [t]);
  if (Array.isArray(view) && !known.some(t => hashes(t) === hashes(view))) known.push(view);
  const views = ["Open", ...known, "Done"], name = v => Array.isArray(v) ? hashes(v) : v;
  const tags = Array.isArray(view) ? view : [], done = view === "Done", today = when.now().due;
  const list = done ? finished(todos) : waiting(tagged(todos, tags));
  const day = t => done ? when.name(time.format(t.done, "%Y-%m-%d"), today) : (t.pin ? "Pinned · " : "") + label(t, today);
  const cards = [{
    id: "list", search: true, empty: done ? "Nothing is done yet" : "Nothing to do",
    list: list.slice(0, ROWS).map(t => ({
      id: t.key, title: cut(t.text, 300), subtitle: hashes(t.tags), note: day(t), check: done,
      buttons: [{ id: "edit", label: "Edit" }, { id: "delete", label: "Delete", tone: "error" }],
    })),
  }];
  if (!done) {
    cards.unshift({
      id: "new", submit: "Add",
      form: [
        { id: "text", label: "New", text: "", hint: "Call mom tomorrow 18:30 #family" },
        { id: "due", label: "Without a day in the text it is for", choice: "Today", options: ["Today", "Tomorrow", "Later"] },
      ],
    });
  }
  if (list.length > ROWS) cards.push({ text: `The other ${list.length - ROWS} are not on this page. Tags divide them`, tone: "dim" });
  const buttons = changed ? [{ id: "undo", label: `Undo: ${store.get("undo").what}` }] : [];
  if (done && list.length) buttons.push({ id: "clear", label: "Delete all of these", tone: "error" });

  const change = (what, ...args) => { what(...args); changed = true; show(); };
  const one = key => all().filter(t => t.key === key); // Nothing, if somebody else has deleted it.
  page.open({
    title: "Todo", tabs: views.map(name), tab: views.findIndex(v => name(v) === name(view)), cards, buttons,
    on: {
      tab: number => { view = views[number]; show(); },
      submit: ({ text, due }) => {
        const other = { Today: when.now().due, Tomorrow: when.read(["tomorrow"]).due, Later: null }[due];
        const todo = understand(split(text), other);
        if (!todo.text) return show();
        change(add, [{ ...todo, tags: [...new Set([...todo.tags, ...tags])].slice(0, TAGS) }]);
      },
      check: (key, on) => change(tick, one(key), on),
      row: (key, button) => {
        if (button === "delete") return change(remove, one(key));
        editing = key;
        show();
      },
      button: id => {
        if (id === "clear") return change(remove, finished(all()));
        undo();
        changed = false;
        show();
      },
    },
  });
}

// `t`: what the fields say. After a mistake that isn't what is saved.
function edit(todo, t, problem) {
  const back = () => { editing = null; show(); };
  const change = (what, ...args) => { what(...args); changed = true; back(); };
  const form = [
    { id: "text", label: "Todo", text: t.text },
    { id: "due", label: "Day", date: t.due ?? "", help: "Without a day it is for later" },
    { id: "at", label: "Time", text: t.at ?? "", hint: "18:30" },
    { id: "tags", label: "Tags", text: Array.isArray(t.tags) ? t.tags.join(" ") : t.tags, hint: "errands work" },
    { id: "pin", label: "Keep it at the top", switch: !!t.pin },
  ];
  page.open({
    title: "Todo", back: "back", cards: [...(problem ? [{ text: problem, tone: "error" }] : []), { id: "edit", form, submit: "Save" }],
    buttons: [
      { id: "tick", label: todo.done ? "Not done" : "Done" }, { id: "delete", label: "Delete", tone: "error" }, { id: "back", label: "Back" },
    ],
    on: {
      submit: values => {
        try {
          change(alter, todo, values);
        } catch (e) {
          edit(todo, values, e.message ?? e);
        }
      },
      button: id => id === "tick" ? change(tick, [todo], !todo.done) : id === "delete" ? change(remove, [todo]) : back(),
    },
  });
}

function alter(todo, { text, due, at, tags, pin }) {
  const { words, tags: more } = take(split(text));
  const own = tags.split(/[\s,#]+/).filter(Boolean);
  if (!own.every(t => TAG.test(t))) throw "A tag begins with a letter and has only letters, numbers, - and _, 24 at most";
  if (!words.length) throw "A todo needs a text";
  const clock = at.trim() ? when.clock(at) : null;
  if (at.trim() && !clock) throw "This isn't a time. Write 18:30 or 6:30 pm";
  const both = take([...own, ...more].map(t => "#" + t)).tags;
  const day = due || (clock ? when.now().due : null);
  return commit(`Changed ${short(todo.text)}`, [{ ...todo, text: words.join(" "), due: day, at: clock, tags: both, pin }]);
}

// ---------- the command ----------

// The todos with these numbers in “todo list”, or in “todo all”, where the finished ones follow.
function numbered(numbers) {
  const todos = all(), list = [...waiting(todos), ...finished(todos)];
  const missing = numbers.find(n => !list[n - 1]);
  if (missing) throw `There is no todo ${missing}. “todo all” shows the numbers`;
  return [...new Set(numbers.map(n => list[n - 1]))];
}

const many = {
  done: todos => tick(todos, true), undo: todos => tick(todos, false), rm: remove,
  pin: todos => pin(todos, true), unpin: todos => pin(todos, false),
};
const single = {
  edit([todo], words) {
    const { words: rest, tags } = take(words);
    if (!rest.length) throw "What should it be? “todo edit 1 buy oat milk”";
    return commit(`Changed ${short(todo.text)} to ${short(rest.join(" "))}`, [{ ...todo, text: rest.join(" "), tags: joined(todo, tags) }]);
  },
  due([todo], words) {
    const found = when.read(words);
    if (!found) throw "This isn't a day. Write today, fri 18:30, 19 dec, in 2 weeks or none";
    return commit(`Changed ${short(todo.text)}: ${inside(label(found))}`, [{ ...todo, ...found }]);
  },
  tag([todo], words) {
    const { tags } = take(words.map(w => "#" + w.replace(/^#/, "")));
    return commit(`Tagged ${short(todo.text)} ${hashes(tags)}`, [{ ...todo, tags: joined(todo, tags) }]);
  },
  untag([todo], words) {
    const { tags } = take(words.map(w => "#" + w.replace(/^#/, "")));
    return commit(`Took ${hashes(tags)} away from ${short(todo.text)}`, [{ ...todo, tags: todo.tags.filter(t => !tags.includes(t)) }]);
  },
};
const joined = (todo, tags) => take([...todo.tags, ...tags].map(t => "#" + t)).tags;

function list(tags, done) {
  const todos = all(), today = when.now().due, rows = [...waiting(todos), ...(done ? finished(todos) : [])];
  const shown = rows.map((t, i) => ({ ...t, number: i + 1 })).filter(t => tagged([t], tags).length);
  if (!shown.length) return "Nothing to do";
  const about = t => [hashes(t.tags), t.done ? "done" : (t.pin ? "pinned, " : "") + label(t, today)].filter(Boolean).join("  ");
  out.list(shown.slice(0, ROWS).map(t => ({ title: `${t.number}  ${t.text}`, subtitle: about(t), id: t.key, data: { edit: t.key } })));
  out.text("todo done 1 3, edit 1 …, due 1 fri 18:30, tag 1 …, pin 1, rm 1, undo", "dim");
}

command("todo", (args, call) => {
  if (store.get("told") === undefined) tell(); // The todos of version 1.0.
  const [first = "", ...rest] = args, word = first.toLowerCase(), { words, tags } = take(rest);
  if (!args.length && call.input?.trim()) {
    // From a pipe: one in each line.
    const lines = call.input.split("\n").map(l => understand(split(l.replace(/^\s*[-*] (\[ \] )?/, "")))).filter(t => t.text);
    if (lines.length > 200) throw "These are more than 200 lines";
    return lines.length ? add(lines) : "Nothing to add";
  }
  if (word === "undo" && !rest.length) return undo();
  if (word === "clear" && !rest.length) {
    const old = finished(all());
    return old.length ? remove(old) : "Nothing is done yet";
  }
  if ((word === "list" || word === "all") && !words.length) return list(tags, word === "all");
  // Only with numbers: “todo done 2”, but “todo pin up the poster” is something to do.
  const isNumber = w => /^\d{1,4}$/.test(w);
  if (Object.hasOwn(many, word) && rest.length && rest.every(isNumber)) return many[word](numbered(rest));
  if (Object.hasOwn(single, word) && rest.length > 1 && isNumber(rest[0])) return single[word](numbered([rest[0]]), rest.slice(1));

  const todo = understand(word === "add" && rest.length ? rest : args);
  if (todo.text) return add([todo]);
  if (todo.tags.length) view = todo.tags;
  show();
});

// A row of “todo list”, or a result of the search.
on("activate", ({ edit: key, done, gone }) => {
  const todos = all().filter(t => t.key === (key ?? done ?? gone));
  if (!todos.length) throw "This todo isn't there any more";
  if (done) return log(tick(todos, true));
  if (gone) return log(remove(todos));
  editing = key;
  show();
});

search(text => {
  const words = text.toLowerCase().split(/\s+/), today = when.now().due;
  const found = waiting(all().filter(t => words.every(w => `${t.text} ${hashes(t.tags)}`.toLowerCase().includes(w))));
  return found.slice(0, 5).map(t => ({
    title: t.text, subtitle: [label(t, today), hashes(t.tags)].filter(Boolean).join(" · "), id: t.key, data: { edit: t.key },
    more: [{ title: "Done", data: { done: t.key } }, { title: "Delete", data: { gone: t.key } }],
  }));
});

on("changed", () => tell()); // Another plugin has added or ticked a todo.

// The time of a todo has come, or was there while the computer slept.
on("schedule", run => {
  const from = run.data, to = moment(when.now()); // The run itself can come later than that.
  const due = waiting(all()).filter(t => t.due && t.at && moment(t) >= from && moment(t) <= to);
  tell(); // The next one.
  try {
    if (due.length === 1) notify(due[0].text, [label(due[0]), hashes(due[0].tags)].filter(Boolean).join("  "));
    else if (due.length) notify(`${due.length} todos`, due.map(t => `${t.at} ${t.text}`).join("\n"));
  } catch { } // The user doesn't want notifications.
});

timer("remind", () => {
  tell(true);
  const today = when.now().due, due = waiting(all()).filter(t => t.due && t.due <= today);
  if (!due.length) return;
  try {
    notify(`${due.length} for today`, due.map(t => t.at && t.due === today ? `${t.at} ${t.text}` : t.text).join("\n"));
  } catch { } // The user doesn't want notifications.
});
