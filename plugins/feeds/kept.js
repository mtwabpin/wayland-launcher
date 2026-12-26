// What is kept. A feed is { url, title, name, tags, every, notify, quiet, off } in the list "feed", with how it went the last time:
// { checked, next, error, failed, lost, etag, modified, reading, kept }. Beside it, under the key of the feed with a word in front:
// "news:" its articles, { id, title, link, text, date, seen }
// "index:" the newest of them as [title, link, date], because a search has no time for all
// "read:" what was read, { id: 1 }. Only the page writes this, and the others are only written after a website was asked. So neither undoes
// what the other one does at the same moment.
const { LOGIN, cut, hasPassword } = require("text");

const ARTICLES = 5000; // of all feeds together
const KEEP = 100; // of one feed
const ROOM = 3600 << 10; // bytes for all articles and their marks, and for what the search sees. The launcher keeps 5 MB for a plugin.
const SEARCHED = 600 << 10;

const feeds = () => store.all("feed").map(({ key, value }) => ({ ...value, tags: value.tags ?? [], key }));
const name = f => f.name || f.title || f.url;
const news = key => store.get("news:" + key) ?? [];

// Only these values: the page may have changed others while a website was asked.
function change(key, values) {
  const old = store.get(key);
  if (old) store.set(key, { ...old, ...values });
}

function bytes(text) {
  let n = 0;
  for (const c of text) n += c < "\x80" ? 1 : c < "\u0800" ? 2 : c.length === 1 ? 3 : 4;
  return n;
}

// The time of an article, but never one to come, or it would stay on top. null: it has none.
function when(text) {
  // Most dates name their zone, and need no help from the launcher. That counts with 500 articles in a feed.
  const at = /(GMT|UTC|Z|[+-]\d\d:?\d\d)$/.test(text) ? Date.parse(text) / 1000 : NaN;
  try { return Math.min(at || time.parse(text), time.now()); } catch { return null; }
}

const count = () => store.keys("feed/").length || 1;
const most = n => Math.max(10, Math.min(KEEP, Math.floor(ARTICLES / n)));

// These articles, the newest first, as far as there is room.
function keep(key, articles) {
  const n = count(), kept = articles.slice(0, most(n)), size = () => bytes(JSON.stringify([kept, kept.map(a => a.id)]));
  while (kept.length > 1 && size() > ROOM / n) kept.splice(Math.floor(kept.length * 0.8));
  const index = kept.filter(a => a.link).map(a => [a.title, a.link, Math.floor(a.date)]);
  while (index.length && bytes(JSON.stringify(index)) > SEARCHED / n) index.splice(Math.floor(index.length * 0.8));
  store.set("news:" + key, kept);
  store.set("index:" + key, index);
  change(key, { kept: kept.length });
  return kept;
}

// With more feeds each of them has less room.
function trim() {
  const all = feeds(), n = most(all.length || 1);
  all.filter(f => f.kept > n).forEach(f => keep(f.key, news(f.key)));
}

// Put what a website has sent beside what is there. Returns the new articles.
function put(key, items) {
  const now = time.now(), n = most(count());
  const old = new Map(news(key).map(n => [n.id, n]));
  let before = now;
  const sent = items.map(({ id, title, link, text, date }) => {
    id = id.slice(-1000).replace(/^[\uDC00-\uDFFF]/, "");
    // An article without a date is a little older than the one before it. One that is known keeps its time.
    const at = old.get(id)?.date ?? when(date) ?? before - 0.001;
    before = at;
    return {
      id, title: cut(title || text || link, 200), link: link.length > 1000 ? "" : link, text: cut(text, 200),
      date: at, seen: old.get(id)?.seen ?? now,
    };
  });
  const newest = all => all.sort((a, b) => b.date - a.date).slice(0, n);
  const kept = keep(key, newest([...new Map([...old.values(), ...newest(sent)].map(a => [a.id, a])).values()]));
  return kept.filter(a => !old.has(a.id));
}

// Returns what `restore` needs.
function remove(key) {
  const all = [key, "news:" + key, "index:" + key, "read:" + key].map(k => [k, store.get(k)]);
  all.forEach(([k]) => store.remove(k));
  return all.map(([, value]) => value);
}
function restore(key, [feed, ...parts]) {
  // The key of the last feed is free again when it is removed, so another one can have it.
  if (store.get(key)) key = store.add("feed", feed); else store.set(key, feed);
  ["news:", "index:", "read:"].forEach((start, i) => store.set(start + key, parts[i]));
}

// The user looks at the page. Version 1.0 knows only this time, so going back to it loses nothing.
// “marked” comes first, and `upgrade` reads it last: another run can look between the two, and must not take this for a visit of version 1.0.
function visit() {
  const now = time.now();
  store.set("marked", now);
  store.set("visited", now);
}

// An address with a password can still be in the store, for example from a backup. No website is ever asked with it, so only this part goes.
function forget() {
  for (const f of feeds()) {
    const url = f.url.replace(LOGIN, "https://"), bare = (text, other) => hasPassword(text ?? "") ? other : text;
    const title = bare(f.title, url), name = bare(f.name, "");
    if (url !== f.url || title !== f.title || name !== f.name) change(f.key, { url, title, name, next: 0 });
  }
}

// The user comes from version 1.0, for the first time or after going back to it. That version only knows “visited”, so this is the later one then.
// What was there when they looked at the page of that version is read.
function upgrade() {
  forget();
  const visited = store.get("visited") ?? 0, marked = store.get("marked") ?? 0;
  if (visited <= marked) return;
  const all = feeds().map(f => f.key), gone = key => !all.includes(key.slice(key.indexOf(":") + 1));
  ["index:", "read:"].forEach(start => store.keys(start).filter(gone).forEach(key => store.remove(key)));
  for (const key of all) {
    const old = store.get("read:" + key) ?? {}, read = n => old[n.id] || (n.seen > marked && n.seen <= visited);
    store.set("read:" + key, Object.fromEntries(keep(key, news(key)).filter(read).map(n => [n.id, 1])));
  }
  if (!(store.get("marked") > visited)) store.set("marked", visited); // Or the user has looked at the page meanwhile.
}

module.exports = { feeds, name, news, change, put, trim, remove, restore, visit, upgrade };
