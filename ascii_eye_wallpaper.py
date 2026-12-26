#!/usr/bin/env python3
"""Interactive ASCII Eye wallpaper for Hyprland.

The eye is rendered off-screen with pygame (the same engine as ascii_eye.py),
written straight into a triple-buffered shared-memory file, and presented on
the Wayland background layer by the tiny `layerhost` helper (wlr-layer-shell).
No GTK/Qt scene graph sits in the hot path.

Frame loop:
  * one pending frame at a time, paced to a ceiling of 59.95 FPS (hard 60 cap);
  * publish only after the collision-free shared slot is written;
  * the helper commits on compositor frame callbacks, so updates are vsynced;
  * when a monitor is covered by a fullscreen window, rendering pauses fully;
  * pointer coordinates come from a background `hyprctl cursorpos` poller.
"""

from __future__ import annotations

import json
import mmap
import os
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import threading
import time

# Rendering is off-screen; pygame must never open a window or touch Wayland.
os.environ["SDL_VIDEODRIVER"] = "dummy"
os.environ.setdefault("PYGAME_HIDE_SUPPORT_PROMPT", "1")

import pygame

import ascii_eye as eye

CURSOR_RE = re.compile(r"(-?\d+)\s*,\s*(-?\d+)")
FPS_CEILING = 59.95  # never above 60 on a 60.02 Hz panel either
HEADER_SIZE = 4096
SLOTS = 3
HEADER = struct.Struct(
    "<8I"
)  # ready_seq, ready_slot, busy_mask, committed_seq, host_ready, width, height, reserved
POINTER_ACTIVE = 0.034
POINTER_IDLE = 0.078
HERE = os.path.dirname(os.path.abspath(__file__))


def _log(message):
    print(f"[ascii-eye-wallpaper] {message}", file=sys.stderr, flush=True)


def _hypr_json(hyprctl, *args, timeout=0.7):
    try:
        result = subprocess.run(
            [hyprctl, *args], capture_output=True, text=True, timeout=timeout
        )
        if result.returncode != 0 or not result.stdout:
            return None
        return json.loads(result.stdout)
    except Exception:
        return None


class _HyprCursorWorker(threading.Thread):
    """Background poller for the global Hyprland cursor position."""

    def __init__(self, hyprctl, stop_event, publish):
        super().__init__(daemon=True, name="ascii-eye-wall-cursor")
        self.hyprctl = hyprctl
        self._stop_event = stop_event  # never name this `_stop` (Thread uses it)
        self._publish = publish

    def run(self):
        last_x = None
        last_y = None
        active_until = 0.0
        while not self._stop_event.is_set():
            t0 = time.monotonic()
            try:
                result = subprocess.run(
                    [self.hyprctl, "cursorpos"],
                    capture_output=True,
                    text=True,
                    timeout=0.5,
                )
                match = CURSOR_RE.search(result.stdout or "")
                if match:
                    gx = float(match.group(1))
                    gy = float(match.group(2))
                    now = time.monotonic()
                    if (
                        last_x is None
                        or abs(gx - last_x) > 1.0
                        or abs(gy - last_y) > 1.0
                    ):
                        active_until = now + 1.2
                    last_x, last_y = gx, gy
                    self._publish(gx, gy, now)
            except Exception:
                pass
            interval = (
                POINTER_ACTIVE if time.monotonic() < active_until else POINTER_IDLE
            )
            self._stop_event.wait(max(0.003, interval - (time.monotonic() - t0)))


class _HyprPauseWorker(threading.Thread):
    """Which monitor origins currently have a fullscreen window active?"""

    def __init__(self, hyprctl, stop_event):
        super().__init__(daemon=True, name="ascii-eye-wall-pause")
        self.hyprctl = hyprctl
        self._stop_event = stop_event
        self.paused_xy = frozenset()

    def run(self):
        while not self._stop_event.is_set():
            try:
                monitors = _hypr_json(self.hyprctl, "monitors", "-j")
                workspaces = _hypr_json(self.hyprctl, "workspaces", "-j")
                if isinstance(monitors, list) and isinstance(workspaces, list):
                    fullscreen_ids = {
                        ws.get("id") for ws in workspaces if ws.get("hasfullscreen")
                    }
                    paused = set()
                    for monitor in monitors:
                        active = monitor.get("activeWorkspace") or {}
                        if active.get("id") in fullscreen_ids:
                            paused.add(
                                (
                                    int(round(float(monitor.get("x", 0)))),
                                    int(round(float(monitor.get("y", 0)))),
                                )
                            )
                    self.paused_xy = frozenset(paused)
            except Exception:
                pass
            self._stop_event.wait(0.8)


