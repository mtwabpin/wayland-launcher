# Wayland launcher: plan

Working title. Status on 2026-12-24: milestone 0 is over, and the owner wants the real launcher as fast as possible. Work goes through the
milestones without waiting for approval between them.

**Interactive mockup:** `docs/mockup/index.html`, open it in a browser. It shows the prompt, log, pages and shaders with sample data.
It is there to choose the look and window style, not code to build on.

## 1. What we are building
A keyboard-first launcher for Wayland, written in Rust. You press a key, type in one prompt, and it opens
apps, runs commands and shows results in a log you can scroll back through. Lua and JavaScript plugins add
commands, search results, timers and full pages. GLSL shaders draw wallpapers and make images.

It is inspired by Kolahal but independent: its own API, formats and look. What Kolahal can do and makes sense on a computer, it shall be able to do
too, in its own way: [PARITY.md](PARITY.md) lists all of it.

**It is a launcher, not a desktop shell.** No bar, dock, notification server or lock screen. It runs beside a
shell such as Noctalia and takes over the launcher key.

### Why it is worth building
| Existing tool | What it already does | What its docs don't show |
|---|---|---|
| Noctalia (in use on this machine) | Launcher, clipboard, image wallpapers, Luau plugins | Plugin permissions ("Plugins are trusted code"), shader wallpapers |
| Vicinae | Command palette, React/TypeScript extensions | Wallpapers, plugin permissions |
| Walker, Anyrun | Fast launchers in Rust with GTK4 | Wallpapers, plugin permissions |

Our difference: a lasting log, sandboxed plugins with visible permissions, plugin pages, and shader wallpapers.

Alternative considered: a Noctalia plugin. Much less work, but Luau only, no permission model, and tied to Noctalia.

## 2. What we take from Kolahal
| Area | Decision |
|---|---|
| One prompt, log, suggestions, aliases, pipes, `&&`, history | Keep. This is the heart of it |
| Lua 5.4 and QuickJS with one shared API | Keep |
| Plugins as commands, on timers, on events | Keep |
| Plugin pages | Keep and extend (section 5) |
| Full-screen character screens (`matrix`, `clock`, games) | Fold into pages as a `grid` card |
| Shader wallpapers, parameters, photos, images from shaders | Keep, in GLSL (section 6) |
| Calculator, units, dates, time zones, reminders | Keep, built in |
| Todos, notes, feeds, weather | Official plugins, installed on request |
| Termux | Replaced by running real shell commands |
| Widgets | Dropped. Their content fits pages or the log |
| Calls, SMS, contacts, unlock counts, work profile, torch, tilt, key bar, gestures | Dropped: phone features |
| Screen time, 2FA codes | Not in version 1 |
| AI assistant, text to speech | Dropped. The assistant's page was for the phone |
| Two home styles | Dropped. One style; two meant testing every screen twice |

What the 115 shared Kolahal plugins use tells us what to build first: 64 have pages, 51 use the internet and
43 run on timers, but only 9 draw character screens and 8 react to events.

## 3. Commands
**Built in**
| Group | Commands | Linux mechanism |
|---|---|---|
| Apps | open, list, pin, hide, rename, app actions | Desktop entries, XDG activation |
| Shell | `$ <command>`, output in the log, open in a terminal | Child process, streamed |
| Windows | list, focus, close, workspaces | `wlr-foreign-toplevel-management`, `ext-workspace` |
| Files | find, open, reveal | Index of chosen folders, XDG portals |
| Web | search, open links | Default browser |
| Tools | calculator, units, dates, time zones, timers, reminders | Built in |
| Media and sound | play, pause, next, volume | MPRIS, PipeWire |
| System | brightness, Wi-Fi, Bluetooth, battery, power profile | logind, NetworkManager, BlueZ, UPower |
| Session | lock, log out, suspend, restart, with confirmation | logind |
| Clipboard | history and search, off by default | `ext-data-control` |
| Look | theme, font, shader, wallpaper | Built in |
| Itself | help, config, alias, history, plugin, backup | Built in |

