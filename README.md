# Wayland launcher

A keyboard-first launcher for Wayland, in Rust: one prompt, a lasting log, sandboxed Lua and JavaScript plugins, and GLSL shader
wallpapers. "Launcher" is a working title.

**It is early**, but usable:
- **Search** for apps (most used first), open windows and commands. `pin`, `hide` and `rename` change what an app is called and where it shows
- **Type** a sum (`18 * 1.21`), a conversion (`5 ft 3 in to cm`), a date (`next friday`), or `$` and a shell command. Answers and output stay in the log
- **The log:** `/parcel @yesterday` searches it by words, day, kind or plugin, and what you type after `/` is never saved. `log only plugins` shows one
  kind, `log all` everything again. A line that begins with a space isn't saved, and neither is one in which it recognises a key for 2FA codes or an
  address with a password
- **Files:** `find tax` looks for names of files and folders in Documents, Downloads, Pictures, Music, Videos and Desktop. `find` alone says how to
  choose others. The names are only in memory, never on the disk
- **Commands** for timers and a stopwatch, open windows, media players, themes, aliases. `help` lists them all, and `help louder` finds one by what it does.
  `yt`, `wiki`, `maps` and your own searches open in the browser, and only when you press Enter on them
- **Reminders** can repeat (`remind every mon and thu 18:00 bins`), and the notification lets you put one off or mark it done. `alarm 7:00` rings each
  minute until you stop it, 10 minutes at most. `reminders` lists what will come, `reminders past` what went off. A sleeping computer isn't woken
- **Calendar:** `agenda` shows what comes next from the calendar files, folders and https addresses that you add with `agenda add`, with your todos and
  reminders. `cal` shows a month. Calendars are only read, never changed
- **Settings:** each can be changed from the prompt (`config glass 0.2`, `font size 1.2`) or on the page `settings`, and `undo` takes it back. The launcher never writes
  `config.toml`: your change counts until that file says something else
- **An empty window** shows the prompt, the log and one line with keys. `settings window` brings back the row of apps, the lines of plugins and the hints,
  shortens the log, sets width and place, and says which results come up while you type and which of them come first. With a short log or none, one line
  below the prompt says when something failed out of sight
- **`status`** shows the lines of all plugins, such as the weather, and what of the launcher has failed, such as the last backup
- **Themes:** nine, each dark and light. `theme nord-auto` follows the light or dark setting of the desktop, and `theme wallpaper` takes its colours from the
  wallpaper. Your own go into `~/.config/launcher/themes`. A colour that nobody could read there is made lighter or darker, and `config` says which
- **Backup:** `backup now` puts settings, aliases, log, reminders and plugins with their data into one file, daily or weekly if you like. `backup restore`
  shows first what is in it and what it replaces, and `backup undo` brings back exactly what was replaced, for 7 days or until the next restore.
  Recognised passwords and keys stay out. Everything else is in the file as it is, also what plugins have stored, and nothing in it is encrypted.
  Plugins ask for their permissions again
- **Control the desktop:** volume and microphone, brightness, Wi-Fi, VPN, Bluetooth, power profile, battery, `lock` and `suspend`. `logout`, `reboot` and
  `poweroff` ask first. A clipboard history, off until you set `clipboard = true`
- **What the computer knows:** `info firefox` says where an app comes from, whether it runs and how much room it takes. `storage` shows the free space
  and the largest folders in your home folder, and Enter looks into one. `data` shows what went over the network, for days and months only if `vnstat`
  runs. `installs` lists what came, went and changed on NixOS, and `fetch` sums up the computer. They only look, and nothing is deleted. What `info` and
  `storage` show is never saved
