# Decisions
Choices made while building, one line each with the reason. The big ones (language, GPUI, sandbox) are in [PLAN.md](PLAN.md). Any of them can be changed.

## Using it
- **Searching the web is never chosen by itself**, only with the arrow keys, a click or `web …`: what was typed may be a password or a mistyped command.
- **Power off, restart and log out ask first**, and a second Enter within 30 seconds does it. Lock and suspend run at once, because nothing is lost by them.
- **The confirmed form ("poweroff now") isn't kept in the history**, so Up and Enter can't switch the computer off.
- **A line that starts with a space isn't kept**, neither in the history nor in the log on disk, as in most shells: for lines with something private in them.
- **A line with a command that nobody knows never reaches the disk**, and neither do its error and the text of a crash: it may be a password that was
  meant for another window. The open log and the Up key have it until the launcher ends, so that a typo can be corrected.
- **What begins with `$` is always a shell line, and is kept**, even if it was a password: `$` says "run this", and a shell keeps it too.
- **A line with an address that has a password in it is private**, `https://name:password@…` for any kind of address, like one with a key for 2FA codes:
  it isn't saved, no plugin sees it while it is typed, and it can't become a setting or an alias. Behind a `$` it is kept, by the rule above, but no
  backup takes it along. The usual forms are recognised, not all of them: with or without a name, a long token in place of the name, and both also
  as a part of another address (`%3A%2F%2F`) or of JSON (`:\/\/`). Not `https:/…`, and no password with a `/` or `?` in it.
- **While somebody types, plugins see nothing from the first letter of such a password on**, though the `@` that makes it one comes last. Only up to
  five digits could be a port, as in `http://localhost:8080`, so those they see. This says nothing about the finished line: it is kept if it has no password.
- **A private timer or reminder stays in the file of timers**, or a restart would lose it, but nothing about it goes into the saved log. While
  one is pending, listing and stopping timers isn't saved either, because the answer has its name in it.
- **What is typed and not sent yet never reaches the disk through the launcher**, because it may be half a password: the error of a plugin's search is
  only in the window, and its answers from the web stay in memory, so that it is as fast as before.
- **The clipboard history is off by default**: most desktop shells keep one, and a second one only doubles the copies of private text.
- **It stays in memory, and shows only after the word `clipboard`**, never in the log, because the log is on the disk. Copies that a password
  manager has marked aren't even read. One that sets no mark can't be told from other text.
- **No small pictures in the list of the clipboard:** decoding a picture of up to 16 MB for an icon takes too long.
- **`find` looks in the user's own folders by default** (Documents, Downloads, Pictures, Music, Videos, Desktop, as xdg-user-dirs names them), never in
  the whole home folder: that has far more names than anybody looks for. `[files] folders` in the settings names others.
- **No file name is read before somebody types `find`**, and there is no lasting watch on the disk: the names are read again when they are older than a
  minute and somebody looks for a file. Measured with planted files on a disk that had them in its cache: 10,000 names take 10 ms and 1 MB, 200,000 take
  0.15 to 0.35 s and 15 MB. More than 200,000 aren't read, and `find` says so.
- **Names of files are never on the disk:** the index is in memory, they show only after the word `find`, and lines and errors with such a name stay out of
  the history and the log. A whole line stays out when one part of it is a `find`, also behind an alias.
- **`find` follows no links and stays on the file system of the folder**, so that a link or a mounted disk doesn't bring in a million names. The chosen
  folder itself may be a link.
- **The usual folders are left out when they are on a network or on a disk that comes and goes**, because nobody asked for those: `find` alone says so.
  A folder that is written down in the settings may be anywhere.
- **Opening a file never starts a program**, also not through an app that would run it (Wine, Java, a terminal). Scripts and `.desktop` files open in an
  editor; AppImages, `.exe` and `.jar` files don't open at all, only their folder does. So a name that somebody sent can't start anything with one Enter.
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
- **Every loop in a shader of the user's asks a counter before each turn, also the short ones,** and what can't be rewritten so is refused. It costs
  16 % more time on the graphics card on average (0 to 36 %, measured with our own shaders). To trust loops that look short cost 7 %, but was
  a way around the counter. Our own shaders come without it and lose nothing.
- **A wallpaper that doesn't work any more is still remembered, and `contour` is on in its place.** The launcher says why when it is opened. At
  the start `contour` also comes after a second if the user's own needs longer than that.