**Custom commands, simplest first**
1. Alias: `alias gs = $ git status`
2. Script: any executable file in `~/.config/<name>/commands/`
3. Plugin: Lua or JavaScript, with suggestions, pages, timers and permissions

## 4. Plugins
A plugin is a folder. Its ID never changes, even if its name does, and it is installed, updated and backed up as a whole.

```toml
# plugin.toml
id = "weather"
name = "Weather"
version = "1.0.0"
api = 1
main = "main.lua"            # or main.js

[[command]]
name = "weather"
usage = "[<city>]"

[run]
every = "30m"

[permissions]
internet = ["api.open-meteo.com"]
notify = true
```

A plugin can add **commands**, **search results as you type** (with a time limit), **pages**, **timers**, **event
handlers** and **live values** that shaders and themes can follow.

### API version 1, the same in both languages
- Output: log lines, lists, tables, progress, styled text, a line that updates in place
- Data: key-value store, one SQLite database per plugin, options, secrets (Secret Service)
- Network: HTTP with caching from the start, RSS
- Time: timers, daily times, one-off schedules
- Desktop: apps, windows, clipboard, notifications, media, battery, network, wallpaper
- **New on Linux:** `exec` (named programs), `files` (chosen folders), `dbus` (named services)

### Safety
- Each run is a separate worker process with no direct access to files or network. It asks the main process, which checks permissions.
- Permissions come only from the manifest and the user's switches, never from guessing at the code.
- Limits on time, memory, output, and plugins that trigger each other.
- `exec` runs one named program with a list of arguments, never a shell string. Allowing a shell or an interpreter
  gives a plugin everything the user can do, and the install screen must say so.

## 5. Plugin pages
A page fills the launcher window: title, optional tabs, cards, and a row of buttons.

| Card | Use |
|---|---|
| text, stat, progress, image, code | Simple content |
| list, table | Rows with search, sorting and actions |
| chart | Lines, bars, dots |
| form | Text, choice, switch, date, file |
| grid | Character screen with frames and keys: clocks, games, monitors |
| shader | A live shader fed with the plugin's data |
| web | Later, if plugins need it |

Desktop changes from Kolahal: one or two columns, full keyboard control, and a plugin that **stays running while its page
is open**, so it can update one card instead of redrawing everything. Text is shown exactly as the plugin wrote it.

## 6. Shaders: wallpapers and images
- **Language:** GLSL ES 3.00 on OpenGL ES. The graphics driver compiles it directly.
- **Entry point:** `void mainImage(out vec4 color, in vec2 p)`, the convention Shadertoy uses, so many examples need little change.
- **Header comments** set name, author, licence, frame rate and parameters. Parameters get sliders and choices.
- **Inputs:** time, date, size, scale, pointer, theme colors, battery, one photo, and values from plugins (rain today, open todos).
  A setting can follow one of these values, in the file (`@follow battery / 20`) or chosen by the user. `@once 6` plays for six seconds and then
  stands still. As a wallpaper it plays again when a monitor comes back and when the wallpaper program starts, such as at the login.
- **Wallpaper:** its own process, one background surface per monitor, a different shader per monitor if wanted.
- **Images:** `shader export aurora --size 3840x2160 --at 12s -o aurora.png` renders any shader, or a shader applied to a photo, to a file.
  The image can be the wallpaper too, on any desktop.
- **Saving power:** frame-rate cap per shader and overall, a still-picture mode, lower resolution when slow. Animation pauses on
  battery saver, when idle, and when a window is full screen.

**Starter gallery:** a short script converted Kolahal's 125 shared shaders (MIT licence) to GLSL, and 123 compiled. The other two
use a reserved word as a name. Chrome accepts one of those two, and drew all
124 once: the scenes look right in landscape, while effects that need touch or text on screen stay blank. It is a bonus, not a requirement.

**With Noctalia:** both draw a wallpaper, so only one can own the background. Either turn Noctalia's off, or export an image and give it to Noctalia.

