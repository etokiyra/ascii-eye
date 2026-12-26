#!/usr/bin/env python3
"""ASCII EYE - a large, uneasy ASCII eye that watches the cursor.

A single-file pygame-ce desktop toy for Linux.  Run with:

    python ascii_eye.py

Controls: F11 fullscreen, F toggles the FPS counter, Esc quits, click the eye.
Pointer tracking: X11 global query (libX11), Hyprland via hyprctl, else local.
"""

from __future__ import annotations

import os

os.environ.setdefault("PYGAME_HIDE_SUPPORT_PROMPT", "1")
os.environ.setdefault("SDL_VIDEO_CENTERED", "1")

import ctypes
import json
import math
import random
import re
import shutil
import subprocess
import sys
import threading
import time

import pygame

# ---------------------------------------------------------------------------
# Constants
# ---------------------------------------------------------------------------

TITLE = "ASCII EYE // IT SEES YOU"
DEFAULT_SIZE = (1120, 720)
FPS_LIMIT = 60
BLACK = (0, 0, 0)

# Geometry is normalized so that one eye-length unit is R pixels, where R is
# half the eye's width.  The eye is 2R wide and 2R / EYE_ASPECT tall.
EYE_ASPECT = 1.90
B_HALF = 1.0 / EYE_ASPECT
LID_EXP = 1.32
IRIS_RADIUS = 0.36
GAZE_X = 0.36
GAZE_Y = 0.20
WIDE_OPEN = 1.21
MAX_OPEN = 1.23
CLOSED_OPEN = 0.03

# Click sequence phases, in seconds.
CLICK_CLOSE = 0.085
CLICK_SHUT = 0.14
CLICK_OPEN = 0.26
CLICK_SETTLE = 0.65

STARE_DELAY = 2.7
BLOOD_TAU = 3.2

# 10-level density ramp, dark -> bright.  Extra glyphs below are only used for
# special marks such as the closed eyelid seam.
RAMP = " .:-=+*#%@"
EXTRA_CHARS = "~|/\\_^"
ALL_CHARS = RAMP + EXTRA_CHARS
RAMP_LEN = len(RAMP)
CH_SPACE, CH_DOT, CH_COLON, CH_DASH, CH_EQ = 0, 1, 2, 3, 4
CH_PLUS, CH_STAR, CH_HASH, CH_PCT, CH_AT = 5, 6, 7, 8, 9
CH_TILDE = RAMP_LEN

MONO_FONT_NAMES = (
    "dejavusansmono,liberationmono,notosansmono,droidsansmono,"
    "freemono,ubuntumono,couriernew,monospace"
)
SANS_FONT_NAMES = "dejavusans,liberationsans,notosans,arial,helvetica"

# ---------------------------------------------------------------------------
# Colour palette.  Every entry in PALETTE is a cached glyph colour.
# ---------------------------------------------------------------------------

PALETTE = []


def _add_color(rgb):
    PALETTE.append(tuple(int(v) for v in rgb))
    return len(PALETTE) - 1


def _blend_rgb(a, b, t):
    return tuple(int(round(a[i] + (b[i] - a[i]) * t)) for i in range(3))


# Sickly, cold bone-white sclera with an olive cast, from shadow to wet
# highlight.  Six bloodshot stages blend toward a raw, bloody rose (not peach).
# Group 0 is the calm eye, group 5 is freshly bloodshot.
_SCLERA_NORMAL = (
    (58, 64, 59),
    (96, 101, 91),
    (142, 146, 130),
    (184, 185, 166),
    (218, 216, 199),
    (240, 238, 225),
)
_SCLERA_BLOOD = (
    (86, 32, 44),
    (146, 58, 74),
    (196, 100, 116),
    (225, 150, 158),
    (242, 190, 193),
    (253, 225, 227),
)
SCLERA_GROUPS = []
for _stage in range(6):
    _t = _stage / 5.0
    SCLERA_GROUPS.append(
        tuple(
            _add_color(_blend_rgb(_SCLERA_NORMAL[j], _SCLERA_BLOOD[j], _t))
            for j in range(6)
        )
    )
SCLERA_GROUPS = tuple(SCLERA_GROUPS)

# Character density -> sclera palette slot.
SCL_PAL_MAP = (0, 0, 1, 2, 2, 3, 4, 4, 5, 5)

# Maroon -> raw blood -> arterial scarlet.  Every vein stays in the red family.
VEIN_IDS = tuple(
    _add_color(c)
    for c in (
        (82, 4, 12),
        (134, 6, 16),
        (196, 10, 24),
        (250, 36, 46),
    )
)

# The iris is a controlled bleed: near-black venous rim, deep blood reds, then
# hot arterial crimson around the pupil.  No orange: green stays below blue so
# the hottest tones read ruby / carmine rather than amber.
IRIS_IDS = tuple(
    _add_color(c)
    for c in (
        (22, 0, 6),
        (46, 0, 9),
        (78, 1, 13),
        (112, 2, 18),
        (148, 4, 22),
        (184, 6, 25),
        (214, 10, 28),
        (236, 22, 36),
        (248, 44, 56),
        (255, 86, 92),
    )
)

# The corneal glint keeps a cool core; its warm halo is rose-white, not cream.
SPEC_WARM = _add_color((255, 226, 222))
SPEC_WET = _add_color((232, 252, 250))
PUPIL_RIM = _add_color((28, 1, 6))
LID_IDS = (
    _add_color((92, 34, 38)),
    _add_color((146, 60, 64)),
    _add_color((198, 100, 102)),
)
# A thin, dark blood-rim traced along whichever lid boundary is currently open.
LID_RIM = _add_color((124, 20, 32))

# ---------------------------------------------------------------------------
# Deterministic noise, used only while laying out a window.
# ---------------------------------------------------------------------------


def _hash01(ix, iy, seed):
    h = (ix * 374761393 + iy * 668265263 + seed * 1442695041) & 0xFFFFFFFF
    h = ((h ^ (h >> 13)) * 1274126177) & 0xFFFFFFFF
    h ^= h >> 16
    return (h & 0xFFFFFF) / 16777215.0


def _value_noise(x, y, seed):
    ix = math.floor(x)
    iy = math.floor(y)
    fx = x - ix
    fy = y - iy
    ux = fx * fx * (3.0 - 2.0 * fx)
    uy = fy * fy * (3.0 - 2.0 * fy)
    a = _hash01(ix, iy, seed)
    b = _hash01(ix + 1, iy, seed)
    c = _hash01(ix, iy + 1, seed)
    d = _hash01(ix + 1, iy + 1, seed)
    return (a * (1.0 - ux) + b * ux) * (1.0 - uy) + (c * (1.0 - ux) + d * ux) * uy


def _fbm(x, y, seed):
    return (
        0.55 * _value_noise(x, y, seed)
        + 0.28 * _value_noise(x * 2.03 + 5.1, y * 2.03 - 1.7, seed + 11)
        + 0.17 * _value_noise(x * 4.10 - 2.3, y * 4.10 + 4.2, seed + 23)
    )


# ---------------------------------------------------------------------------
# Procedural branching veins (generated once, rasterized per window layout).
# ---------------------------------------------------------------------------


