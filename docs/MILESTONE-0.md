# Milestone 0: do the risky parts work?
Yes. Measured on 2026-12-24 with the prototypes in [`spikes/`](https://github.com/mtwabpin/wayland-launcher/tree/drop-5/spikes): Ryzen 5 4600H,
Renoir graphics, Mesa 26.3.2, kernel 6.18, 1920x1080 at 120 Hz and scale 1.25, in a **nested** Umbriel. Medians, 95th percentile in brackets.

**Choices: GPUI Kit rather than GTK4, with GPUI Fast rather than standard GPUI.** No GTK4 prototype was built, because nothing in GPUI failed. GPUI Fast
shows menus beyond the panel's edge whole, centres correctly at scale 1.25, and shows a shader card without copying pixels. Standard GPUI cuts menus off
and places the window 20 px off. The risk: GPUI Fast is version 0.1, by the makers of GPUI Kit. Going back is one feature flag.

| Window | Standard | Fast |
|---|---|---|
| Launch to first picture | 180 ms (189) | 157 ms (166) |
| Launch, nothing cached, 6 runs | 357 to 399 ms | 405 to 435 ms |
| Open again in a running process, two series | 63 (75) and 74 ms (76) | 64 (77) and 79 ms (81) |
| Processor when hidden, or open with a steady caret | 0.01% | 0.01% |
| Memory (RSS / own) | 82 / 26 MiB | 70 / 21 MiB |
| 10,000 lines, steady scrolling at 120 Hz, missed frames | 0 of 961 | 4 of 955 |
| Shader card 800x500 at 60 fps, processor | 26% | 11% through dmabuf |

So 100 ms to open holds only for a program that keeps running. A blinking caret costs 0.4%. Scrolling for four minutes added 1.2 MiB (standard) and 3.6 MiB
(Fast), and it had not quite stopped growing.

| Plugin worker, 200 runs | Lua | JavaScript |
|---|---|---|
| Start to first result, sandboxed | 2.1 ms (3.3) | 2.6 ms (3.7) |
| Ten at once, started in advance, until the last result | 0.40 ms | 0.45 ms |

The sandbox held: 13 attacks from scripts and a native program that tried all 463 system calls got nothing out. It needs more than planned: an empty root,
a clean start, limits and a kill from outside, beside Landlock, seccomp and namespaces. An empty network namespace alone doesn't stop socket files
such as D-Bus. It needs Linux 6.12 and user namespaces.

| Wallpaper | contour | koi | earth |
|---|---|---|---|
| GPU per 1080p frame | 1.4 ms | 4.8 ms | 8.2 ms |
| GPU at its own rate (10, 20, 10 fps) | 2.9% | 12.5% | 11% |

Paused it uses nothing. Frames stay within 1 ms of their time. Under a blurred window the compositor needs 57 ms of GPU time per second instead of 9, so the
wallpaper pauses while the launcher is open. Drawing in 1 ms strips at low priority keeps other programs smooth: 3.1 ms instead of 7.4 (95th percentile).
A 4K export of earth takes about 40 ms on the GPU. Its first compile takes 1.2 s, so compiling gets its own thread.

**Known flaws:** both backends report a screen size of 960x540 instead of 1536x864 at this scale. The Kit's window border draws darker squares in the corners.
**Not tested:** real key press to picture, battery use, several real monitors, other compositors, fcitx5, a shader that never ends.

The prototypes left the main branch after drop 5. Its tag has them: `nix run github:mtwabpin/wayland-launcher/drop-5#spike-ui`, `#spike-wallpaper` and
`#spike-worker`. In a checkout of that tag, `spikes/measure-all.sh` measures.
