# Plugins
A plugin adds commands, search results, timers and pages. It is a folder with a `plugin.toml` and a main file in Lua 5.4 or JavaScript
(QuickJS). Both languages have the same functions. Each run is a process of its own in a sandbox: no files, no internet, no programs, except
through the functions below, and only what the user agreed to.

    plugin                    what is installed, and what comes with the launcher
    plugin add todo           use one that comes with the launcher, such as todo, notes, weather or feeds
    plugin new hello          make a plugin to start from (“plugin new hello js” for JavaScript)
    plugin add ~/code/hello   use a folder from somewhere else
    plugin info hello         what it does and may do. Also: allow, deny, enable, disable, set, log, remove, reload

Save a file and the next run uses it. A mistake that stops the plugin from loading shows up in the log. The ones that come with the launcher
use nothing but what this page describes: read them in `plugins/`.

## plugin.toml
```toml
id = "rain"                   # also the name of its folder. Never change it: the stored data belongs to it
name = "Rain"                 # not like a part or a command of the launcher, and no word in two alphabets: the id is shown instead
version = "1.0.0"
api = 1
main = "main.lua"             # or main.js
about = "Rain in the next hours"
events = ["opened"]           # start, opened, closed, changed (another plugin changed its lists)

[[command]]
name = "rain"
usage = "[<city>]"
about = "Rain in the next hours"

[[timer]]
name = "refresh"
every = "30m"                 # or at = "08:00". Once a minute at most

[search]                      # results while the user types
prefix = "r"                  # only after “r ”. Without a prefix it sees everything and needs why = "...". The user agrees to either
min = 2                       # letters

[[setting]]                   # settings.city in the code, “plugin set rain city Utrecht” for the user
name = "city"
default = "Amsterdam"         # text, a number, or true and false. Also: label, about, choices = ["a", "b"]

[[secret]]                    # a key that only the user types, with “plugin secret rain”. See secrets.get
name = "api-key"
about = "From api.example.org/account"
host = "api.example.org"      # gets it, and nobody else. One of the hosts below, or "*" if the user names the site

[permissions]                 # ask only for what you need. The user reads the reason
internet = { hosts = ["api.example.org", "*.example.net"], why = "Gets the forecast" }   # "*" is every website
notify = { why = "Tells you when it starts to rain" }
copy = { why = "..." }        # put text on the clipboard. Nothing can read it
open = { why = "..." }        # open web pages in the browser
files = { write = true, why = "..." }              # only in folders the user chooses
exec = { programs = ["ffmpeg"], why = "..." }      # see below
commands = { why = "..." }    # start harmless commands of the launcher
lists = { why = "..." }       # read the user's todos, notes and so on, and add to them
```