def _generate_vein_network(seed, burst):
    """Build branching polylines in normalized eye coordinates."""
    rng = random.Random(seed)
    veins = []
    step = 0.009

    def add_branch(
        u, v, angle, length, depth, strength, thick, branch_prob, max_branches, phase
    ):
        pts = []
        branches = []
        n = max(2, int(length / step))
        for i in range(n):
            frac = i / (n - 1)
            taper = 1.0 - 0.26 * frac * frac
            pts.append((u, v, strength * taper))
            base = 0.0 if u < 0.0 else math.pi
            diff = math.atan2(math.sin(base - angle), math.cos(base - angle))
            angle += (
                0.030 * diff
                + 0.125 * math.sin(i * 0.17 + phase)
                + rng.uniform(-0.16, 0.16)
            )
            au = abs(u)
            if au > 0.985:
                au = 0.985
            h = B_HALF * max(0.0, 1.0 - au * au) ** LID_EXP
            if abs(v) > h * 0.78:
                angle += -0.62 if v > 0.0 else 0.62
            elif i > 2 and abs(v) > h * 0.60:
                angle += -0.11 if v > 0.0 else 0.11
            u += math.cos(angle) * step
            v += math.sin(angle) * step
            if abs(u) > 0.992 or abs(v) > B_HALF * 1.04:
                break
            if (
                depth < 3
                and len(branches) < max_branches
                and 3 < i < n - 3
                and rng.random() < branch_prob
            ):
                side = -1.0 if rng.random() < 0.5 else 1.0
                ba = angle + side * rng.uniform(0.48, 1.05)
                blen = (n - i) * step * rng.uniform(0.40, 0.68)
                if blen > 0.075:
                    bthick = (
                        thick if (burst and thick > 1 and rng.random() < 0.28) else 1
                    )
                    branches.append(
                        (
                            u,
                            v,
                            ba,
                            blen,
                            depth + 1,
                            strength * rng.uniform(0.68, 0.84),
                            bthick,
                        )
                    )
        veins.append((pts, thick))
        for bu, bv, ba, blen, bd, bs, bt in branches:
            add_branch(
                bu,
                bv,
                ba,
                blen,
                bd,
                bs,
                bt,
                branch_prob * 0.86,
                max(1, max_branches - 1),
                phase + rng.uniform(0.5, 2.5),
            )

    def root(u0, v0, angle0, length, strength, thick, prob, max_branches=2):
        add_branch(
            u0,
            v0,
            angle0,
            length,
            0,
            strength,
            thick,
            prob,
            max_branches,
            rng.uniform(0.0, 6.283185),
        )

    if not burst:
        for side in (-1.0, 1.0):
            base = 0.0 if side < 0.0 else math.pi
            for k in range(3):
                u0 = side * rng.uniform(0.925, 0.972)
                h = B_HALF * max(0.0, 1.0 - u0 * u0) ** LID_EXP
                v0 = rng.uniform(-0.60, 0.60) * h
                a0 = base + rng.uniform(-0.52, 0.52)
                root(
                    u0,
                    v0,
                    a0,
                    rng.uniform(0.58, 0.90),
                    0.84 if k == 0 else 0.79,
                    2 if k == 0 else 1,
                    0.072,
                    max_branches=2,
                )
    else:
        for side in (-1.0, 1.0):
            base = 0.0 if side < 0.0 else math.pi
            for k in range(4):
                u0 = side * rng.uniform(0.900, 0.975)
                h = B_HALF * max(0.0, 1.0 - u0 * u0) ** LID_EXP
                v0 = rng.uniform(-0.60, 0.60) * h
                a0 = base + rng.uniform(-0.56, 0.56)
                root(
                    u0,
                    v0,
                    a0,
                    rng.uniform(0.78, 1.12),
                    0.94 if k < 2 else 0.88,
                    2 if k < 2 else 1,
                    0.094,
                    max_branches=3,
                )
            # Veins creeping in from the upper and lower lids.
            for k in range(4):
                u0 = side * rng.uniform(0.30, 0.82)
                h = B_HALF * max(0.0, 1.0 - u0 * u0) ** LID_EXP
                top = k % 2 == 0
                v0 = -h * 0.80 if top else h * 0.80
                toward_y = 1.0 if top else -1.0
                a0 = math.atan2(toward_y, -0.55 * side)
                root(
                    u0,
                    v0,
                    a0,
                    rng.uniform(0.24, 0.46),
                    rng.uniform(0.72, 0.84),
                    1,
                    0.052,
                    max_branches=2,
                )
    return veins


BASE_VEINS = _generate_vein_network(0xE7E1337, burst=False)
BURST_VEINS = _generate_vein_network(0xB100D5, burst=True)


