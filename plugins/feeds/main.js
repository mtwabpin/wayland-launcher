// A feed is { url, title, checked, error } in the list "feed". Its articles lie under "news:" and its key.
const KEEP = 50;
// Seconds. While somebody waits for the page: for one website, and for all.
const EACH = 5;
const TOTAL = 20;
const news = key => store.get("news:" + key) ?? [];

function when(date) {
  try { return time.parse(date); } catch { return time.now(); }
}

const plain = e => e.message.replace("feed.parse: ", ""); // The place in the code helps nobody.

// `cache`: how old the answer may be.
function read(url, timeout = 8, cache = null) {
  const answer = http.get(url, { timeout, cache });
  if (!answer.ok) throw new Error(`the website answered with ${answer.status}`);
  return answer.body;
}

function update(key, feed_, text) {
  const old = new Map(news(key).map(n => [n.id, n]));
  const now = feed.parse(text);
  const items = now.items.map(({ id, title, link, date, text }) =>
    old.get(id) ?? { id, title: title || text.slice(0, 80) || link, link, text: text.slice(0, 300), date: when(date), seen: time.now() });
  // Some websites send an empty feed for a moment. Their articles would come back as new ones.
  if (items.length) store.set("news:" + key, items.sort((a, b) => b.date - a.date).slice(0, KEEP));
  store.set(key, { ...feed_, title: now.title || feed_.url, checked: time.now(), error: null });
}