## Code
```lua
command("rain", function(args, call)          -- call.rest is the text after the command, call.input what came through a pipe
  local w = http.json("https://api.example.org/rain?city=" .. (args[1] or settings.city), { cache = "30m" })
  out.text { "Rain at ", { text = w.start, tone = "accent", bold = true } }
end)
timer("refresh", function() log("checked") end)
on("opened", function() end)
search(function(text) return { { title = "Rain in " .. text, run = { "rain", text } } } end)
```
```js
command("rain", (args, call) => {
  const w = http.json(`https://api.example.org/rain?city=${args[0] ?? settings.city}`, { cache: "30m" });
  out.text(["Rain at ", { text: w.start, tone: "accent", bold: true }]);
});
timer("refresh", () => log("checked"));
on("opened", () => {});
search(text => [{ title: "Rain in " + text, run: ["rain", text] }]);
```
Calls wait for their answer; there is nothing to `await`. Lua counts from 1 and JavaScript from 0. Lua has its `string`, `table`, `math`, `utf8`
and `coroutine`, but no `os`, `io` or `debug`. Text or a number that a command returns is shown in the log. `call.rest` is exactly what the user
typed, `args` its words without quotes. Tones: normal, dim, accent, good, warn, error, info.

A line that begins with a space is private: nothing of it reaches the disk, also not what the plugin shows, its errors, or answers from the web
that it asked to keep. What you put into the store, the database, a file, a date or a planned run yourself stays.

The text of a search isn't sent yet, and may be half a password. So the launcher shows the error of a search only in its window, and keeps
answers from the web only in memory. What you `log` or store in a search does reach the disk: leave out what was typed.

A failed call raises an error, which ends the run and is shown to the user. Catch it with `pcall` or `try`. In Lua its text starts with the place,
“main.lua:24: ”, which `text:gsub("^[^:]+:%d+: ", "")` takes away. `error("There is no such city", 0)` shows the user this line and no
place, and so does `throw "There is no such city"` in JavaScript, where `e.message` never has the place.

| Function | |
|---|---|
| `log(text, tone)`, `print(...)` | Lines in the log. From a search they go to `plugin log` |
| `out.text(text, tone)`, `out.grid(text, tone)`, `out.big(text)`, `out.progress(0.5, label)`, `out.table(head, rows)`, `out.list(rows)` | A block in the log. In a grid all letters have the same width, for columns made with spaces and boards. Each returns something with `set(...)`, which changes the block later |
| `store.get(key)`, `store.set(key, value)`, `store.remove(key)`, `store.keys(start)` | Its own data, 5 MB. Values are anything JSON can hold |
| `store.add(list, value)`, `store.all(list)` | A list in the store. `add` returns the key; `all` returns `{ key, value }` in order |
| `json.encode(value)`, `json.decode(text)` | In Lua, `null` stands for an empty place in a list |
| `time.now()`, `time.format(at, "%H:%M", zone)`, `time.parts(at, zone)`, `time.from(parts, zone)`, `time.parse(text, zone)` | Seconds since 1970. Without a zone such as "Europe/Amsterdam" it is the user's time. Formats as in `date`: %Y %m %d %-d %H %M %a %A %b %B. `parse` reads "2026-12-24", "2026-12-24 18:30", "2026-12-24T17:30:00Z" and dates of mails and feeds |
| `http.get(url, options)`, `http.json(url, options)`, `http.post(url, body, options)`, `http.request(options)` | Only https, only the hosts in the manifest. Options: `query = { city = "New York" }`, `headers`, `auth = { user, password }`, `cache = "30m"`, `timeout` in seconds; `request` also `url`, `method`, `body`. Returns `{ status, ok, headers, body }`, `http.json` only the content. All of them raise an error when nobody answers; `http.json` also when the status isn't 200 to 299 or the content isn't JSON |
| `feed.parse(text)` | RSS and Atom: `{ title, link, items }`, each item with `id`, `title`, `link`, `date` and `text` without HTML. `time.parse` reads the dates |
| `files.folders()`, `files.list(path)`, `files.read(path)`, `files.write(path, text)` | Paths are inside the first chosen folder, or whole ones inside any of them. Each write looks at all the rules below, so write once with everything and not hundreds of small files |
| `exec(program, args, { input, folder, timeout })` | Returns `{ ok, code, out, err }` |
| `copy(text)`, `open(url)`, `notify(title, text)` | The first two work only in what the user started, a command or a press on a page: not in a timer, an event or a search. A notification has the plugin's name in front: “Tides (plugin): High water” |
| `status(text, { tone, run })`, `status()` | The plugin's one line, after its name, on the page `status`, and in the window only if the user wants it there. It stays until `status()` takes it away, or the plugin or the launcher ends. A plugin that has only just been allowed hears no `start` before the launcher starts again, so show the line from a timer too if it shouldn't wait for that. `run = { "command", "argument" }` is the plugin's own command that Enter on it starts |
| `give(name, value)`, `give(name)` | A number that a shader can follow, as `<plugin>.<name>`, 20 at most. Without a value it is taken back |
| `run(line)` | Starts a command of the launcher with an entry of its own: `run("volume 30")`. Only in the 10 seconds after the user did something: a command, a result, or something on a page. There are: volume, output, brightness, playing, play, pause, skip, previous, stopwatch, windows, battery, apps, calc, convert, date, time and help. Not two at once, and not one that the user has as an alias |
| `agenda.set(id, { title, day = "2026-12-24", at = "18:30", note })`, `agenda.remove(id)` | A date that `agenda` shows without starting the plugin, 4000 at most. Without `at` it is the whole day. `kind = "todo"` stays in the agenda until it is removed, also when it is overdue. `run` is as in `status`. `agenda.set` also takes a list of dates, each with its `id`. `remove` returns whether there was one |
| `schedule.at(time, { name, data })`, `schedule.list()`, `schedule.cancel(name)` | One run at this second, as `on("schedule", function(run) end)` with `run.name`, `run.at` and `run.data` (4 KB). It survives a new start, and one that was missed comes then. `at` returns the name; the same name again replaces the run, and without one it gets a number. 50 at most, a year ahead at most, and a minute apart: more at the same time come one after the other |
| `secrets.get(name)` | A text that stands for the key which the user typed for this plugin, or `nil` while there is none. See Keys |
| `lists.todos()`, `lists.notes(most)`, `lists.unread(most)` | The user's todos `{ id, text, due, at, done, tags, pin }`, notes `{ id, text, changed, pin }` and unread articles `{ id, feed, title, link, date, text }` |
| `lists.reminders()`, `lists.events(days)` | Reminders `{ id, text, at, repeats }`, and what is in the calendars `{ id, title, from, to, whole_day, note, source }`. Times are seconds |
| `lists.add(kind, what)`, `lists.done(id, done)` | Adds a “todo” `{ text, due, at, tags, pin }`, a “note” `{ text, pin }` or a “reminder” `{ text, at, repeats }`, and returns its id; ticks a todo, and returns whether that changed something. A reminder and a todo with a day end in a notification, so they get the plugin's name in front. 50 in one run. Todos, notes and articles are those of the plugins `todo`, `notes` and `feeds` that come with the launcher: without them the lists are empty |
| `db.query(sql, values)` | The rows of a `SELECT` in the plugin's own SQLite database: `{ { day = "2026-12-24", km = 12.5 } }`. `values` is a list, one for each `?` |
| `db.exec(sql, values)`, `db.batch(sql, rows)`, `db.size()` | One statement that changes something: `{ changes, id }`. The same statement for each list of values in `rows`: how many rows changed. The size in bytes |
| `db.transaction(f)` | Returns what `f` returns, and keeps all that it changed. After an error in `f` it keeps nothing of it |
| `device.battery()`, `device.network()` | `{ level, charging }`, or `nil` without a battery, and `{ online, metered }`. What nobody knows is `nil`, and for now that is always so for `metered`. The answer can be two seconds old |
| `require("name")` | `name.lua` or `name.js` beside the main file. JavaScript modules set `exports` |

**Keys.** `secrets.get("api-key")` never returns the key itself but a text that stands for it, another one in each run. Put it where the key belongs:
- a header, as its whole value, or behind one space and one of the words `Bearer`, `Token`, `Bot`, `ApiKey`, `Api-Key`, `Key`, `OAuth`, `Client-ID`,
  `DeepL-Auth-Key`, `GenieKey` or `SSWS`: `{ headers = { Authorization = "Bearer " .. key } }`. Nothing else can stand there;
- `query`, as the whole value of one parameter: `{ query = { token = key } }`;
- `auth`, as the whole user or the whole password: `{ auth = { user = "me", password = key } }`. This is what others call `Basic`. A user in front of a
  key has 100 letters at most.

The launcher puts the key in its place when it sends the request to `host`. Such a request goes nowhere else, also not after a redirect. A key in the path,
in the body, in a part of a value or in a request to another site is an error: a site that repeats only the start of a long value could otherwise give it
away letter by letter. A key has 4 to 2048 letters.

What is promised is only this: the plugin doesn't get the key from the launcher, and if the website that the key is for sends it back, the usual forms
are taken out of the answer. The key is taken out of the answers of that website, nowhere else. There it happens to every answer, also to a request
without a key, after a redirect to it or from it, and for a key that was typed for this plugin before. The usual forms are the key as it is, in capital or
small letters, each letter as in JSON, in an address or in HTML, in any mixture, and the whole key in hex or base64, also in several lines. A site that
sends it back in another form, such as backwards or cut off, could give it to the plugin. So a key goes only to the site that it is for.

This has a price, for every request to that website:
- It can't have headers that change the form of the answer: `Accept-Charset`, `Accept-Encoding`, `Range`, or `charset` in a value.
- The answer has to be text in UTF-8. Pictures on pages are fine.
- Looking for the key is part of the plugin's work. If the time of the run is over before that, the run ends with an error, and the plugin doesn't get the
  answer. Four megabytes of ordinary text take about a second, with a very long key several.

While the keyring is locked, a plugin on a timer gets an error when it uses a key: nobody is asked for a password out of nowhere. Requests without a key
work then too. But the launcher knows only the keys that were typed or used since it started, so an older one that the website still has isn't found in
the answer. Such an answer isn't kept for `cache`. The same is true for a key that the user has taken away, after the next start of the launcher.

A key with fewer than 8 letters is too short for all this: the plugin could find it out by trying, and answers lose whatever only looks like it. The user
is told so, and also to use a key made for this plugin, not a password that they use elsewhere. When `host` changes, the user has to agree again and type
the key again.

**Rows** in `out.list` and search results: `title`, `subtitle`, and one of `run = { "command", "argument" }` (its own commands), `copy`, `open` or
`data`, which goes to `on("activate", f)` (nothing to list in `events`). `copy` and `open` need their permissions. `more` is a list of further
actions, each with a `title`. Search results also take a `score` up to 900; without one it is 500. Apps have 0 to 1000 by how well their name fits,
names of commands 1500 and sums 2000. A search may use `http` if that answers within its 1.5 seconds.

## Pages
```lua
local function show()
  local rows = {}
  for i, t in ipairs(store.all("todo")) do rows[i] = { id = t.key, title = t.value.text, check = t.value.done } end
  page.open {
    title = "Todo",
    cards = {
      { id = "list", list = rows, search = true, empty = "Nothing to do" },
      { id = "new", form = { { id = "text", label = "New", text = "" } }, submit = "Add" },
    },
    on = {
      check = function(key, on) local t = store.get(key) t.done = on store.set(key, t) show() end,
      submit = function(values) store.add("todo", { text = values.text }) show() end,
    },
  }
