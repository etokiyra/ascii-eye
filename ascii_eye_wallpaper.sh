#!/usr/bin/env bash
# Control the interactive ASCII Eye wallpaper (Hyprland background layer).
# Usage: ascii_eye_wallpaper.sh [start|stop|restart|status|toggle]
set -u

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PY="$DIR/.venv/bin/python"
SCRIPT="$DIR/ascii_eye_wallpaper.py"
BIN=""
if [ -x "$DIR/ascii-eye" ]; then
    BIN="$DIR/ascii-eye"
elif [ -x "$DIR/target/release/ascii-eye" ]; then
    BIN="$DIR/target/release/ascii-eye"
fi
LOG_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/ascii_eye"
RUNTIME="${XDG_RUNTIME_DIR:-/tmp}"
PIDFILE="$RUNTIME/ascii_eye_wallpaper.pid"
LOG="$LOG_DIR/wallpaper.log"
SHELL_CONF="${XDG_CONFIG_HOME:-$HOME/.config}/illogical-impulse/config.json"
PLACEHOLDER="$DIR/wallpaper_placeholder_transparent.png"

mkdir -p "$LOG_DIR" "$RUNTIME"

running_pid() {
    local pid
    [ -f "$PIDFILE" ] || return 1
    pid="$(cat "$PIDFILE" 2>/dev/null || true)"
    [ -n "$pid" ] || return 1
    kill -0 "$pid" 2>/dev/null || return 1
    printf '%s\n' "$pid"
}

ensure_transparent_shell_background() {
    # The dynamic eye lives on the layer below quickshell:background, so that
    # layer must stay an empty transparent image (not a video thumbnail).
    [ -f "$SHELL_CONF" ] && [ -f "$PLACEHOLDER" ] || return 0
    command -v jq >/dev/null 2>&1 || return 0
    local current
    current="$(jq -r '.background.wallpaperPath // empty' "$SHELL_CONF" 2>/dev/null || true)"
    if [ "$current" != "$PLACEHOLDER" ]; then
        jq --arg p "$PLACEHOLDER" \
            '.background.wallpaperPath = $p | .background.thumbnailPath = $p' \
            "$SHELL_CONF" > "$SHELL_CONF.ascii-eye.tmp" \
            && mv "$SHELL_CONF.ascii-eye.tmp" "$SHELL_CONF"
    fi
}

start_wallpaper() {
    local pid
    if pid="$(running_pid)"; then
        echo "ascii-eye wallpaper already running (pid $pid)"
        return 0
    fi
    rm -f "$PIDFILE"
    # Free the background layer from the video wallpaper and stale state.
    pkill -x mpvpaper 2>/dev/null || true
    pkill -x layerhost 2>/dev/null || true
    pkill -f '[a]scii-eye-layerhost-' 2>/dev/null || true
    rm -f "$RUNTIME"/ascii_eye_wallpaper_*.shm "$RUNTIME"/ascii-eye-rust-*.shm
    rm -f "$RUNTIME"/ascii-eye-layerhost-* 2>/dev/null || true
    ensure_transparent_shell_background
    if [ -z "$BIN" ]; then
        # Legacy Python renderer fallback (only used when the Rust binary has
        # not been built yet).
        if [ ! -x "$PY" ] || [ ! -f "$SCRIPT" ]; then
            echo "ascii-eye wallpaper: no binary found (run ./build.sh) and Python fallback is missing" >&2
            return 1
        fi
        if [ ! -x "$DIR/layerhost" ]; then
            echo "ascii-eye wallpaper: layerhost missing, building it..." >&2
            "$DIR/build_layerhost.sh" || return 1
        fi
    fi
    # Keep the log bounded without losing the last run.
    if [ -f "$LOG" ] && [ "$(wc -c < "$LOG" 2>/dev/null || echo 0)" -gt 524288 ]; then
        tail -c 131072 "$LOG" > "$LOG.tmp" && mv "$LOG.tmp" "$LOG"
    fi
    if [ -n "$BIN" ]; then
        nohup "$BIN" --wallpaper >> "$LOG" 2>&1 &
    else
        nohup "$PY" "$SCRIPT" >> "$LOG" 2>&1 &
    fi
    pid=$!
    echo "$pid" > "$PIDFILE"
    sleep 0.5
    if kill -0 "$pid" 2>/dev/null; then
        # At login the default end-4 video restore script may still be spawning
        # mpvpaper a moment after us; reap it so it cannot burn GPU behind the eye.
        ( sleep 1.5; pkill -x mpvpaper 2>/dev/null || true ) >/dev/null 2>&1 &
        echo "ascii-eye wallpaper started (pid $pid)"
        return 0
    fi
    rm -f "$PIDFILE"
    echo "ascii-eye wallpaper failed to start; last log lines:" >&2
    tail -n 8 "$LOG" >&2 || true
    return 1
}

stop_wallpaper() {
    local pid
    if pid="$(running_pid)"; then
        kill -TERM "$pid" 2>/dev/null || true
        for _ in $(seq 1 30); do
            kill -0 "$pid" 2>/dev/null || break
            sleep 0.1
        done
        if kill -0 "$pid" 2>/dev/null; then
            kill -KILL "$pid" 2>/dev/null || true
        fi
        echo "ascii-eye wallpaper stopped"
    else
        echo "ascii-eye wallpaper not running"
    fi
    rm -f "$PIDFILE" "$RUNTIME"/ascii_eye_wallpaper_*.shm "$RUNTIME"/ascii-eye-rust-*.shm
    rm -f "$RUNTIME"/ascii-eye-layerhost-* 2>/dev/null || true
    pkill -x layerhost 2>/dev/null || true
    pkill -f '[a]scii-eye-layerhost-' 2>/dev/null || true
}

status_wallpaper() {
    local pid
    if pid="$(running_pid)"; then
        echo "ascii-eye wallpaper running (pid $pid)"
    else
        echo "ascii-eye wallpaper stopped"
    fi
    hyprctl layers -j 2>/dev/null \
        | jq -r 'to_entries[] | .value.levels | to_entries[] | .value[] | select(.namespace == "ascii-eye:wallpaper") | "layer \(.namespace): \(.w)x\(.h) at (\(.x),\(.y)), pid \(.pid)"' 2>/dev/null || true
}

case "${1:-start}" in
    start) start_wallpaper ;;
    stop) stop_wallpaper ;;
    restart) stop_wallpaper; start_wallpaper ;;
    status) status_wallpaper ;;
    toggle)
        if running_pid >/dev/null; then stop_wallpaper; else start_wallpaper; fi
        ;;
    *)
        echo "usage: $(basename "$0") {start|stop|restart|status|toggle}" >&2
        exit 2
        ;;
esac
