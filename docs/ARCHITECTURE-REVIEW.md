# Review of the architecture
On 25 December 2026, after drop 5 (`905be79`). How the launcher is built is in [ARCHITECTURE.md](ARCHITECTURE.md).

Three reviewers read the code without knowing of each other: one looked at the **borders** between the crates, one read as somebody who wants to
**learn** from it, one followed **state, threads and time**. They made 31 proposals. A fourth then tried to refute each one: is it true, is it really simpler
afterwards, what can break, would the owner notice? Four of the 31 were refused, and many of the others came out smaller. The faults below were found by
reading. None has been provoked yet: that is the first step of each repair.

## The short answer
- **The borders are right.** No crate should be joined with another or split. Each of the 13 keeps something out of a place where it doesn't belong.
- **`spikes/` should leave the main branch.** It is a third of all `.toml` files, and nothing uses it.
- **The faults are at the edges:** what happens when an entry can't be read, the disk is full, a thread can't start or the graphics card resets.
  As far as we know, nobody has met one of them in use.
- **For reading,** the largest files are the problem, not the structure: in two of them more than 40 % are tests.
- **The hidden launcher does nothing.** In 100 seconds it used 0 ms of processor time. The 0.6 % from an earlier look is most likely the average
  since the start, which is what `ps` prints: the work of the start and of the time when the window was open.

## Accepted, the most valuable first
Size is in changed lines, without tests. "Move" means that lines only change their place.

| | What | Why | Size | Risk |
|---|---|---|---|---|
| 1 | **The protection against crashing wallpapers counts right.** It counts a shader once per start, not once per compile, and forgets a single bad end after a good start. Two bad ends in a row still switch it off | Today a wallpaper that works can be switched off at the next login, with the wrong message that it crashed twice. It is enough to show one shader with two photos on two monitors, or to save an own shader twice within two seconds | 50 | medium: it is there to stop endless crashes, so the rule gets tests of its own |
| 2 | **No entry of the log is overwritten.** New entries get numbers that are always higher than the old ones, and one unreadable entry doesn't hide those before it | If the newest entry can't be read, numbers start at 1 again and old entries are replaced. That needs a step back to an older version, so it is rare, but what is lost is lost | 5 | low |
| 3 | **`spikes/` leaves the main branch.** The tag `drop-5` keeps it, and the texts point there | 85 files and 25,000 lines less, 22 `.toml` files instead of 31 | 85 files | low |
| 4 | **Wrong comments are corrected, missing ones added.** About 20 are wrong, among them the first lines of `guard.rs` and `provider.rs`. The `unsafe` places in `plugins` and `worker` get the reason why they are right (except `io.rs`, see the end). The list of modules in `shader` says which process each one runs in | Whoever learns from the code believes the comments | comments | none |
| 5 | **Tests of more than 300 lines get their own file:** `apps/lib`, `core/engine`, `desktop/session`, `tools/timers`, `tools/shell` | `apps/lib.rs` turns from 1,125 lines into 417, `engine.rs` from 1,382 into 769 | move | low |
| 6 | **Plugin timers survive a full disk and a missing thread.** The last run is also kept in memory. Four places that start a thread handle it when there is none | With a full disk, a timer for "every 30 minutes" would run again and again without a pause. If a thread can't start, all plugin timers would stop until the next start | 40 | medium: a job that didn't start has to go back into the queue |
| 7 | **The wallpaper sleeps when nothing is shown.** | With no monitor and a shader on trial it would use a whole core | 3 | low |
| 8 | **A file with format rules (`rustfmt.toml`), and one commit that only formats** | The code follows a style (140 columns) that is written down nowhere, so an editor that formats on saving would rewrite each file | 5,000, by the tool | low, but every open branch collides with it |
| 9 | **The crate `app` gets another name,** for example `assembly` | `launcher-app` and `launcher-apps` differ by one letter, and do quite different things | 12 places | low |
| 10 | **The choice of wallpapers survives an update.** Missing colours get a default, and a file that can't be read is put aside instead of overwritten | The first version with one more colour in the theme would lose all choices | 8 | low |
| 11 | **A wallpaper process that crashes is started once more,** and the log says so | Today the background stays empty without a word | 20 | medium, needs number 1 |
| 12 | **The two largest files are divided, a little.** `ui/panel.rs`: drawing and keys get files of their own. `core/engine.rs`: how a line runs | 1,424 and 769 lines are too much to begin with | move | low |
| 13 | **`shader`: the text part of `renderer.rs` and the page part of `provider.rs` get files of their own** | The text part can then be tested without a graphics card | move | low |
| 14 | **One place for each shared name:** the ids "shaders" and "plugins", the list of colours, the function that writes to the error output, the event of a page | Two copies of the id decide which page may name shader files | 30 | low |
| 15 | **Clearer code in five places:** `switch` in `desktop/clipboard.rs`, `small` in `shader/guard.rs` (an enum instead of -1), `expand` in `preprocess.rs`, three copies in `worker/lua.rs`, bare numbers in `egl.rs` and for exit codes | Each is a bad example for a learner today | 100 | low, `guard.rs` has its tests |
| 16 | **About ten names that mislead,** such as `is_ready` for "part of the program", `ALWAYS` for a switch that starts as off, `Commands` twice in `core` | The same | 40 places | none |
| 17 | **The question "are there enough results for this key?" in `Panel::key` becomes a function** with a test | The most complicated part of the longest function | 15 | low |
| 18 | **The brake for fast output also counts what waits for the window** | With `$ yes` and a window that hangs for seconds, lines pile up in memory. The test for it looks at the wrong queue | 15 | low |
| 19 | **One `lock()` for the five places that go on after a panic,** and a panic while settings are read is caught | The same few lines five times | 15 | low |