end
command("todo", show)
```
The plugin keeps running while its page is open, so variables stay. `page.open` again replaces the page, `page.card(id, card)` changes one card,
`page.close()` closes it. A page opens only from a command, a result or another page. It has `title`, `tabs`, `tab`, `columns` (1 or 2), `cards`,
`buttons = { { id = "add", label = "Add", tone = "accent" } }`, `back`, `keys = { { key = "space", label = "Pause" } }` and `every`, the seconds between ticks. New settings
reach it when it is opened again. With `screen = true` a page with a `grid` gets every key as `key(name)`: "a", "A", "space", "enter", "up", "ctrl-c".
A key that is held down counts once, except arrows and the page keys. With `screen = true` every key but Enter comes again and again. Escape stays
with the launcher. A grid of 80 × 25 fits well as the only card, and a click on it is `select(index)`, counted row by row.

`back = "cancel"` names the button that leads back to where the user came from. Escape presses it, and a second Escape right after it goes to the
prompt. Nobody agrees to anything with Escape, so `open`, `copy` and `run` are refused in what comes of it then.

A page that comes more than a second after Enter, or after the user typed on, is shown without the keyboard until the user takes it. The window
shows about 1000 lines and 100,000 letters of text, code and grids together, 2000 letters in a line, 300 in a title or cell, and 40,000 values
in all charts together, and says how much it left out. Values of fields and options are never cut. When several versions of a card wait for the window, only the newest is shown.

| Card | With |
|---|---|
| `text = ...` | `tone` |
| `stat = 12` (or a text), `progress = 0.5` | `label` |
| `list = rows` | `search`, `empty`. A row is text, or has `title` and any of `id`, `subtitle`, `note`, `check = false`, `buttons` |
| `table = rows` | `head`, `sort` |
| `chart = "line"`, `"bars"` or `"dots"` | `series = { 1, 2 }` or `{ { name = "Rain", values = { 1, 2 } } }`, `labels`, `unit`, `selected` |
| `form = fields` | `submit`, the text of the button, or `false` for none: Enter in a field sends the form all the same. On a switch, choice, slider or date Enter only goes to the button. A field has `id`, `label`, `help`, `warn` and its value: `text = ""` (`hint`, `lines`), `choice = "a"` (`options = { "a", "b" }`), `switch = true`, `date = "2026-12-24"` or `slider = 5` (`min`, `max`, `step`). `file = true` lets the user choose a file: `submit` brings `{ name, text }` (4 MB, only text) or `nil`, and never where it is |
| `code = ...` | `language` |
| `grid = ...` | Text in fixed squares, for games and clocks |
| `buttons = { { id = "undo", label = "Undo" } }` | Buttons for what stands above them, 20 at most. They send `button(id)` like those at the end of the page, so no two of them have the same id |
| `image = "a.png"` | A file beside the main one, or `https://…` from one of the plugin's hosts: png, jpg, webp or gif, 4 MB at most. The page opens when they are there; one that can't be had leaves a line with the reason |
| `shader = "a.frag"` | A file beside the main one, in GLSL with `void mainImage(out vec4 color, in vec2 p)`. It takes `params = { rain = 0.5 }`. Only for plugins that come with the launcher; this may change |

