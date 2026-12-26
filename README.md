# ASCII Eye

A large, uneasy ASCII eye for Linux, now rewritten in **Rust as one self-contained executable**. It runs as a resizable desktop window or as an interactive **Hyprland wallpaper** on the Wayland background layer. The same palette can theme an [end-4 / illogical-impulse](https://github.com/end-4/dots-hyprland) desktop in arterial blood red.

![ASCII Eye preview](assets/preview.png)

*Click the eye in window mode and it slams shut, then reopens wide and bloodshot.*

![Bloodshot state](assets/bloodshot.png)

## Highlights

- Almond-shaped lids, a textured blood-red iris, a dilating slit pupil, a wet corneal highlight and branching procedural veins — drawn live as a grid of monospace characters.
- Gaze follows the cursor with easing and a slight lag; the iris foreshortens when looking sideways.
- Pupil dilates as the cursor approaches and contracts as it flees.
- Irregular blinking, double blinks, tiny involuntary gaze and eyelid twitches.
- If the pointer stays still for 2.7 seconds, the eye slowly turns to stare straight at you.
- Clicking the eye in window mode snaps it shut, holds it closed, then reopens it wide (1.21×) and bloodshot.
- **Global pointer tracking:** X11 `XQueryPointer` on X11, `hyprctl cursorpos` on Hyprland. Other Wayland compositors fall back to window-local tracking and show a notice saying so.
- **Uncapped window, capped wallpaper:** `./ascii-eye` runs its window loop without a frame limiter and shows a top-right FPS counter (on by default, `F` toggles it). `./ascii-eye --wallpaper` keeps the hard 60 FPS ceiling (59.95 FPS publish pacing + compositor vsync). No busy-waiting in either mode.
- **One binary:** the eye engine, embedded Liberation fonts, SDL2 window frontend and the wallpaper layer-shell helper are all inside `ascii-eye` (about 1.6 MB). Nothing in the hot path is interpreted or Python.
- **No orange:** the eye, veins, lids and highlight halo stay in the red / crimson / maroon family; the sclera is cold, sickly bone-white with a rose flush.

## Performance

The Rust rewrite replaces per-cell Python blits with direct `u32` framebuffer writes and pre-rendered `(character, colour)` glyph tiles copied straight into the frame buffer. On the development machine (eDP-1 1920×1080 @ 60.02 Hz, Hyprland 0.57.2, Rust 1.100):

| Mode | Result | Eye draw time |
| --- | --- | --- |
| Window, Hyprland (uncapped) | ~200–215 FPS measured; top-right counter reads the 250 ms wall-clock average | ~1.5–1.7 ms per 1120×720 frame |
| Window, X11 (Xvfb, uncapped) | ~116–118 FPS (software display path) | ~1.3 ms per 1120×720 frame |
| Wallpaper, 1920×1080 (capped) | ≈59.0 FPS steady (pacing 59.95, hard 60 ceiling) | ~4.0–4.5 ms per frame, zero-copy shared memory |

Window mode is deliberately uncapped now, so its frame rate depends on the compositor, display and GPU upload path; the wallpaper renderer remains capped below 60 FPS. The legacy Python implementation measured 6–10 ms of eye drawing and ran through SDL/pygame + Python; it is kept in the repo for reference and as a fallback, but the Rust binary is the primary implementation.

## Requirements

| What | Needs |
| --- | --- |
| Build | Stable Rust toolchain (tested 1.100, edition 2021), Cargo, `pkg-config`, SDL2 development files. For the embedded wallpaper helper: `gcc`, `wayland-scanner`, `wayland-client` headers and `wayland-protocols` at build time (if absent, the build still succeeds and window mode works; `--wallpaper` then needs a separate `./layerhost` binary). |
| Window runtime | Linux with SDL2 (Wayland or X11/XWayland); `libX11` for X11 global tracking; `hyprctl` on Hyprland. |
| Wallpaper runtime | Hyprland and `jq` for the launcher. |
| Optional end-4 theme | An end-4 / illogical-impulse Quickshell setup (`qs -c ii`), `matugen` 4.x, `jq`, `gsettings`, and end-4's scripts under `~/.config/quickshell/ii/scripts/colors/` (Python `uv` + its venv are only needed for this optional helper). |

On Arch-based systems (Arch, Artix, CachyOS, …):

```bash
sudo pacman -S --needed rust cargo sdl2 pkgconf gcc wayland wayland-protocols jq libx11
# only for the optional end-4 theme applier:
sudo pacman -S --needed python uv
```

No Rust toolchain? `rustup` works as well; any recent stable Rust is fine.

## Build and run the eye binary

```bash
git clone https://github.com/etokiyra/ascii-eye.git
cd ascii-eye

./build.sh
./ascii-eye
```

`./build.sh` runs `cargo build --release` and copies the single executable to `./ascii-eye`. You can also call `cargo build --release` directly; the binary is then at `target/release/ascii-eye`.

### Controls

| Input | Action |
| --- | --- |
| Move the mouse | The eye follows the pointer across the desktop where a global backend is available. |
| Left-click inside the eye | Snap shut, hold, reopen wide and bloodshot. |
| `F` | Toggle the top-right FPS counter (visible by default). |
| `F11` | Toggle fullscreen. |
| `Esc` | Quit. |
| Resize the window | The ASCII grid rescales and the glyph atlas is cached by `(character, colour)`. |

On Hyprland, the window follows your compositor rules and may open tiled or floating; the layout adapts to whatever geometry it gets. Float it (or add a window rule) if you want a wide window.

Useful extra modes:

```bash
./ascii-eye --selftest                      # headless palette, render, simulation checks
./ascii-eye --snapshot eye.ppm --state normal --size 1280x800
./ascii-eye --snapshot eye.ppm --state bloodshot
./ascii-eye --snapshot eye.ppm --state closed
ASCII_EYE_FPS_DEBUG=1 ./ascii-eye           # per-5s FPS / eye-draw stats on stderr
./ascii-eye --help
```

`--snapshot` writes a plain PPM image (no SDL window needed).

## Interactive wallpaper on Hyprland

The same binary has a native wallpaper mode:

```bash
./ascii-eye --wallpaper
```

It renders each frame off-screen with the same eye engine, writes it zero-copy into a triple-buffered shared-memory slot and publishes it through `layerhost` on the background layer as namespace `ascii-eye:wallpaper`. `layerhost` is the small C/wlroots helper (`layerhost.c`) compiled by `build.rs` and **embedded inside the binary**; at runtime it is written to `$XDG_RUNTIME_DIR/ascii-eye-layerhost-<pid>` and spawned once per monitor. There is no Python, no GTK/Qt scene graph and no compositor-side copy in the hot path.

### Start, control, autostart

`./ascii_eye_wallpaper.sh` is the small process manager for the wallpaper (it prefers the Rust binary and falls back to the legacy Python renderer if no binary was built):

```bash
./build.sh                       # build ./ascii-eye (embeds layerhost)
./ascii_eye_wallpaper.sh start
./ascii_eye_wallpaper.sh status
./ascii_eye_wallpaper.sh restart
./ascii_eye_wallpaper.sh stop
./ascii_eye_wallpaper.sh toggle
ASCII_EYE_WALLPAPER_DEBUG=1 ./ascii_eye_wallpaper.sh restart   # per-5s stats in wallpaper.log
```

`start` stops any running `mpvpaper` video wallpaper (immediately and again 1.5 s later to beat end-4's login restore script), clears stale helper/shm state, points end-4's Quickshell background at the transparent placeholder when that config exists, and launches the daemon. Logs go to `~/.local/state/ascii_eye/wallpaper.log`.

**Autostart** — add this inside `hl.on("hyprland.start", function () ... end)` in `~/.config/hypr/custom/execs.lua` (adjust the path if you cloned elsewhere):

```lua
hl.exec_cmd("$HOME/ascii-eye/ascii_eye_wallpaper.sh start >/dev/null 2>&1")
```

### How the wallpaper behaves

- The eye follows the global pointer through an adaptive background `hyprctl cursorpos` poller (about 29 Hz while moving, about 13 Hz while still); the spring simulation smooths between samples.
- **60 FPS ceiling:** the render loop waits for each commit acknowledgement, renders the next frame, then publishes no faster than 59.95 FPS. The helper only commits on compositor frame callbacks. On the tested 60.02 Hz panel this settled at ≈59.0 FPS; it never runs uncapped.
- **Power saving:** when a monitor's active workspace has a fullscreen window (`hyprctl workspaces -j` reports `hasfullscreen: true`), that monitor's surface stops publishing entirely until fullscreen ends. No frames are committed while paused.
- **Pointer clicks** are not delivered to the wallpaper layer — normal windows always sit above it. The wallpaper reacts to gaze, blinking, twitching, pupil dilation and the idle stare; the click-to-slam-shut reaction is a window-mode feature.
- **Multi-monitor:** one surface thread and one embedded helper per Hyprland monitor. Pointer-to-monitor mapping assumes scale-1 logical coordinates, which is the tested 1920×1080 setup; mixed-DPI setups are not yet verified.
- Without end-4, simply run `./ascii-eye --wallpaper` (or the launcher). The launcher only edits `~/.config/illogical-impulse/config.json` when that file exists, so the eye can still sit on the background layer of a plain Hyprland session (remove other wallpapers if they cover it).

### Files the wallpaper touches

| Path | Purpose |
| --- | --- |
| `~/.local/state/ascii_eye/wallpaper.log` | daemon + helper log |
| `$XDG_RUNTIME_DIR/ascii_eye_wallpaper.pid` | pid file (runtime dir) |
| `$XDG_RUNTIME_DIR/ascii-eye-rust-<pid>-<n>.shm` | triple-buffered shared framebuffer (removed on stop) |
| `$XDG_RUNTIME_DIR/ascii-eye-layerhost-<pid>` | embedded helper extracted for this run (removed on stop) |
| `~/.config/illogical-impulse/config.json` | end-4 only: background path switched to the transparent placeholder |

## Blood-red theme for end-4 / Hyprland

`ascii_eye_theme.py` imports an exact eye-derived Material role table into Matugen, then lets the normal end-4 helpers regenerate the theme:

- Quickshell `colors.json` (survives shell reloads and is watched live by `MaterialThemeLoader`)
- Hyprland border/background colours (`~/.config/hypr/hyprland/colors.lua`)
- Hyprlock colours, fuzzel theme, GTK3/GTK4 CSS, KDE seed colour
- end-4 `material_colors.scss`, terminal palette, kitty/terminal colour application, and Qt/KDE colours

```bash
python3 ascii_eye_theme.py                 # apply everything and reload Hyprland
python3 ascii_eye_theme.py --no-reload     # skip `hyprctl reload`
python3 ascii_eye_theme.py --skip-kde      # do not touch Qt/KDE colours
python3 ascii_eye_theme.py --print-palette # print the dark role table as JSON
```

The palette is built from the eye itself:

| Role | Colour | Source |
| --- | --- | --- |
| Background / surface | `#060203` | the eye's black canvas, warmed a hair toward maroon |
| Surface containers | `#100608` → `#2f181e` | layered dried-blood darks |
| Primary | `#ff4650` | hot arterial iris / vein red |
| Primary container | `#7c0815` | deep blood red |
| Secondary | `#e6a3a2` | washed-out rose of the inflamed sclera |
| Tertiary | `#f0e8d6` | sickly bone-white sclera highlight |
| Outline | `#a17a7d` | dried rose |
| Matugen seed / accent | `#c8141c` | arterial blood red between iris and vein tones |

The script pins `appearance.palette.accentColor = "#c8141c"` and `type = "scheme-content"` in `~/.config/illogical-impulse/config.json` so a light/dark toggle through end-4 keeps the red accent. The first pre-change `config.json` is copied to `~/.local/state/ascii_eye/backup/config.json.before-ascii-eye`.

> **end-4 caveat:** choosing a new image or video wallpaper from end-4's own picker runs `switchwall.sh`, starts `mpvpaper` and overwrites the Matugen palette with colours derived from that wallpaper. To leave the eye setup, stop the eye wallpaper first (`./ascii_eye_wallpaper.sh stop`) and pick another wallpaper. To return, run `python3 ascii_eye_theme.py` and `./ascii_eye_wallpaper.sh start`.

The theme script expects the standard end-4 paths (`~/.config/quickshell/ii`, `~/.config/matugen`, `~/.config/illogical-impulse`). It is a personal-rice integration, not a generic desktop theme installer.

## Project layout

```text
Cargo.toml, Cargo.lock, build.rs      Rust project; build.rs compiles and embeds layerhost
build.sh                              cargo build --release + copy to ./ascii-eye
src/main.rs                           CLI, --selftest, --snapshot
src/eye.rs                            palette, veins, layout, simulation, renderer
src/font.rs                           embedded Liberation font rasterizer + glyph tiles
src/window.rs                         SDL2 window (uncapped), HUD + top-right FPS counter
src/pointer.rs                        Hyprland / X11 global pointer pollers + pause watcher
src/wallpaper.rs                      layer-shell wallpaper renderer using the embedded helper
layerhost.c                           tiny wlr-layer-shell shared-memory helper (C)
wlr-layer-shell-unstable-v1.xml       vendored protocol definition
ascii_eye_wallpaper.sh                start / stop / restart / status / toggle
ascii_eye_theme.py                    end-4 / Hyprland / GTK theme applier
assets/preview.png, bloodshot.png     README renders
assets/fonts/                         Liberation Mono/Sans (SIL OFL 1.1) + LICENSE
wallpaper_placeholder_transparent.png transparent 1x1 placeholder for quickshell:background

# Legacy Python implementation and its tests (kept for reference / fallback):
ascii_eye.py, ascii_eye_wallpaper.py, build_layerhost.sh, tests/smoke_test.py
```

Rust build outputs (`target/`, `./ascii-eye`), legacy helper outputs (`layerhost`, generated protocol files), `.venv/`, caches and logs are git-ignored. After a fresh clone, `./build.sh` needs network access once for Cargo crates.

## Tests

```bash
./ascii-eye --selftest
```

The Rust self-test needs no display or compositor. It checks the red-family palette invariants, layout size, glyph tile cache dimensions, closed/narrow/normal/wide render paths, pupil approach/flee response, idle stare, the full click sequence and blink frequency, and prints a summary such as:

```text
OK palette=57 colours, grid=138x49, cells=3900, closed=265, cached=912, near=0.92, far=0.23, blood_after=0.46, blinks=15
ALL RUST CORE SELF-TESTS PASSED
```

The legacy Python smoke suite still passes too:

```bash
.venv/bin/python tests/smoke_test.py
```

## Verified environment

- Rust 1.100.0, Cargo 1.100.0, SDL2 2.32.76, gcc 16.2.1, Hyprland 0.57.2, Quickshell end-4 (`qs -c ii`)
- eDP-1 at 1920×1080, 60.02 Hz, scale 1; binary `ascii-eye` 0.2.0, ~1.6 MB
- `--selftest` passes. Uncapped window mode tested live on Hyprland (pointer = Hyprland global): 197–216 FPS over 5 s windows, ~1.5 ms eye draw, top-right counter averaged 250 ms windows; under Xvfb (pointer = X11 global): ~116–118 FPS, ~1.3 ms draw. Wallpaper mode tested live with `ascii-eye:wallpaper` at 1920×1080 on the background layer and re-checked after the window uncap: 58.6 FPS steady, still below its 60 FPS ceiling.
- `py_compile`/`ruff --select F,E9` still clean for the Python helper/legacy files; `cargo build --release` warning-free
- The fullscreen-pause logic is covered by synthetic Hyprland-data tests and mirrors the Python implementation; it has not been hand-verified against a real fullscreen game/video window.

## Limitations

- Other Wayland compositors (Sway, GNOME, KDE, River, …) get **window-local** pointer tracking, with a HUD notice; the wallpaper is Hyprland-only because it is built on `wlr-layer-shell` + `hyprctl`.
- Pointer mapping in wallpaper mode assumes scale-1 logical coordinates. Mixed-DPI multi-monitor setups are not verified yet.
- The wallpaper does not receive mouse clicks; only window mode has the click reaction.
- The binary links dynamically to the system SDL2 and libc; it is one executable file, not a static musl build. `--wallpaper` additionally extracts its embedded helper to `$XDG_RUNTIME_DIR` because a layer-shell client needs a separate Wayland connection per process.
- The eye is software-rendered into a framebuffer; GPU use is limited to presenting the window texture or compositing the wallpaper surface. Window mode is uncapped and can use noticeable CPU/GPU while it runs; wallpaper mode stays capped below 60 FPS and pauses under fullscreen windows.

## Uninstall / revert

```bash
cd ~/ascii-eye
./ascii_eye_wallpaper.sh stop
```

1. Remove the `ascii_eye_wallpaper.sh start` line from `~/.config/hypr/custom/execs.lua`.
2. Pick another wallpaper in end-4's wallpaper picker (this restores its Matugen/`mpvpaper` flow), or restore from `~/.local/state/ascii_eye/backup/` if present.
3. Delete the repository directory (and optionally `~/.config/matugen/ascii_eye.json` and `~/.local/state/ascii_eye/`).

## License

[The Unlicense](LICENSE) — public domain. The embedded Liberation fonts are under the SIL Open Font License 1.1 (`assets/fonts/LICENSE`).
