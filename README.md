# ASCII Eye

A large, uneasy ASCII eye for Linux. It lives in its own resizable pygame-ce window, or as an interactive **Hyprland wallpaper** on the Wayland background layer. The same palette can theme an [end-4 / illogical-impulse](https://github.com/end-4/dots-hyprland) desktop in arterial blood red.

![ASCII Eye preview](assets/preview.png)

*Click the eye in window mode and it slams shut, then reopens wide and bloodshot.*

![Bloodshot state](assets/bloodshot.png)

## Highlights

- Almond-shaped lids, a textured blood-red iris, a dilating slit pupil, a wet corneal highlight and branching procedural veins — all drawn live as a grid of monospace characters.
- Gaze follows the cursor with easing and a slight lag; the iris foreshortens when looking sideways.
- The pupil dilates as the cursor approaches and contracts as it flees.
- Irregular blinking, double blinks, tiny involuntary gaze and eyelid twitches.
- If the pointer stays still for 2.7 seconds, the eye slowly turns to stare straight at you.
- Clicking the eye in window mode snaps it shut, holds it closed, then reopens it wide (1.21×) and bloodshot.
- **Global pointer tracking:** X11 `XQueryPointer` on X11, `hyprctl cursorpos` on Hyprland. Other Wayland compositors fall back to window-local tracking and show a notice saying so.
- **Hard 60 FPS ceiling:** all glyphs are pre-rendered and cached by `(character, colour)`; window mode uses a deadline-based limiter with no catch-up bursts, and wallpaper mode publishes at most every 1/59.95 s and commits on compositor vsync.
- **No orange:** the eye, veins, lids and highlight halo stay in the red / crimson / maroon family; the sclera is cold, sickly bone-white with a rose flush.

## Requirements

| What | Needs |
| --- | --- |
| Window mode | Linux, Python 3.10+, `pygame-ce 2.x` (tested with 2.5.9). X11 global tracking uses `libX11.so.6`; Hyprland global tracking uses `hyprctl`. |
| Wallpaper mode | Hyprland, a clone of this repo with a project `.venv` (see below), plus the native helper dependencies: `gcc`, `pkg-config`/`pkgconf`, `wayland-client` headers, `wayland-scanner`, `wayland-protocols` and `jq`. |
| Theme (optional) | An end-4 / illogical-impulse Quickshell setup (`qs -c ii`), `matugen` 4.x, `jq`, `gsettings` and the end-4 scripts under `~/.config/quickshell/ii/scripts/colors/`. Qt/KDE theming is skipped with `--skip-kde`. |

On Arch-based systems (Arch, Artix, CachyOS, …):

```bash
sudo pacman -S --needed python uv gcc pkgconf wayland wayland-protocols jq libx11
```

`uv` is only used to create the project virtualenv; `python3 -m venv` + `pip` works too.

## Install and run the window eye

```bash
git clone https://github.com/etokiyra/ascii-eye.git
cd ascii-eye

uv venv .venv
uv pip install --python .venv/bin/python pygame-ce

.venv/bin/python ascii_eye.py
```

Without `uv`:

```bash
python3 -m venv .venv
. .venv/bin/activate
pip install pygame-ce
python ascii_eye.py
```

### Controls

| Input | Action |
| --- | --- |
| Move the mouse | The eye follows the pointer across the desktop where a global backend is available. |
| Left-click inside the eye | Snap shut, hold, reopen wide and bloodshot. |
| `F` | Toggle the FPS counter. |
| `F11` | Toggle fullscreen. |
| `Esc` | Quit. |
| Resize the window | The ASCII grid rescales and the glyph atlas is reused when the cell size is unchanged. |

On Hyprland, the window follows your compositor rules and may open tiled or floating; the layout adapts to whatever geometry it gets. On a tiling compositor, float it (or add a window rule) if you want a wide window.

## Interactive wallpaper on Hyprland

The wallpaper is a real layer-shell background client: `ascii_eye_wallpaper.py` renders each frame off-screen with the same eye engine and writes it directly into a triple-buffered shared-memory file. The tiny compiled helper `layerhost` owns the Wayland connection and commits the newest buffer on `wl_surface.frame` callbacks as namespace `ascii-eye:wallpaper` on the background layer. There is no GTK/Qt scene graph, no compositor-side pixel copy and no busy-waiting.

1. **Install and build:**

   ```bash
   cd ascii-eye
   uv venv .venv
   uv pip install --python .venv/bin/python pygame-ce
   ./build_layerhost.sh          # generates the wlroots/xdg protocol files and compiles layerhost
   ```

2. **Start it:**

   ```bash
   ./ascii_eye_wallpaper.sh start
   ./ascii_eye_wallpaper.sh status
   ```

   `start` stops any running `mpvpaper` video wallpaper, clears stale helper/shm state, makes sure end-4's Quickshell background points at the transparent placeholder, and launches the daemon. Logs go to `~/.local/state/ascii_eye/wallpaper.log`.

3. **Control it:**

   ```bash
   ./ascii_eye_wallpaper.sh restart
   ./ascii_eye_wallpaper.sh stop
   ./ascii_eye_wallpaper.sh toggle
   ASCII_EYE_WALLPAPER_DEBUG=1 ./ascii_eye_wallpaper.sh restart   # per-5s FPS / draw stats in the log
   ```

4. **Optional autostart** — add this inside `hl.on("hyprland.start", function () ... end)` in `~/.config/hypr/custom/execs.lua` (adjust the path if you cloned elsewhere):

   ```lua
   hl.exec_cmd("$HOME/ascii-eye/ascii_eye_wallpaper.sh start >/dev/null 2>&1")
   ```

   At login the end-4 video restore script may still spawn `mpvpaper`; the launcher kills it once immediately and once again 1.5 s later, then leaves the eye running.

### How the wallpaper behaves

- The eye follows the global pointer through an adaptive background `hyprctl cursorpos` poller (about 29 Hz while moving, about 13 Hz while still). The spring simulation smooths between samples.
- **60 FPS ceiling:** the render loop waits for each commit acknowledgement, renders the next frame, then publishes no faster than 59.95 FPS. The helper only commits on compositor frame callbacks. On the tested 60.02 Hz panel this settled around 59.3 FPS with ~8–11 ms of eye drawing per 1080p frame; it never runs uncapped.
- **Power saving:** when a monitor's active workspace has a fullscreen window (`hyprctl workspaces -j` reports `hasfullscreen: true`), that monitor's surface stops publishing entirely until fullscreen ends. No frames are committed while paused.
- **Pointer clicks** are not delivered to the wallpaper layer — normal windows always sit above it. The wallpaper reacts to gaze, blinking, twitching, pupil dilation and the idle stare; the click-to-slam-shut reaction is a window-mode feature.
- **Multi-monitor:** one surface thread and one `layerhost` per Hyprland monitor. Pointer-to-monitor mapping assumes scale-1 logical coordinates, which is the tested 1920×1080 setup; mixed-DPI setups are not yet verified.
- Without end-4, simply run the launcher. It only edits `~/.config/illogical-impulse/config.json` when that file exists, so the eye can still sit on the background layer of a plain Hyprland session (remove other wallpapers if they cover it).

### Files the wallpaper touches

| Path | Purpose |
| --- | --- |
| `~/.local/state/ascii_eye/wallpaper.log` | daemon + helper log |
| `$XDG_RUNTIME_DIR/ascii_eye_wallpaper.pid` | pid file (runtime dir) |
| `$XDG_RUNTIME_DIR/ascii_eye_wallpaper_<pid>_<n>.shm` | triple-buffered shared framebuffer (removed on stop) |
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
ascii_eye.py                          core eye engine + standalone pygame window
ascii_eye_wallpaper.py                Hyprland layer-shell wallpaper renderer
ascii_eye_wallpaper.sh                start / stop / restart / status / toggle
ascii_eye_theme.py                    end-4 / Hyprland / GTK theme applier
layerhost.c                           tiny wlr-layer-shell shared-memory host (C)
build_layerhost.sh                    regenerates protocols and compiles layerhost
wlr-layer-shell-unstable-v1.xml       vendored protocol definition
wallpaper_placeholder_transparent.png transparent 1x1 placeholder for quickshell:background
tests/smoke_test.py                   headless checks for palette, layout, simulation, limiter
assets/                               README preview renders
```

Build outputs (`layerhost`, `*-protocol.c`, `*-client-protocol.h`), `.venv/`, caches and logs are git-ignored.

## Tests

```bash
.venv/bin/python tests/smoke_test.py
```

The smoke suite needs no display or compositor. It checks the palette invariants, glyph cache, closed/narrow/normal/wide render paths, pupil approach/flee response, idle stare, click sequence, blink statistics, the hard frame limiter and the other-Wayland fallback notice. A passing run on the development machine reported:

```text
PASS palette: 57 colours, 18 red-family eye colours, no orange
PASS layout/atlas: 3900 cells, 265 seam cells, 912 cached glyphs (char, colour)
PASS render: closed, narrow, normal and wide-open states draw without error
PASS pupil/gaze: near 0.92, far 0.23; flee 0.92->0.41; idle stare 1.00->0.002
PASS click/blinks: reopen 1.21x, blood 0.46 after 2.5 s, 15 blinks and 236 twitch frames in 45 s
PASS frame limiter: no frame interval below 1/60 s
PASS Wayland fallback notice: Wayland: in-window cursor tracking only - this compositor exposes no global pointer
ALL SMOKE TESTS PASSED
```

## Verified environment

- pygame-ce 2.5.9, SDL 2.32.10, Python 3.12.16 (project `.venv`; core also tested earlier on Python 3.14.10)
- Hyprland 0.57.2, Quickshell end-4 (`qs -c ii`), Wayland session, XWayland
- eDP-1 at 1920×1080, 60.02 Hz, scale 1
- Wallpaper debug run: layer `ascii-eye:wallpaper` at 1920×1080 on the background layer; ~59.3 FPS steady; zero-copy shared memory; global pointer samples from `hyprctl`
- Window limiter: minimum frame interval 16.667 ms, never above 60 FPS
- `py_compile` and `ruff --select F,E9` clean on all Python files

The fullscreen-pause logic is unit-tested with synthetic Hyprland data; it has not been hand-verified against a real fullscreen game/video window.

## Limitations

- Other Wayland compositors (Sway, GNOME, KDE, River, …) get **window-local** pointer tracking in window mode, with a HUD notice; the wallpaper itself is Hyprland-only because it is built on `wlr-layer-shell` + `hyprctl`.
- Pointer mapping in wallpaper mode assumes scale-1 logical coordinates. Mixed-DPI multi-monitor setups are not verified yet.
- The wallpaper does not receive mouse clicks; only window mode has the click reaction.
- The eye is software-rendered from cached glyphs (no GPU glyph pipeline); GPU usage is limited to compositing the background surface, and frame output is capped below 60 FPS.

## Uninstall / revert

```bash
cd ~/ascii-eye
./ascii_eye_wallpaper.sh stop
```

1. Remove the `ascii_eye_wallpaper.sh start` line from `~/.config/hypr/custom/execs.lua`.
2. Pick another wallpaper in end-4's wallpaper picker (this restores its Matugen/`mpvpaper` flow), or restore from `~/.local/state/ascii_eye/backup/` if present.
3. Delete the repository directory (and optionally `~/.config/matugen/ascii_eye.json` and `~/.local/state/ascii_eye/`).

## License

[The Unlicense](LICENSE) — public domain. Do whatever you want with it.
