# Review of the architecture
On 25 December 2026, after drop 5 (`905be79`). This is a record of that day and stays as it
is, also where the code has changed since: there were 13 crates then. How the launcher is built now is in [ARCHITECTURE.md](ARCHITECTURE.md).

Three reviewers read the code without knowing of each other: one looked at the **borders** between the crates, one read as somebody who wants to
**learn** from it, one followed **state, threads and time**. They made 31 proposals. A fourth then tried to refute each one: is it true, is it really simpler
afterwards, what can break, would the owner notice? Four of the 31 were refused, and many of the others came out smaller. The faults below were found by
reading. Before each repair a test provoked the fault.

All 19 accepted proposals are carried out, in `drop-7`. What became of them is [at the end](#what-became-of-them). The text before that is
as it was written, before the work.

## The short answer
- **The borders are right.** No crate should be joined with another or split. Each of the 13 keeps something out of a place where it doesn't belong.
- **`spikes/` should leave the main branch.** It is a third of all `.toml` files, and nothing uses it.
- **The faults are at the edges:** what happens when an entry can't be read, the disk is full, a thread can't start or the graphics card resets.
  As far as we know, nobody has met one of them in use.
- **For reading,** the largest files are the problem, not the structure: in two of them more than 40 % are tests.
- **The hidden launcher does nothing.** In 100 seconds it used 0 ms of processor time. An earlier look that gave 0.6 % of a core
  was 41 seconds after the start. A later one, on the owner's own screen, gave 0 ms in 25 seconds.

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

## What became of them
Each line is one proposal, with its commits in the order in which they were made. What moves and what changes is never in the same commit.

| | Commits | What came out differently |
|---|---|---|
| 1 | [127a89d](https://github.com/mtwabpin/wayland-launcher/commit/127a89d), [a6071ec](https://github.com/mtwabpin/wayland-launcher/commit/a6071ec), [5b2068e](https://github.com/mtwabpin/wayland-launcher/commit/5b2068e), [d1f83df](https://github.com/mtwabpin/wayland-launcher/commit/d1f83df), [450c978](https://github.com/mtwabpin/wayland-launcher/commit/450c978), [bbe5347](https://github.com/mtwabpin/wayland-launcher/commit/bbe5347) | The first version was wrong: it took logging out for a crash. A reviewer found that, and that a shader which resets the graphics card now and then went on for ever. The rule is now tried with every order of events until nothing new comes up. The second blamed what was on the monitors for a reset, though a shader draws its first picture while it is being compiled |
| 2 | [4f8592a](https://github.com/mtwabpin/wayland-launcher/commit/4f8592a) | The next number comes from the file. The clock, our first idea, can be set back |
| 3 | [0d3bda2](https://github.com/mtwabpin/wayland-launcher/commit/0d3bda2) | |
| 4 | [39a55ea](https://github.com/mtwabpin/wayland-launcher/commit/39a55ea), [1bfaa52](https://github.com/mtwabpin/wayland-launcher/commit/1bfaa52), [1c603f5](https://github.com/mtwabpin/wayland-launcher/commit/1c603f5), [1714be1](https://github.com/mtwabpin/wayland-launcher/commit/1714be1), [156bdb8](https://github.com/mtwabpin/wayland-launcher/commit/156bdb8) | To say why an `unsafe` place is right, one has to check it. Three weren't quite: [b7229dd](https://github.com/mtwabpin/wayland-launcher/commit/b7229dd), [dec2cd9](https://github.com/mtwabpin/wayland-launcher/commit/dec2cd9), [a694c9a](https://github.com/mtwabpin/wayland-launcher/commit/a694c9a) |
| 5 | [7868658](https://github.com/mtwabpin/wayland-launcher/commit/7868658), [0025f86](https://github.com/mtwabpin/wayland-launcher/commit/0025f86) | |
| 6 | [9f6cc39](https://github.com/mtwabpin/wayland-launcher/commit/9f6cc39), [f1731e4](https://github.com/mtwabpin/wayland-launcher/commit/f1731e4), [8e184d1](https://github.com/mtwabpin/wayland-launcher/commit/8e184d1), [b9996e8](https://github.com/mtwabpin/wayland-launcher/commit/b9996e8), [dda3238](https://github.com/mtwabpin/wayland-launcher/commit/dda3238), [c888d5d](https://github.com/mtwabpin/wayland-launcher/commit/c888d5d), [5ca286a](https://github.com/mtwabpin/wayland-launcher/commit/5ca286a) | Five places, not four. The last one is for two sessions of the same user, which share the file. They still run a timer twice if both wake in the same second |
| 7 | [056994e](https://github.com/mtwabpin/wayland-launcher/commit/056994e) | |
| 8 | [1ffdd94](https://github.com/mtwabpin/wayland-launcher/commit/1ffdd94), [3f444ee](https://github.com/mtwabpin/wayland-launcher/commit/3f444ee) | Tables stay as they were written. `git blame` leaves this commit out |
| 9 | [50c1ea3](https://github.com/mtwabpin/wayland-launcher/commit/50c1ea3) | `assembly` |
| 10 | [efc0bfa](https://github.com/mtwabpin/wayland-launcher/commit/efc0bfa), [22b471b](https://github.com/mtwabpin/wayland-launcher/commit/22b471b) | |
| 11 | [7d558f5](https://github.com/mtwabpin/wayland-launcher/commit/7d558f5) | |
| 12 | [f8a2531](https://github.com/mtwabpin/wayland-launcher/commit/f8a2531), [b1b9d9d](https://github.com/mtwabpin/wayland-launcher/commit/b1b9d9d) | |
| 13 | [d9dcf33](https://github.com/mtwabpin/wayland-launcher/commit/d9dcf33), [c1a0d5c](https://github.com/mtwabpin/wayland-launcher/commit/c1a0d5c) | With tests for the text part: [0a84a3a](https://github.com/mtwabpin/wayland-launcher/commit/0a84a3a) |
| 14 | [d100a73](https://github.com/mtwabpin/wayland-launcher/commit/d100a73) | |
| 15 | [51dad52](https://github.com/mtwabpin/wayland-launcher/commit/51dad52), [3837499](https://github.com/mtwabpin/wayland-launcher/commit/3837499), [b4397a6](https://github.com/mtwabpin/wayland-launcher/commit/b4397a6), [44ad992](https://github.com/mtwabpin/wayland-launcher/commit/44ad992), [be251ea](https://github.com/mtwabpin/wayland-launcher/commit/be251ea), [05156c3](https://github.com/mtwabpin/wayland-launcher/commit/05156c3) | |
| 16 | [b8bba34](https://github.com/mtwabpin/wayland-launcher/commit/b8bba34), [7e964f0](https://github.com/mtwabpin/wayland-launcher/commit/7e964f0), [e2062c9](https://github.com/mtwabpin/wayland-launcher/commit/e2062c9) | |
| 17 | [411ed5e](https://github.com/mtwabpin/wayland-launcher/commit/411ed5e) | The rule that a search of the web is never chosen by itself has a test now too |
| 18 | [ddc90ce](https://github.com/mtwabpin/wayland-launcher/commit/ddc90ce) | |
| 19 | [5201152](https://github.com/mtwabpin/wayland-launcher/commit/5201152), [11ce71e](https://github.com/mtwabpin/wayland-launcher/commit/11ce71e) | |

Found on the way, and not in the list above:
- What was taken from a plugin in one session came back when the same user had a launcher in a second one ([76977e1](https://github.com/mtwabpin/wayland-launcher/commit/76977e1), [a840dba](https://github.com/mtwabpin/wayland-launcher/commit/a840dba), [1aadc46](https://github.com/mtwabpin/wayland-launcher/commit/1aadc46)).
- With two sessions, a run under way kept its permissions until its end, and a plugin could get the data of an earlier one with the same name
  ([8b85baa](https://github.com/mtwabpin/wayland-launcher/commit/8b85baa), [a72efdf](https://github.com/mtwabpin/wayland-launcher/commit/a72efdf), [8c2a163](https://github.com/mtwabpin/wayland-launcher/commit/8c2a163), [5e25b65](https://github.com/mtwabpin/wayland-launcher/commit/5e25b65),
  [112e314](https://github.com/mtwabpin/wayland-launcher/commit/112e314)).
- Three tests could fail by chance, and one looked at the clipboard of whoever ran it ([da5bd9e](https://github.com/mtwabpin/wayland-launcher/commit/da5bd9e), [664b58b](https://github.com/mtwabpin/wayland-launcher/commit/664b58b), [5d903c2](https://github.com/mtwabpin/wayland-launcher/commit/5d903c2)).
- A few limits and names in the translation of `.agsl` files, left over from `drop-6` ([3bcc47f](https://github.com/mtwabpin/wayland-launcher/commit/3bcc47f)).

| Lines, with tests | before | after |
|---|---|---|
| `apps/lib.rs` | 1,125 | 424 |
| `core/engine.rs` | 1,382 | 615 |
| `tools/timers.rs` | 865 | 572 |
| `tools/shell.rs` | 748 | 457 |
| `desktop/session.rs` | 776 | 369 |
| `ui/panel.rs` | 1,424 | 781 |
| `shader/provider.rs` | 908 | 823 |
| `shader/renderer.rs` | 801 | 638 |