class WallpaperSurface(threading.Thread):
    """One monitor: helper host + shared framebuffer + per-monitor eye."""

    def __init__(self, index, monitor, helper, app):
        super().__init__(daemon=True, name=f"ascii-eye-wall-{index}")
        self.index = index
        self.monitor = monitor
        self.helper = helper
        self.app = app
        self.name = str(monitor.get("name") or "")
        self.x = int(round(float(monitor.get("x", 0))))
        self.y = int(round(float(monitor.get("y", 0))))
        scale = float(monitor.get("scale", 1.0) or 1.0)
        # Hyprland reports physical pixels; Wayland layout coordinates used by
        # cursorpos are logical pixels.  At scale 1 these are identical.
        self.width = max(2, int(round(float(monitor.get("width", 0)) / scale)))
        self.height = max(2, int(round(float(monitor.get("height", 0)) / scale)))
        self.period = 1.0 / FPS_CEILING
        self.slot_size = self.width * self.height * 4
        self.total_size = HEADER_SIZE + SLOTS * self.slot_size

        runtime = os.environ.get("XDG_RUNTIME_DIR") or "/tmp"
        self.shm_path = os.path.join(
            runtime, f"ascii_eye_wallpaper_{os.getpid()}_{index}.shm"
        )
        self._file_fd = None
        self.mm = None
        self._notify_w = -1
        self._ack_r = -1
        self.proc = None
        self.slot_views = []
        self.slot_surfaces = []
        self.layout = None
        self.atlas = None
        self.sim = None
        self.sequence = 0
        self._pending_seq = None
        self._last_publish = None
        self._slot_cursor = 0
        self.failed = False
        self.draws = 0
        self.eye_seconds = 0.0
        self.wait_seconds = 0.0

    # -- lifecycle ---------------------------------------------------------

    def _setup(self):
        self._file_fd = os.open(
            self.shm_path, os.O_RDWR | os.O_CREAT | os.O_TRUNC, 0o600
        )
        os.ftruncate(self._file_fd, self.total_size)
        self.mm = mmap.mmap(self._file_fd, self.total_size)
        # width/height are written by the renderer; everything else is owned
        # by one side only (ready_* by us, busy/committed/host_ready by host).
        HEADER.pack_into(self.mm, 0, 0, 0, 0, 0, 0, self.width, self.height, 0)

        notify_r, self._notify_w = os.pipe()
        self._ack_r, ack_w = os.pipe()
        os.set_blocking(self._notify_w, False)
        os.set_blocking(self._ack_r, False)
        cmd = [
            self.helper,
            "--shm",
            self.shm_path,
            "--width",
            str(self.width),
            "--height",
            str(self.height),
            "--notify-fd",
            str(notify_r),
            "--ack-fd",
            str(ack_w),
        ]
        if self.name:
            cmd += ["--output", self.name]
        env = os.environ.copy()
        env.setdefault(
            "WAYLAND_DISPLAY", os.environ.get("WAYLAND_DISPLAY", "wayland-1")
        )
        self.proc = subprocess.Popen(
            cmd, pass_fds=(notify_r, ack_w), close_fds=True, env=env
        )
        os.close(notify_r)
        os.close(ack_w)

        deadline = time.monotonic() + 3.0
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(
                    f"layerhost exited early with {self.proc.returncode}"
                )
            if HEADER.unpack_from(self.mm, 0)[4] == 1:  # host_ready
                break
            time.sleep(0.004)
        else:
            raise RuntimeError("layerhost did not configure the layer surface")

        # Zero-copy rendering: wrap each shared-memory slot directly as a BGRA
        # pygame surface.  "BGRA" stores bytes B,G,R,A on little-endian Linux,
        # exactly WL_SHM_FORMAT_XRGB8888's B,G,R,X memory layout (X is ignored).
        base_view = memoryview(self.mm)
        for i in range(SLOTS):
            start = HEADER_SIZE + i * self.slot_size
            slot_view = base_view[start : start + self.slot_size]
            slot_surface = pygame.image.frombuffer(
                slot_view, (self.width, self.height), "BGRA"
            )
            self.slot_views.append(slot_view)
            self.slot_surfaces.append(slot_surface)
        try:
            density = float(os.environ.get("ASCII_EYE_WALLPAPER_DENSITY", "0.94"))
        except ValueError:
            density = 0.94
        self.layout = eye.EyeLayout(
            self.width, self.height, density=max(0.6, min(1.0, density))
        )
        self.atlas = eye.GlyphAtlas(self.layout.font)
        self.sim = eye.EyeSim(seed=0xE7E + self.index * 97)

    def stop(self):
        self.app.stop_event.set()

    def _cleanup(self):
        proc = self.proc
        if proc is not None and proc.poll() is None:
            try:
                proc.terminate()
                proc.wait(timeout=1.5)
            except Exception:
                try:
                    proc.kill()
                    proc.wait(timeout=1.0)
                except Exception:
                    pass
        for fd_name in ("_notify_w", "_ack_r"):
            fd = getattr(self, fd_name)
            if fd >= 0:
                try:
                    os.close(fd)
                except OSError:
                    pass
                setattr(self, fd_name, -1)
        self.slot_surfaces.clear()
        for view in self.slot_views:
            try:
                view.release()
            except Exception:
                pass
        self.slot_views.clear()
        if self.mm is not None:
            try:
                self.mm.close()
            except Exception:
                pass
            self.mm = None
        if self._file_fd is not None:
            try:
                os.close(self._file_fd)
            except OSError:
                pass
            self._file_fd = None
        try:
            os.unlink(self.shm_path)
        except OSError:
            pass

    def run(self):
        try:
            self._setup()
            _log(
                f"monitor {self.index} {self.name or '?'}: {self.width}x{self.height} "
                f"at ({self.x},{self.y}), layer background"
            )
            self._loop()
        except Exception as exc:
            self.failed = True
            _log(f"monitor {self.index} failed: {exc}")
        finally:
            self._cleanup()

    # -- shared-memory handshake ------------------------------------------

    def _header(self):
        return HEADER.unpack_from(self.mm, 0)

    def _pick_slot(self):
        """Return a slot no buffer/helper is using, waiting briefly if needed."""
        deadline = time.monotonic() + 0.25
        while not self.app.stop_event.is_set():
            busy = HEADER.unpack_from(self.mm, 0)[2]
            if self.proc.poll() is not None:
                return None
            for step in range(SLOTS):
                slot = (self._slot_cursor + step) % SLOTS
                if not (busy & (1 << slot)):
                    self._slot_cursor = (slot + 1) % SLOTS
                    return slot
            if time.monotonic() > deadline:
                return None
            time.sleep(0.0005)
        return None

    def _wait_for_ack(self, seq, timeout=0.30):
        """Wait until the helper has committed our pending frame."""
        deadline = time.monotonic() + timeout
        while not self.app.stop_event.is_set():
            if HEADER.unpack_from(self.mm, 0)[3] >= seq:
                return True
            if self.proc.poll() is not None:
                return False
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return False
            try:
                ready, _, _ = select.select([self._ack_r], [], [], min(0.05, remaining))
            except InterruptedError:
                continue
            if ready:
                try:
                    while os.read(self._ack_r, 64):
                        pass
                except (BlockingIOError, OSError):
                    pass
        return False

    def _notify_host(self):
        try:
            os.write(self._notify_w, b"x")
        except (BlockingIOError, OSError):
            pass

    # -- main render/present loop -----------------------------------------

    def _paused(self):
        return (self.x, self.y) in self.app.paused_xy()

    def _loop(self):
        last_render = time.monotonic()
        while not self.app.stop_event.is_set() and self.proc.poll() is None:
            if self._pending_seq is not None:
                t0 = time.monotonic()
                ok = self._wait_for_ack(self._pending_seq)
                self.wait_seconds += time.monotonic() - t0
                if not ok:
                    if self.app.stop_event.is_set():
                        break
                    raise RuntimeError("layerhost did not acknowledge a frame")
                self._pending_seq = None

            if self._paused():
                self._pending_seq = None
                self._last_publish = None
                last_render = time.monotonic()
                time.sleep(0.06)
                continue

            slot = self._pick_slot()
            if slot is None:
                if self.app.stop_event.is_set():
                    break
                raise RuntimeError("no free shared-memory slot")

            now = time.monotonic()
            dt = now - last_render
            last_render = now
            sample = self.app.cursor_sample()
            if sample is not None:
                px = sample[0] - self.x
                py = sample[1] - self.y
            else:
                px = self.width * 0.5
                py = self.height * 0.5
            layout = self.layout
            self.sim.update(dt, px, py, True, (layout.cx, layout.cy, layout.radius))

            t0 = time.perf_counter()
            slot_surface = self.slot_surfaces[slot]
            slot_surface.fill(eye.BLACK)
            eye.draw_eye(slot_surface, layout, self.atlas, self.sim)
            self.eye_seconds += time.perf_counter() - t0

            # Hard publish ceiling.  Waiting here (after rendering, before
            # publishing) keeps frames ready before the next vsync, and the
            # helper cannot commit before we publish.
            if self._last_publish is not None:
                allowed = self._last_publish + self.period
                now = time.monotonic()
                if now < allowed:
                    time.sleep(allowed - now)
            self.sequence += 1
            seq = self.sequence
            struct.pack_into("<I", self.mm, 4, slot)  # ready_slot
            struct.pack_into("<I", self.mm, 0, seq)  # ready_seq (publish last)
            self._notify_host()
            self._last_publish = time.monotonic()
            self._pending_seq = seq
            self.draws += 1