- **Live wallpapers:** `wallpaper` opens a page with a gallery, a preview and the settings of each one. Shader files from elsewhere work too: each is
  tried in a process of its own first, and its loops have a limit. That is new, so take only ones you trust. A heavy one can still slow down the desktop.
  They go into `~/.local/share/launcher/shaders`, or `wallpaper ~/sky.frag` shows one from anywhere. `.frag` and `.glsl` are GLSL with a `mainImage`,
  as on Shadertoy, and `.agsl` are Android's, such as those of Kolahal: their sliders work too, the battery is the computer's, and what only a phone
  has stands still. Effects on the text of a page say that a desktop has none behind them
  A setting can follow a value: with `wallpaper koi`, `shader follow koi todo.open` shows a fish for each
  todo, three at most. `shader play hearts` plays a file with `@once 6` in it once, over the wallpaper
- **By keyboard:** `↓` in the empty prompt goes into the log, `→` at the end of the line lists what else can be done with a result
- **Plugins**, still experimental, for todos, notes, the weather, news and currencies, or your own. Each runs in a sandbox, after you agreed to what
  it asks for. They can have a database, dates in your agenda, planned runs and a line on the page `status`. Keys for websites stay in your keyring: the
  launcher puts them into requests to the one website that you agreed to, and takes their usual forms out of its answers