- **A shader that took too much in the trial is tried again after a day,** because the driver may be a new one by then.
- **`.agsl` files, the shaders of Kolahal and other Android apps, count wherever a `.frag` file does.** They are translated when they are loaded, and
  the files stay as they are: so a new version of one can simply be copied over the old one.
- **The translation goes through the same trial, budget and limits as any other shader of the user's**, and those see it as the driver does. What the
  translator doesn't understand it leaves alone, so that the driver says what is wrong and in which line, and no guess of ours draws something else.
- **What only a phone has stands still:** tilt, notch and the seed are 0, and what plays once shows its middle. A setting that follows such a value (how
  often the phone was unlocked) is a plain slider. Battery, charging and the values of plugins are real here, so settings follow those.
- **Behind an Android shader is the background colour of the theme**, as in Kolahal's own live wallpaper. Effects that change the text of a page have none
  here. The gallery says so in words, because on an empty page they would look broken.
- **Android's time only runs with `@animated` in the file**, as in Kolahal, and never faster than 30 pictures a second: that is what its authors tested.
- **Without a word about the battery it is full**, also in small pictures and previews. Before, it was empty there.
- **Pinned apps are the most used ones** until the user pins some. In the mockup they are fixed.
- **Descriptions count in the search only from four letters on**, and after names: otherwise "the" finds nearly every command.
- **Keys typed in the first moment after the launcher key can still reach the program below.** The compositor first has to start `launcher toggle`:
  usually about 13 ms, but 60 ms were seen on a very busy computer. No program can catch them. From the moment the launcher knows, none is lost.
- **The launcher key stays `spawn launcher toggle`.** Umbriel can also report a key to a running program, through the desktop portal, which would
  close that gap. But it wants a first approval by a person at the keyboard, so it wasn't tried yet, and may come later as an option.
- **Letters typed while Super is still down go to the compositor's shortcuts,** as with any program. Switching the shortcuts off for a moment was tried
  and left out: in 6 of 25 rounds letters were lost in the middle, when the window took over the keyboard.
- **Plugins were off in drops 2 and 3 and are on from drop 4** (setting `plugins`). A review had found ways around their permissions, and a warning
  protects nobody. Each of those is closed and has a test, and the reviewer has tried again. With `plugins = false` nothing of a plugin is read
  or started.
- **Official plugins lie beside the launcher, switched off** (from drop 3). `plugin add todo` switches one on and asks for its permissions: nothing
  runs or shows up in the search that the user didn't choose, and an update of the launcher updates them.
- **An hour of processor time is the last limit for a plugin's process**, also while its page is open and the window hidden. The limits for each event end
  a script long before that. To notice an idle page that computes on is planned for drop 5.
- **A plugin has 30 seconds to start,** because the kernel can hold up a new sandbox for many seconds on a busy computer, and an error would blame
  the plugin.
- **Only plugins that come with the launcher may show shaders on a page.** A heavy one can hang the graphics card, and with it the desktop, and no
  sandbox helps against that.
- **A plugin may ask for "any website"**, with a plain warning. The feed reader needs it, because the user adds the addresses. Computers in the
  user's own network stay out of reach.
- **The question for permissions ignores keys and clicks for its first half second and has nothing focused**, so that nobody agrees by typing on
  or by a double click. Enter alone never agrees.
- **A plugin's page can't name a file or an address to show.** It hands over the bytes of a picture, or the text of a shader. A path would let it
  show files it may not read.
- **The log works by keyboard:** Down from the empty prompt goes into it, Enter takes a line back, Tab reaches what is in an entry, Ctrl+C copies or
  stops, Del removes, Esc goes back.
- **The right arrow at the end of the line, or the right mouse button, lists what else can be done** with a result.
- **The currency plugin fetches all rates at once** and calculates here, so that the service doesn't learn what is converted. The rates are
  Frankfurter's blend of many central banks: about 200 currencies instead of the European Central Bank's 30.
- **The weather doesn't show up while typing**, only as a command: otherwise the plugin would see everything that is typed.
- **“poweroff”, “reboot” and “logout” always ask first,** also when “poweroff now” is typed as a whole: one rule without exceptions, and it costs one Enter.
- **A web row and a question count only after 250 ms on the screen, and an Enter that is held down counts once:** nobody can agree to what they haven't read.
- **Only Enter or a click on the row answers that question.** A line never does, whoever sends it: not `launcher run`, an alias, a timer or a plugin.
  After Esc or a while the question is gone.