## 7. How it is built
```
 key press / CLI ──socket──▶ main process ──────────▶ plugin worker (one per run, sandboxed)
                             prompt, log, pages        Lua 5.4 or QuickJS
                             commands, timers
                             permissions, SQLite ────▶ wallpaper process
                                                       GLSL on every monitor
```
A crash in a plugin or shader can't take down the launcher.

| Part | Choice | Why |
|---|---|---|
| Window and UI | GPUI Kit 1.1 (Apache-2.0) on GPUI 0.3 | Ready-made lists, tables, charts, forms and a code editor. Its own API is stable for all of 1.x. Drawn on the GPU, all Rust. Layer shell, Wayland input methods, fractional scaling and accessibility are in its Linux code |
| Shaders | `glow` and EGL in our own renderer; cards and previews are copied into a GPUI texture | GPUI 0.3 can't run a custom shader on Linux, but GPUI Kit's optional GPUI Fast backend has textures that update in place on Linux |
| Lua | `mlua`, Lua 5.4 | Memory limit and instruction hooks |
| JavaScript | `rquickjs` | Memory limit and interrupt handler. The limit is ignored with its `rust-alloc` feature, so keep that off |
| Sandbox | Landlock, seccomp, empty network namespace | Proven or replaced in milestone 0 |
| Data | SQLite (`rusqlite`), TOML config | |
| Desktop services | `zbus` | |
| Fuzzy search | `nucleo-matcher` | |

**Toolkits compared** (published source, December 2026)
| Toolkit | For | Against |
|---|---|---|
| **GPUI Kit** | See above. Powers a shipped desktop app, Longbridge Pro. A GPUI Wayland shell with a launcher also exists | 1.0 came out on 2026-12-14. GPUI underneath is still 0.x, so code that uses it directly can break in a Kit minor release. GPUI's docs ask apps to patch two dependencies |
| Iced | Custom GPU drawing inside the UI | Layer shell comes from a separate project; no accessibility code found |
| Slint | Stable 1.x, accepts OpenGL textures | No layer shell found |
| Freya, Dioxus Native | New and pleasant to write | No layer shell found |
| GTK4 | Most mature, runs our GLSL directly | A C library underneath, and harder to give its own look |

GTK4 is the fallback if GPUI fails milestone 0. Only `crates/ui` may depend on the toolkit, so a change stays in one place.
The Kit version is pinned and updated on purpose, not automatically.

**Not used: GPUI Kit's own plugin runtime, `gpui-shell`.** It has QuickJS and a permission model, but no Lua, and scripts run inside the
app's process. We want both languages in separate workers. Its permission and page design are worth studying before milestone 2.

```
crates/core        shared types, engine, prompt parser, log, themes, config, socket messages. No GPUI, no Wayland
crates/apps        desktop entries, icons, search, starting programs
crates/tools       calculator, units, dates, timers, "$" commands
crates/files       `find`: files and folders by their name
crates/plugins     the launcher's side of plugins: manifest, permissions, starting workers and answering them
crates/worker      the other side, a process of its own: closes the sandbox, runs Lua or JavaScript
crates/wire        the messages between these two
crates/desktop     windows, media, sound, network, session, clipboard
crates/shader      header parser, GLSL renderer, image export
crates/wallpaper   background process
crates/assembly    puts the providers together, without a window
crates/ui          GPUI window and pages. The only crate that touches GPUI
crates/cli         the `launcher` command
```
Apps, tools, desktop control and the plugin host are all a `Provider` (`crates/core/src/provider.rs`): search results, commands, output to the log.

**Compositors:** Umbriel first, then niri, Hyprland, Sway, KDE and COSMIC, which list layer-shell support. GNOME doesn't, so there it
opens as a normal window and wallpapers are exported images.