- **Plugins of [Kolahal](https://github.com/mtwabpin/kolahal)** run here as they are, most of them: `plugin get` lists the 80 of the 103
  shared ones that work here, and gets one by name. `plugin get all` shows the others too, with the reason. Each file is checked against a checksum
  that comes with the launcher, and an update shows what changes before it runs.
  See [docs/KOLAHAL.md](docs/KOLAHAL.md)

- [docs/PLAN.md](docs/PLAN.md): what it will be, and the milestones
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): how it is built. [docs/LEARN-RUST.md](docs/LEARN-RUST.md): a path through the code for learning Rust
- [docs/mockup/index.html](docs/mockup/index.html): the look, as an interactive page. Open it in a browser
- `crates/`: the launcher. The prototypes from before, which showed that the risky parts work ([results](docs/MILESTONE-0.md)), are in the tag
  [`drop-5`](https://github.com/mtwabpin/wayland-launcher/tree/drop-5/spikes)

## Use it on NixOS
Only `x86_64-linux`, and a compositor with layer shell: Umbriel, where it is tested, and probably niri, Hyprland, Sway, KDE and COSMIC, but not GNOME.

Compiling it takes 20 minutes or more, so there is a cache with the finished programs. **1. Trust the cache**, and rebuild once with only this:
```nix
nix.settings = {
  substituters = [ "https://mtwabpin.cachix.org" ];
  trusted-public-keys = [ "mtwabpin.cachix.org-1:lwN57FzsjJtZDYXTAduvL+i07yD5sRv2irDgJsS7TOk=" ];
};
```
Nix uses a cache only after the rebuild that adds it. In one step instead:
```sh
sudo nixos-rebuild switch --option extra-substituters https://mtwabpin.cachix.org \
  --option extra-trusted-public-keys mtwabpin.cachix.org-1:lwN57FzsjJtZDYXTAduvL+i07yD5sRv2irDgJsS7TOk=
```
Trusting a cache means running programs from whoever holds its key.

**2. Add the flake and the module:**
```nix
{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11"; # yours, any version
  inputs.wayland-launcher.url = "github:mtwabpin/wayland-launcher/release";

  outputs = { nixpkgs, wayland-launcher, ... }: {
    nixosConfigurations.my-computer = nixpkgs.lib.nixosSystem {
      modules = [
        ./configuration.nix
        wayland-launcher.nixosModules.default
        { programs.launcher.enable = true; }
      ];
    };
  };
}
```
- **Don't add `wayland-launcher.inputs.nixpkgs.follows = "nixpkgs"`.** It builds the launcher with your nixpkgs instead of ours. As soon as the
  two differ in a compiler or library, the result has another path in the store, the cache doesn't have it, and your computer compiles
  GPUI. It may seem to work until some later update.
- **Take the branch `release`.** It is moved to a new version once that is in the cache. `main` is newer, but you would compile it yourself.
- To see what would happen before you rebuild: `nix build --dry-run github:mtwabpin/wayland-launcher/release` must list everything as fetched
  and nothing as built.

**3. Give it a key** in your compositor. For Umbriel, in `config.toml`:
```toml
[keybinds]
"Mod+D" = { action = "spawn launcher toggle", repeat = false }
```
You can type at once: the launcher takes the keyboard before its window is drawn. Only in the first moment, while the compositor starts the command,
can a letter still reach the program below: usually about 13 ms, but 60 ms were seen on a very busy computer. Letters that you type while Super is
still down go to the compositor's shortcuts, as in any program.

A key can also open a page: `spawn launcher run --show wallpaper`. It starts the launcher too if it isn't running. Without `--show` the line runs in
the background, the window stays as it is, and nothing is started. With `--wait` a script gets the text: `launcher run --wait status`.

**Text from elsewhere needs quotes.** Without them, `launcher run note <text>` also runs what follows a `|` or `&&` in the text, as a command of its own.
[docs/examples/add-to-notes](docs/examples/add-to-notes) does it the safe way.

The module starts the launcher with your session, as the user service `launcher`, so that the key only has to show the window. It restarts it after a
crash. With `programs.launcher.autostart = false` there is no service, and the first press starts it. This needs a session that starts
`graphical-session.target`, as Umbriel does. If yours doesn't, let the compositor run `launcher start`.

**Settings** become its `config.toml`. A user's own `~/.config/launcher/config.toml` counts more. New ones apply with the next rebuild, without closing it.
```nix
programs.launcher.settings = {
  results = 6;
  window.apps = "pinned"; # "off" without it, or "used"
  aliases.gs = "$ git status";
};
```

**Home Manager** instead of NixOS: import `wayland-launcher.homeModules.default`, with the same options. The cache still goes into the system's settings.

**Only try it:** `nix run github:mtwabpin/wayland-launcher/release -- toggle`, after step 1. It keeps running: `launcher quit` ends it, or the same `nix run` with
`-- quit`. Without step 1, Nix ignores a cache given on the command line unless you are a trusted user, and starts compiling.

The programs load your system's graphics driver. We only test them with the nixpkgs in [flake.nix](flake.nix), so a much older or newer NixOS may fail there.

## Plugins
On, but none runs before you add it and agree to what it asks for. To switch them all off, set `plugins = false` in `config.toml`, or
`programs.launcher.settings.plugins = false` on NixOS. It takes effect at once.
Five come with it:

| | | Asks for |
|---|---|---|
| `todo` | `todo call mom tomorrow 18:30 #family`: things to do, with days in words, tags, and a reminder when it is time | seeing what you type in the prompt, to find your todos; notifications |
| `notes` | `note` keeps a text, `notes <words>` finds it again | seeing what you type after `n ` |
| `weather` | Rain and temperature, and a warning before it rains | the weather service Open-Meteo, notifications |
| `feeds` | News from the websites you choose, by RSS and Atom, with tags, saved articles, and lists from other readers (OPML) | all websites, opening your browser, seeing what you type after `f `, notifications for websites where you switch them on |
| `currency` | Money, with the reference rates of central banks | the rates from frankfurter.dev; seeing what you type in the prompt, to answer `20 usd to eur`; the clipboard, only to copy a result |

Type `plugin add todo` in the launcher, read what it wants, switch off what you don't like, and agree. `plugin` lists them all.
`plugin get habits` does the same with one that was made for Kolahal. Only `plugin get` and `plugin update` with a name ask GitHub.
To write your own, in Lua or JavaScript, see [docs/PLUGINS.md](docs/PLUGINS.md).

## Licence
Our code is [GPL-3.0-or-later](LICENSE). The shaders in `crates/shader/shaders` (all but `photo.frag`) and
`docs/mockup/shaders.js` are converted from Kolahal's shared shaders and stay under the MIT licence, with their notice in each file.
The fonts in `crates/ui/fonts` are under the [SIL Open Font License](crates/ui/fonts/OFL.txt).