- **`show` and `toggle` answer when the launcher has the keyboard,** after 200 ms at the latest, so that a script can type right after them.
- **The launcher asks for file dialogs itself, without naming a parent, and hides meanwhile:** the way of the GPUI library ends the connection of a layer window.
- **When the connection to the compositor ends, the launcher saves its log and ends with code 1,** so that the service starts it again.
- **GPUI is a fixed package and goes into the cache,** so a new version compiles in minutes. The public build may take 180 minutes, because GPUI is lost
  when the job ends before it is uploaded.
- **Enter on a sum keeps the answer in the log, as in the mockup.** Copying is the first of the other actions: the row says so, and nothing
  disappears unannounced.
- **A mistake in the settings file never switches plugins on:** if the file can't be read, or its words about plugins are broken, they are off.
- **The web row can be chosen only after it was on the screen for a moment** (0.25 s), so that keys typed in a hurry don't reach it.
- **Moving in the wallpaper gallery only looks, Enter uses it:** each new wallpaper is seen by everybody in the room. In the mockup a click is enough.
- **Only shaders that use the pointer get it.** With all others, clicks go past the wallpaper to the compositor, as on an empty desktop.
- **"Animate" switched off stays off after a restart**, until the user switches it on again. Pauses for other reasons don't last.
- **An image made on the wallpaper page shows up in the log**, and the page closes for it: that is where all results are.
- **What a plugin has stored stays when its folder disappears and comes back at the same place**, but it has to ask for its permissions again: a disk
  that wasn't mounted shouldn't cost anybody their notes. A plugin from any other folder gets nothing.
- **While plugins are off, nothing of the plugin system is even created** (drop 3). So the setting counts from the next start. It works at once when
  plugins are on by themselves again.
- **The exact name of an official plugin offers to add it** (“Add Weather”), because nobody can guess `plugin add weather`.
- **A search with a word before it is a permission too,** and another word asks again.
- **Rows that copy or open something without that permission are refused at once,** not when the user presses Enter.
- **Programs that a plugin starts end with the call,** so that nothing goes on that the user can't see.
- **A folder replaced by a copy counts as another plugin** and asks again.
- **No second lock for official plugins in a folder that the user can write to:** whoever can write there can change the launcher beside them too.
- **No plugin runs from a folder that another one may write to.** The one whose code could be changed is refused, at every start, and asks again later.
- **What plugins may do with files:** nothing whose name begins with a dot, and never the home itself. They write no programs, no `.desktop` files, and
  nothing in folders that programs, settings or services are started or read from. Asked at every start. A project with a Makefile can still be
  changed, and the question says so.
- **What a link directly in `/etc/nixos` leads to is closed for writing too:** many keep their NixOS files in the home, and the next rebuild runs them
  as root.
- **A plugin that can't run any more says why in the log,** once for each plugin, and the entry goes when the reason is gone.
- **A plugin that is switched on again must lie in the same folder as when the user agreed,** or it asks again. While it is off its folder isn't held
  open, so that a disk can be unmounted.
- **A yes counts only for what the question showed:** this folder, these permissions, and what was said about old data.
- **A plugin whose folder is a link into the Nix store asks again when a new configuration gives it another folder.** Its data stays. A list of
  permissions in the settings may come later, if somebody needs it.
- **A plugin that nobody agreed to has no commands**, because their names could be those of apps. `plugin add` asks.
- **"Allow" counts only after half a second in which nothing was pressed or clicked and nothing has moved**, and looks paler until then: a yes should
  be meant. A no needs no thought, so "Not now" and Escape work at once.
- **If the window ever hangs, the next start shows the prompt and one line**, and not the log, the apps or what plugins show: what was on the screen may be
  the reason. Nothing is deleted. Down brings all of it back, and only when it has been there for 3 seconds do the starts go on as always.
- **An empty launcher shows the prompt, the log and one line with keys, and nothing else.** No row of apps, because two or three letters are quicker than
  the Tab key, no lines of plugins and no hints. Settings bring each of them back (`window.*`), and what is off isn't loaded either.
- **Lines of plugins aren't shown where results are.** They have a page, `status`, and the last line names it while there are any.
- **What failed can't be hidden together with the log.** With a short log or none, one line below the prompt says that the launcher itself failed at
  something, a command of the user did while the window was hidden, or an alarm rings. It never has news or a text of a plugin, and it goes when the cause does.
- **What shows while typing is two settings, not one list:** `window.hide` for kinds that never show and `window.order` for those that come first. In one
  list, a kind that is added later would be missing without a word.
- **No order puts anything above a name typed in full, or makes the web search the first choice:** Enter should do what it says.
- **To change its place, the window closes and opens again,** because GPUI can't move one that is open. The page and the text stay.
- **Settings of parts that were given up are passed over without a word** (`[assistant]`, `[speech]`): an old file or backup did nothing wrong.