class EyeWallpaperApp:
    def __init__(self):
        self.stop_event = threading.Event()
        self.debug = os.environ.get("ASCII_EYE_WALLPAPER_DEBUG", "") not in ("", "0")
        self._pointer_latest = None
        self.worker = None
        self.pause_worker = None
        self.surfaces = []
        self.hyprctl = (
            shutil.which("hyprctl")
            if os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
            else None
        )
        self.helper = os.path.join(HERE, "layerhost")

    def _publish(self, gx, gy, now):
        self._pointer_latest = (gx, gy, now)

    def cursor_sample(self):
        sample = self._pointer_latest
        if sample is None:
            return None
        if time.monotonic() - sample[2] > 0.35:
            return None
        return sample

    def paused_xy(self):
        return self.pause_worker.paused_xy if self.pause_worker else frozenset()

    def _monitors(self):
        monitors = _hypr_json(self.hyprctl, "monitors", "-j") if self.hyprctl else None
        if not isinstance(monitors, list) or not monitors:
            return []
        result = []
        for monitor in monitors:
            if monitor.get("disabled"):
                continue
            result.append(monitor)
        return result

    def run(self):
        if not os.path.isfile(self.helper) or not os.access(self.helper, os.X_OK):
            _log(f"missing helper binary: {self.helper} (run build_layerhost.sh)")
            return 1
        if not self.hyprctl:
            _log(
                "Hyprland session required (HYPRLAND_INSTANCE_SIGNATURE / hyprctl not found)"
            )
            return 1

        self.worker = _HyprCursorWorker(self.hyprctl, self.stop_event, self._publish)
        self.worker.start()
        self.pause_worker = _HyprPauseWorker(self.hyprctl, self.stop_event)
        self.pause_worker.start()
        _log("pointer tracking: Hyprland global (hyprctl cursorpos)")

        monitors = self._monitors()
        if not monitors:
            _log("no active Hyprland monitors found")
            self.stop_event.set()
            return 1
        for index, monitor in enumerate(monitors):
            self.surfaces.append(WallpaperSurface(index, monitor, self.helper, self))
        for surface in self.surfaces:
            surface.start()

        def on_signal(_signum, _frame):
            self.stop_event.set()

        signal.signal(signal.SIGTERM, on_signal)
        signal.signal(signal.SIGINT, on_signal)

        _log(f"running at hard 60 FPS ceiling (pacing {FPS_CEILING:.2f})")
        stat_start = time.monotonic()
        prev_draws = {s.index: 0 for s in self.surfaces}
        prev_eye = {s.index: 0.0 for s in self.surfaces}
        while not self.stop_event.is_set():
            time.sleep(0.2)
            if not any(s.is_alive() for s in self.surfaces):
                break
            if self.debug:
                wall_now = time.monotonic()
                elapsed = wall_now - stat_start
                if elapsed >= 5.0:
                    parts = []
                    total_draws = 0
                    eye_ms_total = 0.0
                    for s in self.surfaces:
                        draws = s.draws - prev_draws[s.index]
                        total_draws += draws
                        if draws:
                            eye_ms_total += 1000.0 * (s.eye_seconds - prev_eye[s.index])
                        prev_draws[s.index] = s.draws
                        prev_eye[s.index] = s.eye_seconds
                        paused = (s.x, s.y) in self.paused_xy()
                        parts.append(
                            f"{s.name or s.index}:{draws / elapsed:.2f}/s"
                            f"{' paused' if paused else ''}"
                        )
                    denom = max(1, total_draws)
                    sample = self.cursor_sample()
                    _log(
                        f"frames={total_draws / elapsed:.2f}/s "
                        f"eye={eye_ms_total / denom:.2f}ms zero-copy "
                        f"({', '.join(parts)}) pointer={'global' if sample else 'local'}"
                    )
                    stat_start = wall_now
        for s in self.surfaces:
            if s.is_alive():
                s.join(timeout=2.0)
        for s in self.surfaces:
            if s.proc is not None and s.proc.poll() is None:
                try:
                    s.proc.terminate()
                    s.proc.wait(timeout=1.0)
                except Exception:
                    pass
        self.stop_event.set()
        for worker in (self.worker, self.pause_worker):
            if worker is not None and worker.is_alive():
                worker.join(timeout=0.8)
        if all(s.failed for s in self.surfaces) and self.surfaces:
            return 1
        return 0


def main():
    if not os.environ.get("WAYLAND_DISPLAY") or not os.environ.get(
        "HYPRLAND_INSTANCE_SIGNATURE"
    ):
        _log("must be run inside a Hyprland Wayland session")
        return 1
    pygame.font.init()
    app = EyeWallpaperApp()
    code = app.run()
    _log("stopped")
    return code


if __name__ == "__main__":
    raise SystemExit(main())
