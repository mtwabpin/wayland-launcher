// Reads a day and a time in words: "tomorrow", "fri 18:30", "19 dec", "in 2 weeks". Days are texts such as "2026-12-24", times "18:30".
const WEEKDAYS = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const MONTHS = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const LONGEST = 8; // words, as in “by fri 1 jan 2027 at 9 pm”

const two = n => String(n).padStart(2, "0");
// Days are counted in UTC, where each has 24 hours. A day too large for its month is in the next one.
const date = (year, month, day) => new Date(Date.UTC(year, month - 1, day)).toISOString().slice(0, 10);
const parts = day => day.split("-").map(Number);
const later = (day, n) => { const [y, m, d] = parts(day); return date(y, m, d + n); };
const weekday = day => (new Date(day + "T00:00:00Z").getUTCDay() + 6) % 7; // Monday is 0.
// "fri", "tues" and "friday" are the same one. -1: none of them.
const among = (names, word = "") => word.length < 3 ? -1 : names.findIndex(n => n.startsWith(word));

const moment = at => { const t = time.parts(at); return { due: date(t.year, t.month, t.day), at: `${two(t.hour)}:${two(t.minute)}` }; };

// "18:30", "9am", "9:30 pm", "at noon", and after “at” also "9". `night`: 9 is 21:00.
function clock(words, night) {
  const at = words[0] === "at", text = words.slice(at ? 1 : 0).join("");
  if (text === "noon") return "12:00";
  if (text === "midnight") return "00:00";
  const [, hour, minute = "00", half] = text.match(/^(\d{1,2})(?::([0-5]\d))?(am|pm)?$/) ?? [];
  if (!hour || !(text.includes(":") || half || at || night) || (half ? hour < 1 || hour > 12 : hour > 23)) return null;
  const evening = half ? half === "pm" : night && hour < 12;
  return `${two(half || evening ? hour % 12 + (evening ? 12 : 0) : hour)}:${minute}`;
}

function exact(y, m, d) {
  const day = `${y}-${two(m)}-${two(d)}`;
  time.parse(day); // Complains about 2026-02-30.
  return day;
}
// The next one, today included. 29 February isn't in every year.
function yearly(m, d, today) {
  const [year] = parts(today);
  for (let y = year; y <= year + 8; y++) {
    const day = date(y, m, d), [, month, number] = parts(day);
    if (day >= today && month === m && number === d) return day;
  }
  return exact(year, m, d);
}

// A day that nobody writes at the end of a text without meaning it.
function clear(words, today) {
  const [first, second, third] = words, all = words.join(" "), [y, m, d] = parts(today);
  if (all === "today") return today;
  if (all === "tomorrow") return later(today, 1);
  if (all === "day after tomorrow") return later(today, 2);
  if (/^\d{4}-\d\d-\d\d$/.test(all)) return exact(...parts(all));
  if (first === "next" && words.length === 2) {
    const monday = later(today, 7 - weekday(today)), day = among(WEEKDAYS, second);
    return second === "week" ? monday : second === "month" ? date(y, m + 1, 1) : day < 0 ? null : later(monday, day);
  }
  if (first !== "in" || words.length !== 3 || !/^(an?|one|\d{1,3})$/.test(second)) return null;
  const n = parseInt(second) || (second === "0" ? 0 : 1);
  if (/^days?$/.test(third)) return later(today, n);
  if (/^weeks?$/.test(third)) return later(today, 7 * n);
  if (!/^(month|year)s?$/.test(third)) return null;
  const month = m + n * (third[0] === "y" ? 12 : 1), last = parts(date(y, month + 1, 0))[2];
  return date(y, month, Math.min(d, last)); // A month after 31 January is the last day of February.
}