def _rasterize_veins(veins, x0, y0, cell_w, cell_h, cx, cy, radius, ncols, nrows):
    """Stamp normalized vein polylines onto the character grid."""
    field = [[0.0] * ncols for _ in range(nrows)]
    for pts, thick in veins:
        for u, v, s in pts:
            px = cx + u * radius
            py = cy + v * radius
            col = int((px - x0) // cell_w)
            row = int((py - y0) // cell_h)
            if not (0 <= col < ncols and 0 <= row < nrows):
                continue
            if s > field[row][col]:
                field[row][col] = s
            if thick >= 2:
                hval = s * 0.55
                vval = s * 0.40
                if col > 0 and hval > field[row][col - 1]:
                    field[row][col - 1] = hval
                if col + 1 < ncols and hval > field[row][col + 1]:
                    field[row][col + 1] = hval
                if row > 0 and vval > field[row - 1][col]:
                    field[row - 1][col] = vval
                if row + 1 < nrows and vval > field[row + 1][col]:
                    field[row + 1][col] = vval
    return field


# The sclera mottling is expensive noise, so bake it once into a normalized
# lookup grid and bilinearly sample that grid whenever the window is resized.
_SCLERA_GRID = None
_SCLERA_NX, _SCLERA_NY = 112, 76
_SCLERA_VMIN = -(B_HALF * MAX_OPEN + 0.06)
_SCLERA_VMAX = B_HALF * MAX_OPEN + 0.06


def _sclera_lum_grid():
    global _SCLERA_GRID
    if _SCLERA_GRID is not None:
        return _SCLERA_GRID
    nx, ny = _SCLERA_NX, _SCLERA_NY
    vmin, vmax = _SCLERA_VMIN, _SCLERA_VMAX
    grid = []
    for iy in range(ny):
        v = vmin + (vmax - vmin) * (iy + 0.5) / ny
        row = []
        for ix in range(nx):
            u = -1.0 + 2.0 * (ix + 0.5) / nx
            n1 = _fbm(u * 7.3 + 2.1, v * 10.5 - 3.4, 101)
            n2 = _value_noise(u * 31.0, v * 47.0, 233)
            lum = 0.835 + 0.19 * (n1 - 0.5) + 0.055 * (n2 - 0.5)
            lum -= 0.27 * (u * u * 0.74 + 0.10 * abs(u))
            if lum < 0.26:
                lum = 0.26
            elif lum > 0.985:
                lum = 0.985
            row.append(lum)
        grid.append(row)
    _SCLERA_GRID = (grid, nx, ny, vmin, vmax)
    return _SCLERA_GRID


# The iris fibre texture is also independent of window size.  Bake it into a
# square table in normalized iris coordinates so each frame only samples it.
_IRIS_TEX = None
_IRIS_TEX_N = 96
_IRIS_TEX_HALF = _IRIS_TEX_N * 0.5


def _iris_texture_grid():
    global _IRIS_TEX
    if _IRIS_TEX is not None:
        return _IRIS_TEX
    n = _IRIS_TEX_N
    tex = []
    for iy in range(n):
        ny = -1.0 + 2.0 * (iy + 0.5) / n
        row = []
        for ix in range(n):
            nx = -1.0 + 2.0 * (ix + 0.5) / n
            r2 = nx * nx + ny * ny
            if r2 > 1.0:
                row.append(0.0)
                continue
            r = math.sqrt(r2)
            th = math.atan2(ny, nx)
            s1 = math.sin(th * 17.0 + 2.4 * math.sin(th * 3.0 + 0.7) + 7.2 * r)
            s2 = math.sin(th * 39.0 - 12.0 * r + 1.7 * math.sin(th * 5.0 + 1.1))
            s3 = math.sin(th * 7.0 + 3.4 * r + 1.3)
            fib = 0.5 + 0.27 * s1 + 0.14 * s2 + 0.10 * s3
            glow = (1.0 - r) ** 0.62
            hot = math.exp(-(((r - 0.26) * 5.0) ** 2))
            b = 0.20 + 0.68 * glow + 0.20 * hot
            b += (0.36 * fib - 0.18) * (0.48 + 0.52 * (1.0 - r))
            if r > 0.88:
                b *= 1.0 - 0.58 * ((r - 0.88) / 0.12)
            row.append(b)
        tex.append(row)
    _IRIS_TEX = tex
    return tex


# ---------------------------------------------------------------------------
# Fonts, glyph atlas and window layout
# ---------------------------------------------------------------------------


def _make_mono_font(size):
    path = pygame.font.match_font(MONO_FONT_NAMES)
    if not path:
        path = pygame.font.match_font("monospace")
    if path:
        return pygame.font.Font(path, max(6, int(size)))
    return pygame.font.SysFont("monospace", max(6, int(size)))


def _make_sans_font(size):
    path = pygame.font.match_font(SANS_FONT_NAMES)
    if path:
        return pygame.font.Font(path, max(8, int(size)))
    return pygame.font.SysFont("sans", max(8, int(size)))


class GlyphAtlas:
    """Every glyph is rendered once per (character, colour) and cached."""

    def __init__(self, font):
        self.font = font
        self.cache = {}
        self.table = []
        for color_id in range(len(PALETTE)):
            row = []
            for ch in ALL_CHARS:
                row.append(self._glyph(ch, color_id))
            self.table.append(row)

    def _glyph(self, ch, color_id):
        key = (ch, color_id)
        surface = self.cache.get(key)
        if surface is None:
            # A black background gives pygame's faster colour-key blit path;
            # we only ever draw these glyphs onto the black eye canvas.
            surface = self.font.render(ch, True, PALETTE[color_id], BLACK)
            self.cache[key] = surface
        return surface


class EyeLayout:
    """Resolution-dependent grid, normalized cell data, lid rims and closed seam."""

    def __init__(self, width, height, density=1.0):
        self.width = width
        self.height = height
        self.cx = width * 0.5
        self.cy = height * 0.485
        self.radius = max(1.0, min(width * 0.42, height * 0.36 * EYE_ASPECT))

        # density 1.0 is the window-mode grid.  Background-wallpaper views can
        # pass a smaller value for a slightly coarser (faster) glyph grid.
        density = max(0.45, float(density))
        row_target = max(10.0, min(52.0, height / (56.0 * density)))
        font_size = max(8, int(round(row_target / 1.14)))
        self.font = _make_mono_font(font_size)
        self.cell_h = max(1, self.font.get_height())
        self.cell_w = max(1, self.font.size("M")[0])
        self.glyph_key = (font_size, self.cell_w, self.cell_h)

        cw, ch = self.cell_w, self.cell_h
        r = self.radius
        cx, cy = self.cx, self.cy

        top = -B_HALF * MAX_OPEN - 0.018
        bottom = B_HALF * MAX_OPEN + 0.018
        left = -1.018
        right = 1.018
        x_min = cx + left * r
        x_max = cx + right * r
        y_min = cy + top * r
        y_max = cy + bottom * r

        # Anchor the grid to the window origin so characters do not shimmer
        # while the window is being resized.
        col0 = math.floor(x_min / cw)
        row0 = math.floor(y_min / ch)
        x0 = col0 * cw
        y0 = row0 * ch
        ncols = int(math.ceil((x_max - x0) / cw))
        nrows = int(math.ceil((y_max - y0) / ch))
        self.x0, self.y0 = x0, y0
        self.ncols, self.nrows = ncols, nrows

        base_field = _rasterize_veins(
            BASE_VEINS, x0, y0, cw, ch, cx, cy, r, ncols, nrows
        )
        burst_field = _rasterize_veins(
            BURST_VEINS, x0, y0, cw, ch, cx, cy, r, ncols, nrows
        )

        inv_r = 1.0 / r
        lum_grid, lnx, lny, lvmin, lvmax = _sclera_lum_grid()
        inv_lvspan = (lny - 1) / (lvmax - lvmin)
        half_lnx = (lnx - 1) * 0.5
        cells = []
        for row in range(nrows):
            py = y0 + row * ch
            v = (py + ch * 0.5 - cy) * inv_r
            av = abs(v)
            bf = base_field[row]
            brf = burst_field[row]
            gy = (v - lvmin) * inv_lvspan
            if gy < 0.0:
                gy = 0.0
            elif gy > lny - 1.001:
                gy = lny - 1.001
            ry = int(gy)
            ty = gy - ry
            grow0 = lum_grid[ry]
            grow1 = lum_grid[ry + 1]
            for col in range(ncols):
                px = x0 + col * cw
                u = (px + cw * 0.5 - cx) * inv_r
                au = abs(u)
                if au >= 0.999:
                    continue
                one_minus = 1.0 - u * u
                if one_minus <= 0.0:
                    continue
                hb = B_HALF * one_minus**LID_EXP
                if av > hb * MAX_OPEN + 0.004:
                    continue

                # Static, sickly sclera shading: mottled, darker at the canthi.
                gx_n = (u + 1.0) * half_lnx
                if gx_n < 0.0:
                    gx_n = 0.0
                elif gx_n > lnx - 1.001:
                    gx_n = lnx - 1.001
                rx = int(gx_n)
                tx = gx_n - rx
                l0 = grow0[rx] + (grow0[rx + 1] - grow0[rx]) * tx
                l1 = grow1[rx] + (grow1[rx + 1] - grow1[rx]) * tx
                lum = l0 + (l1 - l0) * ty

                cells.append(
                    (
                        px,
                        py,
                        u,
                        v,
                        av,
                        hb,
                        1.0 / hb,
                        lum,
                        bf[col],
                        brf[col],
                    )
                )
        self.cells = cells

        # Closed eyelid seam: a heavy, tapered, blood-red arc three rows deep
        # at its centre, so a slammed-shut eye reads at a glance even during a
        # single blink frame.
        closed = []
        for col in range(ncols):
            px = x0 + col * cw
            u = (px + cw * 0.5 - cx) * inv_r
            au = abs(u)
            if au > 0.975:
                continue
            v_line = B_HALF * (0.050 + 0.105 * (1.0 - u * u))
            target_y = cy + v_line * r
            row = int(round((target_y - ch * 0.5 - y0) / ch))
            if not (0 <= row < nrows):
                continue
            py = y0 + row * ch
            jitter = _hash01(col, 31, 7)
            jitter2 = _hash01(col, 57, 19)
            jitter3 = _hash01(col, 83, 29)

            # Main seam: sparse and dark at the corners, dense and bright in
            # the middle.
            if au > 0.86:
                chi = CH_TILDE if jitter < 0.50 else CH_DASH
                cid = LID_IDS[0]
            elif au > 0.62:
                chi = (
                    CH_EQ if jitter < 0.50 else (CH_PLUS if jitter < 0.82 else CH_STAR)
                )
                cid = LID_IDS[1] if jitter < 0.60 else LID_IDS[0]
            elif au > 0.30:
                chi = (
                    CH_EQ
                    if jitter < 0.35
                    else (
                        CH_PLUS
                        if jitter < 0.65
                        else (CH_STAR if jitter < 0.90 else CH_HASH)
                    )
                )
                cid = LID_IDS[1] if jitter < 0.45 else LID_IDS[2]
            else:
                chi = (
                    CH_HASH if jitter < 0.40 else (CH_PCT if jitter < 0.68 else CH_STAR)
                )
                cid = LID_IDS[2] if jitter < 0.72 else LID_IDS[1]
            closed.append((px, py, chi, cid))

            # Second row: the lower lip of the seam, tapering out.
            if au < 0.74:
                row2 = row + 1
                if row2 < nrows:
                    if au < 0.24:
                        chi2 = (
                            CH_STAR
                            if jitter2 < 0.50
                            else (CH_EQ if jitter2 < 0.82 else CH_PLUS)
                        )
                        cid2 = LID_IDS[2] if jitter2 < 0.38 else LID_IDS[1]
                    elif au < 0.50:
                        chi2 = (
                            CH_PLUS
                            if jitter2 < 0.55
                            else (CH_EQ if jitter2 < 0.85 else CH_STAR)
                        )
                        cid2 = LID_IDS[1] if jitter2 < 0.70 else LID_IDS[0]
                    else:
                        chi2 = CH_EQ if jitter2 < 0.55 else CH_DASH
                        cid2 = LID_IDS[0] if jitter2 < 0.65 else LID_IDS[1]
                    if not (au > 0.64 and jitter2 < 0.40):
                        closed.append((px, y0 + row2 * ch, chi2, cid2))

            # Third row: a short, dark crease under the centre of the lid.
            if au < 0.34:
                row3 = row + 2
                if row3 < nrows:
                    chi3 = CH_EQ if jitter3 < 0.55 else CH_DASH
                    cid3 = LID_IDS[1] if jitter3 < 0.35 else LID_IDS[0]
                    if not (au > 0.26 and jitter3 < 0.40):
                        closed.append((px, y0 + row3 * ch, chi3, cid3))
        self.closed_cells = closed

    def point_in_eye(self, px, py):
        u = (px - self.cx) / self.radius
        if abs(u) >= 1.0:
            return False
        hb = B_HALF * max(0.0, 1.0 - u * u) ** LID_EXP
        v = (py - self.cy) / self.radius
        return abs(v) <= hb * 1.08


# ---------------------------------------------------------------------------
# Simulation: gaze, lids, pupil, blinking and the click reaction
# ---------------------------------------------------------------------------


def _clamp(value, lo, hi):
    if value < lo:
        return lo
    if value > hi:
        return hi
    return value


class EyeSim:
    def __init__(self, seed=0xA5C11):
        self.rng = random.Random(seed)
        self.time = 0.0

        # Gaze in normalized target space: gx, gy in roughly [-1, 1].
        self.gx = 0.0
        self.gy = 0.0
        self.gvx = 0.0
        self.gvy = 0.0
        self.twx = 0.0
        self.twy = 0.0

        self.dil = 0.38
        self.blood = 0.0
        self.click_t = None
        self.open_eff = 1.0
        self.stare = 0.0
        self.staring = False

        self._last_px = None
        self._last_py = None
        self._last_move_t = 0.0
        self._pvx = 0.0
        self._pvy = 0.0

        self._blink_t0 = None
        self._blink_durs = (0.07, 0.04, 0.17)
        self._next_blink = self.rng.uniform(1.1, 2.6)

        self._twitch_t0 = None
        self._twitch_dur = 0.1
        self._twitch_amp = 0.15
        self._next_twitch = self.rng.uniform(0.8, 2.2)

        self._next_gaze_twitch = self.rng.uniform(0.7, 2.2)

    # -- public triggers ---------------------------------------------------

    def click_eye(self):
        """Snap the eye shut; it will reopen wide and bloodshot."""
        self.click_t = 0.0
        self.blood = 1.0
        self._blink_t0 = None
        self._twitch_t0 = None
        self._next_blink = max(self._next_blink, self.time + 2.0)
        # Keep the wide, bloodshot reopen steady for a moment before any
        # involuntary twitch is allowed again.
        self._next_twitch = max(self._next_twitch, self.time + 2.6)
        self._next_gaze_twitch = max(self._next_gaze_twitch, self.time + 0.6)
        # A tiny startled flinch.
        self.gvx += self.rng.uniform(-0.8, 0.8)
        self.gvy += self.rng.uniform(-0.4, 0.4)

    # -- internals ---------------------------------------------------------

    def _start_blink(self):
        close = self.rng.uniform(0.055, 0.085)
        hold = self.rng.uniform(0.025, 0.06)
        reopen = self.rng.uniform(0.13, 0.21)
        self._blink_durs = (close, hold, reopen)
        self._blink_t0 = self.time
        total = close + hold + reopen
        # Roughly one in six blinks is followed by a quick double blink.
        if self.rng.random() < 0.17:
            gap = self.rng.uniform(0.14, 0.24)
        else:
            gap = self.rng.uniform(1.5, 5.2)
        self._next_blink = self.time + total + gap

    # -- per-frame update --------------------------------------------------

    def update(self, dt, px, py, has_pointer, geom):
        dt = _clamp(float(dt), 0.0, 0.05)
        if dt <= 0.0:
            dt = 1.0 / 60.0
        self.time += dt
        cx, cy, radius = geom

        # ---- pointer motion, velocity and idle detection ------------------
        if has_pointer:
            if (
                self._last_px is None
                or abs(px - self._last_px) + abs(py - self._last_py) > 0.6
            ):
                self._last_move_t = self.time
            if self._last_px is None:
                self._last_px = px
                self._last_py = py
            else:
                inst_vx = (px - self._last_px) / dt
                inst_vy = (py - self._last_py) / dt
                if abs(inst_vx) > 20000.0 or abs(inst_vy) > 20000.0:
                    inst_vx = 0.0
                    inst_vy = 0.0
                kv = 1.0 - math.exp(-dt * 14.0)
                self._pvx += (inst_vx - self._pvx) * kv
                self._pvy += (inst_vy - self._pvy) * kv
                self._last_px = px
                self._last_py = py
        else:
            kd = math.exp(-dt * 9.0)
            self._pvx *= kd
            self._pvy *= kd

        idle = (self.time - self._last_move_t) >= STARE_DELAY
        self.staring = idle
        stare_target = 1.0 if idle else 0.0
        ks = 1.0 - math.exp(-dt * (1.6 if idle else 7.0))
        self.stare += (stare_target - self.stare) * ks
        self.stare = _clamp(self.stare, 0.0, 1.0)

        if has_pointer:
            dx = px - cx
            dy = py - cy
            dist = math.hypot(dx, dy)
        else:
            dx = 0.0
            dy = 0.0
            dist = 0.0

        # ---- gaze target ---------------------------------------------------
        if not idle and dist > 1e-4:
            mag = min(1.0, dist / (0.55 * radius))
            tx = dx / dist * mag
            ty = dy / dist * mag
        else:
            tx = 0.0
            ty = 0.0

        # Tiny involuntary gaze twitches.
        if self.time >= self._next_gaze_twitch:
            self._next_gaze_twitch = self.time + self.rng.uniform(0.55, 2.7)
            if not idle:
                amp = self.rng.uniform(0.045, 0.115)
                if self.rng.random() < 0.14:
                    amp *= 1.75
                ang = self.rng.uniform(0.0, 6.283185)
                self.twx += math.cos(ang) * amp
                self.twy += math.sin(ang) * amp * 0.75
        decay = math.exp(-dt * 15.0)
        self.twx *= decay
        self.twy *= decay

        # Easing spring: quick and slightly underdamped while following the
        # cursor, slow and heavy while turning to stare at the viewer.
        if idle:
            omega, zeta, tw_scale = 2.05, 0.92, 0.30
        else:
            omega, zeta, tw_scale = 10.0, 0.80, 1.0
        target_x = tx + self.twx * tw_scale
        target_y = ty + self.twy * tw_scale
        steps = 2 if dt > 0.018 else 1
        hdt = dt / steps
        for _ in range(steps):
            ax = omega * omega * (target_x - self.gx) - 2.0 * zeta * omega * self.gvx
            ay = omega * omega * (target_y - self.gy) - 2.0 * zeta * omega * self.gvy
            self.gvx += ax * hdt
            self.gvy += ay * hdt
            self.gx += self.gvx * hdt
            self.gy += self.gvy * hdt
        if self.gx > 1.12:
            self.gx = 1.12
            self.gvx *= 0.5
        elif self.gx < -1.12:
            self.gx = -1.12
            self.gvx *= 0.5
        if self.gy > 1.12:
            self.gy = 1.12
            self.gvy *= 0.5
        elif self.gy < -1.12:
            self.gy = -1.12
            self.gvy *= 0.5

        # ---- pupil dilation: approach -> widen, flee -> narrow ------------
        if dist > 1e-4:
            prox = 1.0 / (1.0 + (dist / (0.85 * radius)) ** 2)
        else:
            prox = 1.0
        if idle:
            # Staring through the screen at the viewer.
            dil_target = 0.24 + 0.50 * prox
        else:
            radial = 0.0
            if dist > 1.0:
                radial = (dx * self._pvx + dy * self._pvy) / dist
            flee = _clamp(radial / (radius * 1.6), -1.0, 1.0)
            dil_target = 0.10 + 0.82 * prox - 0.085 * flee
        dil_target = _clamp(dil_target, 0.07, 0.97)

        # ---- full click sequence: slam shut, hold, reopen wide ------------
        open_scale = 1.0
        click_active = self.click_t is not None
        if click_active:
            self.click_t += dt
            t = self.click_t
            c1 = CLICK_CLOSE
            c2 = c1 + CLICK_SHUT
            c3 = c2 + CLICK_OPEN
            c4 = c3 + CLICK_SETTLE
            if t < c1:
                p = t / c1
                open_scale = 1.0 - p * p * p
                dil_target = 0.22
            elif t < c2:
                open_scale = 0.0
                dil_target = 0.22
            elif t < c3:
                p = (t - c2) / CLICK_OPEN
                open_scale = WIDE_OPEN * (1.0 - (1.0 - p) ** 3)
                u = (t - c2) / (CLICK_OPEN + CLICK_SETTLE)
                dil_target = max(dil_target, 0.95 - 0.35 * u)
            elif t < c4:
                p = (t - c3) / CLICK_SETTLE
                open_scale = 1.0 + (WIDE_OPEN - 1.0) * (1.0 - p) ** 2
                u = (t - c2) / (CLICK_OPEN + CLICK_SETTLE)
                dil_target = max(dil_target, 0.95 - 0.35 * u)
            else:
                self.click_t = None
                open_scale = 1.0
        self.dil += (dil_target - self.dil) * (1.0 - math.exp(-dt * 5.6))
        self.dil = _clamp(self.dil, 0.06, 0.99)

        # ---- bloodshot decay ----------------------------------------------
        if self.blood > 0.0:
            self.blood *= math.exp(-dt / BLOOD_TAU)
            if self.blood < 0.004:
                self.blood = 0.0

        # ---- eyelids: click sequence, irregular blinks, small twitches -----
        if self.click_t is not None:
            self._blink_t0 = None
            self._twitch_t0 = None
            self.open_eff = _clamp(open_scale, 0.0, MAX_OPEN)
            return

        if self._blink_t0 is None and self.time >= self._next_blink:
            self._start_blink()

        blink_closed = 0.0
        if self._blink_t0 is not None:
            t = self.time - self._blink_t0
            c, h, o = self._blink_durs
            if t < c:
                p = t / c
                blink_closed = p * p * (3.0 - 2.0 * p)
            elif t < c + h:
                blink_closed = 1.0
            elif t < c + h + o:
                p = (t - c - h) / o
                blink_closed = 1.0 - p * p * (3.0 - 2.0 * p)
            else:
                blink_closed = 0.0
                self._blink_t0 = None

        if self._twitch_t0 is None and self.time >= self._next_twitch:
            self._twitch_t0 = self.time
            self._twitch_dur = self.rng.uniform(0.07, 0.14)
            self._twitch_amp = self.rng.uniform(0.10, 0.24)
            self._next_twitch = (
                self.time + self._twitch_dur + self.rng.uniform(0.7, 3.2)
            )
        twitch_closed = 0.0
        if self._twitch_t0 is not None:
            p = (self.time - self._twitch_t0) / self._twitch_dur
            if p >= 1.0:
                self._twitch_t0 = None
            else:
                twitch_closed = self._twitch_amp * math.sin(math.pi * p) ** 2

        wide_bias = 0.028 * self.stare
        self.open_eff = (1.0 + wide_bias) * (1.0 - blink_closed) * (1.0 - twitch_closed)


# ---------------------------------------------------------------------------
# Renderer
# ---------------------------------------------------------------------------


def draw_eye(surface, layout, atlas, sim):
    table = atlas.table
    blit = surface.blit
    time_now = sim.time
    open_eff = sim.open_eff

    # Fully shut: a curved, tapered seam.
    if open_eff <= CLOSED_OPEN:
        for x, y, chi, cid in layout.closed_cells:
            blit(table[cid][chi], (x, y))
        return

    inv_open = 1.0 / open_eff
    gx = sim.gx
    gy = sim.gy
    ox = gx * GAZE_X
    oy = gy * GAZE_Y

    # Foreshortening as the iris looks sideways.
    gx_eff = min(1.08, abs(gx))
    fs = math.sqrt(max(0.30, 1.0 - 0.62 * gx_eff * gx_eff))
    inv_rx = 1.0 / (IRIS_RADIUS * fs)
    inv_ry = 1.0 / IRIS_RADIUS

    dil = sim.dil
    inv_ph = 1.0 / (0.86 + 0.06 * dil)
    hw0 = 0.03 + 0.70 * (dil**1.45)

    blood = sim.blood
    blood_group = int(blood * 5.999) if blood > 0.018 else 0
    if blood_group > 5:
        blood_group = 5
    elif blood_group < 0:
        blood_group = 0
    # Three nearby sclera stages let the flesh blush pinker right around the
    # iris, then fade back into the cold bone-white of the outer eye.
    sclera_pal0 = SCLERA_GROUPS[blood_group]
    sclera_pal1 = SCLERA_GROUPS[blood_group + 1 if blood_group < 5 else 5]
    sclera_pal2 = SCLERA_GROUPS[blood_group + 2 if blood_group < 4 else 5]

    vein0, vein1, vein2, vein3 = VEIN_IDS
    iris_pal = IRIS_IDS
    spec_warm = SPEC_WARM
    spec_wet = SPEC_WET
    pupil_rim = PUPIL_RIM
    lid_rim = LID_RIM
    scl_map = SCL_PAL_MAP

    sin = math.sin
    exp = math.exp
    iris_tex = _iris_texture_grid()
    iris_half = _IRIS_TEX_HALF
    iris_max = _IRIS_TEX_N - 1
    blood_vein_boost = 0.42 * blood
    base_vein_boost = 0.16 * blood
    has_blood = blood > 0.004
    pulse = 0.022 * sin(time_now * 2.3)

    for x, y, u, v, av, hb, inv_hb, base_lum, base_vein, burst_vein in layout.cells:
        if av > hb * open_eff:
            continue

        dx = u - ox
        dy = v - oy
        nx = dx * inv_rx
        ny = dy * inv_ry
        r2 = nx * nx + ny * ny

        if r2 <= 1.0:
            # --- wet corneal highlight (attached to the iris surface) -----
            hx = nx + 0.34
            hy = ny + 0.37
            ex = 0.914 * hx + 0.406 * hy
            ey = -0.406 * hx + 0.914 * hy
            d_main = (ex * ex) / 0.081 + (ey * ey) / 0.017
            spec = 0.0
            if d_main < 1.25:
                spec = exp(-1.35 * d_main)
            gx2 = nx - 0.30
            gy2 = ny - 0.32
            g2 = gx2 * gx2 + gy2 * gy2
            if g2 < 0.0100:
                spec += 0.62 * exp(-g2 / 0.0048)
            if spec > 0.0:
                spec *= 0.94 + 0.06 * sin(time_now * 2.7 + nx * 5.0)
                if spec > 0.56:
                    if spec > 0.84:
                        blit(table[spec_wet][CH_AT], (x, y))
                    else:
                        blit(table[spec_warm][CH_PCT], (x, y))
                    continue

            # --- slit pupil: a tapering vertical lens --------------------
            yp = ny * inv_ph
            if -1.0 < yp < 1.0:
                hw = hw0 * (1.0 - yp * yp) ** 0.72
                an = nx if nx >= 0.0 else -nx
                if an < hw:
                    if an > hw * 0.86:
                        blit(table[pupil_rim][CH_COLON], (x, y))
                    # Otherwise the black window background is the pupil.
                    continue

            # --- textured, burning iris (pre-baked fibre table) ----------
            tx = int((nx + 1.0) * iris_half)
            if tx < 0:
                tx = 0
            elif tx > iris_max:
                tx = iris_max
            ty = int((ny + 1.0) * iris_half)
            if ty < 0:
                ty = 0
            elif ty > iris_max:
                ty = iris_max
            b = iris_tex[ty][tx]
            if spec > 0.20:
                b += (spec - 0.20) * 0.50
            # A hot pupillary ruff: the iris brightens right against whichever
            # slit shape the current dilation produces, then falls off.
            if -1.0 < yp < 1.0:
                gap = an - hw
                if gap < 0.28:
                    ruff = 1.0 - gap / 0.28
                    b += 0.15 * ruff * ruff
            b += pulse * (1.0 - r2)
            if b < 0.015:
                b = 0.015
            elif b > 0.999:
                b = 0.999
            idx = int(b * 10.0)
            if idx < 1:
                idx = 1
            elif idx > 9:
                idx = 9
            blit(table[iris_pal[idx]][idx], (x, y))
            continue

        # --- sclera --------------------------------------------------------
        edge = av * inv_hb * inv_open
        if edge > 1.15:
            edge = 1.15
        # A thin, dark blood-rim along whichever lid edge is currently open.
        if edge > 0.905:
            blit(table[lid_rim][CH_EQ], (x, y))
            continue
        lum = base_lum * (1.0 - 0.40 * edge * edge * edge)
        # The upper lid casts a soft shadow down over the top of the sclera;
        # the lower lid keeps only the thinner edge shading above.
        if v < 0.0 and edge > 0.32:
            lum *= 1.0 - 0.30 * (edge - 0.32) / 0.68
        lvl = int(lum * 8.35 + 0.35)
        if lvl < 1:
            lvl = 1
        elif lvl > 8:
            lvl = 8

        vscore = base_vein
        if base_vein > 0.0:
            vscore = min(1.0, base_vein + base_vein_boost)
        if has_blood:
            bv = burst_vein * blood
            if bv > vscore:
                vscore = bv

        if vscore > 0.27:
            heat = vscore * 0.78 + blood_vein_boost
            if heat < 0.55:
                vc = vein0
            elif heat < 0.82:
                vc = vein1
            elif heat < 1.06:
                vc = vein2
            else:
                vc = vein3
            vl = int(3.0 + vscore * 5.8)
            if vl > 9:
                vl = 9
            blit(table[vc][vl], (x, y))
        else:
            sc = scl_map[lvl]
            if r2 < 1.26:
                blush_pal = sclera_pal2
            elif r2 < 1.56:
                blush_pal = sclera_pal1
            else:
                blush_pal = sclera_pal0
            blit(table[blush_pal[sc]][lvl], (x, y))


class HudRenderer:
    """Small non-ASCII-status HUD (controls, tracker mode, FPS, notices)."""

    def __init__(self, width, height, mode_label, notice):
        self.width = width
        self.height = height
        self.font = _make_sans_font(max(10, min(18, round(height * 0.0165))))
        self.cache = {}
        self.mx = max(8, int(round(width * 0.015)))
        self.my = max(6, int(round(height * 0.015)))
        if width >= 760:
            controls = "F11 fullscreen   F fps   Esc quit   click the eye"
        elif width >= 540:
            controls = "F11 fullscreen   F fps   Esc quit"
        else:
            controls = "F11  F fps  Esc"
        self.controls = self._text(controls, (128, 120, 106))
        show_mode = width >= 520
        self.mode = (
            self._text("tracking: " + mode_label, (108, 114, 102))
            if show_mode
            else None
        )
        self.notice = None
        if notice:
            text = notice.upper()
            surf = self._text(text, (255, 122, 112))
            maxw = max(40, width - self.mx * 2)
            if surf.get_width() > maxw:
                nh = max(8, int(round(surf.get_height() * maxw / surf.get_width())))
                surf = pygame.transform.smoothscale(surf, (maxw, nh))
            self.notice = surf

    def _text(self, text, color):
        key = (text, color)
        surf = self.cache.get(key)
        if surf is None:
            surf = self.font.render(text, True, color)
            self.cache[key] = surf
        return surf

    def fps_surface(self, text):
        return self._text(text, (208, 198, 170))

    def draw(self, surface, show_fps, fps_text):
        w, h = self.width, self.height
        mx, my = self.mx, self.my
        if show_fps and fps_text:
            surface.blit(self.fps_surface(fps_text), (mx, my))
        ch = self.controls.get_height()
        surface.blit(self.controls, (mx, h - my - ch))
        if self.mode is not None:
            mh = self.mode.get_height()
            surface.blit(self.mode, (w - mx - self.mode.get_width(), h - my - mh))
        if self.notice is not None:
            nh = self.notice.get_height()
            ny = h - my - ch - max(6, nh // 2) - nh
            if ny < my:
                ny = my
            surface.blit(self.notice, ((w - self.notice.get_width()) // 2, ny))


# ---------------------------------------------------------------------------
# Global pointer sources (all polling happens off the render thread)
# ---------------------------------------------------------------------------

_X11_ERROR_FUNC = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)


def _x11_quiet_error(_display, _event):
    # A window can briefly disappear while toggling fullscreen; a BadWindow
    # from our background query must never kill the process.
    return 0


_X11_ERROR_CALLBACK = _X11_ERROR_FUNC(_x11_quiet_error)


def _window_xid(wm_info):
    try:
        xid = wm_info.get("window")
        return int(xid) if xid is not None else None
    except Exception:
        return None


class _X11Worker(threading.Thread):
    """Polls XQueryPointer on its own Xlib connection."""

    def __init__(self, xid, stop_event, publish):
        super().__init__(daemon=True, name="ascii-eye-x11")
        self.xid = int(xid)
        # Never call this `_stop`: Thread already has a private `_stop` method.
        self._stop_event = stop_event
        self._publish = publish
        self.ready = threading.Event()
        self.error = None

    def set_window(self, xid):
        self.xid = int(xid) if xid is not None else 0

    def run(self):
        lib = None
        dpy = None
        prev_handler = 0
        try:
            lib = ctypes.CDLL("libX11.so.6")
            c_void_p = ctypes.c_void_p
            c_ulong = ctypes.c_ulong
            c_int = ctypes.c_int
            c_uint = ctypes.c_uint
            lib.XOpenDisplay.argtypes = [ctypes.c_char_p]
            lib.XOpenDisplay.restype = c_void_p
            lib.XCloseDisplay.argtypes = [c_void_p]
            lib.XCloseDisplay.restype = c_int
            lib.XSetErrorHandler.argtypes = [c_void_p]
            lib.XSetErrorHandler.restype = c_void_p
            lib.XQueryPointer.argtypes = [
                c_void_p,
                c_ulong,
                ctypes.POINTER(c_ulong),
                ctypes.POINTER(c_ulong),
                ctypes.POINTER(c_int),
                ctypes.POINTER(c_int),
                ctypes.POINTER(c_int),
                ctypes.POINTER(c_int),
                ctypes.POINTER(c_uint),
            ]
            lib.XQueryPointer.restype = c_int

            dpy = lib.XOpenDisplay(None)
            if not dpy:
                raise RuntimeError("XOpenDisplay(None) failed")
            prev_handler = lib.XSetErrorHandler(
                ctypes.cast(_X11_ERROR_CALLBACK, c_void_p)
            )
            self.ready.set()

            root_ret = c_ulong()
            child_ret = c_ulong()
            root_x = c_int()
            root_y = c_int()
            win_x = c_int()
            win_y = c_int()
            mask = c_uint()
            while not self._stop_event.is_set():
                xid = self.xid
                if xid:
                    ok = lib.XQueryPointer(
                        dpy,
                        c_ulong(xid),
                        ctypes.byref(root_ret),
                        ctypes.byref(child_ret),
                        ctypes.byref(root_x),
                        ctypes.byref(root_y),
                        ctypes.byref(win_x),
                        ctypes.byref(win_y),
                        ctypes.byref(mask),
                    )
                    if ok:
                        self._publish(win_x.value, win_y.value, time.monotonic())
                self._stop_event.wait(0.007)
        except Exception as exc:  # pragma: no cover - depends on host X server
            self.error = exc
            self.ready.set()
        finally:
            if dpy and lib is not None:
                try:
                    if prev_handler:
                        lib.XSetErrorHandler(ctypes.c_void_p(prev_handler))
                    lib.XCloseDisplay(dpy)
                except Exception:
                    pass


_CURSOR_RE = re.compile(r"(-?\d+)\s*,\s*(-?\d+)")


class _HyprlandWorker(threading.Thread):
    """Polls `hyprctl cursorpos`, mapping layout coordinates into the window."""

    def __init__(self, hyprctl, stop_event, publish):
        super().__init__(daemon=True, name="ascii-eye-hyprland")
        self.hyprctl = hyprctl
        # Never call this `_stop`: Thread already has a private `_stop` method.
        self._stop_event = stop_event
        self._publish = publish
        self._force_geom = True

    def refresh_geometry(self):
        self._force_geom = True

    def _find_geometry(self):
        try:
            res = subprocess.run(
                [self.hyprctl, "clients", "-j"],
                capture_output=True,
                text=True,
                timeout=0.9,
            )
            if res.returncode != 0 or not res.stdout:
                return None
            clients = json.loads(res.stdout)
        except Exception:
            return None
        if not isinstance(clients, list):
            return None
        pid = os.getpid()
        exact = []
        by_pid = []
        by_title = []
        for client in clients:
            if not isinstance(client, dict):
                continue
            cpid = client.get("pid")
            title = str(client.get("title") or "")
            if cpid == pid and title == TITLE:
                exact.append(client)
            elif cpid == pid:
                by_pid.append(client)
            elif title == TITLE:
                by_title.append(client)
        chosen = (exact or by_pid or by_title or [None])[0]
        if chosen is None:
            return None
        try:
            at = chosen.get("at") or [0, 0]
            size = chosen.get("size") or [0, 0]
            return (float(at[0]), float(at[1]), float(size[0]), float(size[1]))
        except Exception:
            return None

    def run(self):
        # hyprctl is a short-lived process, so poll briskly while the cursor is
        # actually moving and back off once it has been still for a moment.
        # This keeps the CPU cost of the background poller modest.
        geom = None
        last_geom = -1e9
        last_x = None
        last_y = None
        active_until = 0.0
        while not self._stop_event.is_set():
            t0 = time.monotonic()
            if geom is None or self._force_geom or (t0 - last_geom) > 0.5:
                self._force_geom = False
                found = self._find_geometry()
                if found is not None:
                    geom = found
                last_geom = t0
            if geom is not None:
                try:
                    res = subprocess.run(
                        [self.hyprctl, "cursorpos"],
                        capture_output=True,
                        text=True,
                        timeout=0.5,
                    )
                    match = _CURSOR_RE.search(res.stdout or "")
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
                        self._publish(gx - geom[0], gy - geom[1], now)
                except Exception:
                    pass
            now = time.monotonic()
            interval = 0.034 if now < active_until else 0.078
            self._stop_event.wait(max(0.003, interval - (now - t0)))


WAYLAND_NOTICE = "Wayland: in-window cursor tracking only - this compositor exposes no global pointer"
HYPR_MISSING_NOTICE = (
    "Hyprland: hyprctl not found - cursor tracking is limited to this window"
)
X11_LOCAL_NOTICE = (
    "X11: global pointer unavailable - cursor tracking is limited to this window"
)
GENERIC_LOCAL_NOTICE = (
    "Cursor tracking is limited to this window - no global pointer backend is available"
)


class PointerSource:
    """Selects the best pointer backend and exposes a fresh window-local sample."""

    def __init__(self, driver, wm_info, env=None):
        e = os.environ if env is None else env
        self.driver = driver
        self._latest = None
        self._stop = threading.Event()
        self._worker = None
        self.mode_label = "window only"
        self.notice = ""

        hypr_session = bool(e.get("HYPRLAND_INSTANCE_SIGNATURE"))
        wayland_session = (
            bool(e.get("WAYLAND_DISPLAY"))
            or e.get("XDG_SESSION_TYPE", "").lower() == "wayland"
            or driver.startswith("wayland")
        )

        if hypr_session:
            hyprctl = shutil.which("hyprctl")
            if hyprctl:
                self._worker = _HyprlandWorker(hyprctl, self._stop, self._publish)
                self._worker.start()
                self.mode_label = "Hyprland global"
            else:
                self.notice = HYPR_MISSING_NOTICE
        elif wayland_session:
            # Sway, KDE, GNOME, river, ...: never pretend XWayland is global.
            self.notice = WAYLAND_NOTICE
        elif driver.startswith("x11") or e.get("DISPLAY"):
            self._start_x11(wm_info)
        else:
            self.notice = GENERIC_LOCAL_NOTICE

    def _publish(self, x, y, when):
        self._latest = (float(x), float(y), float(when))

    def _start_x11(self, wm_info):
        xid = _window_xid(wm_info)
        if xid is None:
            self.notice = X11_LOCAL_NOTICE
            return
        worker = _X11Worker(xid, self._stop, self._publish)
        try:
            worker.start()
            worker.ready.wait(0.6)
        except Exception:
            self.notice = X11_LOCAL_NOTICE
            return
        if (
            worker.error is not None
            or not worker.ready.is_set()
            or not worker.is_alive()
        ):
            self.notice = X11_LOCAL_NOTICE
            return
        self._worker = worker
        self.mode_label = "X11 global"

    def get_sample(self, max_age=0.35):
        sample = self._latest
        if sample is None:
            return None
        if time.monotonic() - sample[2] > max_age:
            return None
        return sample

    def update_window(self, wm_info):
        if isinstance(self._worker, _X11Worker):
            xid = _window_xid(wm_info)
            if xid is not None:
                self._worker.set_window(xid)
        elif isinstance(self._worker, _HyprlandWorker):
            self._worker.refresh_geometry()

    def close(self):
        self._stop.set()
        worker = self._worker
        if worker is not None and worker.is_alive():
            worker.join(timeout=0.8)


# ---------------------------------------------------------------------------
# Application
# ---------------------------------------------------------------------------


class HardFrameLimiter:
    """Deadline-based FPS ceiling.

    Frame starts are always at least 1/fps apart.  There is no burst catch-up
    and no busy-wait: a slow frame can only lower the rate, never exceed it.
    """

    def __init__(self, fps=FPS_LIMIT):
        self.period = 1.0 / float(fps)
        self._last_start = None
        self._deadline = 0.0

    def start(self):
        now = time.monotonic()
        dt = self.period if self._last_start is None else now - self._last_start
        self._last_start = now
        self._deadline = now + self.period
        return dt

    def wait(self):
        while True:
            remaining = self._deadline - time.monotonic()
            if remaining <= 0.0:
                return
            time.sleep(remaining)


class EyeApp:
    def __init__(self):
        pygame.init()
        pygame.display.set_caption(TITLE)
        self.screen = pygame.display.set_mode(DEFAULT_SIZE, pygame.RESIZABLE)
        self.sim = EyeSim()
        self.fullscreen = False
        self.windowed_size = DEFAULT_SIZE
        self.show_fps = False
        self.running = True

        self._layout = None
        self._atlas = None
        self._atlas_key = None
        self._hud = None
        self._size = (0, 0)

        self.pointer = PointerSource(
            pygame.display.get_driver(), pygame.display.get_wm_info()
        )
        self._fps_smooth = 0.0
        self._fps_text = ""
        self._fps_next_update = 0.0

        print(
            f"[ascii-eye] pointer tracking: {self.pointer.mode_label}", file=sys.stderr
        )
        if self.pointer.notice:
            print(f"[ascii-eye] {self.pointer.notice}", file=sys.stderr)

        self._rebuild(self.screen.get_size())

    # -- layout / fonts ----------------------------------------------------

    def _rebuild(self, size):
        w, h = int(size[0]), int(size[1])
        if w < 2 or h < 2:
            return
        layout = EyeLayout(w, h)
        if self._atlas is None or layout.glyph_key != self._atlas_key:
            self._atlas = GlyphAtlas(layout.font)
            self._atlas_key = layout.glyph_key
        self._layout = layout
        self._hud = HudRenderer(w, h, self.pointer.mode_label, self.pointer.notice)
        self._size = (w, h)

    # -- window management -------------------------------------------------

    def _refresh_window_handle(self):
        try:
            info = pygame.display.get_wm_info()
        except Exception:
            info = {}
        self.pointer.update_window(info)

    def _toggle_fullscreen(self):
        if not self.fullscreen:
            self.windowed_size = self.screen.get_size()
            try:
                self.screen = pygame.display.set_mode((0, 0), pygame.FULLSCREEN)
                self.fullscreen = True
            except pygame.error as exc:
                print(f"[ascii-eye] fullscreen failed: {exc}", file=sys.stderr)
                return
        else:
            try:
                self.screen = pygame.display.set_mode(
                    self.windowed_size, pygame.RESIZABLE
                )
                self.fullscreen = False
            except pygame.error as exc:
                print(f"[ascii-eye] leaving fullscreen failed: {exc}", file=sys.stderr)
                return
        self._refresh_window_handle()
        self._rebuild(self.screen.get_size())

    def _handle_events(self):
        for event in pygame.event.get():
            if event.type == pygame.QUIT:
                self.running = False
            elif event.type == pygame.KEYDOWN:
                if event.key == pygame.K_ESCAPE:
                    self.running = False
                elif event.key == pygame.K_F11:
                    self._toggle_fullscreen()
                elif event.key == pygame.K_f:
                    self.show_fps = not self.show_fps
                    self._fps_next_update = 0.0
            elif event.type == pygame.VIDEORESIZE and not self.fullscreen:
                nw = max(260, int(event.w))
                nh = max(180, int(event.h))
                try:
                    self.screen = pygame.display.set_mode((nw, nh), pygame.RESIZABLE)
                except pygame.error:
                    pass
            elif event.type == pygame.MOUSEBUTTONDOWN and event.button == 1:
                pos = getattr(event, "pos", None)
                if pos is not None and self._layout is not None:
                    if self._layout.point_in_eye(pos[0], pos[1]):
                        self.sim.click_eye()

    # -- main loop ---------------------------------------------------------

    def _poll_pointer(self):
        sample = self.pointer.get_sample()
        if sample is not None:
            return sample[0], sample[1], True
        # Wayland fallback, or the first frames before the global worker has
        # produced a sample: track the pointer inside the window instead.
        try:
            px, py = pygame.mouse.get_pos()
            return float(px), float(py), True
        except Exception:
            return 0.0, 0.0, False

    def _update_fps(self, dt, real_now):
        if dt > 0.0005:
            fps = 1.0 / dt
            if self._fps_smooth <= 0.0:
                self._fps_smooth = fps
            else:
                self._fps_smooth += (fps - self._fps_smooth) * 0.12
        if self.show_fps and real_now >= self._fps_next_update:
            self._fps_text = f"FPS {self._fps_smooth:5.1f}"
            self._fps_next_update = real_now + 0.12

    def run(self):
        limiter = HardFrameLimiter(FPS_LIMIT)
        try:
            while self.running:
                dt = limiter.start()
                self._handle_events()
                if not self.running:
                    break

                size = self.screen.get_size()
                if size != self._size:
                    self._rebuild(size)

                px, py, has_pointer = self._poll_pointer()
                if self._layout is None:
                    limiter.wait()
                    continue
                geom = (self._layout.cx, self._layout.cy, self._layout.radius)
                self.sim.update(dt, px, py, has_pointer, geom)

                self.screen.fill(BLACK)
                draw_eye(self.screen, self._layout, self._atlas, self.sim)
                self._update_fps(dt, time.monotonic())
                self._hud.draw(self.screen, self.show_fps, self._fps_text)
                pygame.display.flip()
                limiter.wait()
        finally:
            self.pointer.close()
            pygame.quit()


def main():
    app = EyeApp()
    app.run()


if __name__ == "__main__":
    main()