// The address may be a website that only names its feed.
function add(address) {
  if (!/^\S+\.\S+$/.test(address)) throw new Error(`“${address}” isn't the address of a website, such as www.example.org`);
  let url = address.replace(/^http:/, "https:");
  if (!url.startsWith("https://")) url = "https://" + url;
  let text = read(url);
  const link = !/<(rss|feed|rdf:RDF)[\s>]/.test(text) && (text.match(/<link[^>]+>/gi) ?? []).find(l => /application\/(rss|atom)\+xml/i.test(l));
  const target = link && link.match(/href=["']?([^"'\s>]+)/i)?.[1].replaceAll("&amp;", "&");
  if (target) {
    const host = url.match(/^https:\/\/[^/]+/)[0];
    url = /^https?:/.test(target) ? target.replace(/^http:/, "https:") : target.startsWith("//") ? "https:" + target : host + "/" + target.replace(/^\//, "");
    text = read(url);
  }
  const old = store.all("feed").find(f => f.value.url === url);
  if (old) return old.value.title;
  feed.parse(text); // Complains before anything is kept.
  const key = store.add("feed", { url });
  update(key, { url }, text);
  return store.get(key).title;
}

function all() {
  const items = store.all("feed").flatMap(f => news(f.key).map(n => ({ ...n, from: f.value.title })));
  return items.sort((a, b) => b.date - a.date);
}

const day = at => time.format(at, "%Y-%m-%d");
const short = at => day(at) === day(time.now()) ? time.format(at, "%H:%M") : time.format(at, "%-d %b");

const visited = store.get("visited") ?? 0; // What came after the last visit is new.
let tab = 0;
let looking = null; // { keys: what is left, others: what the timer reads now, all: how many there were, time: seconds left, failed: names, error }
let note = null;

const name = key => { const f = store.get(key); return f?.title ?? f?.url; };
const names = list => list.length > 3 ? `${list.slice(0, 3).join(", ")} and ${list.length - 3} more` : list.join(", ");

function show(problem) {
  let cards;
  if (tab === 0) {
    const items = all().slice(0, 200);
    cards = note ? [{ id: "note", text: note, tone: "warn" }] : [];
    cards.push({
      id: "news", search: true, empty: store.all("feed").length ? "Nothing yet" : "Add a website first, on the tab “Websites”",
      list: items.map(n => ({ id: n.link || n.id, title: n.title, subtitle: `${n.from}  ${n.text}`.slice(0, 160), note: n.seen > visited ? "new" : short(n.date) })),
    });
  } else {
    cards = [
      { id: "add", form: [{ id: "address", label: "Website", text: "", hint: "www.example.org" }], submit: "Add" },
      {
        id: "feeds", empty: "You don't follow a website yet",
        list: store.all("feed").map(({ key, value: f }) => ({
          id: key, title: f.title ?? f.url, subtitle: f.error ? `${f.url}: ${f.error}` : f.url, buttons: [{ id: "delete", label: "Remove", tone: "error" }],
        })),
      },
    ];
    if (problem) cards.unshift({ text: problem, tone: "error" });
  }
  page.open({
    title: "Feeds", tabs: ["News", "Websites"], tab, cards,
    // In place of the button, so that the news stays where it is.
    buttons: [looking ? { id: "busy", label: `Looking at website ${looking.all - looking.keys.length - looking.others.length + 1} of ${looking.all}` } : { id: "fetch", label: "Look for news" }],
    every: looking ? 0.05 : null,
    on: {
      tick,
      tab: number => { tab = number; show(); },
      row: (id, button) => {
        if (tab === 0) {
          if (/^https?:/.test(id)) open(id);
        } else if (button === "delete") {
          store.remove("news:" + id);
          store.remove(id);
          show();
        }
      },
      submit: ({ address }) => {
        let problem;
        try { if (address.trim()) add(address.trim()); } catch (e) { problem = plain(e); }
        show(problem);
      },
      button: id => {
        const keys = due(), others = store.all("feed").filter(f => reading(f.value)).map(f => f.key);
        if (id !== "fetch" || !(keys.length + others.length)) return;
        looking = { keys, others, all: keys.length + others.length, time: TOTAL, failed: [], error: null };
        note = null;
        show();
      },
    },
  });
}

// One website or a few quick ones, then the page again. What the user does meanwhile comes in between.
function tick() {
  if (!looking) return;
  const { keys, others, all, failed } = looking, start = time.now();
  if (!keys.length && others.some(k => reading(store.get(k)))) return;
  let spent = 0;
  while (keys.length && spent < 0.3) {
    const key = keys.shift();
    const error = renew(key, Math.min(EACH, looking.time)); // Without the cache: whoever asks wants to know it now.
    if (error) {
      failed.push(name(key));
      looking.error = error;
    }
    spent = time.now() - start;
  }
  looking.time -= spent;
  const late = looking.time > 0.2 ? [] : keys.splice(0).map(name).filter(Boolean); // They come first the next time.
  if (!keys.length && !others.some(k => reading(store.get(k)))) {
    for (const f of others.map(k => store.get(k))) {
      if (f?.error) failed.push(f.title ?? f.url), looking.error = new Error(f.error);
    }
    const lines = [];
    if (failed.length === all) lines.push(`No news: ${plain(looking.error)}`);
    else if (failed.length) lines.push(`No news from ${names(failed)}. The tab “Websites” says why`);
    if (late.length) lines.push(`There was no time left for ${names(late)}. Look again`);
    note = lines.join("\n") || null;
    looking = null;
  }
  show();
}

// The ones that waited longest come first, because the time may run out.
// A feed that ends the whole program can't be caught. One that did is left alone for a day.
function due() {
  const feeds = store.all("feed").filter(({ value: f }) => !f.reading || time.now() - f.checked >= 86400);
  return feeds.sort((a, b) => (a.value.checked ?? 0) - (b.value.checked ?? 0)).slice(0, 45).map(f => f.key);
}

// Is the timer reading it at this moment? Later than that, it has ended the whole program.
const reading = f => f?.reading && time.now() - f.checked < 10;

// Read one website. Returns what went wrong.
function renew(key, timeout, cache) {
  const value = store.get(key);
  if (!value) return; // Removed a moment ago.
  store.set(key, { ...value, checked: time.now(), reading: true, error: "this feed can't be read" });
  try {
    update(key, { ...value, reading: false }, read(value.url, timeout, cache));
  } catch (e) {
    store.set(key, { ...value, reading: false, checked: time.now(), error: plain(e) });
    return e;
  }
}

function fetch(cache = "10m") {
  const keys = due(), start = time.now(), errors = [];
  for (const key of keys) {
    if (time.now() - start > 40) break;
    errors.push(renew(key, 8, cache));
  }
  if (keys.length && errors.filter(Boolean).length === keys.length) throw errors[0]; // No internet, most likely. Then the launcher tries again sooner.
}

command("feeds", args => {
  if (args[0] === "add" && args[1]) {
    try { return `Added ${add(args[1])}`; } catch (e) { throw plain(e); }
  }
  if (args.length) throw "type “feeds” or “feeds add www.example.org”";
  show();
  store.set("visited", time.now());
});

timer("fetch", () => fetch());

search(text => {
  const words = text.toLowerCase().split(/\s+/);
  return all().filter(n => n.link && words.every(w => n.title.toLowerCase().includes(w))).slice(0, 8)
    .map(n => ({ title: n.title, subtitle: `${n.from}, ${short(n.date)}`, open: n.link }));
});