// A day that can also be a part of the text, as in “pack for sat”.
function vague(words, today) {
  if (/^(this|the)$/.test(words[0])) words = words.slice(1);
  const [first = "", second, year] = words, name = among(WEEKDAYS, first);
  if (name >= 0) {
    if (words.length === 1) return later(today, (name - weekday(today) + 7) % 7);
    const day = vague(words.slice(1), today); // “fri 1 jan”
    return day && weekday(day) === name ? day : null;
  }
  const number = (word = "") => /^\d{1,2}(st|nd|rd|th|\.)?$/.test(word) ? parseInt(word) : 0;
  if (words.length === 1) {
    const [, d, m, y] = first.match(/^(\d{1,2})\.(\d{1,2})\.(\d{4})?$/) ?? [];
    if (d) return y ? exact(y, m, d) : yearly(+m, +d, today);
    const day = /\d[a-z]/.test(first) ? number(first) : 0; // “the 19th”
    if (day < 1 || day > 31) return null;
    const [y1, m1] = parts(today);
    // Of two months one after the other, one has 31 days, and at the end of January it is the one after the next.
    return [0, 1, 2].map(n => date(y1, m1 + n, day)).find(d => d >= today && parts(d)[2] === day) ?? null;
  }
  if (words.length > 3 || (year && !/^\d{4}$/.test(year))) return null;
  for (const [d, name] of [[first, second], [second, first]]) {
    const month = among(MONTHS, name) + 1;
    if (month && number(d)) return year ? exact(year, month, number(d)) : yearly(month, number(d), today);
  }
  return null;
}

// What all of these words mean together: { due, at }, or null. `sure`: they say when, as after “by”, and aren't a part of the text.
function whole(words, sure) {
  const { due: today, at: hour } = moment(time.now()), all = words.join(" ");
  if (all === "later" || (sure && all === "none")) return { due: null, at: null };
  if (all === "tonight") return { due: today, at: ["20:00", "21:00", "22:00"].find(t => t > hour) ?? "23:00" };
  const [, n, unit] = all.match(/^in (\d{1,4}|an?) ?(m|h)(?:in|inutes?|ours?)?$/) ?? [];
  if (unit) return moment(time.now() + (parseInt(n) || 1) * (unit === "h" ? 3600 : 60));
  // The time stands behind the day or in front of it.
  for (let i = 0; i <= words.length; i++) {
    for (const [day, at] of [[words.slice(0, i), words.slice(i)], [words.slice(i), words.slice(0, i)]]) {
      const night = day.join(" ") === "tonight", time = at.length ? clock(at, night) : null;
      if (at.length && !time) continue;
      if (night) return { due: today, at: time };
      if (!day.length) {
        // A time alone is the next one. A lone “noon” can be a part of the text.
        if (sure || at[0] === "at" || /\d/.test(at[0])) return { due: time > hour ? today : later(today, 1), at: time };
        continue;
      }
      const due = clear(day, today) ?? (sure || time ? vague(day, today) : null);
      const over = due === today && time && time <= hour && day.length === 1 && among(WEEKDAYS, day[0]) >= 0;
      if (due) return { due: over ? later(due, 7) : due, at: time }; // “fri 9:00” on a Friday at noon is the next one.
    }
  }
  return null;
}

const plain = word => word.toLowerCase().replace(/,$/, "");
// “Turn the light on tomorrow” keeps its “on”: only a date has one of its own.
const own = ([first, second]) => first === "due" || first === "by"
  || (first === "on" && (among(WEEKDAYS, second) >= 0 || among(MONTHS, second) >= 0 || /^(the|this|\d.*)$/.test(second)));

// The day at the end of a text: { words: the rest, due, at }, or null. Something always stays in front of it.
exports.end = words => {
  for (let i = Math.max(1, words.length - LONGEST); i < words.length; i++) {
    const last = words.slice(i).map(plain), sure = last.length > 1 && own(last);
    const found = whole(sure ? last.slice(1) : last, sure);
    if (found) return { words: words.slice(0, i), ...found };
  }
  return null;
};
// "by fri 18:30", all of it. "none" is no day.
exports.read = words => {
  const last = words.map(plain);
  return last.length ? whole(last.length > 1 && own(last) ? last.slice(1) : last, true) : null;
};
exports.clock = text => clock(["at", ...text.toLowerCase().trim().split(/\s+/)]);
exports.now = (at = time.now()) => moment(at);

const capital = name => name[0].toUpperCase() + name.slice(1);
// "Today", "Tomorrow", "Friday", "1 Jan", "31 Jan 2020"
exports.name = (day, today) => {
  if (day === today) return "Today";
  if (day === later(today, 1)) return "Tomorrow";
  if (day > today && day < later(today, 7)) return capital(WEEKDAYS[weekday(day)]);
  const [y, m, d] = parts(day);
  return `${d} ${capital(MONTHS[m - 1].slice(0, 3))}${y === parts(today)[0] ? "" : " " + y}`;
};