What the user typed in a form stays when the page changes. A field takes your value when it differs from the last one you sent, and after
`submit` the next version of the form sets all its fields. Text sends `change` after a short pause, so don't replace the form in answer to it.
`change` brings one field: keep the others in variables if you calculate with several.

Every card can have `id`, `title` and `column`. Events in `on`: `button(id)`, `row(row, button, card)`, `check(row, on, card)`, `select(index, card)`,
`change(field, value, card)`, `submit(values, card)`, `tab(number)`, `key(name)`, `tick()` (only while the window is visible) and `closed()`.

## Limits
- A run may use 5 seconds of processor time and 64 MB of memory (its whole process 192 MB at most), and take 2 minutes in all; a timer or
  event 1 minute. A search has 150 ms and 1.5 seconds.
- What the launcher does for a plugin (its answers, cards, database and entries) may take 5 seconds of processor time at once. Only when
  these are used up the answers wait, and from then on this stays at about 4 % of one processor core for all plugins together: what takes
  the launcher a second then takes 25, and longer while other plugins have used a lot too. A `grid` of 80 × 25 letters that changes 30 times
  a second needs less than that, and a run with a thousand calls a small part of the 5 seconds. The waiting is part of the 2 minutes that a
  run may take, so one that wants several seconds more is stopped there.
