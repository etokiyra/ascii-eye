#!/usr/bin/env python3
"""Headless smoke tests for the ASCII Eye core.

Run from the repository root:

    .venv/bin/python tests/smoke_test.py

No display, audio, Hyprland or desktop files are touched.
"""

from __future__ import annotations

import os
import sys

os.environ["SDL_VIDEODRIVER"] = "dummy"
os.environ.setdefault("PYGAME_HIDE_SUPPORT_PROMPT", "1")

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)

import pygame  # noqa: E402

import ascii_eye as eye  # noqa: E402

DT = 1.0 / 60.0


def run(sim, px, py, seconds, geom):
    for _ in range(int(round(seconds / DT))):
        sim.update(DT, px, py, True, geom)


def test_palette():
    reds = list(eye.IRIS_IDS) + list(eye.VEIN_IDS) + list(eye.LID_IDS) + [eye.LID_RIM]
    assert len(reds) == 18, len(reds)
    for cid in reds:
        r, g, b = eye.PALETTE[cid]
        # Red/crimson family only: strongly red-dominant and never orange-ish
        # (green must not exceed blue).
        assert r > g * 1.45 and r > b and b >= g, (cid, (r, g, b))
    for cid in eye.SCLERA_GROUPS[-1]:
        r, g, b = eye.PALETTE[cid]
        assert r > g and b >= g, (cid, (r, g, b))
    print(
        f"PASS palette: {len(eye.PALETTE)} colours, 18 red-family eye colours, no orange"
    )


def test_layout_and_atlas():
    layout = eye.EyeLayout(1120, 720)
    atlas = eye.GlyphAtlas(layout.font)
    assert len(layout.cells) > 3000, len(layout.cells)
    assert len(layout.closed_cells) > 200, len(layout.closed_cells)
    assert len(atlas.cache) == len(eye.PALETTE) * len(eye.ALL_CHARS)
    assert all(isinstance(key, tuple) and len(key) == 2 for key in atlas.cache)

    coarse = eye.EyeLayout(1920, 1080, density=0.94)
    fine = eye.EyeLayout(1920, 1080, density=1.0)
    assert len(coarse.cells) < len(fine.cells)
    print(
        f"PASS layout/atlas: {len(layout.cells)} cells, {len(layout.closed_cells)} seam cells, "
        f"{len(atlas.cache)} cached glyphs (char, colour)"
    )
    return layout, atlas


def test_render(layout, atlas):
    surface = pygame.Surface((layout.width, layout.height))
    sim = eye.EyeSim(seed=11)
    for open_eff in (0.0, 0.05, 0.4, 1.0, 1.21):
        surface.fill(eye.BLACK)
        sim.open_eff = open_eff
        eye.draw_eye(surface, layout, atlas, sim)
    print("PASS render: closed, narrow, normal and wide-open states draw without error")


def test_pupil_and_gaze():
    layout = eye.EyeLayout(1120, 720)
    geom = (layout.cx, layout.cy, layout.radius)
    x, y = layout.cx, layout.cy

    sim = eye.EyeSim(seed=1)
    run(sim, x, y, 1.3, geom)
    near = sim.dil
    run(sim, x + 2.0 * layout.radius, y, 1.5, geom)
    far = sim.dil
    assert near > 0.85 and far < 0.35 and near - far > 0.5, (near, far)

    sim = eye.EyeSim(seed=1)
    run(sim, x, y, 1.0, geom)
    before = sim.dil
    for i in range(25):
        sim.update(DT, x + (i + 1) * 30, y, True, geom)
    flee_after = sim.dil
    assert flee_after < before - 0.25, (before, flee_after)

    # Pointer stationary to the side: hold, then let the eye turn to stare.
    sim = eye.EyeSim(seed=2)
    far_x = x + 2.0 * layout.radius
    run(sim, far_x, y, 1.2, geom)
    gx_before = sim.gx
    run(sim, far_x, y, 4.8, geom)
    assert abs(gx_before) > 0.8 and abs(sim.gx) < 0.03 and sim.staring, (
        gx_before,
        sim.gx,
        sim.staring,
    )
    print(
        f"PASS pupil/gaze: near {near:.2f}, far {far:.2f}; flee {before:.2f}->{flee_after:.2f}; "
        f"idle stare {gx_before:.2f}->{sim.gx:.3f}"
    )


def test_click_and_blinks():
    layout = eye.EyeLayout(1120, 720)
    geom = (layout.cx, layout.cy, layout.radius)
    x, y = layout.cx, layout.cy

    sim = eye.EyeSim(seed=3)
    run(sim, x, y, 1.0, geom)
    sim.click_eye()
    closed = False
    max_open = 0.0
    reopened_bloodshot = False
    blood_after = 0.0
    for i in range(300):
        sim.update(DT, x, y, True, geom)
        closed |= sim.open_eff <= eye.CLOSED_OPEN
        max_open = max(max_open, sim.open_eff)
        if max_open > 1.15 and sim.blood > 0.7:
            reopened_bloodshot = True
        if i == int(2.5 / DT):
            blood_after = sim.blood
    assert closed and max_open > 1.15 and reopened_bloodshot and blood_after > 0.3
    assert sim.click_t is None

    sim = eye.EyeSim(seed=4)
    full_blinks = 0
    partial_frames = 0
    was_closed = False
    for _ in range(int(45 / DT)):
        sim.update(DT, x, y, True, geom)
        is_closed = sim.open_eff <= eye.CLOSED_OPEN
        if is_closed and not was_closed:
            full_blinks += 1
        was_closed = is_closed
        partial_frames += int(eye.CLOSED_OPEN < sim.open_eff < 0.97)
    assert full_blinks >= 5 and partial_frames > 30, (full_blinks, partial_frames)
    print(
        f"PASS click/blinks: reopen {max_open:.2f}x, blood {blood_after:.2f} after 2.5 s, "
        f"{full_blinks} blinks and {partial_frames} twitch frames in 45 s"
    )


def test_frame_limiter():
    limiter = eye.HardFrameLimiter(60)
    intervals = []
    for _ in range(8):
        intervals.append(limiter.start())
        limiter.wait()
    assert intervals[0] > 0
    assert min(intervals[1:]) >= limiter.period - 1e-4, min(intervals[1:])
    print("PASS frame limiter: no frame interval below 1/60 s")


def test_pointer_fallback():
    ps = eye.PointerSource(
        "wayland",
        {},
        env={"WAYLAND_DISPLAY": "wayland-0", "XDG_SESSION_TYPE": "wayland"},
    )
    try:
        assert ps.mode_label == "window only"
        assert "Wayland" in ps.notice
    finally:
        ps.close()
    print(f"PASS Wayland fallback notice: {ps.notice}")


def main():
    pygame.font.init()
    test_palette()
    layout, atlas = test_layout_and_atlas()
    test_render(layout, atlas)
    test_pupil_and_gaze()
    test_click_and_blinks()
    test_frame_limiter()
    test_pointer_fallback()
    print("ALL SMOKE TESTS PASSED")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
