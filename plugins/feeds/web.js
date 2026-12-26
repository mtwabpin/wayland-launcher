// Asks the websites, and as seldom as it can: only for what has changed, and those that don't answer less and less often.
const { news, change, put } = require("kept");
const { LOGIN, cut, hasPassword } = require("text");

const HALF_HOUR = 1800; // The timer looks no more often, and it is what a feed has without a choice.
const DAY = 86400;

const plain = e => e.message.replace("feed.parse: ", ""); // The place in the code helps nobody.
const every = f => f.every ?? HALF_HOUR;

const refused = () => new Error("Feeds can't follow an address with a name or password in it: its list of websites is in every backup, "
  + "and that is no place for a password");

function ask(url, timeout, headers = {}) {
  if (LOGIN.test(url)) throw refused();
  const answer = http.get(url, { timeout, headers });
  if (answer.ok || answer.status === 304) return answer;
  const wait = +answer.headers["retry-after"] || 0;
  throw Object.assign(new Error(`the website answered with ${answer.status}`), { answered: true, wait });
}

// The address of a feed and what is in it. `address` may be a website that only names its feed.
function find(address) {
  let url = address.replace(/^feed:(\/\/)?(?=https?:)/i, "").replace(/^(http|feed):/i, "https:");
  if (!/^\S+\.\S+$/.test(url)) throw new Error("This isn't the address of a website, such as www.example.org");
  if (!/^https:\/\//i.test(url)) url = "https://" + url;
  if (hasPassword(url)) throw refused(); // Also when it is for another website, behind the “?”.
  let text = ask(url, 8).body;
  const links = /<(rss|feed|rdf:RDF)[\s>]/.test(text) ? [] : text.match(/<link[^>]+>/gi) ?? [];
  const target = links.find(l => /application\/(rss|atom)\+xml/i.test(l))?.match(/href=["']?([^"'\s>]+)/i)?.[1].replaceAll("&amp;", "&");
  if (target) {
    const host = url.match(/^https:\/\/[^/]+/i)[0];
    if (/^https?:/.test(target)) url = target.replace(/^http:/, "https:");
    else url = target.startsWith("//") ? "https:" + target : host + "/" + target.replace(/^\//, "");
    text = ask(url, 8).body;
  }
  return { url, ...feed.parse(text) }; // Complains before anything is kept.
}

// Is somebody else reading it at this moment? Later than that, it has ended the whole program.
const reading = f => !!f?.reading && time.now() - f.checked < 10;

// Those to ask, the ones that waited longest first, because the time may run out. A feed that ends the whole program can't be caught. One
// that did is left alone for a day.
function waiting(all) {
  return all.filter(f => !f.off && !(f.reading && time.now() - f.checked < DAY)).sort((a, b) => (a.checked ?? 0) - (b.checked ?? 0));
}

// How long to leave a website alone that didn't work, and the numbers to keep for the next time.
function pause(f, e, answered) {
  // Without an answer it can be the internet that is missing. Only another website that has answered meanwhile proves the opposite.
  if (!answered && (store.get("answered") ?? 0) <= (f.checked ?? 0)) {
    const lost = (f.lost ?? 0) + 1;
    return { lost, wait: Math.min(every(f), 150 * 2 ** lost) };
  }
  const failed = Math.min((f.failed ?? 0) + 1, 9);
  return { failed, wait: Math.max(every(f), Math.min(DAY, every(f) * 2 ** failed), Math.min(DAY, e.wait ?? 0)) };
}

// What a website says to be asked with the next time. It may be anything.
const mark = value => /^[\x20-\x7e]{1,300}$/.test(value ?? "") ? value : null;

// Read one website. Returns the new articles and how much it sent, or the error, and `lost` when it may be the internet that is missing.
function renew(key, timeout) {
  const f = store.get(key);
  if (!f) return { fresh: [], size: 0 }; // Removed a moment ago.
  change(key, { checked: time.now(), reading: true, error: "this feed can't be read" });
  let answered = false;
  const done = values => {
    if (answered) store.set("answered", time.now());
    const now = time.now(), { wait = every(f), ...rest } = values;
    // A little sooner, or a timer that comes some seconds too early would find nothing to do.
    change(key, { reading: false, checked: now, next: now + wait * 0.9, ...rest });
  };
  try {
    const headers = {}, some = news(key).length > 0;
    if (some && f.etag) headers["If-None-Match"] = f.etag;
    if (some && f.modified) headers["If-Modified-Since"] = f.modified;
    const answer = ask(f.url, timeout, headers), good = { error: null, failed: 0, lost: 0 };
    answered = true;
    if (answer.status === 304) {
      done(good);
      return { fresh: [], size: 0 };
    }
    const now = feed.parse(answer.body), first = !store.get("news:" + key);
    // Some websites send an empty feed for a moment. Their articles would come back as new ones.
    const full = now.items.length > 0, fresh = full ? put(key, now.items) : [];
    if (full) Object.assign(good, { etag: mark(answer.headers.etag), modified: mark(answer.headers["last-modified"]) });
    done({ ...good, title: cut(now.title || f.url, 200) });
    return { fresh: first ? [] : fresh, size: answer.body.length };
  } catch (e) {
    answered ||= !!e.answered || /not allowed/.test(e.message);
    const rest = pause(f, e, answered);
    done({ error: plain(e), ...rest });
    return { error: e, lost: !!rest.lost };
  }
}

module.exports = { ask, find, renew, reading, waiting, plain, HALF_HOUR };