- A command of a plugin that has used more than it gets starts later, one after the other, and the log says when. So does a timer or event,
  without a word, and what happens again meanwhile is still one run. A timer or event waits for answers for 10 seconds in all, or for 1
  second when others need its place, and is stopped then.
- When the user closes a page, its plugin doesn't have to wait any more. But one that would have to is stopped 3 seconds later, and `closed` is
  part of these. So store what matters when it changes, and not only in `closed`.
- All plugins together: 6 commands and open pages (4 pages at most), 4 timers and events, 4 searches at the same time. One plugin runs one
  timer and one event at a time; the others wait.
- 50 requests and 20 MB from the web and files, 5 notifications, 3 links and 100 programs in one run. An answer or file has 4 MB at most,
  the shaders of a page 256 KB together.
- 200 changes with `status`, `give` and `schedule`, 10 commands with `run`, and 50 changes of the user's lists in one run.
- 5000 lines or rows in one block, 20,000 in one run, 100 columns, 50,000 tables or objects in one call. What the launcher does for a plugin,
  such as reading its store, counts as the plugin's processor time.
- A database has 16 MB at most, one transaction 8 MB of changes, one run 64 MB. A query brings 10,000 rows or 8 MB. SQLite runs inside the
  sandbox and holds the whole database in memory, so what it needs counts as the plugin's own time and memory. There is no `BEGIN` and no
  `ATTACH`, and of the `PRAGMA`s there are only those that describe the tables, the checks, `foreign_keys` and `user_version`.
