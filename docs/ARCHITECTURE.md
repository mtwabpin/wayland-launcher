# How the launcher is built
For somebody who wants to read the code. What the program can do is in the [README](../README.md), why it was decided like that in
[DECISIONS.md](DECISIONS.md), what is planned in [PLAN.md](PLAN.md), and an order for reading the code to learn Rust in
[LEARN-RUST.md](LEARN-RUST.md).

Names like `Engine::search` are types and functions, names like `core/engine.rs` are files: `crates/core/src/engine.rs`. This text names no line
numbers, because they move. Mind the capital letter: `panel::show` is a function in the file `panel.rs`, `Panel::opened` belongs to the type `Panel`.

This text fits version 11. If you have read the one for version 7: what is new since then is [at the end](#since-version-7).

## The idea in one minute
- The launcher is a program that **waits in the background** and opens a window when a key is pressed.
- In its middle is the **engine**. It knows no app, no calculator and no wallpaper. It only knows **providers**: parts that can answer a search and
  run commands. There are 15: the launcher's own commands, the search in the log, tools, apps, windows, controls (sound, media, network, session), the
  clipboard, light or dark, files, wallpapers, calendars, backup, 2FA codes (not written yet), the computer itself, and all plugins together as one.
- The window asks the engine and listens to its **events**. It never calls a provider itself, and no provider draws anything.
- Everything that could crash or be hostile runs in **another process**: plugins and everything that draws shaders.
- The code is divided into 19 **crates**, Rust's word for a library or a program. Each crate and each plugin needs exactly one `.toml` file, and that
  is why there are so many ([more below](#why-there-are-so-many-toml-files)).

**Words that come up everywhere:**

| Word | Meaning here |
|---|---|
| compositor | The program that puts all windows on the screen, such as Umbriel. A window is a **surface** to it |
| GPUI | The library that draws our window |
| trait | A list of functions that a type promises to have, like an interface. `Provider` is one: a part that can answer a search and run commands |
| `Item` | One result in the list under the prompt, such as an app |
| `Entry` | One line that you ran, with everything that came out of it |
| log | All entries, the newest first, as the window shows them. Not a file with messages for programmers |
| `Page` | What fills the window instead of the log: settings with sliders, the gallery. It consists of **cards**, and is only data, not drawing |
| `Event` | What the engine tells the window: new results, a changed entry, "hide" |
| channel | A queue between threads: one puts values in, another takes them out |
| socketpair | Two ends of a connection without a name or address, only for the two processes that were given them |
| token | A one-time permission from the compositor. Whoever has it may take the focus |
| `Mutex` | A lock around a value. Only the thread that holds the lock gets at the value |
| `Arc` | A pointer that several owners share. The value is freed when the last one lets go |
| keyring | The program of the desktop that keeps passwords, such as GNOME Keyring or KeePassXC |
| a panic | Rust's word for a crash that the program causes itself, for example by reading past the end of a list |
| dropped | Rust frees a value at the end of its life, and may run code then. (A "drop" with a number is something else: a version that the owner tries) |

## The processes

```mermaid
flowchart LR
  key([launcher key]) --> cmd["launcher<br/>the command, lives for milliseconds"]
  cmd -- "socket, JSON" --> win["launcher-ui<br/>window and engine, always there"]
  win -- "socket, JSON" --> wall["launcher-wallpaper run<br/>only while a wallpaper is chosen"]
  win -- "socketpair, frames" --> work["launcher-worker<br/>one for each run of a plugin"]
  win -- "socketpair" --> prev["launcher-wallpaper preview<br/>only while a page shows a moving picture"]
  win --> apps["the apps you start<br/>not our children any more"]
```

| Program | Crate | Lives | Why it is a process of its own |
|---|---|---|---|
| `launcher` | `cli` | milliseconds | It runs on each press of the key. Without a window library it starts at once, sends one message and ends |
| `launcher-ui` | `ui` | the whole session | A window that is loaded already opens in about 60 milliseconds. Loading everything for each press would take much longer |
| `launcher-worker` | `worker` | one run, or as long as the plugin's page is open or you go on typing | Plugins are code of others. The kernel can fence in a process, but not a part of one |
| `launcher-wallpaper` | `wallpaper` | `run`: while there is a wallpaper. The others: for one job | A crash in the graphics driver ends this process and not the launcher. It stays when the launcher ends |

`launcher-wallpaper` has several jobs, chosen by its first word: `run` is the wallpaper, `preview` makes the moving pictures of a page, `thumbs` the
still ones of the gallery, `colours` finds the colours of a wallpaper for the theme, and `try` finds out whether a shader of somebody else is
harmless. The others are in its `main.rs`.

## The crates
A crate is what Rust compiles as one piece. Ours are all in `crates/`.

```mermaid
flowchart TD
  ui --> assembly
  ui --> shader
  assembly --> apps & tools & desktop & files & shader & plugins & calendar & backup & secrets & system & codes
  tools & files & system --> apps
  calendar --> tools & http
  plugins --> http & wire
  worker --> wire
  wallpaper --> shader
  apps & desktop & shader & http & backup & secrets & codes & cli --> core
```

Read an arrow as "uses". It never goes back up: `core` knows none of the others. That is why each part can be compiled and tested alone. Not drawn, or
nobody could read it: every crate except `wire` and `worker` uses `core` directly, also where the picture shows a longer way. And tests
may use more: those of `http` and `worker` use `plugins`.

| Crate | What it does | What it must not know | Open first |
|---|---|---|---|
| `core` | What all parts share: the types (`Item`, `Entry`, `Page`), the `Provider` trait, the engine, the log on disk, the settings, the messages between processes. Also two providers that need nothing else: the launcher's own commands (`commands.rs`) and the search in the log (`find.rs`) | GPUI, Wayland, what the other providers do | `provider.rs`, then `item.rs` |
| `cli` | The command `launcher`. Turns words into one `Request` and prints the answer. Starts `launcher-ui` when nobody listens | The engine, everything about windows | `main.rs` |
| `assembly` | Puts the parts together: makes all providers, opens the log, starts the engine and the socket. One file | How anything looks | `lib.rs` |
| `ui` | The window: prompt, results, log, pages. The only crate that uses GPUI | How a search works, what a plugin is | `main.rs`, then `event` and `show` in `panel.rs`. What a key does is in `panel/key.rs`, how it looks in `panel/draw.rs` |
| `apps` | Finds apps and their icons, searches them, starts programs, opens links | Other providers | `lib.rs`, then `start.rs` |
| `tools` | Calculator, units, dates, time zones, timers, and shell commands with `$` | Other providers, except `apps` for the environment of a program | `lib.rs`, then `number.rs` |
| `desktop` | Controls the desktop: windows, media, sound, network, session, clipboard, notifications | Other providers. It gets the names of apps through a function that `assembly` hands in | `lib.rs`, then `media.rs` |
| `files` | `find`: names of files and folders, only in memory | What is in the files. It uses `apps` only to open them | `lib.rs`, then `search.rs` |
| `plugins` | The launcher's side of plugins: reads `plugin.toml`, asks for permission, starts workers, checks each thing a plugin asks for. Also `plugin get`, and shared plugins of the Android launcher Kolahal (`kolahal.rs`) | Lua and JavaScript | `lib.rs`, `manifest.rs`, `run.rs` |
| `worker` | The other side: closes the sandbox around itself, then runs the Lua or JavaScript | The launcher. It knows only `wire` | `lib.rs`, then `sandbox.rs` |
| `wire` | The messages between those two, so that both agree on them | Everything else. 140 lines | `lib.rs` |
| `shader` | Shaders without a window: the gallery, reading settings from comments, translating Android's `.agsl` files, checking, compiling, drawing. Also the provider for `wallpaper` | Wayland, GPUI | `gallery.rs`, then `header.rs` |
| `wallpaper` | The program that draws: one picture for each monitor, when to draw, when to stand still | The engine | `main.rs`, then `pace.rs` |
| `http` | The web for all others: https only, only hosts that the caller names, nothing in the home network. By itself it sends no cookies and no passwords. A library, no provider | What the answers are for | `lib.rs` (`Http::fetch`), then `web.rs` |
| `calendar` | `agenda` and `cal`: events out of `.ics` files and addresses, only for reading | Where the other dates come from: it asks the engine, which asks each provider (`Provider::due`). It uses `tools` only to read days such as "friday" | `lib.rs`, then `ics.rs` and `rule.rs` |
| `backup` | `backup`: settings, log, plugins and their data in one file, and back, and that undone again. No secrets | What belongs into it. Each provider saves and restores its own part (`Provider::save`, `restore`) | `lib.rs`, then `make.rs` and `restore.rs` |
| `secrets` | Keeps keys and passwords in the keyring. A library, no provider: `assembly` gives it to `calendar`, `plugins` and `codes`, which only know the trait `Secrets` | What the keys are for | `lib.rs`, then `service.rs` |
| `system` | What the computer says about itself: `info` about an app, `storage`, `data`, `installs`, `fetch`. It only looks, and changes nothing | Other providers, except `apps` | `lib.rs`, then `look.rs` |
| `codes` | **Only a stub:** 20 lines that hold the place for 2FA codes | | |

Some are small on purpose. `wire` is apart because the worker runs strangers' code and shall contain as little as possible. `assembly` is apart so
that the whole launcher can be tested without a window (`crates/assembly/tests`). `cli` is apart so that the key doesn't have to load the window's
libraries. `http` and `secrets` are apart so that there is only one place each that opens a connection to the web or talks to the keyring: whoever
wants to know what the launcher sends reads one crate. A crate isn't the same as a provider: `desktop` has four of them, `http` has none.

**Why 19 and not 3?** A border between crates is one that the compiler guards. What isn't in a crate's list of libraries can't be used there, not even
by accident: so no provider can touch the window, and the plugin process can't reach the settings. It also keeps testing short, because a change
in `desktop` doesn't compile `tools` again. Whether each border is in the right place was looked at by three reviewers when there were 13:
[ARCHITECTURE-REVIEW.md](ARCHITECTURE-REVIEW.md).

## Why there are so many `.toml` files
TOML is only a way of writing settings, like JSON or INI. Four different programs read the 32 files here:

| Files | How many | Read by | What for |
|---|---|---|---|
| `Cargo.toml` at the top | 1 | Cargo, Rust's build tool | The **workspace**: which crates belong together, and versions that all share |
| `crates/*/Cargo.toml` | 19 | Cargo | One for each crate, always. Its name, and which libraries it uses. A crate can't exist without it |
| `nix/gpui/Cargo.toml` | 1 | Cargo, called by Nix | A crate without code. It names GPUI and the libraries that our code shares with it, so that Nix compiles them once (20 minutes) and keeps the result while our code changes |
| `rustfmt.toml` | 1 | `cargo fmt`, which lays out the code | How long a line may be |
| `plugins/*/plugin.toml` | 5 | the launcher (`plugins/manifest.rs`) | What each plugin is called, adds and wants to be allowed. One for each plugin, also for those that you write |
| `crates/worker/tests/drop-7/*/plugin.toml` | 3 | the same, in a test | Three of our plugins as they were in version 7: they must still run |
| `tools/nested.toml`, `crates/wallpaper/tests/nested.toml` | 2 | Umbriel, the compositor | Settings for the test compositor without a screen: size, scale, blur. Your own session never reads them |

Two more kinds aren't in the repository, because they are yours: `~/.config/launcher/config.toml` and `themes/*.toml` beside it (`core/settings.rs`).
The launcher only reads them. `Cargo.lock` is TOML too, without the ending: Cargo writes down there which version of each library was used.

## What happens when …
Keep the code open beside this. `Panel` is in `ui/panel.rs`, `Engine` and its `Shared` in `core/engine.rs`. For everything else, look into the file
that was named last.

### … the launcher key is pressed
1. The compositor runs `launcher toggle`. `main` and `run` in `cli/main.rs` make a `Request::Toggle` out of it, and `open` sends it.
2. `Connection::open` in `core/ipc.rs` connects to the socket. If nobody listens, `start` in `cli/main.rs` starts `launcher-ui --show` and waits until
   it does. In that case `main` in `ui/main.rs` takes the keyboard and calls `panel::show` itself, and it goes on there, in step 6. Steps 3 to 5 are
   for a launcher that is running already.
3. In `launcher-ui` the thread `socket` accepts (`Claim::serve` in `core/server.rs`). A thread `client` reads the line, and `answer` turns it into
   `Event::Toggle`, followed by `Event::Ready`: "say when the keyboard is there". `Engine::send` puts both into a channel. The other end of it came
   out of `Engine::new`, and `main` in `ui/main.rs` has it.
4. `on_time` in `ui/main.rs`, a thread of its own, gets the event before the window does. `wanted::decide` turns "toggle" into "show" or "hide" and
   gives each showing a number, `turn`. So a late message from a window that is gone can't disturb the next one. For "hide" the keyboard is given
   back (`Keys::release`), the window closes, and that is all.
5. For "show" it calls `Keys::grab` (`ui/keys.rs`). A second, tiny Wayland client takes the keyboard with an invisible surface. The real window needs
   about 60 milliseconds, and what is typed meanwhile must not be lost. As soon as the keyboard is there, or after 200 ms, `Ready` is answered and the
   command `launcher` ends.
6. The event reaches the window's thread through `ui/queue.rs`. `panel::event` calls `panel::show`, which opens the window with GPUI. The settings
   (`config::Window`) say how wide it is and whether it stands in the middle or at the top. `room` makes it narrower if a monitor is too small.
7. `Panel::opened` makes the input field, decides how much of the log is shown (`ui/short.rs`), tells the engine (`Engine::opened`, so that providers
   can look for new apps) and calls `Panel::fill` with an empty text. That ends in `Panel::changed`, which starts a search like any letter does. For
   an empty text only `apps` has an answer, the row of apps, and only if the setting `window.apps` wants that row.
8. Keys that were caught early go into the prompt. As soon as the window is on the screen, `Panel::settle` hands the keyboard over to it.

What is below an empty prompt is drawn by `ui/home.rs`. In a new launcher that is nothing at all.

### … a letter is typed
1. GPUI gives the letter to the input field, which reports `InputEvent::Change`. `Panel::changed` calls `Engine::search` and remembers the number
   that it returns. Until there are results, the window keeps what it shows (`Below` in `panel.rs`), so that nothing flickers.
2. `Engine::ask` puts the query into a mailbox (`Mailbox`) for each provider, but not for one whose results are all hidden by the settings
   (`Provider::finds`). A text like `/parcel` is a search in the log, and only `Find` gets it: plugins shall not see it. A query that nobody has
   started on is replaced, so quick typing never makes a queue.
3. Each provider has a thread `search-0`, `search-1`, … that takes the query and calls `Provider::search`. A provider that is at work can ask
   `query.cancelled()`, whether another letter has come.
4. `Shared::answer` collects the results. As soon as all quick providers are there, `Shared::show` (also in `core/engine.rs`) sorts them by `score`,
   after what the settings say (`engine/results.rs`), and sends `Event::Results`. The thread `patience` does the same after 50 ms without those that
   are late. A slow provider (`Provider::slow`, only the plugins) updates the list when it is ready.
5. Late answers are dropped twice: `Shared::answer` doesn't take results of an older search, and `Panel::results` drops everything that doesn't carry
   the newest number.
6. `Panel::render` describes the new picture, and GPUI draws it. Each line of text passes through `ui/letters.rs`, which names the font for characters
   that the window's own font lacks, and keeps a line with words in both directions in the order that Unicode gives it.

### … Enter starts an app
1. `Panel::key` in `ui/panel/key.rs` gets the key before the input field does. Enter counts once, however long you hold it down
   (`Panel::told`). `Panel::act` looks up what it means now. If the results aren't there yet, `Panel::wait` keeps it for at most half a second. Then
   `Panel::enter` decides: run the highlighted result, or the line as it was typed?
2. `Panel::activate` leaves the window's thread at once: a background task asks the compositor for a token (`Panel::token`), with which the app may
   come to the front, and calls `Engine::activate`.
3. The `Item` carries an `Action`. For an app it is `Action::Activate` with a little JSON that names the app, never the command. A new thread calls
   `Provider::activate` of the provider that made the item.
4. `Apps::activate` in `apps/lib.rs` finds the app in its list, `Inner::open` takes the command that its desktop file gives, `start_app`
   prepares it, and `start::detached` in `apps/start.rs` starts it: two forks, so that the app belongs to the system and not to the launcher.
5. `Ok(After::Hide)` becomes `Event::Hide`, and the window closes. An error becomes an entry in the log (`Engine::failure`), and the window stays.
6. How often each app was opened is written to a small file afterwards, on a thread of its own (`Inner::remember`).

A line that is a command goes another way: `Engine::submit_with` makes an entry in the log and a thread, `run_text` in `core/engine/lines.rs` takes
the line apart (`&&`, `|`, aliases), and `run_command` finds the provider for each part. Its `Provider::run` writes the result into an `Output`. Each
change reaches the window as `Event::Entry` or `Event::Lines`. When a command writes faster than the window can show it, `Running::flush` in
`core/running.rs` holds its output back and puts it together. For that it has to know how much waits: in the channel, and in the queue of the window
(`Engine::unseen`).

After such a line the prompt is empty at once, but the page or the first words come a moment later. So that the window doesn't get small and large
again in between, `ui/steady.rs` keeps it as high as it was, for at most 80 ms.

### … a plugin runs on a timer
1. The thread `plugins` (`Background::work` in `plugins/background.rs`) sleeps until the next timer is due, a plugin's file is saved, or another
   thread wakes it. Without a plugin that waits for a time it sleeps without an end.
2. `Background::timers` looks up when each timer ran last and queues those that are due. That time is in memory (`Jobs::last`), because a full disk
   can't keep it, and in the database, which a launcher in a second session of the same user shares. The newer one counts. `run_jobs` gives each job a
   thread, four at the same time at most (`places.rs`). That thread runs `Background::run`, which leads to `Run::new`. (`Background::plans` does the
   same for a single run that a plugin has planned itself, with `schedule.at`.)
3. `Run::new` in `run.rs` asks the thread `plugin-starter` for a worker. `Worker::start` in `process.rs` makes the new process, already without
   network and with an empty view of the system of its own (Linux calls that namespaces).
4. In the new process, `run` in `worker/lib.rs` closes the rest (`sandbox::enter`): no files, no new programs, only a handful of system calls. It says
   `READY`, and only then it gets the plugin's code (`START`).
5. `Run::event` sends `EVENT` with the name of the timer. When the plugin wants something, for example a web page, the worker sends `CALL`.
   `api::answer` in `plugins/api.rs` checks the permission and does it, and `Run::send` sends the answer as `REPLY`. The plugin can only ask, the
   launcher does. A plugin's own small database works the same way: SQLite runs in the worker, but its pages lie with the launcher (`PAGES`,
   `plugins/base.rs`).
6. `DONE` is the answer to `START`, and once more to `EVENT`. The second one ends the run. What the plugin wrote is an entry in the log, with the
   plugin's name and the reason (`Source::Plugin`). The worker is killed when `Worker` is dropped, also after an error.

Both sides count time and memory. The worker does it for a clear message, the launcher for the case that the worker lies. What the launcher itself has
to do for a plugin counts too: one that asks for too much waits a little for its answers (`plugins/pace.rs`).

**A line that stays.** A plugin can also leave one line, such as "3 parcels on the way". It goes to `Engine::status`. When a part of the launcher
itself has failed, it calls `Engine::trouble`. Both reach the window as `Event::Status`: `ui/trouble.rs` shows a trouble right below the prompt, and
`ui/status.rs` the lines of plugins where the settings want them. Without a setting they are only on the page `status` (`core/commands/status.rs`),
which hears of new lines only while it is open, and draws them five times a second at most.

### … a wallpaper is chosen
1. `wallpaper` and Enter: `Shaders::run` in `shader/provider.rs` calls `open_page` in `shader/provider/events.rs`. It builds a `Page` out of cards
   (`shader/page.rs`) and sends it with `Engine::page`. The window shows it like a plugin's page (`Panel::page_changed` in `ui/page.rs`). It knows
   nothing about wallpapers.
   - A page takes the keyboard only as the answer to your last Enter or click (`Engine::takes`). If you have typed on since, it waits below the
     prompt.
   - Keys press only what is in sight, and a held key presses once (`ui/page/sight.rs`, `press.rs`).
   - Whether what a plugin sends is the next page or news for this one is found out in `ui/page/same.rs`.
2. The moving preview is a card with the name of a shader (a plugin's page can hand over the text of one). `ui/page/shader.rs` starts
   `launcher-wallpaper preview` for it (`shader/preview.rs`) and gets finished pictures.
3. Enter or "Use" comes back as `PageEvent`. `Shared::page_event` in `shader/provider/events.rs` calls `wish` and `put`: only the newest wish for a
   monitor counts, since a slider sends many.
4. On the thread `wallpaper-page`, `Shared::show` (this `Shared` is the one in `shader/provider.rs`) starts the wallpaper process if there is none
   (`ensure`) and sends `Wallpaper::Set` over its socket. The thread `wallpaper-end` waits for the end of that process. After a crash it starts it
   again, but only once (`start_again`). After the second one `Engine::trouble` says that the wallpaper is off.
5. In that process `App::answer` in `wallpaper/app.rs` gets it. If the shader is compiled already, as with each step of a slider, it is on at once.
   Otherwise `App::compile` first counts that it will be tried (`Trying::count` in `shader/saved.rs`, see below) and gives it to the thread
   `compiler`. There `ready` in `shader/complete.rs` writes the text for the driver: it translates an `.agsl` file (`agsl::translate`), adds what the
   file leaves out, and puts a limit on every loop (`guard.rs`). A shader that isn't ours is then tried in a separate process with limits
   (`check.rs`). Only then the wallpaper process itself compiles it.
6. When it is ready, `App::compiled` saves the choice in `wallpaper.json` and shows it. From then on `wallpaper/view.rs` and `pace.rs` decide when
   each monitor gets its next picture, and `governor.rs` slows down what is too heavy.

**When a shader crashes.** A bad one can take the wallpaper down, or the whole graphics card. At every login it would do so again. So `Trying` counts:
- Each start adds one for a shader before it is compiled, and takes that back after two good seconds. After a crash nobody takes it back.
- A shader with two bad ends in a row stays off at the next start. Logging out is no bad end.
- When the graphics card was reset, `Trying::reset` finds out who is to blame: first the shader that is being compiled, then what is on the monitors.
  The process starts itself again (`wallpaper/again.rs`) and hands over what it has counted. If there was no shader at all, it ends.

## The other folders
| Folder | What is in it |
|---|---|
| `plugins/` | The five plugins that come with the launcher, three in Lua and two in JavaScript |
| `nix/` | The package, the NixOS and Home Manager module, and their tests |
| `tools/` | Scripts: `build`, `nested` (a compositor for tests), `e2e` (one run through everything), `drop` (a version to try), `catalogue` (makes the list for `plugin get`), `scan-private` |
| `site/` | The website. No part of the program, and made with other tools: its own `README.md` says how |
| `docs/` | This text, the plan, the decisions, how to write plugins, and the first drawing of the window (`mockup/`) |

## Who does what at the same time
Rust checks at compile time that two threads don't change the same thing at once. So each thing here either has **one owner** that others send
messages to (a **channel**), or lies in an `Arc<Mutex<…>>` that threads take turns with. A single number or a yes or no can also be an **atomic**
(`AtomicU64`, `AtomicBool`), which needs no lock.

**In `launcher-ui`:**

| Thread | Sleeps until | Started in |
|---|---|---|
| the window's thread | GPUI has an event | `main` in `ui/main.rs` |
| `keys` | the compositor sends a key, or an order comes | `Keys::start` in `ui/keys.rs` |
| `on_time` (without a name) | the engine sends an event | `ui/main.rs` |
| `fonts`, once | the list is read of which font has which characters | `ui/letters.rs`, with the first text that needs it |
| `icons`, three of them | there are icons to load | `ui/icons.rs`, with the first icon |
| `search-0` … one for each provider | there is a new query | `Engine::new` in `core/engine.rs` |
| `patience` | a search has begun | the same |
| `log` | something is to be saved or read | `Database::with` in `core/database.rs` |
| `socket`, and `client` for each caller | somebody connects | `Claim::serve` in `core/server.rs` |
| `settings` | a settings file changes | `watch::folders` in `core/watch.rs` |
| `timers` | the next timer rings | `Timers::start` in `tools/timers.rs` |
| `compositor` | a window opens, closes or gets the focus | `Compositor::follow` in `desktop/compositor.rs` |
| `clipboard`, if the setting is on | something is copied | `desktop/clipboard.rs` |
| `backup`, `agenda`, `notify-end` | the time comes that they have set: a backup is due, a calendar is to be read again, a notification is too old to be answered | `Alarm` in `core/alarm.rs`. Without such a time there is no thread |
| `plugins`, `plugin-starter` | see above | `plugins/background.rs`, `plugins/process.rs` |
| `wallpaper` | there is something to tell the wallpaper process | `Shaders::start` in `shader/provider.rs` |
| `wallpaper-end` | the wallpaper process ends | `ensure` in the same file |
| `preview`, `preview-scenes`, `preview-end`, while a page has a moving picture | there is a picture, or something to say to the process that draws it | `shader/preview.rs` |
| `colours`, only until they are found | the wallpaper program has the colours of a wallpaper | `colours` in `shader/provider/theme.rs` |
| `wallpaper-file`, if the theme has the colours of the wallpaper | the file of the shader that is on changes | `watch_file` in the same file |
| `appearance`, if the theme follows the desktop | the desktop wants light or dark programs | `Appearance::configure` in `desktop/appearance.rs` |
| short ones, some with a name | their work is done | for each command, each Enter, events on a page, each opening of the window. `files` reads names, `calendar` reads events, `look` asks a disk that may not answer (`system/look.rs`), `output` gathers what a quick command writes, `question` waits for a yes before "log out" |

GPUI, the graphics driver and the D-Bus library have some more of their own.

**In `launcher-wallpaper run`:** the main loop (`work`, called by `main_loop` in `wallpaper/app.rs`) owns everything and sleeps in `poll`. Beside it
are `compiler`, `battery` and the threads of the socket. They only send messages and ring (`wake.rs`). **In `launcher-worker`** there is exactly one
thread, and the sandbox refuses to start with more.

**Who owns which state:**

| What | Owner | How others get to it |
|---|---|---|
| Text in the prompt, highlighted row, scroll positions | `Panel`, only on the window's thread | not at all |
| Results of the newest search | `Shared::results` in the engine, behind a `Mutex` | `Event::Results`, a copy |
| Entries that are running | `Running` (`core/running.rs`), one for each | `Output` writes, `Event::Entry` and `Event::Lines` tell the window |
| The log and the history on disk | the thread `log` | messages (`Op`) with a channel for the answer |
| Settings | `Shared::config`, an `Arc<Config>` that is exchanged as a whole | `Engine::config`, `Provider::configure`, `Event::Config` |
| Lines of plugins, and what has failed | the field `status` of `Engine`, behind a `Mutex` | `Engine::status` and `Engine::trouble` change it, `Event::Status` tells the window |
| Whether the window shall be there | `Wanted` in `ui/wanted.rs`, a number behind a `Mutex`: odd means yes | `on_time` and the window ask it |
| Keys and passwords | the keyring of the desktop, never a file of ours | `Secrets` in `core/secrets.rs`, only when somebody needs one |
| The list of apps | `Inner` in `apps/lib.rs`, an `Arc<Vec<…>>` that is exchanged as a whole | a search takes a copy of the `Arc` and needs no lock while it reads |
| Permissions and data of plugins | `plugins/db.rs`, a SQLite file | `Host` in `plugins/host.rs` |
| Which wallpaper is on | the wallpaper process, saved in `wallpaper.json` | Changes: messages (`Wallpaper` in `core/ipc.rs`). For its page the launcher reads the file itself (`Shared::saved` in `shader/provider.rs`). Before it starts the first wallpaper, it puts a damaged file aside (`open_saved`) |

Two habits that you will meet everywhere:
- **Exchange instead of change.** A list that searches read is never changed. A new one is built beside it, and then the `Arc` is replaced in one
  step.
- **Ring instead of ask again.** Threads don't look every second whether something has happened. They sleep in `recv`, `wait` or `poll` until somebody
  wakes them. That is why the hidden launcher costs next to nothing: 4 ms of processor time in 20 seconds (package of `drop-11`). Two threads do look
  at the clock: `plugins` once a minute if a plugin waits for a time, and `battery` in the wallpaper process every 10 seconds. Others look once a
  second, but only while there is a reason: `keys` asks the window that is shown whether it still answers, and ends the program if it hangs, or nobody
  could type anywhere. And the run of a plugin looks whether it still may (`Run::may`), because a launcher in another session can't ring here.

When a provider panics, `guard` in `core/engine.rs` catches it: that call fails, and the launcher goes on. If it held a lock in that
moment, Rust calls the lock poisoned, and `lock().unwrap()` fails from then on. Where the value behind it can't be half changed, `launcher_core::lock`
goes on with it. A crash in the window's thread ends the program, and the next press of the key starts a new one.

## Since version 7
The code has more than doubled, from 55,000 to 120,000 lines with all tests, but the plan is the same: there are still four programs, and the six new
crates hang below `assembly` like the others. They are calendars, backup, the keyring, what the computer says about itself, one way into the web for
all parts, and a stub. The window shows less by itself: what stands below an empty prompt is a matter of the settings, and the lines of plugins have a
page of their own, `status`.