One more comes with drop 6, because it belongs to reading foreign shader files: a panic while compiling a shader becomes an error message and no longer ends the
thread.

**In which order:** first the faults (1, 2, 6, 7, 10, 11, 18, 19), so that they are out even if the rest waits. Then the comments, `spikes/` and names (4, 3, 9,
14). Then the format in one commit, and only after it what moves (8, 5, 12, 13), or the same lines would change twice. Last 15 to 17.

## Refused
| What | Why not |
|---|---|
| Joining or splitting crates | Each border keeps something out: SQLite and TLS out of the plugin process, Wayland out of `core`, GPUI out of the tests |
| Moving the drawing code from `shader` to `wallpaper` (3,200 lines) | It looks right in the graph, but five files are used by both sides and would be torn apart. Nothing gets faster or smaller. A comment that groups the modules does the same for a reader |
| Moving the messages to the wallpaper from `core` to `shader` | All messages between processes are together in `ipc.rs` now. It would only be different |
| One rule for all locks after a panic | Going on isn't always right. Where permissions are kept, failing is the safe way. With number 6 the only known cause is gone |
| Watching the settings folders more exactly | Being woken too often costs a few small files, and only if `~/.config` doesn't exist |
| Hiding functions that only `core` uses | Noise for a reader, no gain |
| Cutting `panel.rs` into six files, `engine.rs` into five | Fragments of 100 lines are as hard to follow as one long file |
| Cutting `Panel::key` into steps | The order is what it says, and steps would hide it |
| Trying a broken shader again by itself after it was repaired | Each saving in that folder would start a trial with up to 1 GB. Choosing it again is enough. The comment that promises more gets corrected |

## Left as they are, because they are exercises
Some weak places have a purpose now: [LEARN-RUST.md](LEARN-RUST.md) asks the reader to repair them. That is `unless_gone` in `cli`, the missing comments in
`worker/io.rs`, the dense line in `files/search.rs`, and the missing tests of `wire` and `places.rs`.
