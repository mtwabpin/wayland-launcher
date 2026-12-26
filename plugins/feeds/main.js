// The page, the commands and the timer. What is kept is in kept.js, how websites are asked in web.js.
const { feeds, name, news, change, put, trim, remove, restore, visit, upgrade } = require("kept");
const { ask, find, renew, reading, waiting, plain, HALF_HOUR } = require("web");
const opml = require("opml");
const { LOGIN, cut, hasPassword } = require("text");

const SHOWN = 200; // articles on the page. The search looks at all of them.
const FEEDS = 200;
const KEPT = 300; // saved articles
const LOAD = 12e6; // characters in one run of the timer. More than 20 MB would end it.
// Seconds. While somebody waits for the page: for one website, and for all.
const EACH = 5;
const TOTAL = 20;

const day = at => time.format(at, "%Y-%m-%d");
const short = at => day(at) === day(time.now()) ? time.format(at, "%H:%M") : time.format(at, "%-d %b");
const split = text => text.split(/\s+/).filter(Boolean);
const several = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;
const list = names => names.length > 3 ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more` : names.join(", ");
const hashes = tags => tags.map(t => "#" + t).join(" ");
const lower = text => text.toLowerCase();
const hasAll = (text, words) => {
  const all = lower(text);
  return words.every(w => all.includes(w));
};

// An address that can be asked: with the name of a website and nothing around it, such as a password or a port.
const RIGHT = /^https:\/\/[^\s/\\?#@:%]+(:443)?([/\\?#]\S*)?$/i;

const NEVER = "Never";
const TIMES = {
  "Every 30 minutes": 1800, "Every hour": 3600, "Every 3 hours": 10800, "Every 6 hours": 21600, "Every day": 86400, "Every week": 604800,
};
const often = f => f.off ? NEVER : Object.keys(TIMES).find(t => TIMES[t] >= (f.every ?? 0)) ?? "Every week";

// ---------- the list of websites ----------

// “www.example.org #tech 6h”. Returns the line for the log.
function add(words) {
  const every = words.map(w => w.match(/^(\d{1,3})([mhd])$/)).find(Boolean), tags = opml.tags(words.filter(w => w[0] === "#"));
  const [address = "", ...others] = words.filter(w => w[0] !== "#" && w !== every?.[0]);
  if (others.length) throw new Error("That is more than one address. Add one website after the other");
  const { url, title, items } = find(address), all = feeds(), old = all.find(f => f.url === url);
  if (old) return `You follow ${name(old)} already`;
  if (all.length >= FEEDS) throw new Error(`You can follow ${FEEDS} websites at most`);
  const wait = every ? Math.max(every[1] * { m: 60, h: 3600, d: 86400 }[every[2]], HALF_HOUR) : HALF_HOUR;
  const now = time.now(), own = { url, title: cut(title || url, 200), tags, every: wait, checked: now, next: now + wait * 0.9 };
  const key = store.add("feed", own);
  try {
    put(key, items);
  } catch (e) {
    remove(key); // There is no room for its articles.
    throw e;
  }
  return `Added ${own.title}`;
}

// The name of a feed that wasn't taken, never its address: a password can be in it, also when the address is broken.
const named = title => title && !/@|%40|:\\?\//.test(title) && !hasPassword(title) ? `“${cut(title, 60)}”` : "one without a name";

// The list of another feed reader, or an address where it is. Returns lines: how many were added, and why others weren't.
function take(text) {
  const { feeds: found, whole } = opml.read(text.length < 2000 && /^\s*https:\/\/\S+\s*$/.test(text) ? ask(text.trim(), 8).body : text);
  if (!found.length) throw new Error("There are no websites in it. It takes OPML, the format in which feed readers hand on their lists");
  const urls = new Set(feeds().map(f => f.url)), left = new Map(); // the titles for each reason
  let added = 0, failed = 0;
  for (const f of found) {
    const url = f.url.replace(/^(http|feed):/i, "https:");
    let why = null;
    if (url.length > 1000) why = "the address is too long";
    else if (urls.has(url)) why = "already there";
    else if (LOGIN.test(url) || hasPassword(url)) why = "a name or password is in the address, and every backup has this list";
    else if (!RIGHT.test(url)) why = "the address isn't right";
    else if (urls.size + failed >= FEEDS) why = `${FEEDS} websites are the most`;
    else {
      try {
        store.add("feed", { url, title: cut(f.title && !hasPassword(f.title) ? f.title : url, 200), tags: f.tags });
        urls.add(url);
        added += 1;
      } catch (e) {
        failed += 1; // The others may still fit.
        why = plain(e);
      }
    }
    if (why && !left.get(why)?.push(f.title)) left.set(why, [f.title]);
  }
  const not = ([why, titles]) => `${titles.length} not added, ${why}: ${list([...titles.slice(0, 3).map(named), ...titles.slice(3)])}`;
  const rest = whole ? [] : [`Only the beginning of this list was read. ${opml.most} are the most`];
  return [`Added ${several(added, "website")}`, ...[...left].map(not), ...rest];
}

// ---------- the page ----------

const NEW = 0, ALL = 1, SAVED = 2, WEBSITES = 3; // its tabs

let tab = NEW;
let from = ""; // a tag with “#”, or the key of a feed
let wanted = ""; // the words of the search
let sent = ""; // what the field was told to hold. It isn't told again what was typed there, or it would lose what is being typed.
let form = null; // on the tab “Websites”: “import”, or the key of a feed
// { keys: what is left, others: what the timer reads now, all: how many there were, time: seconds left, failed: names, error }
let looking = null;
let note = null; // { text, tone }
let back = null; // { label, run }: how to take the last change back
let stay = new Set(); // What was read since the list was made stays in it, so that it doesn't move under the user's hand.

const place = n => `${n.feed} ${n.id}`;

// Reading 5000 articles takes a while, so the page remembers them. `checked` changes when there are others.
const memory = new Map();
function articles(f) {
  let mine = memory.get(f.key);
  if (!mine || mine.checked !== f.checked) {
    mine = { checked: f.checked, news: news(f.key).map(n => ({ ...n, feed: f.key })) };
    memory.set(f.key, mine);
  }
  return mine.news;
}

// What was read, for each feed: { id: 1 }.
const marks = () => Object.fromEntries(store.all("read:feed").map(({ key, value }) => [key.slice("read:".length), value]));

const counts = f => !f.quiet && !f.off;
const unread = (f, read) => articles(f).filter(n => !read[f.key]?.[n.id]);

// The articles of a tab, the newest first.
function collect(all, read) {
  const words = split(lower(wanted)), names = Object.fromEntries(all.map(f => [f.key, name(f)]));
  const fits = n => !words.length || hasAll(`${n.title} ${n.text} ${n.from}`, words);
  if (tab === SAVED) return store.all("saved").map(({ key, value }) => ({ ...value, saved: key })).filter(fits).reverse();
  const chosen = all.filter(f => from[0] === "#" ? f.tags.includes(from.slice(1)) : !from || f.key === from);
  const some = tab === ALL ? chosen.flatMap(articles)
    : chosen.filter(f => counts(f) || f.key === from).flatMap(f => articles(f).filter(n => !read[f.key]?.[n.id] || stay.has(place(n))));
  return some.map(n => ({ ...n, from: names[n.feed] })).filter(fits).sort((a, b) => b.date - a.date);
}

// Returns how to take it back. Marks of articles that aren't there any more go away with this.
function mark(found, on) {
  const chosen = new Set(found.map(place)), keys = new Set(found.map(n => n.feed)), old = marks();
  for (const f of feeds().filter(f => keys.has(f.key))) {
    const read = articles(f).filter(n => chosen.has(place(n)) ? on : old[f.key]?.[n.id]);
    store.set("read:" + f.key, Object.fromEntries(read.map(n => [n.id, 1])));
  }
  return () => keys.forEach(key => store.get(key) && store.set("read:" + key, old[key] ?? {}));
}

function newsCard(found, all, read) {
  const saved = new Set(store.all("saved").map(s => s.value.id));
  const row = n => {
    const old = !!read[n.feed]?.[n.id], state = tab === ALL && !old ? "new  " : tab === NEW && old ? "read  " : "";
    const buttons = tab === SAVED ? [{ id: "forget", label: "Remove" }]
      : [{ id: "mark", label: old ? "Unread" : "Read" }, { id: "save", label: saved.has(n.id) ? "Saved" : "Save" }];
    const subtitle = cut(`${n.from}  ${n.text}`, 160);
    return { id: n.saved ?? place(n), title: n.title, subtitle, note: state + short(n.date), buttons };
  };
  const empty = split(wanted).length ? "Nothing found" : !all.length ? "Add a website first, on the tab “Websites”"
    : ["You have read everything", "Nothing yet", "“Save” keeps an article here, also when its website drops it"][tab];
  const title = found.length > SHOWN ? `The newest ${SHOWN} of ${found.length}` : "";
  return { id: "news", title, list: found.slice(0, SHOWN).map(row), empty };
}

// What the choice beside the search offers: its label, and the value for `from`.
function choices(all) {
  const tags = [...new Set(all.flatMap(f => f.tags))].sort();
  const result = new Map([["All websites", ""], ...tags.map(t => ["#" + t, "#" + t])]);
  for (const f of all) result.set(result.has(name(f)) ? `${name(f)}, ${f.url}` : name(f), f.key);
  return result;
}

function findCard(all) {
  const fields = [{ id: "words", label: "Search", text: sent }], some = choices(all);
  if (all.length > 1 && tab !== SAVED) {
    fields.push({ id: "from", label: "From", choice: [...some.keys()].find(k => some.get(k) === from), options: [...some.keys()] });
  }
  return { id: "find", form: fields, submit: false };
}

function feedRow(f, read) {
  const times = f.failed > 1 ? `, ${f.failed} times` : "", next = f.next > time.now() ? `. Next try ${short(f.next)}` : "";
  const problem = !reading(f) && f.error && f.error + times + next;
  const about = [problem, f.url, often(f).toLowerCase(), hashes(f.tags), f.notify && "notifies", f.quiet && "doesn't count"];
  const n = counts(f) ? unread(f, read).length : 0;
  return {
    id: f.key, title: name(f), subtitle: about.filter(Boolean).join("  "), note: n ? `${n} new` : "",
    buttons: [{ id: "settings", label: "Settings" }, { id: "delete", label: "Remove", tone: "error" }],
  };
}

function settingsCard(f) {
  return { id: "settings", title: name(f), submit: "Save", form: [
    { id: "name", label: "Name", text: f.name ?? "", hint: f.title },
    { id: "url", label: "Address", text: f.url },
    { id: "tags", label: "Tags", text: f.tags.join(" "), hint: "tech friends" },
    { id: "every", label: "Look for news", choice: often(f), options: [...Object.keys(TIMES), NEVER] },
    { id: "notify", label: "Notify me of new articles", switch: !!f.notify },
    { id: "loud", label: "Show and count what is unread", switch: !f.quiet },
  ] };
}

const OPML = {
  id: "import", submit: "Add these", form: [
    { id: "file", label: "The list of another feed reader (OPML)", file: true, help: "“feeds export | $ cat > feeds.opml” writes your own" },
    { id: "opml", label: "Or its text, or an address where it is", text: "", lines: 4, hint: "<opml …" },
  ],
};

function websiteCards(all, read) {
  const chosen = all.find(f => f.key === form);
  if (chosen) return [settingsCard(chosen)];
  if (form === "import") return [OPML];
  const add = { id: "add", form: [{ id: "address", label: "Website", text: "", hint: "www.example.org #tech" }], submit: "Add" };
  return [add, { id: "feeds", list: all.map(f => feedRow(f, read)), empty: "You don't follow a website yet" }];
}

function show() {
  const all = feeds(), read = marks(), cards = note ? [{ id: "note", ...note }] : [];
  if (form && form !== "import" && !all.some(f => f.key === form)) form = null;
  const found = tab === WEBSITES ? [] : collect(all, read);
  cards.push(...(tab === WEBSITES ? websiteCards(all, read) : [findCard(all), newsCard(found, all, read)]));
  const n = all.filter(counts).reduce((sum, f) => sum + unread(f, read).length, 0), buttons = [];
  // In place of the button, so that the news stays where it is.
  const at = looking && looking.all - looking.keys.length - looking.others.length + 1;
  buttons.push(looking ? { id: "busy", label: `Looking at website ${at} of ${looking.all}` } : { id: "fetch", label: "Look for news" });
  if (tab <= ALL && found.some(n => !read[n.feed]?.[n.id])) buttons.push({ id: "all", label: "Mark all as read" });
  if (tab === WEBSITES) buttons.push(form ? { id: "close", label: "Back" } : { id: "import", label: "Bring a list" });
  if (back) buttons.push({ id: "undo", label: back.label });
  page.open({
    title: "Feeds", tabs: [n ? `New (${n})` : "New", "All", "Saved", "Websites"], tab, cards, buttons, every: looking ? 0.05 : null,
    back: buttons.some(b => b.id === "close") ? "close" : null,
    on: { tick, tab: turn, row, submit, change: typed, button },
  });
}

function turn(number) {
  [tab, sent, form, note] = [number, wanted, null, null];
  stay.clear();
  show();
}

function typed(field, value, card) {
  if (card !== "find") return;
  if (field === "from") {
    choose(value);
    return show();
  }
  wanted = value;
  const all = feeds(), read = marks();
  page.card("news", newsCard(collect(all, read), all, read)); // Only the list: the user may be writing still.
}
function choose(label) {
  from = choices(feeds()).get(label) ?? "";
  stay.clear();
}

function submit(values, card) {
  note = null;
  try {
    if (card === "find") {
      wanted = sent = values.words;
      if (values.from) choose(values.from);
    } else if (card === "settings") {
      settle(store.get(form), values);
      form = null;
    } else if (card === "import") {
      const text = values.file?.text ?? values.opml;
      if (!text.trim()) return;
      const said = take(text);
      note = { text: said.join("\n"), tone: said.length > 1 ? "warn" : "good" };
      form = null;
      look();
    } else if (values.address.trim()) {
      note = { text: add(split(values.address)), tone: "good" };
    }
  } catch (e) {
    note = { text: plain(e), tone: "error" };
  }
  show();
}

function settle(old, { name, url, tags, every, notify, loud }) {
  if (!old) throw new Error("This website isn't in the list any more");
  if (hasPassword(name) || hasPassword(tags)) {
    throw new Error("The list of websites is in every backup, and that is no place for a password. Take it out of the name and the tags");
  }
  const values = { name: cut(name.trim(), 200), tags: opml.tags(split(tags)), notify, quiet: !loud, off: every === NEVER };
  if (every !== NEVER && every !== often(old)) Object.assign(values, { every: TIMES[every], next: 0 });
  if (url.trim() !== old.url) {
    const now = find(url.trim());
    if (feeds().some(f => f.url === now.url && f.key !== form)) throw new Error("You follow this address already");
    const title = cut(now.title || now.url, 200);
    Object.assign(values, { url: now.url, title, etag: null, modified: null, error: null, failed: 0, next: 0 });
  }
  change(form, values);
}

function row(id, press) {
  note = null;
  if (tab === WEBSITES) {
    if (press === "delete") {
      const label = `Bring back ${cut(name(store.get(id) ?? {}), 40)}`, parts = remove(id);
      back = { label, run: () => restore(id, parts) };
    } else if (press) {
      form = id;
    } else {
      [tab, from, wanted, sent] = [ALL, id, "", ""];
    }
  } else if (tab === SAVED) {
    const n = store.get(id);
    if (press) {
      store.remove(id);
      back = { label: "Bring it back", run: () => store.add("saved", n) };
    } else if (n) {
      follow(n);
    }
  } else {
    article(id, press);
  }
  show();
}

// Feeds hold all sorts of links.
const LINK = /^https?:\/\/./i;
const follow = n => LINK.test(n.link) && open(n.link);

function article(id, press) {
  const all = feeds(), f = all.find(f => id.startsWith(f.key + " ")), n = f && articles(f).find(n => place(n) === id);
  if (!n) return;
  if (press === "save") {
    const saved = store.all("saved"), old = saved.find(s => s.value.id === n.id);
    if (old) store.remove(old.key);
    else if (saved.length >= KEPT) note = { text: `You can save ${KEPT} articles at most. Remove some on the tab “Saved”`, tone: "warn" };
    else store.add("saved", { id: n.id, title: n.title, link: n.link, text: n.text, date: n.date, from: name(f) });
    return;
  }
  const on = press ? !marks()[n.feed]?.[n.id] : true;
  stay.add(id);
  mark([n], on);
  if (!press) follow(n);
}

function button(id) {
  note = null;
  if (id === "fetch") {
    look();
  } else if (id === "all") {
    // Also those that the list has no room for.
    back = { label: "Take “all read” back", run: mark(collect(feeds(), marks()), true) };
    stay.clear();
  } else if (id === "undo") {
    back.run();
    back = null;
  } else if (id !== "busy") {
    form = id === "import" ? id : null;
  }
  show();
}

// ---------- asking the websites ----------

function look() {
  trim();
  const all = feeds(), keys = waiting(all).map(f => f.key), others = all.filter(reading).map(f => f.key);
  if (keys.length + others.length) looking = { keys, others, all: keys.length + others.length, time: TOTAL, failed: [], error: null };
}

// One website or a few quick ones, then the page again. What the user does meanwhile comes in between.
function tick() {
  if (!looking) return;
  const { keys, others, all, failed } = looking, start = time.now(), named = key => name(store.get(key) ?? {});
  if (!keys.length && others.some(k => reading(store.get(k)))) return;
  let spent = 0;
  while (keys.length && spent < 0.3) {
    const key = keys.shift(), { error } = renew(key, Math.min(EACH, looking.time));
    if (error) {
      failed.push(named(key));
      looking.error = plain(error);
    }
    spent = time.now() - start;
  }
  looking.time -= spent;
  const late = looking.time > 0.2 ? [] : keys.splice(0).map(named).filter(Boolean); // They come first the next time.
  if (!keys.length && !others.some(k => reading(store.get(k)))) {
    for (const f of others.map(k => store.get(k))) {
      if (f?.error) failed.push(name(f)), looking.error = f.error;
    }
    const lines = [];
    if (failed.length === all) lines.push(`No news: ${looking.error}`);
    else if (failed.length) lines.push(`No news from ${list(failed)}. The tab “Websites” says why`);
    if (late.length) lines.push(`There was no time left for ${list(late)}. Look again`);
    // What the list of another reader brought stays there, until the user does something else.
    if (lines.length) note = { text: [note?.text, ...lines].filter(Boolean).join("\n"), tone: "warn" };
    looking = null;
  }
  show();
}

function fetch() {
  upgrade();
  trim();
  const start = time.now(), due = waiting(feeds()).filter(f => !(f.next > start)).slice(0, 45), told = [];
  let size = 0, lost = 0, asked = 0, error;
  for (const f of due) {
    if (time.now() - start > 40 || size > LOAD) break; // The next run goes on.
    const answer = renew(f.key, 8);
    asked += 1;
    size += answer.size ?? 0;
    if (answer.lost) lost += 1, error = answer.error;
    if (f.notify) told.push(...(answer.fresh ?? []).map(n => `${name(f)}: ${n.title}`));
  }
  if (told.length) {
    const more = told.length > 6 ? [`and ${told.length - 6} more`] : [];
    try { notify(several(told.length, "new article"), [...told.slice(0, 6), ...more].join("\n")); } catch { } // The user doesn't want them.
  }
  if (asked && lost === asked) throw error; // No internet, most likely. Then the launcher tries again sooner.
}

timer("fetch", () => fetch());

// ---------- the commands ----------

// Each returns a line for the log, or nothing when the page shows it, or false when these are words to look for.
const works = {
  add(words) {
    if (words.length) return add(words);
    tab = WEBSITES;
  },
  import(words, text) {
    if (text.trim()) {
      const [added, ...others] = take(text);
      return [`${added}. The next look for news reads them`, ...others].join("\n");
    }
    [tab, form] = [WEBSITES, "import"];
  },
  export: words => !words.length && opml.write(feeds().map(f => ({ url: f.url, title: name(f), tags: f.tags }))),
  read(words) {
    if (words.length) return false;
    const found = collect(feeds(), marks());
    mark(found, true);
    return found.length ? `Marked ${several(found.length, "article")} as read` : "You have read everything";
  },
  // As many as a plugin may open at a time.
  open(words) {
    if (words.length) return false;
    const found = collect(feeds(), marks()).filter(n => LINK.test(n.link)).slice(0, 3);
    found.forEach(n => open(n.link));
    mark(found, true);
    return found.length ? `Opened ${several(found.length, "article")}` : "You have read everything";
  },
  // A feed that isn't followed.
  show(words) {
    if (words.length !== 1 || !words[0].includes(".")) return false;
    const { title, url, items } = find(words[0]);
    out.text(title || url);
    out.list(items.slice(0, 50).map(n => ({ title: n.title || n.link, subtitle: cut(n.text, 160), open: n.link })));
    return "“feeds add” follows it";
  },
};

command("feeds", (args, call) => {
  upgrade();
  const word = lower(args[0] ?? ""), rest = args.slice(1);
  let line = false;
  try {
    if (Object.hasOwn(works, word)) line = works[word](rest, rest.join(" ") || call.input || "");
  } catch (e) { throw plain(e); }
  if (line) return line;
  if (line === false && args.length) {
    const tag = args[0][0] === "#" ? opml.tags([args[0]])[0] : null;
    if (tag && !feeds().some(f => f.tags.includes(tag))) throw "No website has this tag. “feeds”, tab “Websites”, “Settings” gives it one";
    from = tag ? "#" + tag : "";
    wanted = sent = (tag ? rest : args).join(" ");
    if (wanted) tab = ALL;
  }
  show();
  visit();
});

search(text => {
  const words = split(lower(text));
  const matches = ({ key, value }) => value.filter(n => hasAll(n[0], words)).map(n => [...n, key.slice("index:".length)]);
  const found = store.all("index:feed").flatMap(matches);
  if (!found.length) return [];
  const names = Object.fromEntries(feeds().map(f => [f.key, name(f)]));
  return found.sort((a, b) => b[2] - a[2]).slice(0, 8)
    .map(([title, link, date, feed]) => ({ title, subtitle: `${names[feed]}, ${short(date)}`, data: { feed, link } }));
});

// A result of the search. An article that was opened is read.
on("activate", ({ feed, link }) => {
  open(link);
  const f = feeds().find(f => f.key === feed);
  mark(f ? articles(f).filter(n => n.link === link) : [], true);
});
