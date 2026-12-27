# How the work on parity is divided
Parity with Kolahal ([PARITY.md](PARITY.md) is the list) is built by several tracks at the same time, each in a branch of its own. This page says what
they share, so that nothing is built twice, and who changes which files. It goes away when the last of them is merged.

## What they share
Everything here is in `crates/core` and `crates/http`. Only the lead changes it: a track that needs more asks for it.

| What | Where | For |
|---|---|---|
| `Provider::due`, `Engine::due`, `Due` | `core/due.rs` | Everything with a date: events, reminders, todos. `agenda` shows what all of them return |
| `Provider::save` and `restore` | `core/provider.rs` | A provider's part of the backup: files in a folder of its own. Never a secret, never a permission |
| `Secrets`, `Secret` | `core/secrets.rs` | Keys and passwords, only in the keyring. Tests use `InMemory` |
| `Alarm` | `core/alarm.rs` | Something to do at a time on the clock. Costs nothing between two times |
| `Engine::status`, `Event::Status` | `core/engine.rs` | A line of a plugin that stays. The settings say where it is |
| `Engine::trouble` | `core/engine.rs` | A part of the launcher has failed or needs the user. Whoever says it takes it back when it is over |
| `Engine::give`, `Provider::values` | `core/engine.rs` | Numbers that a shader can follow |
| `Source::App` | `core/entry.rs` | An entry in the log that is a notification of an app |
| `Input::Secret`, `Page::all_keys` | `core/page.rs` | A field that shows dots, and a page that gets every key |
| `Provider::look`, `restore_only`, `Found` | `core/provider.rs` | What a backup would bring back, piece by piece, for the question before it |
| `Provider::answer`, `Engine::request` | `core/provider.rs` | One part asks for what only another one has, such as "reminders". Whoever asks for a plugin checks its permission first |
| `Engine::post`, `Output::source` | `core/engine.rs` | An entry that is complete from the start, and who ran a line |
| `Engine::secret`, `secrets::holds_key` | `core/engine/lines.rs` | A line that no plugin may see while it is typed, and that never reaches the disk |
| `Activation::outside` | `core/provider.rs` | The line came from another program. What costs money or can't be undone asks once more |
| `Event::CopySecret`, `Event::Fonts`, `Row::value`, `Row::left` | `core/engine.rs`, `core/page.rs` | Codes that leave the clipboard again, the names of the fonts, a large code with the time that is left |
| `Engine::set_setting`, `By` | `core/engine.rs` | Change a setting for the user, as `config` does. Refused when a plugin or a timer runs the line |
| The settings of all tracks, with their defaults | `core/config.rs` | The settings track reads them from the file and shows them on a page. The others only use them |
| `launcher_http::Http` | `crates/http` | The web, https only, never a computer in the home network. Nobody connects in any other way |

**Rules for all:** what isn't used costs nothing: no thread, no timer, no file that is read at the start. A provider finds its files under
`paths::state()` or `paths::data()`, makes them with `paths::private`, writes a new file beside the old one and renames it. A command that changes
something says in one line what it did, and how to take it back.

**A plugin can't, by any way** (`run`, a page, a restored backup): change a setting, agree to a permission, or read notifications,
codes or screen time. **A backup never switches anything on** that is off by default.

## Formats that several tracks read
Whoever reads them takes a missing field for its default, and leaves a field alone that it doesn't know.

- **A todo**, in the list "todo" of the plugin `todo`: `{ text, due, at, done, tags, pin }`. `due` is a day such as "2026-12-24" or null, `at` a time such
  as "18:30" or null, `done` the second when it was ticked or null, `tags` a list of words without "#", `pin` true or false.
- **A note**, in the list "note" of the plugin `notes`: `{ text, changed, pin }`. `changed` is a second. The first line is the title.
- **Dates of a plugin:** `agenda.set(id, { title, day, at, note })` and `agenda.remove(id)`. The launcher keeps them, so `agenda` needs no run of the plugin.
- **Kolahal's own lists** (`todos.*`, `notes.*`, `reminders.*`, `calendar.events`, `feeds.unread`) are the launcher's: the same data as in the plugins
  `todo`, `notes` and `feeds`, the reminders and the agenda. They need the permission `lists`.

## New functions for plugins
The names are fixed, so that the layer for Kolahal's plugins can be written beside them. Each exists in Lua and JavaScript.

| Function | Needs | |
|---|---|---|
| `status(text, { tone })`, `status()` | | One line for each plugin that stays: on the page `status`, or where the settings put it |
| `secrets.get(name)` | `[[secret]]` with `name`, `about` and `host` | Only the user sets it, on a page of the launcher. It is sent to this host only |
| `db.query(sql, values)`, `db.exec(sql, values)`, `db.batch(sql, rows)`, `db.transaction(f)`, `db.size()` | | A SQLite database for each plugin |
| `schedule.at(time, { name, data })`, `schedule.list()`, `schedule.cancel(id)` | | One run later, as `on("schedule", f)` |
| `give(name, value)` | | A number for shaders: `<plugin>.<name>` |
| `page.open { screen = true, … }` | | A page that gets every key, for `grid` |
| `run(line)` | `commands` | A line as if the user had typed it. Never a command of another plugin, `$`, or one that asks for permission |
| `agenda.set`, `agenda.remove` | | See above |
| `lists.todos()` and so on | `lists` | See above |

## Who changes what
| Track | Drop | Its files |
|---|---|---|
| log | 8 | `core/store.rs`, `core/database.rs`, `core/find.rs` (new) |
| settings | 8 | `core/settings.rs`, `core/config.rs`, `core/commands.rs`, `apps/web.rs` |
| backup | 8 | `crates/backup`, and `save`/`restore` of the providers that nobody else changes |
| agenda | 8 | `crates/calendar` |
| reminders | 8 | `tools/timers.rs`, `tools/dates.rs` |
| window | from 8 | `crates/ui`, for all tracks |
| functions | 9 | `crates/plugins` but for the next two, `crates/wire`, `worker/prelude.*` |
| kolahal | 9 | `plugins/kolahal.rs`, `worker/kolahal.*` (both new) |
| catalogue | 9 | `plugins/catalogue.rs` (new), `plugins/manage.rs` |
| lists | 10 | `plugins/todo`, `plugins/notes`, `plugins/feeds` |
| look | 10 | `core/theme.rs`, `crates/shader`, `crates/wallpaper` |
| system | 10 | `crates/system` |
| codes | later | `crates/secrets`, `crates/codes` |
| notifications | later | `desktop/notices.rs` (new) |
| screen time | later | `desktop/screen_time.rs` (new) |

What several must touch, such as the list of providers in `desktop/lib.rs`, gets one line from each. `docs/PLUGINS.md` belongs to the functions
track, the other documents to the lead.