## 8. Milestones
| # | Result | Done when |
|---|---|---|
| 0 | **Prove the risky parts** (done, see [MILESTONE-0.md](MILESTONE-0.md)) | On Umbriel: a GPUI Kit layer window opens over other apps, takes typing and an input method, and gets blur. It scrolls a 10,000-line log smoothly and shows a live GLSL card, with standard GPUI and GPUI Fast compared. Start-up time and memory are measured. A GLSL wallpaper runs on every monitor and pauses. A Lua and a JS worker cannot read the home folder or open a socket. All of it builds with `nix build` |
| 1 | **A launcher you can use daily** | Apps, `$` commands, calculator, dates, log, aliases, themes, config, CLI, and a NixOS module (`programs.<name>.enable`). Opens within 100 ms of the key press and uses no CPU when idle |
| 2 | **Plugins** | Commands, live search results, timers, events, storage, HTTP, permission screen, `plugin new`, reload on save. The same test set passes in Lua and JavaScript |
| 3 | **Pages** | All cards except web. Official todo, notes, weather and feeds plugins use only the public API |
| 4 | **Shaders** | Gallery, parameters, photos, plugin values, image export, power saving |
| 5 | **Desktop control** | Windows, media, sound, network, session, clipboard |
| 6 | **Sharing and release** | Plugin and shader catalogue with checksums, updates, Home Manager module, docs |

Milestone 1 replaces Noctalia's launcher. Milestone 4 needs only milestone 0, so it can run beside 1 and 2.

**Tracks:** one lead agent and one subagent per track, each in its own git worktree: UI, apps, core, tools, plugins, shaders and wallpaper, desktop
control, Nix. All start at once, whatever milestone they belong to. The interfaces in `crates/core` are agreed first and changed only by the lead.

**Drops for the owner to try**, each with a git tag. One that is ready earlier ships earlier.
| Tag | What it adds |
|---|---|
| `drop-1` | Opens apps: search with icons, most used first, `$` commands, calculator, the look of the mockup |
| `drop-2` | Milestone 1 complete, with the NixOS module |
| `drop-3` | Pages, desktop control and the wallpaper page. Plugins are off |
| `drop-4` | Plugins on, the wallpaper gallery with ready-made pictures. `drop-4.1`: what is typed by mistake isn't saved |
| `drop-5` | Finding files. Desktop control came earlier, with `drop-3` |
| `drop-6` | Android's `.agsl` shaders, such as Kolahal's, open directly |
| `drop-7` | What the [review of the architecture](ARCHITECTURE-REVIEW.md) found: faults first, then easier reading. `drop-7.1`: what is typed right after the launcher opens no longer lands in the program below |
| `drop-8` | Daily use: searching the log, backup, agenda, repeating reminders, a settings page, fonts, more web searches |
| `drop-9` | Kolahal's plugins run here, and a catalogue to get them from |
| `drop-10` | Depth: nine themes and the wallpaper's colors, shaders that follow a value, app details, disk space, data use, checklists, pages that open at their beginning |
| `drop-11` | Settings for what the window shows: the row of apps, the lines of plugins, the log, hints, which results and in which order, width and place. With the defaults an empty launcher is the prompt, the log and one line with keys |
| later | Sensitive things, each off until the user switches it on: notifications, screen time, 2FA codes |

**Update to `drop-8` if others have an account on your computer:** up to `drop-7.1` they could read what your plugins had stored (`plugins.sqlite`), unless
your home folder was closed to them. Since `drop-8` only you can, and it closes a file that is there already.

## 9. Testing
- Core parsers: unit tests, plus random input for the prompt, pipes and manifests.
- Plugin API: one set of cases run in both languages.
- Sandbox: hostile plugins that try to read files, open sockets, run forever, use all memory or start each other.
- Shaders: small reference images. Time them on AMD with `AMD_DEBUG=nooptvariant`, or results mislead.
- UI: a headless compositor with screenshots, and a daily-use check by the owner at each milestone.

## 10. Risks
| Risk | Answer |
|---|---|
| Scope: this is a large project | Each drop is useful alone. The tracks share only the interfaces in `crates/core` |
| GPUI changes often, or a Linux feature is incomplete | Pinned version, one crate that touches it, tested in milestone 0 with GTK4 as fallback |
| Animated wallpapers drain the battery | Still picture by default on battery |
| `exec` weakens the sandbox | Named programs only, clear warning, off by default |
| Text is hard to read over a picture | The panel gets its own contrast treatment, not just a theme color |
| A theme that nobody can read | Each color of a theme file or a wallpaper is measured where it is loaded, and made lighter or darker if it has to be, just as far as needed |

