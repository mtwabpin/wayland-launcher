// A todo is { text, due, done } in the list "todo". due is a day such as "2026-12-24" or null, done the time when it was ticked.
const day = later => {
  const now = time.parts(time.now());
  return time.format(time.from({ year: now.year, month: now.month, day: now.day + later }), "%Y-%m-%d");
};
const days = { today: () => day(0), tomorrow: () => day(1), later: () => null };

const label = due => {
  if (!due) return "Later";
  if (due < day(0)) return "Overdue since " + short(due);
  return due === day(0) ? "Today" : due === day(1) ? "Tomorrow" : short(due);
};
const short = due => time.format(time.parse(due), "%-d %b");

// The open ones come in the order of their days, those without a day last.
const waiting = () => store.all("todo").map(t => ({ key: t.key, ...t.value })).filter(t => !t.done).sort((a, b) => order(a) < order(b) ? -1 : 1);
const order = t => (t.due ?? "9") + t.key;
const done = () => store.all("todo").map(t => ({ key: t.key, ...t.value })).filter(t => t.done).sort((a, b) => b.done - a.done);

const add = (text, due) => store.add("todo", { text, due, done: null });
const change = (key, values) => {
  const old = store.get(key);
  if (old) store.set(key, { ...old, ...values });
};

let tab = 0, deleted;

function show() {
  const list = {
    id: "list", search: true, empty: tab ? "Nothing is done yet" : "Nothing to do",
    list: (tab ? done() : waiting()).map(t => ({
      id: t.key, title: t.text, note: tab ? short(time.format(t.done, "%Y-%m-%d")) : label(t.due), check: !!t.done,
      buttons: [{ id: "delete", label: "Delete", tone: "error" }],
    })),
  };
  const form = {
    id: "new", submit: "Add",
    form: [{ id: "text", label: "New", text: "", hint: "Something to do" }, { id: "due", label: "Due", choice: "Today", options: ["Today", "Tomorrow", "Later"] }],
  };
  page.open({
    title: "Todo", tabs: ["Open", "Done"], tab, cards: tab ? [list] : [form, list],
    buttons: deleted ? [{ id: "undo", label: `Bring back “${deleted.text}”` }] : [],
    on: {
      tab: number => { tab = number; show(); },
      submit: ({ text, due }) => {
        if (text.trim()) add(text.trim(), days[due.toLowerCase()]());
        show();
      },
      check: (key, on) => { change(key, { done: on ? time.now() : null }); show(); },
      row: (key, button) => {
        if (button !== "delete") return;
        deleted = store.get(key);
        store.remove(key);
        show();
      },
      button: () => {
        store.add("todo", deleted);
        deleted = undefined;
        show();
      },
    },
  });
}

command("todo", args => {
  if (!args.length) return show();
  const last = args.at(-1).toLowerCase(), more = args.length > 1;
  const date = more && /^\d{4}-\d\d-\d\d$/.test(last);
  const word = more && Object.hasOwn(days, last);
  if (date) time.parse(last); // Complains about 2026-02-30.
  const due = date ? last : word ? days[last]() : day(0);
  add((date || word ? args.slice(0, -1) : args).join(" "), due);
  return `Added to your list: ${label(due).toLowerCase()}`;
});

search(text => {
  const words = text.toLowerCase().split(/\s+/);
  return waiting().filter(t => words.every(w => t.text.toLowerCase().includes(w))).slice(0, 5)
    .map(t => ({ title: t.text, subtitle: label(t.due), run: ["todo"] }));
});

timer("remind", () => {
  const due = waiting().filter(t => t.due && t.due <= day(0)).map(t => t.text);
  if (!due.length) return;
  try {
    notify(`${due.length} for today`, due.join("\n"));
  } catch { } // The user doesn't want notifications.
});