## How it is built
- **At most 14 plugin workers at once, 64 MB each for the script and 192 MB for the whole process**, with separate places for commands, searches and timers: timers that hang can't block a command.
- **A result says how sure Enter has to be** (`Item::choice`): chosen by itself, only by hand, or only after a quarter of a second on the
  screen. A word in the description of a command is no reason to run it, and what can't be undone must not happen to somebody who types
  ahead. A plugin can't say this about its own results.
- **A page gets the keyboard only as the answer to the last thing the user did** (a line, a result, a button on a page), within a second, with nothing
  typed and the window not hidden since, and once for each press. Every press has a number, which the page brings along. All other pages open
  below the prompt, and Ctrl+O, Tab, Down or a click takes them. Otherwise a slow command could catch what is meant for another.
- **`launcher run` is no press, only `launcher run --show` is, and only while the window is hidden:** a status bar may run a line every second,
  also while the user types a password. With `--show` it is a key of the compositor, or something that opens the window in plain sight.
  So only that one starts a launcher that isn't running: a status bar would bring back what the user has ended.
- **A page shows at most 1000 lines and 100,000 characters of text, code and grids,** 2000 in one line and 300 in a title or a cell, and says what
  was left out. The window lays out all text for each frame, so more than that would make it stand still. All charts of a page
  have 40,000 values together, as many as one chart can have: with fifty such charts, Escape took half a second and the window 287 MB.
- **Of the news for a page the window reads only the newest,** because a plugin that is quicker than the window would fill the memory.
- **Pages carry the bytes of a picture, not its path:** a path could point to another file by the time the window opens it.
- **The branch `release` is moved by hand**, after a version was tested and is in the cache.
- **The wallpaper stays when the launcher ends**, and the next one finds it again: it isn't part of the window.
- **Systemd stops only the launcher itself** (`KillMode=process`), so that an app always survives a restart, even if it got no scope of its own.
- **An address that would become part of a shell line is refused**, not put in quotes: the line may have quotes of its own, which would cancel ours.
- **The plugin worker is a program of its own, built on its own.** The launcher contains no Lua or JavaScript, and GPUI isn't compiled again.
- **A small web client of our own for plugins**, on top of `ureq-proto` and `rustls`: the complete one would have changed libraries under GPUI.
- **No change to GPUI.** Opening takes about 70 ms in a release build, so sharing its pipelines between windows isn't needed.
- **Between starts the launcher remembers where icons are, not the pictures** (`icons.json` in the cache folder, at most 1 MB). It checks each path
  like a new one, and reads the pictures while the graphics start, so they are in the first picture anyway.
- **While an icon is looked for, its place stays empty.** The grey sign only means that there is none, so nothing flashes.
- **`tools/build` instead of cargo in the shared folder:** cargo mixed up two checkouts, and drop 1 got the wrong window.
- **The cache also holds the compiled GPUI** (493 MB of 5 GB), so that a build on GitHub takes minutes and not an hour.
- **The next entry of the log gets its number from the file, not from the clock:** a clock can be set back, and an entry would replace an old one.
- **When a plugin's timer ran last is kept in memory too,** because on a full disk the database can't say it, and the timer would run without a pause.
- **A wallpaper that crashed is started again once, then not until the user chooses one:** a second crash so soon means that the third comes as well.
- **A shader that took the wallpaper down twice, without a good end between, stays off until the user chooses it again.** Only an end in the first
  two seconds and a reset of the graphics card are bad ends. A later crash isn't, because a power cut looks the same. Logging out after two good
  seconds is a good end, and 10 minutes with pictures count as one too, but not after a reset: a shader that resets the card every 11 minutes would
  then do so for ever. The price: after two resets that another program caused, a good wallpaper is off too, until the user chooses it again.
- **The window looks up in a list which font has a character**, instead of leaving that to the text system, which tries the fonts one after the other.
  The list is read once, when a text needs it. The price is a layer of our own between GPUI and its text system, 1,400 lines with their tests.
- **"plugin remove" first forgets what the plugin has stored, then deletes it.** If something fails between, the plugin is still there and asks again.
  The other way round, its data could be left for the next plugin with the same name.
- **One format for all code, by `cargo fmt`, with lines of 140 characters.** Tables are left as they were written, since one entry per line makes them
  three times as long and no easier to read.
- **The prototypes are only in the tag `drop-5`,** so that a search in the code finds the launcher and nothing else.