## 11. Decisions for the owner
Decided on 2026-12-24: our code is GPL-3.0-or-later. That also allows porting code or tests from Kolahal's app, which is GPL-3.0.

1. **Name.** Also used for the command, config folder and window rules.
2. **Window.** A centered panel that fits its content, as in the mockup the owner approved on 2026-12-24. Side and full screen stay possible later.

## 12. What is still open
As of 2026-12-27. Nothing here stops daily use.

**Missing from this plan**
- Scripts: an executable file in `~/.config/launcher/commands/` as a command.
- Plugins: the permission `dbus`, the card `web`.
- Milestone 6: the final name.

**Speed and memory**
- The package opens in 62 ms until the first picture (`drop-11`, median of 156, nested compositor), and the goal was 100. About 56 of them pass
  inside GPUI until the window is there. `drop-10` needs 63 ms, measured by turns.
- What this plan said about opening, memory and processor time of the drops before 2026-12-27 came from development builds, which compile our own
  code with less optimisation. That shows how one drop compares with the next, not what the package does: the development build of `drop-10` needs
  119 ms to open.
- One limit for the memory of all plugins together. 14 workers with 192 MB each could take 2.7 GB. That is calculated, not measured. There is none for
  the disk either: 50 plugins with a full database each would take 800 MB.
- With a plugin in another session that stores without a pause, storing can fail after 2 seconds, with a sentence that says so.
- Searching the log for a word that isn't in it takes 0.7 s of processor time when the log is at its limit of 100 MB.
- A slow search of one plugin holds up the results of all others, for 1.5 seconds at most.
- If another program keeps the plugins' database locked, the first results of a search can come up to 4 seconds late.
- A plugin's page that computes on while the window is hidden should be noticed. The last limit is an hour of processor time.
- After a login with a very large shader the background stays empty until it is compiled, 3 to 4 seconds. One of ours should stand in after one
  second, but it has to wait for the same driver.
- The window takes 10 to 20 MB more in the tests with pictures and large pages than in `drop-4`. The cause is unknown.

**Safety**
- The size of a shader is estimated too low for some functions (`smoothstep`, `normalize`, `mod`, `atan`, division of whole numbers). Only the
  trial, with its 1 GB and 20 seconds, stops those.
- A shader that is light at first and heavy later is stopped only after four slow pictures. One that takes more than a second should be enough.
- A hard crash can write memory with typed text to the disk, if the system keeps such dumps. The fix is written, but never built or run.
- A reset of the graphics card while nothing is drawn, for example with a photo or without a monitor, is blamed on the next wallpaper that is chosen.
- If a harmful wallpaper runs on one monitor while a harmless one is being compiled for the other, the harmless one is blamed first.
- On a graphics card that can't even draw `contour`, which stands in for the others, the chosen wallpaper gets the blame first.
- No test simulates a reset of the graphics card, only the rule behind it is tested. A real reset was never tried.
- `plugin` should say why it paused a plugin, also after a restart.
- `find` also reads a folder of the same disk that is mounted below a chosen one. And a few kinds of programs (`.msix`, `.class`, `.pyc`) still open
  with their usual app.

**Small things**
- `clipboard` and Enter copies again what is copied already. The second row would be the better choice.
- A setting of a shader that follows a number of a plugin, such as `todo.open`, only has it once the plugin has run. After a start of the launcher the
  last number counts for 10 seconds, then the value of the setting itself. Better: ask the plugin, but only when a shader follows its number.
- Two sessions of the same user share the file with the reminders, and each writes its whole list. So a reminder from one is lost when the other
  one sets or ends a reminder after it. One can also ring in both.
