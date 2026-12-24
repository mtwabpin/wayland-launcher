# Wayland launcher

A keyboard-first launcher for Wayland, in Rust: one prompt, a lasting log, sandboxed Lua and JavaScript plugins, and GLSL shader
wallpapers. It has no name yet.

**There is no launcher to install yet.** This repository holds the plan and the prototypes of milestone 0, which only find out whether the
risky parts work. They are test programs: the panel opens nothing, and nothing is configured or saved.

- [docs/PLAN.md](docs/PLAN.md): what it will be, and the milestones
- [docs/mockup/index.html](docs/mockup/index.html): the look, as an interactive page. Open it in a browser
- `spikes/ui`: the panel, built on GPUI Kit
- `spikes/wallpaper`: shader wallpapers and image export
- `spikes/worker`: sandboxed plugin workers, and `spikes/worker-breakout`: attempts to get out of them

## Licence
Our code is [GPL-3.0-or-later](LICENSE). The shaders in `docs/mockup/shaders.js`, `spikes/wallpaper/shaders` and `spikes/ui/shaders` are converted from
Kolahal's shared shaders and stay under the MIT licence, with their notice in or next to each file.
