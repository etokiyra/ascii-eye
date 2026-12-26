#!/usr/bin/env python3
"""Apply the ASCII Eye 'arterial blood' palette to the end-4 / Hyprland desktop.

The palette is derived from the eye itself: near-black venous backgrounds,
bright arterial-red primary, dried-rose secondary, sickly bone-white tertiary
and deep-wine surfaces.  Matugen renders all configured templates (Quickshell
colors.json, Hyprland colors, GTK, fuzzel, hyprlock, KDE seed) from an imported
exact role table, then the end-4 helpers refresh terminals and Qt/KDE apps.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import time

HOME = os.path.expanduser("~")
SEED = "#c8141c"  # arterial blood red, between eye iris #d60a1c and vein #c40a18

MATUGEN = os.path.join(HOME, ".config/matugen")
MATUGEN_CONFIG = os.path.join(MATUGEN, "config.toml")
IMPORT_PATH = os.path.join(MATUGEN, "ascii_eye.json")
QS_ROOT = os.path.join(HOME, ".config/quickshell/ii")
SHELL_CONFIG = os.path.join(HOME, ".config/illogical-impulse/config.json")
QS_STATE = os.path.join(HOME, ".local/state/quickshell/user/generated")
II_VENV = os.environ.get(
    "ILLOGICAL_IMPULSE_VIRTUAL_ENV", os.path.join(HOME, ".local/state/quickshell/.venv")
)
STATE_HOME = os.environ.get("XDG_STATE_HOME", os.path.join(HOME, ".local/state"))
BACKUP_DIR = os.path.join(STATE_HOME, "ascii_eye", "backup")


def backup_once(path, label):
    """Keep the first pre-ASCII-Eye copy of a file so a run is reversible."""
    if not os.path.isfile(path):
        return
    try:
        os.makedirs(BACKUP_DIR, exist_ok=True)
        destination = os.path.join(BACKUP_DIR, f"{label}.before-ascii-eye")
        if not os.path.exists(destination):
            shutil.copy2(path, destination)
    except OSError:
        pass


def _rgb(hex_color):
    value = hex_color.lstrip("#")
    return tuple(int(value[i : i + 2], 16) for i in (0, 2, 4))


def _hex(rgb):
    return "#%02x%02x%02x" % tuple(max(0, min(255, int(round(c)))) for c in rgb)


def _mix(a, b, t):
    ra, rb = _rgb(a), _rgb(b)
    return _hex(tuple(ra[i] + (rb[i] - ra[i]) * t for i in range(3)))


# ---------------------------------------------------------------------------
# Eye palette -> Material role table (dark is the live theme, light is kept
# valid for GTK4's dark/light template branches and the end-4 light toggle).
# ---------------------------------------------------------------------------

DARK = {
    "background": "#060203",
    "on_background": "#f2e7da",
    "surface": "#060203",
    "surface_dim": "#060203",
    "surface_bright": "#3b2429",
    "surface_container_lowest": "#020000",
    "surface_container_low": "#100608",
    "surface_container": "#17090c",
    "surface_container_high": "#221015",
    "surface_container_highest": "#2f181e",
    "on_surface": "#f2e7da",
    "surface_variant": "#55343a",
    "on_surface_variant": "#d4b8b5",
    "inverse_surface": "#f2e7da",
    "inverse_on_surface": "#2a1418",
    "outline": "#a17a7d",
    "outline_variant": "#4f2c32",
    "primary": "#ff4650",
    "on_primary": "#210004",
    "primary_container": "#7c0815",
    "on_primary_container": "#ffe2de",
    "inverse_primary": "#b00c19",
    "primary_fixed": "#ffd9d7",
    "primary_fixed_dim": "#ffb4b2",
    "on_primary_fixed": "#3a0004",
    "on_primary_fixed_variant": "#8f0d19",
    "secondary": "#e6a3a2",
    "on_secondary": "#3c0f14",
    "secondary_container": "#531922",
    "on_secondary_container": "#ffd9d7",
    "secondary_fixed": "#ffdada",
    "secondary_fixed_dim": "#e6a3a2",
    "on_secondary_fixed": "#2c060b",
    "on_secondary_fixed_variant": "#5e2027",
    "tertiary": "#f0e8d6",
    "on_tertiary": "#2b241a",
    "tertiary_container": "#443a2e",
    "on_tertiary_container": "#f5eddb",
    "tertiary_fixed": "#f2ead8",
    "tertiary_fixed_dim": "#d5cab5",
    "on_tertiary_fixed": "#201a12",
    "on_tertiary_fixed_variant": "#4a4034",
    "error": "#ff8a80",
    "on_error": "#3d0004",
    "error_container": "#6e0f16",
    "on_error_container": "#ffe2de",
    "shadow": "#000000",
    "scrim": "#000000",
    "surface_tint": "#ff4650",
}

LIGHT = {
    "background": "#fff8f5",
    "on_background": "#251416",
    "surface": "#fff8f5",
    "surface_dim": "#ecd6d4",
    "surface_bright": "#fff8f5",
    "surface_container_lowest": "#ffffff",
    "surface_container_low": "#fff0ed",
    "surface_container": "#fae9e6",
    "surface_container_high": "#f4e3e0",
    "surface_container_highest": "#eedddb",
    "on_surface": "#251416",
    "surface_variant": "#f4dada",
    "on_surface_variant": "#594143",
    "inverse_surface": "#3b2b2d",
    "inverse_on_surface": "#ffe8e5",
    "outline": "#8d6f71",
    "outline_variant": "#e2c2c3",
    "primary": "#b51a25",
    "on_primary": "#ffffff",
    "primary_container": "#ffdad7",
    "on_primary_container": "#410007",
    "inverse_primary": "#ffb3b0",
    "primary_fixed": "#ffdad7",
    "primary_fixed_dim": "#ffb3b0",
    "on_primary_fixed": "#410007",
    "on_primary_fixed_variant": "#910d18",
    "secondary": "#8f4b4b",
    "on_secondary": "#ffffff",
    "secondary_container": "#ffdad8",
    "on_secondary_container": "#3a0a0d",
    "secondary_fixed": "#ffdad8",
    "secondary_fixed_dim": "#ffb3b1",
    "on_secondary_fixed": "#3a0a0d",
    "on_secondary_fixed_variant": "#733333",
    "tertiary": "#6a5a43",
    "on_tertiary": "#ffffff",
    "tertiary_container": "#f2e2c6",
    "on_tertiary_container": "#261a08",
    "tertiary_fixed": "#f2e2c6",
    "tertiary_fixed_dim": "#d5c5ab",
    "on_tertiary_fixed": "#261a08",
    "on_tertiary_fixed_variant": "#51452f",
    "error": "#ba1a1a",
    "on_error": "#ffffff",
    "error_container": "#ffdad6",
    "on_error_container": "#410002",
    "shadow": "#000000",
    "scrim": "#000000",
    "surface_tint": "#b51a25",
}


def build_import():
    missing = sorted(set(DARK) ^ set(LIGHT))
    if missing:
        raise RuntimeError(f"palette role mismatch: {missing}")
    colors = {}
    for role in sorted(DARK):
        colors[role] = {
            "default": {"color": DARK[role]},
            "dark": {"color": DARK[role]},
            "light": {"color": LIGHT[role]},
        }
    colors["source_color"] = {
        "default": {"color": SEED},
        "dark": {"color": SEED},
        "light": {"color": SEED},
    }
    return {"colors": colors}


def write_import():
    os.makedirs(MATUGEN, exist_ok=True)
    with open(IMPORT_PATH, "w", encoding="utf-8") as handle:
        json.dump(build_import(), handle, indent=2)
        handle.write("\n")


def run(cmd, *, env=None, timeout=60, capture=False):
    return subprocess.run(
        cmd,
        env=env,
        timeout=timeout,
        text=True,
        capture_output=capture,
    )


def update_shell_config():
    if not os.path.isfile(SHELL_CONFIG):
        return
    backup_once(SHELL_CONFIG, "config.json")
    with open(SHELL_CONFIG, encoding="utf-8") as handle:
        data = json.load(handle)
    appearance = data.setdefault("appearance", {})
    palette = appearance.setdefault("palette", {})
    palette["accentColor"] = SEED
    palette["type"] = "scheme-content"
    tmp = SHELL_CONFIG + ".ascii-eye.tmp"
    with open(tmp, "w", encoding="utf-8") as handle:
        json.dump(data, handle, indent=2)
        handle.write("\n")
    os.replace(tmp, SHELL_CONFIG)


def apply_theme(reload_hyprland=True, skip_kde=False):
    if not os.path.isfile(MATUGEN_CONFIG):
        raise RuntimeError(f"matugen config not found: {MATUGEN_CONFIG}")
    matugen = shutil.which("matugen")
    if not matugen:
        raise RuntimeError("matugen is not installed")
    os.makedirs(QS_STATE, exist_ok=True)
    write_import()

    env = os.environ.copy()
    env["ILLOGICAL_IMPULSE_VIRTUAL_ENV"] = II_VENV

    # 1. Matugen renders every template from the exact imported eye palette.
    print("[theme] matugen: rendering desktop templates from ASCII Eye palette")
    result = run(
        [
            matugen,
            "-m",
            "dark",
            "--config",
            MATUGEN_CONFIG,
            "--import-json",
            IMPORT_PATH,
            "color",
            "hex",
            SEED,
        ],
        env=env,
        timeout=60,
        capture=True,
    )
    if result.returncode != 0:
        raise RuntimeError(f"matugen failed: {result.stderr.strip()[:500]}")

    # 2. Pin the accent in end-4's config so light/dark toggles keep it.
    update_shell_config()

    # 3. End-4 terminal palette generation.
    material_gen = os.path.join(QS_ROOT, "scripts/colors/generate_colors_material.py")
    term_scheme = os.path.join(QS_ROOT, "scripts/colors/terminal/scheme-base.json")
    venv_python = os.path.join(II_VENV, "bin/python3")
    if os.path.isfile(material_gen) and os.path.isfile(venv_python):
        print("[theme] end-4: generating terminal palette")
        args = [
            venv_python,
            material_gen,
            "--color",
            SEED,
            "--mode",
            "dark",
            "--scheme",
            "scheme-content",
            "--termscheme",
            term_scheme,
            "--blend_bg_fg",
            "--cache",
            os.path.join(QS_STATE, "color.txt"),
            "--harmony",
            "0.6",
            "--harmonize_threshold",
            "100",
            "--term_fg_boost",
            "0.35",
        ]
        gen = run(args, env=env, timeout=45, capture=True)
        if gen.returncode == 0 and gen.stdout.strip():
            with open(
                os.path.join(QS_STATE, "material_colors.scss"), "w", encoding="utf-8"
            ) as handle:
                handle.write(gen.stdout)
        else:
            print(
                f"[theme] warning: terminal palette generation failed: {gen.stderr.strip()[:300]}"
            )

    # 4. End-4 applies terminal colours (kitty + terminal escape sequences).
    applycolor = os.path.join(QS_ROOT, "scripts/colors/applycolor.sh")
    if os.path.isfile(applycolor):
        print("[theme] end-4: applying terminal colours")
        try:
            res = run(["bash", applycolor], env=env, timeout=30, capture=True)
            if res.returncode != 0:
                print(f"[theme] warning: applycolor.sh exited {res.returncode}")
        except Exception as exc:
            print(f"[theme] warning: applycolor.sh failed: {exc}")

    # 5. GTK dark preference (matches switchwall pre_process).
    for gsetting in (
        [
            "gsettings",
            "set",
            "org.gnome.desktop.interface",
            "color-scheme",
            "prefer-dark",
        ],
        [
            "gsettings",
            "set",
            "org.gnome.desktop.interface",
            "gtk-theme",
            "adw-gtk3-dark",
        ],
    ):
        if shutil.which(gsetting[0]):
            try:
                run(gsetting, env=env, timeout=10, capture=True)
            except Exception:
                pass

    # 6. KDE / Qt palette using the same arterial seed.
    if not skip_kde:
        wrapper = os.path.join(
            MATUGEN, "templates/kde/kde-material-you-colors-wrapper.sh"
        )
        if os.path.isfile(wrapper):
            print("[theme] end-4: updating Qt/KDE colours")
            try:
                res = run(
                    ["bash", wrapper, "--scheme-variant", "scheme-content"],
                    env=env,
                    timeout=60,
                    capture=True,
                )
                if res.returncode != 0:
                    print(
                        f"[theme] warning: KDE colours wrapper exited {res.returncode}: {res.stderr.strip()[:200]}"
                    )
            except Exception as exc:
                print(f"[theme] warning: KDE colours wrapper failed: {exc}")

    # 7. Reload Hyprland so borders / background colour pick up colors.lua.
    if (
        reload_hyprland
        and shutil.which("hyprctl")
        and os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    ):
        time.sleep(0.25)
        res = run(["hyprctl", "reload"], env=env, timeout=15, capture=True)
        if res.returncode != 0:
            print(
                f"[theme] warning: hyprctl reload exited {res.returncode}: {res.stderr.strip()[:200]}"
            )

    print("[theme] ASCII Eye palette applied")
    print(
        f"[theme] background={DARK['background']} surface={DARK['surface_container']} primary={DARK['primary']} secondary={DARK['secondary']} tertiary={DARK['tertiary']}"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--no-reload", action="store_true", help="do not run hyprctl reload"
    )
    parser.add_argument(
        "--skip-kde", action="store_true", help="skip Qt/KDE colour regeneration"
    )
    parser.add_argument(
        "--print-palette",
        action="store_true",
        help="print the dark palette as JSON and exit",
    )
    args = parser.parse_args()
    if args.print_palette:
        print(json.dumps(DARK, indent=2))
        return 0
    try:
        apply_theme(reload_hyprland=not args.no_reload, skip_kde=args.skip_kde)
    except Exception as exc:
        print(f"[theme] error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
