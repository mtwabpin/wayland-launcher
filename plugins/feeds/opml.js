// OPML is how feed readers hand their lists to each other: an <outline> for each feed, in folders that are outlines too. These become tags.
const NAMES = { amp: "&", lt: "<", gt: ">", quot: "\"", apos: "'" };
const TAG = /^\p{L}[\p{L}\p{N}_-]{0,23}$/u;
const TAGS = 8;

const decode = text => text.replace(/&(#x[0-9a-f]{1,6}|#\d{1,7}|[a-z]{2,4});/gi, (all, name) => {
  const number = name[0] !== "#" ? null : /^#x/i.test(name) ? parseInt(name.slice(2), 16) : +name.slice(1);
  return number === null ? NAMES[name.toLowerCase()] ?? all : number <= 0x10ffff ? String.fromCodePoint(number) : all;
});
const encode = text => text.replace(/[\x00-\x1f]/g, " ").replace(/[&<>"]/g, c => `&${Object.keys(NAMES).find(n => NAMES[n] === c)};`);

// “Tech & News” is the tag tech-news. What can't be a tag, such as “2024”, is left out.
exports.tags = names => {
  const all = names.map(n => n.toLowerCase().replace(/[^\p{L}\p{N}_]+/gu, "-").replace(/^-|-$/g, "")).filter(n => TAG.test(n));
  return [...new Set(all)].slice(0, TAGS);
};

// Without comments. A pattern would look for the end of each “<!--” again in all that follows.
const bare = text => text.split("<!--").map((part, i) => {
  const end = i ? part.indexOf("-->") : -3;
  return end === -1 ? "" : part.slice(end + 3);
}).join("");

// [{ url, title, tags }], each address once.
exports.read = text => {
  const feeds = new Map(), folders = [];
  // The beginning or the end of an outline. A “>” in quotes is only a character.
  for (const [, end, inside] of bare(text).matchAll(/<(\/?)outline\b((?:[^<>"']|"[^"]*"|'[^']*')*)>/gi)) {
    if (end) {
      folders.pop();
      continue;
    }
    const values = {};
    for (const [, name, a, b] of inside.matchAll(/([\w:.-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) {
      values[name.toLowerCase()] = decode(a ?? b).trim();
    }
    const url = values.xmlurl, title = values.title || values.text || "";
    if (url) {
      const old = feeds.get(url), own = [...folders, ...(values.category ?? "").split(/[,/]/)];
      feeds.set(url, { url, title: old?.title || title, tags: exports.tags([...(old?.tags ?? []), ...own]) });
    }
    if (!inside.trimEnd().endsWith("/")) folders.push(url ? "" : title);
  }
  return [...feeds.values()];
};

exports.write = feeds => [
  "<?xml version=\"1.0\" encoding=\"UTF-8\"?>", "<opml version=\"2.0\">", "  <head><title>Feeds</title></head>", "  <body>",
  ...feeds.map(({ url, title, tags }) => {
    const category = tags.length ? ` category="${encode(tags.join(","))}"` : "";
    return `    <outline type="rss" text="${encode(title)}" title="${encode(title)}" xmlUrl="${encode(url)}"${category}/>`;
  }),
  "  </body>", "</opml>",
].join("\n");