- The buttons of a reminder's notification do nothing any more after a day, or when more than 20 of them are open.
- `undo` in a second launcher reaches over a backup that was restored in the first.
- A plugin in a folder of your own that was gone for a moment, for example while it was moved, comes back only with `plugin reload`.
- `backup undo` knows only the last restore. Several ways back would be better. Restoring needs up to 1 GB of disk for a moment. What a plugin had
  planned comes late when the backup is old.
- The window of the package takes 1.3 MB less memory than in `drop-10`, measured by turns (78.8 MB instead of 80.1), and 1.0 MB more with the row of
  apps, the lines of plugins and the hints switched on. Only numbers of the same hour can be compared: the same package of `drop-10` had 94.1 MB
  half a day earlier, and why isn't known.
- Hidden, the package takes 0.02 % of a core (4 ms in 20 seconds), as in `drop-10`, also with a theme that follows the wallpaper. Most of that is a
  thread of a library, `blocking-1`, which wakes every second. Who asks for that is still to be found.
- The agenda leaves out tasks in calendar files, changes to "this and all later" events, a second rule for one event, and calendar servers at home or
  with a port of their own. Events that somebody declined are shown like all others. When a file describes a time zone under a name that the system
  knows, the system's rules count.
- The agenda learns of the todos in a restored backup at their next change, or at 9:00.
- An alias with a name like `/x` counts more than the search of the log for x.
- A plugin can't see whether a connection costs by the amount: `metered` in `device.network()` is always empty. Only NetworkManager knows it, over
  D-Bus, and `crates/system` has no D-Bus. It would need a library, a connection with one time limit around all of it, and a bus for the tests, for
  three of Kolahal's plugins that ask for the network at all.
- `find` shows folders with the icon of a file, and a single letter takes 0.15 s with 200,000 names.
- A thread that waits for a folder in the network that never answers can't be ended, not even with the launcher. If the launcher is killed meanwhile, the
  next one starts only when that folder answers or is unmounted.
- `storage` counts files that share their data on the disk (reflinks) each in full, and doesn't look into file systems that are mounted below a folder.
- `installs` knows only the versions of a system or profile that are still there, and neither Flatpak nor other distributions. If `vnstat`, `nix` or
  `zfs` starts a program in a session of its own and then doesn't answer, that program stays behind when the launcher gives up. `data` can't say
  what one app had: that needs root. A network card that isn't here any more counts only if the kernel or udev gave it its name, and a line says
  what is left out.
- `info` finds folders of an app by their name, so one with another name is missing. For a page that a browser shows as an app it often can't tell
  whether it runs.
- A plugin's timer still runs twice when the same user has a launcher in two sessions and both wake in the same second. A run is only noted at its
  end: noted at its start, one that is cut off by switching the computer off would be skipped.
- In an open window that is busy, what is typed right after `launcher show <text>` can be handled before the text: then the text takes its place, or it
  runs as a line of its own if it ends with Enter. An Enter never runs the text before somebody can have read it.
- What is typed before the launcher has the keyboard goes to the program below. In a test that types while the command is still running, on a very
  busy computer, that was 1 to 4 of 40 lines. What was typed after the command had returned was whole in all 120.
- The test `what_the_log_says_about_the_question` fails about once in a hundred runs on a busy computer: it can take the page of the weather for the
  question. The launcher itself does nothing wrong there.
- The open window keeps its size when the resolution or the scale of the monitor changes, until it is opened again.
- With two KeePassXC databases, one of them locked, a list of what is in the keyring doesn't say that more may be in the locked one. Asking for one
  name does. It would take a function of its own, such as `Secrets::partly`.
- A line from the history that is longer than the prompt shows its beginning. Its end, where the caret is, should be in sight.

**Never tried**
- Several monitors with the window, a touch screen, a screen reader, input methods, compositors other than Umbriel.
- The five plugins with their real websites for a longer time, a full disk, a real program for file dialogs.
- `info` with an app from a real shop of Flatpak (only with a small one of our own, installed by Flatpak 1.18), `data` with real counts of `vnstat`, and
  `storage` with btrfs or a real folder on another computer. A folder that never answers was only tried with a stand-in.
