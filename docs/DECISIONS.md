# Decisions
Choices made while building, one line each with the reason. The big ones (language, GPUI, sandbox) are in [PLAN.md](PLAN.md). Any of them can be changed.

## Using it
- **Searching the web is never chosen by itself**, only with the arrow keys, a click or `web …`: what was typed may be a password or a mistyped command.
- **Power off, restart and log out ask first**, and a second Enter within 30 seconds does it. Lock and suspend run at once, because nothing is lost by them.
- **The confirmed form ("poweroff now") isn't kept in the history**, so Up and Enter can't switch the computer off.
- **A line that starts with a space isn't kept**, neither in the history nor in the log on disk, as in most shells: for lines with something private in them.
- **The clipboard history is off by default**: most desktop shells keep one, and a second one only doubles the copies of private text. It stays in memory.
- **The confirmation of `logout` warns about unsaved work**: ending the session through logind works with every compositor, but programs can't ask.
- **Only the centred panel** for now. The side and full-screen styles of the mockup stay possible later, as the plan says.
- **The settings of a wallpaper say what one sees:** koi has 0 to 3 fish near the surface. Before, it was minutes of rest (`rest`), a leftover from the
  app it comes from. A value saved under that name is ignored.
- **The small pictures of the wallpapers are drawn once and come with the launcher**, with the settings each wallpaper starts with, in the
  standard dark theme. Other settings or colours only show in the large preview: so the page is complete at once.
- **A shader of the user's may have 100,000 words with every call written out:** five times our second largest, and a changed copy of `earth`
  still fits. The compiler of the graphics driver needs up to about 440 MB for that.
- **The limit for memory is on a trial process and not on the wallpaper,** because a limit there could end the wallpaper of people who did
  nothing wrong. What is compiled afterwards is the text that was tried, not the file read again.
- **A shader that took too much in the trial is tried again after a day,** because the driver may be a new one by then.
- **Pinned apps are the most used ones** until the user pins some. In the mockup they are fixed.
- **Descriptions count in the search only from four letters on**, and after names: otherwise "the" finds nearly every command.
- **Keys are safe from about 20 ms after the launcher key.** Before that the compositor is still starting `launcher toggle`, and no program can catch them.

## How it is built
- **The wallpaper stays when the launcher ends**, and the next one finds it again: it isn't part of the window.
- **Systemd stops only the launcher itself** (`KillMode=process`), so that an app always survives a restart, even if it got no scope of its own.
- **An address that would become part of a shell line is refused**, not put in quotes: the line may have quotes of its own, which would cancel ours.
- **The plugin worker is a program of its own, built on its own.** The launcher contains no Lua or JavaScript, and GPUI isn't compiled again.
- **A small web client of our own for plugins**, on top of `ureq-proto` and `rustls`: the complete one would have changed libraries under GPUI.
- **No change to GPUI.** Opening takes about 70 ms in a release build, so sharing its pipelines between windows isn't needed.
- **`tools/build` instead of cargo in the shared folder:** cargo mixed up two checkouts, and drop 1 got the wrong window.
- **The cache also holds the compiled GPUI** (493 MB of 5 GB), so that a build on GitHub takes minutes and not an hour.
- **A branch `release`** for users, moved only when a version is in the cache: whoever follows `main` would compile GPUI.
