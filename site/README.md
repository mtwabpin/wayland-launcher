# The website
Six pages about the launcher, made with [Astro](https://astro.build). The first one has a prompt that works in the browser.

```sh
cd site
pnpm install
pnpm dev        # http://localhost:4400/wayland-launcher/
pnpm check      # what the demo works out, compared with recorded answers of the launcher
pnpm build      # into dist/, then checks every link
```
`.github/workflows/site.yml` puts it on GitHub Pages when something in `site/` changes on `main`.

## Where things come from
| | |
|---|---|
| `src/site.ts` | The name, the command, the version and the addresses. Only here |
| `src/data/*.json` | Commands, settings, plugins, themes, wallpapers and answers. Made by the launcher and `scripts/data.mjs`, never by hand |
| `src/pictures/` | The launcher in a test compositor, with made-up data, dark and light |
| `src/readme.ts` | The code on the pages Install and Settings is that of the README of the repository |
| `../crates/shader/shaders` | The wallpapers, as they are |
| `public/fonts` | A small version of the launcher's fonts, made by `scripts/fonts.py` |

## A new version of the launcher
In the dev shell of the repository, with the folder that has the programs:
```sh
nix develop -c site/scripts/record.sh result/bin      # commands, settings, plugins, answers: some seconds
nix develop -c site/scripts/pictures.sh result/bin    # all pictures: less than a minute
```
Then change the version in `src/site.ts`, run `pnpm check` and `pnpm build`, and look at what is different with `git diff`. Both scripts use
`tools/nested`, so they never touch a launcher that is running, and what they type leaves no trace. `data.mjs` stops when the launcher answers in
another form than it expects.

The workflow doesn't notice changes outside `site/`. When a shader or the README of the repository changes, start it by hand.

What the pages say in sentences is written by hand: read it again for each version. The numbers for time and memory on the first page are too.
