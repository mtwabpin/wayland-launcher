# Plugins of Kolahal
[Kolahal](https://github.com/mtwabpin/kolahal) is a launcher for Android phones, and [kolahal-scripts](https://github.com/mtwabpin/kolahal-scripts)
has over a hundred plugins for it. They run here too, as they are: the file isn't changed, and there is no `plugin.toml`. How to write one is
in Kolahal's guide. This page says what is different here.

    plugin get                                     what there is, and what runs here only in part
    plugin get habits                              use one. It asks for what its header says
    plugin update habits                           get a newer one. First you see every line that changes
    habits                                         what it writes to the log
    gui habits                                     its page, or its widget as a page
    plugin info habits                             what it may do, and what won't work here

- **Where they come from:** the launcher has a list of all 103, made from one commit of kolahal-scripts, with a checksum for each file. Only
  `plugin get` and `plugin update` with a name ask GitHub, and a file that isn't exactly the one in the list isn't used. A newer list comes with a newer
  launcher. `plugin update habits back` returns to the version before. One that comes back from a backup asks for its permissions again, and still
  gets updates. A folder of your own works too: `plugin add ~/code/habits`.
- **The header** (`-- @uses internet`, `// @every 1h`) becomes a normal manifest, which you read and agree to like that of any other plugin. When a
  new version wants more, you are asked again. What the header doesn't say is refused, with a line that names what is missing.
- **Names:** the folder has the name of the plugin. A name that can't be a command here, or that this launcher or one of its plugins has already,
  begins with `k-`: `k-2048`, `k-focus`, `k-weather`.
- **A plugin has the rights of any plugin here, no more.** Without `@connects` it may ask every website, but no computer in your own network,
  so a program on this computer can't be asked either.
- **A run** is the whole file from top to bottom, as in Kolahal. A tap, a form, a timer and a widget that shows itself again are new runs with an
  `event`. A tap that shows no new page writes its first line above the page. Only a run that you started may open a link or copy something, so a
  timer can't.
- **Widgets** are pages: `gui habits` opens the widget when a plugin has no page. There is no place where several of them stay.
- **Cards** are made of the ones that this launcher has: a sky card is its times and a line, a versus card is a table. A deck shows its other side
  after Enter. A picture comes from the websites of `@connects`. A card with a web page (`web`) or a shader only shows its words.
- **Columns** start below each other: bars and tables that a plugin writes with letters (`fmt.bars`, `fmt.table`, a share card) are tables here, on a
  page and in the log. What it writes with `mono` has letters of one width. A text with a wide table, or with very many of them, stays a text, so that
  nothing of it is cut off. A subtitle stands behind a short title, and below a long one.
- **Keys** (`@secret`) are typed on a page of the launcher (`plugin secret gemini`) and stay in your keyring. The plugin gets a text that stands
  for the key, and the launcher puts the key into the request, only for the website that the header names.
- **Your lists** (`@uses todos`, `notes`, `reminders`, `calendar`, `feeds`, `add`) are one permission here: who may read one may read all. The question
  says which of them the header names.
  A todo with a day that a plugin adds begins with the plugin's name, because it may end in a notification.
- **Buttons** stand directly below their card, and those of the page at its end. “Back” and “Cancel” are also what Escape does. A button is known by
  its label, so that “+ 1” can be pressed again and again. A press that comes just when the page is
  drawn again does what the button does then. So one that deletes something, or that must not count for another thing, needs `danger = true`: then such a
  press does nothing. For rows and their buttons that is always so.
- **`tty.screen`** gets a grid of 80 × 25 characters and every key but Escape.
- **Limits** are those of every plugin: 5 seconds of processor time for a run, 64 MB, 50 requests, 20,000 lines. What the launcher does for it has
  [a limit too](PLUGINS.md#limits).

## Which of them run
All 103, as they are at `42e0448` of their repository, were tried on 26 December 2026 in the whole launcher (commit `ccaf861`), one after the other.
Each had a launcher and an empty home of its own: `plugin get`, read and agree, its main job, then its page or widget. What the main job has to
show was written down for each before the trial, and corrected where that text was wrong and the plugin right.

- **68 run**: their main job showed what it should.
- **12 run without a part**, mostly numbers that only a phone has, or a page that is a web page.
- **23 don't.** Five are web pages: `2048`, `mines`, `sudoku`, `breathe`, `math`. Seven need how long you use your apps, or how often a phone is
  unlocked: `app-time`, `data-month`, `screen-time`, `screen-time-months`, `unused-apps`, `unlock-chart`, `unlock-times`. Ten need something else that
  plugins can't have here: `notifiers`, `left-on`, `night-dnd`, `night-work`, `quick-toggles`, `charge-reminder`, `wallhaven`, `github-backup`,
  `webdav-backup`, `ollama`. And `reddit-broken` says itself that it doesn't work.

[KOLAHAL-TRIED.txt](KOLAHAL-TRIED.txt) has a line for each. `plugin get` refuses the 23 and says why. They were put in by hand too, to see whether that is
right. 16 say themselves what is missing, or stop there. `left-on` always says that nothing is left on, because nobody tells it about the ringer.
`charge-reminder`, `night-dnd` and `night-work` do nothing until something happens that isn't told to plugins here, or that they may not do.
`github-backup` and `webdav-backup` were only tried up to the question for their key; that they can't go on after it is known from their code.
`reddit-broken` shows posts when the answers are invented, but the real Reddit refuses it.

**Also used in a real window**, with the keyboard and with pictures of it: `books`, `cards`, `counter`, `elements`, `k-weather`, `lobsters`, `onthisday`,
`puzzle`, `spent`, `split`, `tty-boot`, `tty-matrix`, `tty-top`, `weight` and `xkcd`. Of these, `books`, `tty-boot`, `tty-top` and `weight` were only seen
a little earlier the same day, at `f7244a4`. Not every part was used: the line of `weight` needs entries of several days, and nobody has entered payments
in `split`, chosen another city in `k-weather`, pressed the buttons of `elements` or deleted a deck in `cards`.

**What this trial can't say:**
- 35 of the 80 ask websites. In the trial they got invented answers, made after what each plugin reads. Later that day `aqi` and `wikipedia` asked the
  real ones and got an answer (`aqi Lisbon`, `wikipedia Rust`). Whether the websites of the other 33 still answer like that is unknown.
  `claude`, `gemini`, `gpt`, `openrouter`, `aqi` and `youtube-subscribers` had an invented key as well.
- `week`, `year` and `battery-life` have something to show only after days. The days before were invented and written into their own data.
- Nobody waited for what a plugin does by itself at a certain time or every few hours. That it is started then is tested with plugins made for the tests.
- `shopping`, `snippets` and `text-tools` do their job, but on a phone other apps can share something with them. That isn't here.

## What isn't here
A plugin that uses one of these still loads, and `plugin info` names what is missing. The plugin gets what it would get on a phone that doesn't
let it, and goes on. A line under what it shows says so:

| | |
| --- | --- |
| `usage.*`, `notifications.recent`, `apps.list` | Nothing. The launcher doesn't tell plugins what you do on this computer |
| `device.unlocks`, `device.unlockLimit`, `device.work` | 0 and nothing. A computer has no such thing |
| `clipboard.get` | Nothing, as on a phone while another app is open |
| `shader.play`, `shader.redraw`, `shader.picture` | Nothing, without a line |
| `device.network` | “eth” for every connection, or “offline”, without a line. A plugin that spares mobile data, such as `wallhaven`, can't see yet that a connection costs by amount |

These stop the run with a line that says why:

| | |
| --- | --- |
| `device.dnd`, `device.setDnd`, `device.setWork`, `device.vpn`, `termux.*`, `wallpaper.*`, `backup.*` | Plugins may not see or change it |
| `http.request` with `save` or `file`, `http.base64`, `files.delete`, `files.zip`, `db.export` | There are no files that last for one run |
| `http.request` with the methods of WebDAV, such as `PROPFIND` | The launcher doesn't send them |
| `@on` with anything but `boot`, `@share`, `@web`, `@shaders` | Named in `plugin info`. Nothing runs by itself |
