#!/usr/bin/env bash
# Rebuild the tiny Wayland background-layer helper used by ascii_eye_wallpaper.py.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

WAYLAND_PROTOCOLS_DIR="${WAYLAND_PROTOCOLS_DIR:-/usr/share/wayland-protocols}"
XDG_SHELL_XML="$WAYLAND_PROTOCOLS_DIR/stable/xdg-shell/xdg-shell.xml"
if [ ! -f "$XDG_SHELL_XML" ]; then
    echo "build_layerhost: missing $XDG_SHELL_XML (install wayland-protocols)" >&2
    exit 1
fi

wayland-scanner client-header wlr-layer-shell-unstable-v1.xml wlr-layer-shell-unstable-v1-client-protocol.h
wayland-scanner private-code wlr-layer-shell-unstable-v1.xml wlr-layer-shell-unstable-v1-protocol.c
wayland-scanner client-header "$XDG_SHELL_XML" xdg-shell-client-protocol.h
wayland-scanner private-code "$XDG_SHELL_XML" xdg-shell-protocol.c
gcc -O2 -Wall -Wextra -o layerhost layerhost.c wlr-layer-shell-unstable-v1-protocol.c xdg-shell-protocol.c \
    $(pkg-config --cflags --libs wayland-client)
echo "built $(pwd)/layerhost"
