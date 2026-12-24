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

## Use it on NixOS
**For now you get two prototypes, not a launcher:** `ui-fast`, the panel (Esc closes it, it opens nothing), and `shader-wallpaper`
(`shader-wallpaper list`, `shader-wallpaper run --shader koi`, `shader-wallpaper ctl quit`). The launcher takes their place in the same package
when it opens apps. Only `x86_64-linux`.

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

**2. Add the flake and the package:**
```nix
{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11"; # yours, any version
  inputs.wayland-launcher.url = "github:mtwabpin/wayland-launcher";

  outputs = { nixpkgs, wayland-launcher, ... }: {
    nixosConfigurations.my-computer = nixpkgs.lib.nixosSystem {
      modules = [
        ./configuration.nix
        { environment.systemPackages = [ wayland-launcher.packages.x86_64-linux.default ]; }
      ];
    };
  };
}
```
**Don't add `wayland-launcher.inputs.nixpkgs.follows = "nixpkgs"`.** It builds the package with your nixpkgs instead of ours. As soon as the two
differ in a compiler or library, the result has another path in the store, the cache doesn't have it, and your computer compiles GPUI. It may
seem to work until some later update.

**Check before you build:** this must list `launcher-prototypes` as the only thing to build (a folder of links) and the rest as fetched.
```sh
nix build --dry-run github:mtwabpin/wayland-launcher
```
**Only try it:** `nix run github:mtwabpin/wayland-launcher`, after step 1. Without step 1, Nix ignores a cache given on the command line unless you are a
trusted user, and starts compiling. As root it works: `sudo nix build --no-link`, with the two `--option` lines from above, fetches it, and `nix run`
then finds it.

The cache is filled by a [GitHub workflow](.github/workflows/cache.yml) after each push to `main`. Right after a push it can be up to an hour behind.
The programs load your system's graphics driver. We only test them with the nixpkgs in [flake.nix](flake.nix), so a much older or newer NixOS may fail there.

## Licence
Our code is [GPL-3.0-or-later](LICENSE). The shaders in `crates/shader/shaders` (all but `photo.frag`),
`docs/mockup/shaders.js`, `spikes/wallpaper/shaders` and `spikes/ui/shaders` are converted from
Kolahal's shared shaders and stay under the MIT licence, with their notice in or next to each file.
