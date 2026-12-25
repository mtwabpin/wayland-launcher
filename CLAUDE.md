# Working in this repo
Read `docs/PLAN.md` first. It holds the decisions, the milestones and what "done" means. The look and behavior the owner approved are in
`docs/mockup/index.html`: use it as a reference for design, not as code.

- **NixOS host:** a command that isn't on PATH isn't missing. Use `nix shell nixpkgs#<pkg> -c <cmd>`, or this repo's `flake.nix` dev shell
  (Rust, pkg-config, Wayland, EGL and other libraries belong there). Never install globally, never change the system configuration, and
  never run `nix-collect-garbage`. Binaries need their libraries through the flake, not `/usr/lib`.
- **Work in parallel where parts don't depend on each other.** Use as many subagents as you need when it gets the work done faster: you
  decide the number. Give each its own folder or git worktree and a clear, separate task. Check their results yourself before you call
  something done.
- **Share the machine:** 12 threads and 30 GB of memory, used by the owner and other agents. Several builds may run side by side, but none starts
  while less than 6 GB are available: look right before each. GPUI is compiled once, in the shared target folder of the main checkout, and only
  `tools/build` goes there. Measurements count only while nothing else of ours runs.
- **Speed matters:** the owner wants a launcher they can use soon. Ship small working drops (docs/PLAN.md section 8), merge often, keep `main`
  working. Each track tests its own crate, and each merge gets one short end-to-end run in the nested compositor.
- **Interfaces** between crates are in `crates/core`. Only the lead changes them. The name of the launcher is only in `launcher_core::NAME`.
- **This is the owner's live desktop** (compositor Umbriel, shell Noctalia).
  - Test in a nested or headless compositor first. Use the real session only for short checks that need it.
  - Every test window and wallpaper closes itself after a few seconds, even if it hangs. Never take exclusive keyboard focus without that.
  - Stop only processes you started, by their process ID. Never restart or reconfigure Umbriel, Noctalia or the session.
  - Take screenshots only of your own windows or the nested compositor, never of the owner's screen.
- **Stay in this folder.** Don't read or change other projects. For sandbox tests use files you made yourself, never the owner's real files.
- **Push only to this repository**, `mtwabpin/wayland-launcher` on GitHub, remote `origin`. Before each push run `tools/scan-private`, and look
  yourself at what is new: names, emails, home paths, host names, screenshots, logs. If you find something, don't push, and tell the owner.
  Commit as mtwabpin, already set in this clone. **The repository is public**, so every push is final. No open weaknesses in code, commits or
  documents: tell the owner instead. No other publishing or accounts unless the owner asks. Small commits with clear messages.
- **Licence:** our code is GPL-3.0-or-later. Code and shaders from others keep their own licence and credit.
- Check library APIs against their current source or docs, not memory. Pin versions exactly.
- Report measured numbers and failures as they are. A risk that turns out badly is a useful result.
