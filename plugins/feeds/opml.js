// OPML is how feed readers hand their lists to each other: an <outline> for each feed, in folders that are outlines too. These become tags.
const { hasPassword } = require("text");

const NAMES = { amp: "&", lt: "<", gt: ">", quot: "\"", apos: "'" };
const TAG = /^\p{L}[\p{L}\p{N}_-]{0,23}$/u;
const TAGS = 8;
// What is read of a list at most: more takes too long, or too much memory. Letters, entries, and letters of a name or an address.
const LETTERS = 2_000_000, ENTRIES = 5000, LONG = 20_000;

const decode = text => text.replace(/&(#x[0-9a-f]{1,6}|#\d{1,7}|[a-z]{2,4});/gi, (all, name) => {
  const number = name[0] !== "#" ? null : /^#x/i.test(name) ? parseInt(name.slice(2), 16) : +name.slice(1);
  return number === null ? NAMES[name.toLowerCase()] ?? all : number <= 0x10ffff ? String.fromCodePoint(number) : all;
}).replace(/[\uD800-\uDFFF]/gu, "\uFFFD"); // Half of a letter, which nobody could read. The two halves of one stay as they are.
const encode = text => text.replace(/[\x00-\x1f]/g, " ").replace(/[&<>"]/g, c => `&${Object.keys(NAMES).find(n => NAMES[n] === c)};`);

// “Tech & News” is the tag tech-news. What can't be a tag, such as “2024”, is left out. A list from elsewhere can have any number of any length.
const SOME = 100;
exports.tags = names => {
  const some = names.slice(0, SOME).filter(n => n.length <= SOME && !hasPassword(n));
  const all = some.map(n => n.toLowerCase().replace(/[^\p{L}\p{N}_]+/gu, "-").replace(/^-|-$/g, ""));
  return [...new Set(all.filter(n => TAG.test(n)))].slice(0, TAGS);
};

// Without comments. A pattern would look for the end of each “<!--” again in all that follows.
const bare = text => text.split("<!--").map((part, i) => {
  const end = i ? part.indexOf("-->") : -3;
  return end === -1 ? "" : part.slice(end + 3);
}).join("");

// What is wanted of an outline, and whether it has no end of its own because nothing is in it: { values, empty }. Nothing for a broken one. This goes
// from quote to quote, because a pattern for all of it needs too much time and memory for a long text.
const WANTED = ["text", "title", "xmlurl", "category"];
function attributes(text) {
  const values = {}, sign = /["'<>]/g;
  for (let from = 0, found; (found = sign.exec(text)); from = sign.lastIndex) {
    const before = text.slice(from, found.index).trimEnd();
    if (found[0] === ">") return { values, empty: before.endsWith("/") };
    const end = found[0] === "<" ? -1 : text.indexOf(found[0], sign.lastIndex);
    if (end === -1) return null;
    const name = before.endsWith("=") ? before.slice(0, -1).trimEnd().split(/\s+/).pop().toLowerCase() : "";
    if (WANTED.includes(name)) values[name] = decode(text.slice(found.index + 1, Math.min(end, found.index + 1 + LONG))).trim();
    sign.lastIndex = end + 1; // A “>” in quotes is only a character.
  }
  return null;
}

// { feeds: [{ url, title, tags }], each address once, whole: whether that was all of the list }.
exports.read = list => {
  const text = bare(list.slice(0, LETTERS)), outline = /<(\/?)outline\b/gi, feeds = new Map();
  const folders = []; // For each folder its tags, with those around it.
  let entries = 0, whole = list.length <= LETTERS;
  for (let start = outline.exec(text), next; start; start = next) {
    const from = outline.lastIndex;
    next = outline.exec(text);
    if (start[1]) {
      folders.pop();
      continue;
    }
    entries += 1;
    if (entries > ENTRIES) {
      whole = false;
      break;
    }
    // Never beyond the next one, so that a broken entry costs none of the others.
    const { values, empty } = attributes(text.slice(from, next?.index)) ?? {};
    if (!values) continue;
    const { xmlurl: url, category = "" } = values, title = values.title || values.text || "", around = folders.at(-1) ?? [];
    if (url) {
      const old = feeds.get(url), own = hasPassword(category) ? [] : category.split(/[,/]/, SOME);
      feeds.set(url, { url, title: old?.title || title, tags: exports.tags([...(old?.tags ?? []), ...around, ...own]) });
    }
    if (!empty) folders.push(url ? around : exports.tags([...around, title]));
  }
  return { feeds: [...feeds.values()], whole };
};

exports.most = `${ENTRIES} entries and ${LETTERS / 1e6} million letters`;

exports.write = feeds => [
  "<?xml version=\"1.0\" encoding=\"UTF-8\"?>", "<opml version=\"2.0\">", "  <head><title>Feeds</title></head>", "  <body>",
  ...feeds.map(({ url, title, tags }) => {
    const category = tags.length ? ` category="${encode(tags.join(","))}"` : "";
    return `    <outline type="rss" text="${encode(title)}" title="${encode(title)}" xmlUrl="${encode(url)}"${category}/>`;
  }),
  "  </body>", "</opml>",
].join("\n");
