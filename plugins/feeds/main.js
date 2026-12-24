// A feed is { url, title, checked, error } in the list "feed". Its articles lie under "news:" and its key.
const KEEP = 50;
const news = key => store.get("news:" + key) ?? [];

function when(date) {
  try { return time.parse(date); } catch { return time.now(); }
}

// `cache`: how old the answer may be.
function read(url, cache) {
  const answer = http.get(url, { timeout: 8, cache });
  if (!answer.ok) throw new Error(`the website answered with ${answer.status}`);
  return answer.body;
}

function update(key, feed_, text) {
  const old = new Map(news(key).map(n => [n.id, n]));
  const now = feed.parse(text);
  const items = now.items.map(({ id, title, link, date, text }) =>
    old.get(id) ?? { id, title: title || text.slice(0, 80) || link, link, text: text.slice(0, 300), date: when(date), seen: time.now() });
  store.set("news:" + key, items.sort((a, b) => b.date - a.date).slice(0, KEEP));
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

function show(problem) {
  let cards;
  if (tab === 0) {
    const items = all().slice(0, 200);
    cards = [{
      id: "news", search: true, empty: store.all("feed").length ? "Nothing yet" : "Add a website first, on the tab “Websites”",
      list: items.map(n => ({ id: n.link || n.id, title: n.title, subtitle: `${n.from}  ${n.text}`.slice(0, 160), note: n.seen > visited ? "new" : short(n.date) })),
    }];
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
    title: "Feeds", tabs: ["News", "Websites"], tab, cards, buttons: [{ id: "fetch", label: "Look for news" }],
    on: {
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
        try { if (address.trim()) add(address.trim()); } catch (e) { problem = e.message; }
        show(problem);
      },
      button: () => { fetch(null); show(); }, // Whoever asks wants to know it now.
    },
  });
}

// The ones that waited longest come first, because the time may run out.
function fetch(cache = "10m") {
  const feeds = store.all("feed").sort((a, b) => (a.value.checked ?? 0) - (b.value.checked ?? 0));
  const start = time.now();
  let failed = 0, error;
  for (const { key, value } of feeds.slice(0, 45)) {
    if (time.now() - start > 40) break;
    // A feed that ends the whole program can't be caught. This one did, so the others come first for a day.
    if (value.reading && time.now() - value.checked < 86400) continue;
    store.set(key, { ...value, checked: time.now(), reading: true, error: "this feed can't be read" });
    try {
      update(key, { ...value, reading: false }, read(value.url, cache));
    } catch (e) {
      failed++;
      error = e;
      store.set(key, { ...value, reading: false, checked: time.now(), error: e.message });
    }
  }
  if (failed > 0 && failed === feeds.length) throw error; // No internet, most likely. Then the launcher tries again sooner.
}

command("feeds", args => {
  if (args[0] === "add" && args[1]) {
    try { return `Added ${add(args[1])}`; } catch (e) { throw e.message.replace("feed.parse: ", ""); } // The place in the code helps nobody.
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
