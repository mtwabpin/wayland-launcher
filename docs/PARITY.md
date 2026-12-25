# Parity with Kolahal
What [Kolahal](https://github.com/mtwabpin/kolahal), a launcher for Android, can do, and what of it is here. Parity means: what makes sense on a
computer, this launcher can do too, in its own way. Names, formats and look needn't be the same. This table is the measure of that
work: whoever finishes a row changes it in the same commit.

Looked at on 2026-12-25: Kolahal at commit `78ac75c` (GPL-3.0), its plugins and shaders, `kolahal-scripts`, at `42e0448` (MIT), and this
launcher in the state that becomes `drop-7`. The columns:

- **State:** *there*, *partly*, *missing*, or *left out*. "Decided" in a row that is left out means that the owner said so. "Proposed" is
  only a proposal.
- **Here:** where it is in this launcher, or what comes closest. `core/engine.rs` is `crates/core/src/engine.rs`.
- **To do**, with the size: *small* is one or two files, *medium* several files in one crate, *large* several crates or a new one. These are
  guesses, made before anybody looked into the work itself.
- **Drop:** the version it is planned for. In brackets: nobody asked for it by name, this is a proposal. *later*: useful, but in no drop yet.

In all 326 rows: 73 are there, 65 partly, 141 are missing, and 47 are left out. The rows differ much in size, so this says little about the work left.

Places in Kolahal are below `app/src/main/java/com/mtwabpin/kolahal/`. Its commands are declared in `commands/CommandCatalog.kt` and
`commands/ControlSpecs.kt`, and run in the files named above each table.

## Commands
### Apps
In Kolahal: `terminal/commands/AppCommands.kt`, `ActivityCommands.kt`, `UsageCommands.kt`, `UsageSummaryCommands.kt`, data in `apps/` and `usage/`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `open <app>` | Opens an app | there | `open` in `apps/commands.rs` | | |
| `open <app>:<shortcut>`, `shortcuts <app>` | Opens or lists what an app offers, such as a new window | partly | `→` on an app lists its actions, `item` in `apps/lib.rs`. No command | `open firefox: private`, and the actions as results after the app. Small, `apps` | (10) |
| `open -` | Back to the app before the last one | left out | Proposed: the compositor has a key for it. `focus` and `windows` in `desktop/windows.rs` | | |
| `activity <app>` | Lists the inner screens of an app | left out | Proposed: apps on Linux have no such screens | | |
| `apps` | All apps as a grid or a list | there | `apps` in `apps/commands.rs` | | |
| `info <app>` | Opens the page about an app | missing | | Its package, version, size, command and desktop file. Small, `apps` | 10 |
| `uninstall <app>` | Removes an app | left out | Proposed: on NixOS the configuration says what is installed. `info` can say where an app comes from | | |
| `hide`, `unhide` | Keeps an app out of lists and search | there | `apps/commands.rs` | | |
| `pin`, `unpin` | Favorites come first | there | `apps/commands.rs` | | |
| `pins` | Shows only the favorites | partly | They come first in the empty prompt. No list of only those | `pin` alone lists them. Small, `apps` | (8) |
| `rename <app> = <name>` | Another name for an app | there | `rename` in `apps/commands.rs` | | |
| `usage [<days>]`, `usage <app>`, `usage yesterday` | Screen time for each app | missing | | Which window has the focus, counted only here, off at first. Medium, `desktop` | 11 |
| `usage week`, `month`, `year`, `summary` | The same over longer times | missing | | Sums for each day in the same database. Small after the row above | 11 |
| `gui usage` | A page with charts of it | missing | Cards for charts are there, `ui/page/chart.rs` | A page. Small after the rows above | 11 |
| `storage` | Free space, the largest apps, apps not used for long | missing | | Free space of each disk, large folders. Apps not opened for long are in `apps/memory.rs`. Medium, `desktop`, `apps` | 10 |
| `installs` | Apps that were added or removed lately | missing | `apps/desktop.rs` sees each change of the list | Remember what came and went. Small, `apps` | later |

### People
In Kolahal: `terminal/commands/PeopleCommands.kt`, `ReplyCommands.kt`, data in `contacts/` and `calls/`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `call`, `calls` | Calls somebody, lists calls | left out | Decided: phone only | | |
| `sms` | Starts a message | left out | Decided: phone only | | |
| `contacts` | Finds people | left out | Decided | | |
| `reply` | Answers a message through its notification | left out | Proposed: only the notification server can do that, and that is Noctalia | | |

### Web
In Kolahal: `terminal/commands/WebCommands.kt`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `search`, `g` | Searches the web, with a choice of engines | there | `web` in `apps/web.rs`, the engine is `web_search` in the settings | | |
| `yt`, `wiki`, `maps` | Searches one website | missing | | A list of names and addresses in the settings, with these three and your own. Small, `apps`, `core` | 8 |
| `play` | Searches the Play Store | left out | Decided | | |
| `url <address>` | Opens a link | partly | `open https://…` in `apps/commands.rs`, only with `://` | `open example.org` too, and a row for an address that was typed. Small, `apps` | (8) |

### Feeds
In Kolahal: `terminal/commands/FeedCommands.kt`, data in `feeds/`. Here it is the plugin `feeds`, one page with two tabs
(`plugins/feeds/main.js`). What is to do is in that file, unless the row says otherwise.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `feeds`, `gui feeds` | All news of all feeds, newest first | there | `show` | Show only one feed. Small | 10 |
| `feed add <address>` | Follows a feed | there | `add`, which also finds the feed of a website | | |
| `feed ls` | The feeds with unread counts, interval and state | partly | The tab Websites, with the last error, without counts | Small, with the rows below | 10 |
| `feed url` | Another address for a feed, its items stay | missing | | Small | 10 |
| `feed rm` | Stops following, with undo | partly | Remove in the tab Websites, no undo | Small | 10 |
| `feed fetch` | Looks for news now | there | The button Look for news | | |
| `feed read` | Shows what is unread and marks it as read | partly | Marks what came since the last visit as new | A mark for each article. Medium | 10 |
| `feed all` | The newest, read or not | there | The tab News, 200 articles | | |
| `feed open` | Opens up to 5 unread ones in the browser | missing | A plugin may open 3 links in one run | Small | 10 |
| `feed tag`, `untag`, `feed #tag` | Groups of feeds | missing | | Small | 10 |
| `feed notify <id> on` | A notification for new articles of this feed | missing | | A permission and a switch for each. Small | 10 |
| `feed history <id> off` | Keeps a feed out of the unread ones | missing | | Small | 10 |
| `feed every <id> <time>` | How often to look | missing | 30 minutes for all, `plugin.toml` | Small | 10 |
| `feed on`, `off` | Pauses a feed | missing | | Small | 10 |
| `rss <address>` | Shows a feed once | missing | | `feeds show <address>`. Small | (10) |
| Import and export (`feeds/Opml.kt`) | Lists of feeds from other readers, as OPML | missing | | `feed.parse` for OPML too, and files in a chosen folder. Medium, also `worker/feed.rs` | 10 |

### Notifications
In Kolahal: `terminal/commands/FeedCommands.kt` and `notifications/`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `notifs`, `notifs all` | The notifications, also past ones | missing | | Listen on D-Bus beside Noctalia, off at first, only in memory. Large, `desktop`, `core` | 11 |
| `notifs mute`, `unmute`, `muted`, `mute <app> 1h` | Keeps an app out of the log, for a while or for good | missing | | Small after the row above | 11 |
| `notifs log on` | Whether they are kept | missing | | A setting, off at first: their text isn't written to the disk. Small | 11 |
| `notifs clear` | Dismisses all | left out | Proposed: they belong to Noctalia, which has its own button | | |

### Control
In Kolahal: `terminal/commands/ControlCommands.kt` and `control/`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `media`, `mp` | What is playing, pause and go on | there | `playing`, `play`, `pause` in `desktop/media.rs` | | |
| `media stop` | Stops it | missing | | Small, `desktop` | (8) |
| `next`, `prev` | The next or previous track | there | `skip`, `previous` in `desktop/media.rs` | | |
| `torch` | The flashlight | left out | Decided | | |
| `volume` | How loud, also `+10`, mute | there | `volume`, `mute`, `mic`, `output`, `input` in `desktop/sound.rs` | | |
| `ring` | Ringer, vibrate, silent | left out | Decided | | |
| `dnd` | Do not disturb | missing | | Only if Noctalia lets another program switch it. Small, `desktop` | 11 |
| `brightness` | How bright, also `+10` | there | `brightness` in `desktop/session.rs`. `auto` needs a sensor that few computers have | | |
| `rotate` | Turns the picture with the phone | left out | Decided | | |
| `screen-timeout` | When the screen goes off | left out | Proposed: the compositor or the shell decides that, each in its own settings | | |
| `wifi`, `bt` | Opens the phone's page for it | there | More than there: `wifi`, `vpn`, `bluetooth` in `desktop/network.rs` connect too | | |
| `nfc` | Opens the phone's page for it | left out | Decided | | |
| `data today`, `month`, `week` | How much data each app used | missing | | For each network, not for each app, because that needs root. Counts since the start are in `/sys`. Medium, `desktop` | 10 |
| `toggles` | All switches with their state | missing | Each command shows its own | One list: Wi-Fi, Bluetooth, VPN, sound, power profile. Small, `desktop` | (10) |

### Productivity
In Kolahal: `terminal/commands/ProductivityCommands.kt`, `EditCommands.kt`, data in `productivity/`, `documents/` and `totp/`. Here todos and
notes are plugins.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `todo`, `todo <text> due <when>` | Lists or adds a todo | partly | `command("todo")` in `plugins/todo/main.js`. A day is today, tomorrow, later or 2026-12-31 | "fri", "in 3 days", a time. The words of `tools/dates.rs` as a function for plugins. Medium, `plugins/todo`, `plugins` | 10 |
| `todo #tag`, `todo tag`, `untag` | Groups | missing | | Small, `plugins/todo` | 10 |
| `todo done`, `undo`, `rm <n>` | Ticks or deletes by number | partly | On the page, by mouse or keyboard, with undo | Small, `plugins/todo` | 10 |
| `todo edit`, `todo due` | Changes the text or the day | missing | | Small, `plugins/todo` | 10 |
| `todo pin` | Keeps one at the top | missing | | Small, `plugins/todo` | 10 |
| `todo all`, `todo clear` | Shows or deletes finished ones | partly | The tab Done. Nothing deletes all | Small, `plugins/todo` | 10 |
| `gui todo` | A page for all of it | partly | The page: add, tick, delete, undo, search | Edit, order by hand. Medium, `plugins/todo` | 10 |
| `note <text>` | Keeps a note | there | `command("note")` in `plugins/notes/main.lua` | | |
| `notes`, `notes grep`, `notes rm` | Shows, finds, deletes | partly | The page has search and delete with undo, and `n <text>` finds while typing | Pin. Small, `plugins/notes` | 10 |
| `edit <file>`, `edit new`, `edit recent` | Kolahal's own text editor | missing | `find` opens a file with its app, `files/lib.rs` | Decided: no editor of our own. `edit <file>` opens the owner's (`$EDITOR` or the default app). Small, `files`, `apps` | (8) |
| `remind <when> <text>` | A reminder | there | `reminder` in `tools/timers.rs`, times by `moment` in `tools/dates.rs` | "tonight", "this evening". Small | (8) |
| `remind every day 8:00 …` | One that repeats | missing | `Saved` in `tools/timers.rs` has one time only | Days, weekdays, weeks, months, years, also over a change to summer time. Medium, `tools` | 8 |
| `reminders`, `remind rm` | Lists or cancels them | there | `show`, `stop_named` in `tools/timers.rs` | | |
| `remind past` | Those that went off | missing | Each is an entry in the log | Keep a list, set one again. Small, `tools` | 8 |
| `gui reminders`, with snooze | A page: add, change, later again | missing | | Snooze as buttons of the entry and of the notification, then a page. Medium, `tools`, `desktop/notify.rs` | 8 |
| `timer 10m tea` | A countdown | there | `timer` in `tools/timers.rs` | | |
| `alarm 7:00`, `alarm weekdays 6:30` | An alarm of the clock app | partly | `remind 7:00 up` notifies once, without a sound of ours | After repeating reminders, a word for it. Whether it should ring until somebody stops it is a question for the owner | (8) |
| `alarms`, `stopwatch` | Opens the clock app | there | `timer` lists all, `stopwatch` counts, `tools/timers.rs` | | |
| `agenda [<days>]`, `agenda <day>` | The events of the calendar | missing | | Read `.ics` files, folders and addresses that the owner chooses. Repeating events and time zones are the hard part. Large, a new crate | 8 |
| `agenda` with todos and reminders | Everything with a day in one list | missing | | Reminders are in `tools`, todos in a plugin's store: needs a way to ask for both. Medium | 8 |
| `gui agenda` | The next 14 days as a page | missing | | Small after the rows above | 8 |
| `gui totp` | Codes for signing in, import from Aegis | missing | | Keys only in the Secret Service. Medium, a new crate | 11 |

### Plugins
In Kolahal: `terminal/commands/ScriptCommands.kt` and `script/`. Here `plugin` in `plugins/manage.rs`, unless the row says otherwise.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `plugin ls`, `plugins` | The plugins with timers and state | there | `list` | A page for it comes with the settings page | |
| `shaders`, `shader ls` | The shaders | there | `shader list`, `wallpaper` in `shader/provider.rs` | | |
| `lua <code>`, `js <code>` | Runs one line | missing | | A run of the worker without permissions. Small, `plugins` | (9) |
| `api [lua\|js]` | The functions, to read and copy | missing | [PLUGINS.md](PLUGINS.md) | Show it as a page. Small, `plugins` | (9) |
| `= <sum>` | Calculator, units, currency | there | `tools/calc.rs`, `units.rs`, and the plugin `currency` | | |
| `status`, `status clear` | The status lines of plugins | missing | | With `status()` below. Where they show is a question for the owner. Medium, `plugins`, `ui` | 9 |
| `skill.md` | A guide for an assistant that writes plugins | missing | | [PLUGINS.md](PLUGINS.md) on the clipboard. Small, `plugins` | (9) |
| `plugin get` | The catalogue: list, install, update | missing | `add` takes a folder or one that comes with the launcher | Files from a fixed commit, checked by their checksum. Medium, `plugins` | 9 |
| `plugin sources`, `source add`, `rm` | Catalogues of others | missing | | Nobody checked those plugins. Better after the first catalogue works | later |
| `plugin new <name> [<template>]` | A new plugin from a template | partly | `new`, one template in each language, `plugins/templates.rs` | Templates for a page, a timer, a search. Small, `plugins` | (9) |
| `plugin edit` | Opens the code | missing | `plugin info` names the folder | As decided for `edit`, it opens the owner's editor. Small, `plugins` | (9) |
| `plugin run <name>` | Runs one whose name something else has | missing | Its commands run by their names | Small, `plugins` | (9) |
| `plugin cat` | Shows the code | missing | | Also in the question before a plugin is added. Small, `plugins` | (9) |
| `plugin diff` | What is different from the shared one | missing | | Shown before an update runs. Medium, `plugins` | 9 |
| `plugin every`, `plugin at` | The user sets when it runs | missing | Only the author, `[[timer]]` in `plugins/manifest.rs` | A time that the user chose counts more. Small, `plugins` | (9) |
| `plugin allow`, `deny`, `access`, `notify` | Switches for what it may do | there | `allow`, `deny`, and `info` shows them | | |
| `plugin widget`, `plugin page` | Switches for its widget and page | left out | Decided for widgets. A page here opens only when the user asks | | |
| `plugin on`, `off` | Switches it on or off | there | `enable`, `disable` | | |
| `plugin triggers` | Which events run which plugin | partly | `info` shows timers, not events | Small, `plugins` | (9) |
| `plugin pin`, `unpin` | Its status line at the top of home | missing | | With `status` | 9 |
| `plugin secret` | Sets a key, such as one for a weather service | missing | | In the Secret Service, typed into a field that shows dots, never into the prompt. Medium, `plugins`, `ui`, `desktop` | 9 |
| `plugin set` | Its settings | there | `set` | Days, times and apps as kinds of settings. Small, `plugins` | 9 |
| `plugin data`, `data clear` | What it has stored | partly | `forget` deletes everything, also permissions | Show it, and empty only the data. Small, `plugins` | (9) |
| `plugin mv` | Renames it | left out | Proposed: the ID never changes here, because the stored data belongs to it | | |
| `plugin rm` | Deletes it, with undo | there | `remove`, asks first instead of undo | | |
| `plugin dir`, `export`, `import` | All plugins in a folder, to move them | missing | | Part of `backup` | 8 |

### Terminal
In Kolahal: `terminal/commands/SystemCommands.kt`, `LogCommands.kt`, `HelpCommands.kt`, `ConfigCommands.kt`, `AliasCommands.kt`, `TtsCommands.kt`,
`CalcCommands.kt`, `TermuxCommands.kt`, and `commands/LogQuery.kt`, `CommandSearch.kt`, `Pipes.kt`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `help`, `help <command>` | All commands, or one | there | `help` in `core/commands.rs` | Sections, once there are more of them. Small | (8) |
| `help <words>` | Finds a command by what it does | missing | Typing a word finds commands by their description, from four letters on, `search` in `core/commands.rs` | The same for `help`, with words like "louder". Small, `core` | 8 |
| `help learn` | One command at a time | missing | | Small, `core` | later |
| `history` | Lines typed before | there | `history` in `core/commands.rs` | | |
| `clear`, `clear history` | Empties the log or the history | there | `clear`, `history clear` in `core/commands.rs` | Undo for some seconds. Small, `core`, `ui` | later |
| `/<words>` | Searches the log | missing | `core/database.rs` can only read it from the newest on | A search in the database, an order in `core/engine.rs`, words marked in the window. Medium, `core`, `ui` | 8 |
| `/@yesterday`, `/@plugins`, `/@links` | Searches by day, kind, plugin, links | missing | `Source` in `core/entry.rs` knows who wrote an entry | Medium, with the row above | 8 |
| `log only <name>`, `log all` | Shows only one kind or plugin | missing | | Small after the search | 8 |
| `log only starred`, stars | Lines that are kept for ever | missing | | A mark in the database. Small, `core`, `ui` | later |
| `backup now`, `every`, `dir` | Everything in one file, by itself too | missing | | Settings, aliases, log, plugins and their data, without secrets, and restoring it. Large, `core`, `plugins`, `tools`, `apps` | 8 |
| `fresh` | An empty screen, without deleting | missing | The window opens at the newest entry, `Log::fresh` in `ui/log.rs` | Start empty after some minutes, as a setting. Small, `ui` | later |
| `scramble` | Hides all text for a recording of the screen | missing | | Small, `ui` | later |
| `restart`, `restart plugins` | Starts again | partly | `launcher quit`, then the key. `plugin reload` | Small, `core` | later |
| `update` | Looks for a new version | left out | Proposed: Nix updates it | | |
| `alias`, `unalias` | Short names for lines | there | `alias` in `core/commands.rs`, `alias x =` takes one away | | |
| `alias --eager` | One that runs as soon as it is typed | missing | | Small, `core`, `ui` | later |
| `gui alias` | A page for them | missing | | Part of the settings page | 8 |
| `undo` | Takes back the last change of a setting, app or alias | missing | | Needs one place that all changes go through. Medium, `core` | later |
| `config`, `config set`, `get`, `reset` | Shows and changes each setting | partly | `config` shows them, `core/commands.rs`. Only the file changes them, `core/settings.rs` | Change from the prompt too. On NixOS the file can't be written, so the change goes beside it, as `theme` does. Medium, `core` | 8 |
| `echo` | Prints text | left out | Proposed: `$ echo` does it | | |
| `tts <text>`, `stop`, `voices`, `voice`, `speed` | Reads a text aloud | missing | | With a voice that is installed and works offline. Medium, a new crate or `desktop` | 11 |
| `date`, `date <place>`, `date <day>` | The time here, elsewhere, or how far away a day is | there | `date`, `time` in `tools/dates.rs`, `zones.rs` | | |
| `cal [<month>]` | A month as a calendar | missing | | Small, `tools` | 8 |
| `t <command>` | Runs a line in Termux | there | `$` in `tools/shell.rs`, without another app | | |
| `t open <command>` | Runs it in a terminal window | missing | The setting `terminal` is there, for apps that need one | `$$ htop`, or one more action of `$`. Small, `tools`, `apps` | (8) |
| `a \| grep b`, `head`, `tail`, `sort`, `uniq`, `count` | Filters for the output | partly | `help \| $ grep app`: every program of the shell, `run` in `tools/shell.rs` | Nothing. The shell can do all of them | |
| `… \| copy`, `\| note`, `\| search`, `\| tts` | Hands the output on | partly | `\| note` works. Ctrl+C copies an entry | `copy` as a command, `web` with a pipe. Small, `apps`, `desktop` | (8) |
| `a && b` | One after the other | there | `run_text` in `core/engine/lines.rs` | | |

### Look
In Kolahal: `terminal/commands/ShaderCommands.kt`, `SystemCommands.kt`, `WallpaperStatus.kt`, data in `shader/` and `data/Themes.kt`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `theme <name>` | 13 themes, each dark and light | partly | 4, and your own in files, `core/theme.rs` | The others, each with both, following the desktop's dark mode (the portal says it). Small, `core`, `desktop` | 10 |
| `theme material-you` | Colors from the wallpaper | missing | | From the picture or shader that is on, readable on both. Medium, `core`, `shader` | 10 |
| `font`, `font import`, `font sans` | The font | missing | Fixed in `ui/look.rs` | Name and size, from the fonts that are installed. Medium, `core`, `ui`: heights in the window depend on it | 8 |
| `shader <name>` | A picture behind the log, or an effect over the text | partly | As the wallpaper. Nothing in the window itself | Behind the log it would cost power each time the window is open. A question for the owner | later |
| `shader set`, `reset` | The parameters of a shader | there | `shader set` in `shader/provider.rs`, a button on the page | | |
| `shader set <name> <image>` | A photo in it | there | `shader/photo.rs` | | |
| `shader follow`, `values` | A parameter follows the battery, todos, a plugin | partly | Only what the file says, `follow` in `shader/header.rs`. Battery and charging, no other values yet | Choose it on the page, and more values. Medium, `shader`, `wallpaper` | 10 |
| `shader play`, `words` | One that plays once, also when a notification has a word | missing | `shader/agsl.rs` shows such a one standing still | Over everything, without catching the mouse. The words only after notifications. Medium, `wallpaper`, `shader` | 10 |
| `shader get` | The catalogue of shaders | missing | Copy a file into the folder, `shader/gallery.rs` | With `plugin get`. Small after it, `shader` | 9 |
| `shader check`, `save`, `rm`, `reload` | Work with your own | partly | Each new file is tried by itself, `shader/check.rs`, and the page says what is wrong | `shader check` with line numbers. Small, `shader` | (10) |
| `shader edit` | Opens the code | missing | | As decided for `edit`, it opens the owner's editor. Small, `shader` | (9) |
| `wallpaper` | What it is, and what it can become | there | The page of `wallpaper`, `shader/page.rs` | | |
| `wallpaper theme` | A plain color | partly | `wallpaper off` takes it away | Small, `shader`, `wallpaper` | later |
| `wallpaper shader <name>` | A shader as the wallpaper | there | `wallpaper <name>`, also for one monitor | | |
| `wallpaper live` | The phone's own list | left out | Proposed: phone only | | |
| `wallpaper picture` | A still picture of a shader | there | `shader export` in `shader/export.rs` | | |

### Widgets, device, screens, profiles
In Kolahal: `widgets/`, `ui/widgets/`, `ui/tty/`, `unlock/`, and `SystemCommands.kt`, `Fetch.kt`, `AllowCommands.kt`, `UpdateCommands.kt` in
`terminal/commands/`.

| Command | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `widgets`, `widget add`, `ls`, `page` | Cards beside the log | left out | Decided. What a plugin shows there becomes its page here | | |
| `settings` | The settings screen | missing | `config` lists them, `core/commands.rs` | A page with all settings, permissions of plugins and aliases. Medium, `core`: cards for forms are there | 8 |
| `gui <name>` | Opens a screen by its name | partly | Pages open by their command, also from a key with `launcher run --show` | Nothing, once `settings` is a command | |
| `setup` | What is still to set up | missing | | On the settings page: programs that are missing, such as `wpctl`. Small, `core`, `desktop` | (8) |
| `tour` | Explains the app page by page | partly | An empty log shows lines to try, `ui/examples.rs` | | later |
| `source` | Opens the website of the code | missing | | One line on the settings page | (8) |
| `unlocks` | How often the phone was unlocked | left out | Decided | | |
| `fetch` | The computer and the launcher in a few lines | missing | | Small, `desktop` | (10) |
| `allow` | The permissions that Android gives | left out | Proposed: Linux has none for programs like this. Plugins have their own | | |
| `crashes` | Reports of crashes | missing | Only the journal has them | They must not hold typed text. Small, `core` | later |
| `home` | Makes it the home app | left out | Proposed: the key in the compositor does that | | |
| `lock` | Locks the screen | there | `lock` in `desktop/session.rs` | | |
| `shade`, `system` | The phone's notifications and settings | left out | Proposed: Noctalia has the first, there is no single app for the second | | |
| `matrix`, `pipes`, `sl`, `clock`, `boot`, `tty` | Moving pictures out of letters | missing | The card `grid` and keys on a page are there, `ui/page/view.rs` | As plugins, with `tty.screen` below | 9 |
| `top` | Memory, battery, plugins, each second | missing | | As a plugin too, but it needs numbers of the system. Small after `tty.screen` | (10) |
| `decode` | The lines of the log scramble | left out | Proposed: a plugin can't see the log, and shouldn't | | |
| Screensaver (`screen.saver`) | One of these after some minutes | left out | Proposed: the lock screen belongs to the compositor and the shell | | |
| `commands.off` | Switches single commands off | missing | An alias of the same name hides one | A list in the settings. Small, `core` | (8) |
| `work`, `private`, `-w`, `-p`, `-s`, `-c` | The work profile, the private space and copies of apps | left out | Decided for the work profile. The others are Android's too | | |

## What a plugin can do
The number is how many of the 103 shared plugins use it, not counting the 22 templates. State says whether a plugin here can do the
same, by whatever name. None of Kolahal's names exist here yet: a file of functions with those names, for plugins that come from there, is
the first task of `drop-9`. In Kolahal the functions are declared in `script/HostApi.kt` and described in the guide under `scripting/api`. Here
the names are in `worker/names.rs`, and `plugins/api.rs` answers them.

**What the numbers say:** nearly every shared plugin needs `log` (97), `fmt` (94), a widget (73) or a page (72), and most keep something with `store`
(63). Then come forms (37), the internet (35) and a database (19). Without pages and forms only few of them are any use.

### Text, pages and messages
| Function | Used by | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|---|
| `log(title, body, ctx)` | 97 | A line with more text, a link, a picture, buttons | partly | `log(text, tone)`, `out.text`, `out.list` with rows that open, copy or run | Title and body become a row of a list. Pictures from the web in the log are missing. Medium, `plugins`, `worker` | 9 |
| `logs`, `print` | 0 | Several lines | there | `log`, `print` | | |
| `md.log`, `md.escape` | 0 | Markdown | missing | | No shared plugin uses it | later |
| `fmt.color`, `bold`, `italic`, `mono`, `code`, … | 79 | Styles in a text | partly | Pieces with `tone` and `bold`, `Span` in `core/entry.rs` | Kolahal marks styles inside the text, so they have to be read there. Medium, `worker` | 9 |
| `fmt.tag`, `fmt.link` | 10, 3 | A label, a link in the text | missing | | A tag becomes a colored word, a link a row. Small, `worker` | 9 |
| `fmt.table`, `fmt.list` | 35, 2 | Tables and lists | there | `out.table`, `out.list` | | |
| `fmt.bar`, `bars`, `ranges` | 3, 10, 2 | Bars in the log | partly | `out.progress`, one bar | Several rows with bars, drawn with block letters. Small, `worker` | 9 |
| `fmt.stats` | 21 | A line of big numbers | partly | `out.big`, one | Small, `worker` | 9 |
| `fmt.clock`, `day`, `ago`, `duration` | 22, 38, 8, 13 | "15:00", "Tomorrow", "2 h", "4h 12m" | partly | `time.format` for the first two | Small, `worker` | 9 |
| Buttons under a line (`ctx.actions`) | 23 | Run the plugin again with other words | partly | `run` and `more` on rows of `out.list` | Small, with `log` | 9 |
| `line.set` | 5 | Changes a line | there | `set` on every block | | |
| `notify` | 15 | A notification, with buttons | partly | `notify`, without buttons, `desktop/notify.rs` | Buttons too, as snooze needs them. Medium, `desktop`, `plugins` | 9 |
| `status` | 14 | A line that stays, with a bar | missing | | With the command `status`. Medium, `plugins`, `ui` | 9 |
| `allowed` | 32 | Whether the user allows something | missing | A refused call is an error | Small, `plugins` | 9 |
| `widget.show`, `widget.clear` | 73, 0 | Fills the card on home | partly | `page.open` with one card | It becomes a page: see the kinds of cards below. Large, `worker`, `ui` | 9 |
| `page.show` | 72 | A page of cards, with views, back and forth | partly | `page.open`: tabs, buttons, `on` | There each click runs the plugin again, here it stays. The layer has to start the code again for each. Large, with the row above | 9 |
| `page.log` | 18 | The same page as lines in the log | missing | | Small after the cards | 9 |
| `form`, `form.error` | 37, 33 | A form behind a button, with a check of each field | partly | The card `form`: text, choice, switch, date, slider | Fields for a time, a number, an app, and an error beside a field. Medium, `core/page.rs`, `ui`, `plugins` | 9 |
| Web files on a page (`@web`) | 8 | HTML with scripts on a card | left out | Proposed: a browser inside the launcher is large, and a new way in for others. The plan says "later, if plugins need it" | Eight plugins won't run, mostly games and lessons | |
| `tty.screen` | 7 | A screen of letters, with frames and keys | partly | The card `grid`, `keys` and `every` of a page, 30 pictures a second at most | `start`, `frame`, `key`, `tap`, `resize`, and drawing by column and row. Medium, `worker`, `ui` | 9 |
| `shader.give` | 1 | A value that a wallpaper follows | missing | `Shaders::values` in `shader/provider.rs` waits for it, nobody calls it | Small, `plugins`, `assembly` | 9 |
| `shader.play`, `shader.redraw` | 0 | Plays one once, draws one again | missing | | With `shader play` | 10 |
| `shader.picture` | 3 | A picture of a shader with words on it | partly | `shader export` for the user, not for plugins | Medium, `shader`, `plugins` | (10) |

**Kinds of cards**, with how many of the 103 have one as their widget: `list` 23, `stat` 11, `chart` 8, `progress` 5, `text` 4, `deck` 4, `versus` 3,
`countdown` 2, `buttons` 2, `shader` 2, and one each of `toggles`, `tiles`, `table`, `sky`, `share`, `image`, `counter`, `columns`, `clock`. Nobody
uses `agenda`, `code` (a QR code), `terminal`, `choice` or `trip`.
- There already, `Body` in `core/page.rs`: `list`, `stat`, `chart`, `progress`, `text`, `table`, `image`, and `shader` for our own plugins.
- Can be put together from those and from forms: `buttons`, `toggles`, `choice`, `counter`, `deck`, `tiles`, `columns`, `clock`, `countdown`.
- Need a drawing of their own, or show as a list: `sky`, `versus`, `share`, `trip`.

### Internet, storage and time
| Function | Used by | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|---|
| `http.get`, `http.request` | 25, 8 | Requests | there | `http.get`, `http.post`, `http.request`, only https | Saving an answer as a file. Small, `plugins` | 9 |
| `http.cached` | 9 | Keeps answers for a time | there | The option `cache` | | |
| `http.base64` | 1 | A file inside a request | missing | | Small, `plugins` | 9 |
| `rss.fetch`, `rss.parse` | 3, 1 | Reads a feed | there | `http.get` and `feed.parse` | | |
| `rss.fresh` | 3 | Only what is new | missing | | Small, `worker`, with `store` | 9 |
| `store.get`, `store.set` | 63 | Text by its name | there | `store.*`, 5 MB | | |
| `db.query`, `exec`, `batch`, `transaction`, `size`, `export` | 19 | A database of its own | missing | | SQLite inside the launcher, or in the sandbox with a file handed in. Limits for time, size and memory. Large, `plugins`, `worker` | 9 |
| `secrets.get` | 8 | A key that the user typed in | missing | | With `plugin secret`. Medium, `plugins`, `desktop` | 9 |
| `json.encode`, `decode` | 19 | JSON | there | `json.*` | | |
| `schedule.at`, `list`, `cancel` | 5 | One run at a time that it chooses | missing | Timers from `plugin.toml` only, `plugins/background.rs` | A permission, a limit, and it survives a restart. Medium, `plugins` | 9 |
| `files.list`, `read`, `write` | 4 | One folder that the user chose | there | `files.*` | | |
| `files.delete`, `files.zip` | 0 | Deletes, packs | missing | | No shared plugin uses them | later |
| `sleep` | 4 | Waits up to 5 seconds | missing | | Small, `worker` | 9 |
| `require` | 4 | Its other files | there | `require` | | |
| `args`, `argline`, `options` | 77, 46, 58 | What was typed, its settings | there | `args`, `call.rest`, `settings` | | |
| `event` | 84 | Why it runs: typed, timer, click, form | partly | A function for each instead | The layer fills it in. Small, `worker` | 9 |

### The computer, and what the user has
| Function | Used by | What it does there | State | Here | To do | Drop |
|---|---|---|---|---|---|---|
| `clipboard.set`, `web.open` | 6, 0 | Copies a text, opens a link | there | `copy`, `open` | | |
| `clipboard.get` | 3 | Reads the clipboard | missing | "Nothing can read it", says [PLUGINS.md](PLUGINS.md) | A permission of its own with a warning, or leave it out: a question for the owner. Small, `desktop`, `plugins` | (9) |
| `device.battery` | 4 | Level, charging | missing | `desktop/session.rs` reads it | Small, `plugins`, `desktop` | 9 |
| `device.network`, `vpn` | 3, 0 | Kind of network | missing | `desktop/network.rs` | Small, `plugins`, `desktop` | 9 |
| `device.dnd`, `setDnd` | 2 | Do not disturb | missing | | With `dnd` | 11 |
| `device.unlocks`, `unlockLimit` | 6 | Unlock counts | left out | Decided. The call says so in a clear message | | |
| `device.work`, `setWork` | 2 | The work profile | left out | Decided, the same | | |
| `apps.list` | 1 | The installed apps | missing | `apps/lib.rs` | A permission: apps can tell much about somebody. Small | (9) |
| `notifications.recent` | 1 | Notifications of all apps | missing | | After notifications are there, with a permission. Small | 11 |
| `todos.list`, `setDone`, `add` | 3 | The user's todos | missing | They are in the store of the plugin `todo`, where no other plugin gets at them | One way to share lists, see below. Medium, `plugins`, `plugins/todo` | 9 |
| `notes.list`, `add` | 2 | Notes | missing | The same, plugin `notes` | With the row above | 9 |
| `reminders.list`, `add` | 2 | Reminders | missing | `tools/timers.rs` | Small, with the rows above | 9 |
| `calendar.events` | 1 | The calendar | missing | | After `agenda`. Small | 9 |
| `feeds.unread` | 2 | Unread articles | missing | Plugin `feeds` | After unread marks are there. Small | 10 |
| `usage.*` | 8 | Screen time, data use, unused apps | missing | | After screen time is there, with a permission. Medium | 11 |
| `launcher.run` | 0 | Runs a command | missing | A row can run commands of its own plugin only, `run` | No shared plugin uses it, and it is a way around permissions. Better not | later |
| `termux.run` | 0 | Runs a line in Termux | there | `exec`, with named programs and a warning | | |
| `wallpaper.set` | 3 | Sets a picture as the wallpaper | missing | | A permission. Small, `plugins`, `shader` | (9) |
| `backup.text`, `zip`, `files` | 2 | The whole backup, to send it somewhere | missing | | It holds everything, so the question must say that. After `backup`. Small | (9) |

### The header of a plugin
In Kolahal: comments with `@` at the top of the file, `script/ScriptMeta.kt`. Here: `plugin.toml`, `plugins/manifest.rs`. For a shared plugin the
launcher makes a manifest from the comments, and the user agrees to that.

| Lines | Used by | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `@title`, `@desc`, `@version` | 103 | there | `name`, `about`, `version` | | |
| `@author`, `@icon`, `@tags`, `@requires` | 103 | partly | `api` for the last one | `author`, and the rest for the catalogue. An `@requires` that is too new says so. Small | 9 |
| `@command`, `@usage` | 83 | there | `[[command]]`. Several commands are possible here, one there | | |
| `@every`, `@at` | 27, 13 | there | `[[timer]]`. Several times in one `@at` become several timers | | |
| `@on <event>` | 9 | partly | `events`: start, opened, closed | See the events below | 9 |
| `@uses`, `@connects` | 71, 37 | there | `[permissions]`. Kolahal gives no reason for them, so the question says "the author gives no reason" | `internet` without `@connects` means any website, and must be shown like that | 9 |
| `@service`, `@terms`, `@content` | 37 | missing | `why` | Who answers, their terms, whether an AI or people wrote it. Shown in the question. Small | 9 |
| `@option` | 58 | there | `[[setting]]`: text, number, switch, choice | Days, times, apps. Small | 9 |
| `@secret` | 8 | missing | | With `secrets.get` | 9 |
| `@widget`, `@page` | 73, 72 | partly | | A command that opens the page | 9 |
| `@share` | 4 | left out | Proposed: there is no share menu. A pipe gives a plugin text: `\| name` | | |
| `@modules` | 4 | there | Files beside the main one, `require` | | |
| `@shaders` | 3 | partly | The card `shader`, only for plugins that come with the launcher | For others only after the trial that the user's own shaders go through. Medium, `shader`, `ui` | (10) |
| `@gives` | 1 | missing | | With `shader.give` | 9 |

### Events
In Kolahal: `script/EventTable.kt`, `script/TriggerDispatcher.kt`. Here: `plugins/background.rs`.

| Event | Used by | State | Here | To do | Drop |
|---|---|---|---|---|---|
| `boot` | 2 | there | `start`, when the launcher starts | | |
| `charger`, `unplug`, `battery` | 2 | missing | | UPower tells it. Small, `desktop`, `plugins` | 9 |
| `wifi`, `offline`, `vpn` | 1 | missing | | NetworkManager tells it. Small, `desktop`, `plugins` | 9 |
| `unlock`, `screen-off` | 4 | missing | | logind tells when the session is locked and unlocked. Small, `desktop`, `plugins` | (9) |
| `power-saver`, `airplane`, `theme` | 1 | missing | | Power profile, all radios off, the portal's dark mode. Small, `desktop` | (9) |
| `alarm`, `reminder` | 1 | missing | | From `tools/timers.rs`. Small | (9) |
| `todo` | 0 | missing | | With the shared lists | (9) |
| `notification`, `do-not-disturb` | 1 | missing | | After notifications | 11 |
| `headset`, `ringer` | 1 | left out | Decided for the ringer, proposed for the other | | |

## Settings
In Kolahal: `data/Keys.kt`, shown by `ui/settings/SettingsScreen.kt`, described in the guide under `reference/config`. Here: `core/config.rs` and
`core/settings.rs`, with ten keys: `theme`, `glass`, `results`, `terminal`, `web_search`, `clipboard`, `plugins`, `aliases`, `wallpaper` and `files`.

| Group | What is in it | State | Here | To do | Drop |
|---|---|---|---|---|---|
| The screen itself | All settings with search, and a filter for changed ones | missing | `config` lists them | The page `settings`, see the commands | 8 |
| Header (`header.*`) | Clock, battery, network, memory at the top of home, 27 keys | left out | Proposed: Noctalia's bar shows all of that all the time | | |
| `clock.24h` | 24-hour clock | partly | Always 24 hours. Dates follow `LC_TIME`, `american` in `tools/dates.rs` | Small, `tools` | later |
| Appearance (`theme.*`, `font.*`) | Theme, always dark, font, size | partly | `theme`, `glass` | See `theme` and `font` | 8, 10 |
| Your own themes (`ui/settings/ThemeBuilder.kt`) | Choose each color on a screen | partly | A file for each theme, used as soon as it is saved, `core/settings.rs` | Fields for colors on a page. Medium | later |
| Shaders (`screen.shader*`) | Pictures a second, still, react to touch, fade | there | `wallpaper` with `max_fps`, `battery`, `idle`, and Animate on the page | | |
| Screensaver (`screen.saver*`) | | left out | Proposed, see the commands | | |
| TTY home style (`home.style`, `tty.*`) | Home drawn on a grid of letters | left out | Decided in [PLAN.md](PLAN.md): one style | | |
| Log (`log.*`, `chips.*`) | Times, spacing, folding, how long lines are kept, clean screen, swipes | partly | 180 days and 100 MB, fixed, `LIMITS` in `core/database.rs` | How long, and times on lines. Small, `core`, `ui` | (8) |
| Feeds (`feeds.*`) | Whether new articles show in the log, only on Wi-Fi | missing | | With the feeds | 10 |
| Data plan (`data.*`) | How much of a plan is used | left out | Proposed: a plan with a limit is rare on a computer | | |
| Daily limits (`usage.*`) | Marks a day with much screen time | missing | | With screen time. Small | 11 |
| Launching (`launch.*`) | Runs without Enter when one app is left | missing | Enter always decides | Off at first: whoever types ahead would type into the app. Small, `ui` | later |
| Suggestions (`suggestions.*`) | How many, icons, chips or a list | partly | `results` | Icons off isn't worth a setting | |
| App selector (`selector.*`), Apps page (`apps.*`) | Slide a thumb along the edge | left out | Proposed: made for a touch screen | | |
| Web search (`search.*`) | Six engines or your own | there | `web_search` | Names for the engines. Small, with `yt` and `wiki` | 8 |
| Commands (`commands.off`) | Switches commands off | missing | | See the commands | (8) |
| Gestures (`gesture.*`) | | left out | Decided | | |
| Agenda (`agenda.todos`) | Todos and reminders among the events | missing | | With `agenda` | 8 |
| Notifications (`notifs.dismiss-on-delete`) | Deleting a line dismisses the notification | left out | Proposed: Noctalia owns the notifications | | |
| Your name (`user.name`) | The name that `fetch` shows | left out | Proposed: the system knows it | | |
| Widgets (`widgets.*`, `home.pages`) | | left out | Decided | | |
| Assistant (`assistant.*`) | Service, model, instructions, history | missing | | With the assistant | 11 |
| Keyboard and key bar (`keybar.*`, `keyboard.*`, `prompt.*`) | | left out | Decided | | |
| Text to speech (`tts.*`) | Voice, speed | missing | | With `tts` | 11 |
| Plugins (`plugins.auto-update`) | New versions by themselves | missing | | Off at first here: a change of the code is shown before it runs | 9 |
| Backups (`backup.*`) | How often, how many are kept | missing | | With `backup` | 8 |
| Lab (`data/Lab.kt`) | Switches for unfinished features | left out | Proposed: a drop is tested as a whole here | | |

## Everything else
What isn't a command, a function of a plugin or a setting. In Kolahal it is mostly in `terminal/` and `ui/home/`. "Lab" means that a feature
isn't finished there and is off at first.

### Typing and searching
| Feature | State | Here | To do | Drop |
|---|---|---|---|---|
| Search that forgives: parts of a name, accents, typos (`terminal/Completer.kt`) | partly | Parts and accents, `core/matching.rs`. Typos only for commands, "did you mean" in `core/parse.rs` | `mpas` finds Maps. Small, `core` | (8) |
| The apps used most come first, and old use counts less | there | `apps/memory.rs`: an opening counts half after two weeks, there after one | | |
| What comes after a command: apps, values, names (`terminal/BestArgument.kt`) | there | Usage and suggestions of each command, `core/engine.rs` | Earlier lines that begin the same, such as past searches. Small, `core` | (8) |
| Related words find a command: "flash", "silent" (`commands/CommandSearch.kt`) | partly | Descriptions, from four letters on | With `help <words>` | 8 |
| Calculator (`commands/Calc.kt`, `Units.kt`) | partly | More functions and exact numbers here, `tools/calc.rs`, `units.rs` | `18:00 - 9:30`, `20 as % of 80`, fuel use. Small, `tools` | (8) |
| Offers for a line that is no command: remind, add a todo, note, search (`terminal/SaveLine.kt`, Lab) | partly | Only the search in the web | "dentist mon 10:30" offers a reminder. Small, `tools`, `plugins/todo`, `plugins/notes` | (10) |
| Todos, notes and contacts in the suggestions (`terminal/SavedSearch.kt`, Lab) | partly | Todos while typing, notes with `n`, feeds with `f` | | |
| App selector, Apps page, quick actions, quick menu | left out | Proposed: made for a thumb. `apps` shows all | | |
| Teaching: tips each day, `help learn` (`terminal/Tips.kt`, `Lessons.kt`) | partly | Lines to try in an empty log, `ui/examples.rs` | | later |

### The log
| Feature | State | Here | To do | Drop |
|---|---|---|---|---|
| Groups, colored bars, source of each line (`ui/home/LogView.kt`) | there | An entry for each command, with its source and time, `ui/log.rs` | | |
| Days between the lines, a calendar to jump to a day (`terminal/LogDays.kt`) | missing | | With the search. Small, `ui` | 8 |
| Long lines fold, "+N more" (`log.fold`) | missing | Long output scrolls inside the log | Small, `ui` | later |
| New lines since the last visit (`terminal/NewSources.kt`) | missing | | Small, `ui` | later |
| Actions of a line: copy, run again, edit, delete, star (`terminal/LogLineActions.kt`) | partly | `Enter`, `Ctrl+C`, `Delete` on a chosen entry, `ui/panel/key.rs`. A row has its own actions in `ui/menu.rs` | The same menu for a whole entry: run again, remind me, keep as a note. Small, `ui` | (8) |
| Reminder or todo from a line (`terminal/Later.kt`, Lab) | missing | | With that menu, and the reminders. Small | (10) |
| Several lines at once (`terminal/PickedLines.kt`, Lab) | missing | | Small, `ui` | later |
| Undo after deleting (`terminal/LastChange.kt`) | partly | Plugins have it on their pages | Undo for `clear` and Delete, for some seconds. Small, `core`, `ui` | later |
| Pictures and faces in lines (`ui/home/LogImages.kt`, `Avatars.kt`) | partly | A row can show a picture file, `core/item.rs`. None from the web | With `log` of Kolahal's plugins | 9 |
| Pinned header: what plays, plugins one after the other (`ui/home/PinnedHeader.kt`) | missing | `playing` | With status lines. What plays is in Noctalia's bar | 9 |
| Links, a tap runs the line's action | there | Rows open, copy or run, `core/item.rs` | | |

### Todos, notes and feeds in detail
| Feature | State | Here | To do | Drop |
|---|---|---|---|---|
| Description, reminder at the time, sorting, order by hand, filter by tag (`ui/todo/`) | missing | | With the todo rows above. A reminder of a todo needs `reminders.add`. Medium, `plugins/todo` | 10 |
| Checklists, bullets, numbers and links in a note (`ui/notes/`) | missing | Plain text, `plugins/notes/main.lua` | Checklists. Medium, `plugins/notes`, `ui` for ticking | (10) |
| "Add to Notes" from another app | partly | Text from any program goes in with `launcher run "note …"` | An example in the documents. Small | (10) |
| Pictures, preview with summary, saved articles, search (`ui/feeds/`) | partly | The page searches titles | Saved articles that stay, summary when chosen. Medium, `plugins/feeds` | 10 |
| Feeds with a name and password in the address | missing | Refused, `plugins/http.rs` | With `secrets.get`, never shown. Small, `plugins/feeds` | (10) |

### Plugins
| Feature | State | Here | To do | Drop |
|---|---|---|---|---|
| Lua and JavaScript, each in a process of its own (`script/`) | there | `worker/`, with Landlock and seccomp too | | |
| Limits: 60 seconds, 64 MB, 500 lines, 3 links | there | 5 seconds of work in 2 minutes, 64 MB, 20,000 lines, 3 links, see [PLUGINS.md](PLUGINS.md) | For Kolahal's plugins, find out by trying whether 5 seconds are enough | 9 |
| Several code files | there | `require` | | |
| Editor with completion and find (`ui/editor/`) | left out | Decided for `edit`: the owner's own editor. `plugin log` shows errors with their line | | |
| Starter sets: several plugins at once (`script/StarterSets.kt`, Lab) | missing | | Small after the catalogue | later |
| Tables of a plugin's data to look at (`ui/settings/`, Lab) | missing | | With `plugin data` | (9) |
| Which websites it reaches (`script/ScriptAccess.kt`) | there | Asked for by name, refused for others, `plugins/web.rs` | | |

### Look, shaders and wallpaper
| Feature | State | Here | To do | Drop |
|---|---|---|---|---|
| Header lines `@param`, `@image`, `@follow`, `@fps`, `@once` (`shader/ShaderMeta.kt`) | there | `shader/header.rs`, `shader/agsl.rs` for Android's shaders | `@once` with one-shot shaders | 10 |
| Values to follow: battery, charging, day, night, todos (`shader/ShaderValues.kt`) | partly | Battery, charging. A shader knows the time of day by itself | Todos, and what plugins give. Small, `shader` | 10 |
| Values from unlock counts and screen time (`shader/UsageValues.kt`) | left out | Decided for unlocks. Screen time with its part | | 11 |
| Touch and tilt | partly | The mouse on an empty part of the desktop, no tilt | | |
| 142 shared shaders | partly | 14 come along, others as files | With `shader get`. How many of them run after the translation has to be tried | 9 |
| Preview while typing `theme` or a slider (`terminal/LivePreview.kt`) | partly | `wallpaper` has previews, a theme changes at once | Try a theme while choosing it. Small, `core`, `ui` | (10) |
| Share a theme as a file | there | A theme is a file | | |

### Backup, privacy, the program itself
| Feature | State | Here | To do | Drop |
|---|---|---|---|---|
| Import with a check first, and a list of what to look at (`data/Backup.kt`) | missing | | With `backup`: new plugins come in switched off | 8 |
| What stays out: secrets, 2FA codes, notifications (`data/BackupZip.kt`) | missing | | The same rule here | 8 |
| Weekly safety copy, repair of a broken database (`data/SafetyCopy.kt`, `DamagedDb.kt`) | partly | A database that can't be read is set aside and a new one starts, `core/database.rs` | Say so in the log, and keep a copy each week. Small, `core` | (8) |
| Backup to a server by a plugin (`backup.*`) | missing | | A question for the owner | (9) |
| Crash reports stay on the device (`CrashReports.kt`) | missing | | See `crashes` | later |
| Screen readers | partly | Rows have names and roles, `ui/`. Not tried with a screen reader here | | |
| Assistant (`assistant/`) | missing | | A page with a chat, your own key, off at first. Shows what is sent. Medium, a plugin with a permission may be enough | 11 |
| Termux (`termux/`) | there | `$` | | |
| Work profile, private space, dialer (`contacts/`, `calls/`) | left out | Decided for the work profile, calls and contacts | | |

## What several parts need
To be settled before the work spreads out, because otherwise two helpers build it twice or change the same file. Only the lead changes `crates/core`.

| What | Who needs it | Proposal |
|---|---|---|
| Changing a setting from the launcher | Settings page, `config set`, `font`, `commands.off`, all switches of `drop-11` | Beside the file, as the theme is kept now: `Chosen` in `core/settings.rs` for every key. The file counts again when it changes |
| Fields of a form | Settings page, reminders, `plugin secret`, `form` of Kolahal's plugins | In `core/page.rs`: a time, a number, an app, a secret that shows dots, and an error beside a field |
| Secrets | `plugin secret`, 2FA codes, the assistant | One small module for the Secret Service in `desktop`, handed in by `assembly`. Never in the log, the history or a backup |
| What is due, and when | `agenda`, its page, `todos.*`, `reminders.*`, `calendar.events` | A method of `Provider` that answers with everything between two days. The plugins `todo` and `notes` say in `plugin.toml` which list they share |
| Buttons on a notification | Snooze, `notify` with buttons | `Event::Notify` gets a list of buttons, and the answer comes back as a line or an event |
| What belongs in a backup | `backup`, and every part that keeps something | A method of `Provider` that hands over its files and takes them back. So `backup` knows no places, and nobody forgets a new one |
| Names of the new functions | The layer for Kolahal's plugins, and the launcher's side | All names in `worker/names.rs` in one commit first, each answering "isn't ready yet" |

## Order
What helps most for the least work comes first. The drops are the order of release, not of work.

1. **Small and useful each day:** `yt`, `wiki`, `maps` and your own searches, `cal`, `help <words>`, `pin` alone, `open example.org`, `$` in a
   terminal window.
2. **Repeating reminders, snooze, those that went off.** Then **searching the log**, by words, day and kind.
3. **Changing settings, the settings page and the font**, in this order. Then **`backup`**, which needs the methods from above.
4. **`agenda`**, the largest part of `drop-8`. It can start at once, since it is a crate of its own, and takes in todos and reminders at the end.
5. **Kolahal's plugins.** First the header lines, `log`, styles, `store`, `http`, cards, pages and forms. By the functions they call, 33 of the 103
   need nothing else. With the database, status lines, times of their own, secrets, `tty.screen`, the battery, the network and events it is 69. The
   other 34 need screen time, unlock counts, web pages, lists of the user, the wallpaper or something else from the tables above. That is counted in
   the code, not tried. Last the catalogue, because it should offer what runs.
6. **Todos, notes, feeds, themes, wallpapers that follow a value or play once.** They touch nothing of the above.
7. **The sensitive ones:** screen time, notifications, 2FA codes, reading aloud, the assistant. Each needs its own review.

**Side by side,** without touching the same files:

| Track | Files | Waits for |
|---|---|---|
| Searching the log | `core/database.rs`, `core/store.rs`, `ui/log.rs`, `ui/panel/` | |
| Settings, font | `core/settings.rs`, `core/config.rs`, `ui/look.rs` | |
| Reminders, `cal` | `tools/`, `desktop/notify.rs` | Buttons on a notification |
| Agenda | A new crate | What is due |
| Web searches, `info`, `open` | `apps/` | |
| Backup | A new file in `core`, then a little in each part | What belongs in a backup. Best after the settings |
| The layer for Kolahal's plugins | `worker/`, `plugins/manifest.rs`, `plugins/page.rs` | The names |
| Database, secrets, schedules, status, catalogue | `plugins/` without those two files, `desktop/` for the secrets | The names |
| Cards, fields, character screens | `core/page.rs`, `ui/page/` | Fields of a form |
| Todos, notes, feeds, one each | `plugins/todo`, `plugins/notes`, `plugins/feeds` | |
| Themes | `core/theme.rs`, one file in `desktop` | |
| Wallpapers | `shader/`, `wallpaper/` | |
| Screen time; notifications; 2FA codes; reading aloud; assistant | A crate or a file of its own each | Changing a setting, secrets |

Everybody meets in `core/commands.rs`, `core/provider.rs`, `assembly/lib.rs` and `Cargo.lock`, so new commands go into files of their own.

## Questions for the owner
1. **Status lines of plugins**, such as a score or the rain: where? Proposal: above the log, only while the prompt is empty, and only for plugins that
   you pin.
2. **Alarm:** should `alarm 7:00` ring until somebody stops it? Now a reminder shows one notification. A computer that sleeps doesn't ring.
3. **Reading the clipboard:** may a plugin ask for that? Now none can. 3 of the 103 use it (flash cards, snippets, text tools).
4. **Games and lessons with web pages** (8 of the 103, such as Sudoku and the math lessons): leave them out? They would need a browser inside the
   launcher.
5. **An effect over the launcher's own window**, such as an old monitor over the log: wanted, or is the wallpaper enough?
6. **Backup:** should the file be locked with a password? It holds the log, and with it what you typed. And should a plugin be able to send it
   somewhere?
7. **Screen time:** only the names of apps, or also the titles of windows? Proposal: only the names.
8. **Catalogues of others:** later, or never? Nobody has checked those plugins.
9. **What is "proposed" as left out** above: is something of it wanted after all?