- After 5 failures in a row on its own (timers, events, searches) a plugin is paused. No internet doesn't count.

## Permissions
A plugin can't have the id of one that comes with the launcher, or lie in a folder that another plugin may use. Nothing runs before the user
agreed, and until then a plugin's commands don't exist. "Allow" can be pressed when nothing has been pressed and nothing has moved for half a
second. An update that wants more, or another word for `search`, asks again. The id and the folder can't change: remove the plugin and add it
again. If its folder disappears or is exchanged, its permissions end. `plugin info <plugin>` shows what is on, `plugin deny` switches it off.
What you switched off stays off, also after an update, on the way back to an earlier version, after `backup restore` and in another folder: the
page says so, and `plugin allow <plugin>` leaves it off until you name it, as in `plugin allow <plugin> internet`. (A launcher from before drop 9
that runs beside the new one forgets this for the plugins it decides about.)

**`files`** works only in the folders that the user chose for this plugin, and never through a link that leads out of them. Refused is, for all:
- the home folder itself and everything above it, also for reading only, because the launcher's own files are in there. The same goes for every
  other folder that holds files of the launcher or of a plugin, or lies in one that does
- a folder whose real path has a part that begins with a dot, such as ~/.ssh or ~/.config. Inside a chosen folder such names aren't there:
  `files.list` leaves them out, and reading or writing one is an error

and for a plugin with `write = true`:
- a folder in `PATH` and the folders for settings, data and caches (`XDG_CONFIG_HOME` and so on), and any folder inside or around these
- a folder that one of the user's settings leads to: a link in the home whose name begins with a dot, a link in ~/.config or in
  ~/.config/systemd/user, /etc/nixos or a link in there
- writing a file that is a program or ends in .desktop. New files are never programs. A FAT disk marks every file as one, so nothing can be
  written there

These rules are looked at before each run and each time that it writes, so a folder can also stop working later. The user then reads in the log
which folder it was, why, and how to give another one.

What the launcher doesn't notice or hide:
- a folder with programs that only your shell adds to `PATH`. Programs in there are safe, but not a script that loads a file from beside it
- reading a folder with settings whose name has no dot. Only writing there is refused
- how long an answer takes. A plugin that measures may guess whether a hidden folder is there, but reads nothing in it
- one folder that is mounted at two places. If a plugin may write to the one, don't keep the code of another plugin in the other
- a folder that was deleted and made again, on a disk that keeps no creation times. It can get the number of the old one, and with it what the
  user allowed the old one

**`lists`** is private data: everything that the user wrote down, and what is in their calendars. The user reads next to it what else the plugin asks
for that could send it away.

**`exec` leaves the sandbox.** The program has all of the user's rights, so agree only if you trust the plugin; it is off until you switch it on
yourself. Programs that it starts end with it. Those that make a session of their own can go on, and others when the launcher is killed by force.
