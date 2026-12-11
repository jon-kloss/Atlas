#!/bin/sh
# Wayland case (#120): headless Sway (pixman renderer, floating window), the
# prototype, two screenshots a second apart (grim), one virtual-pointer click
# at (640, 100) and one on the opaque right panel at (1100, 300) (tools/vclick), and the prototype's own resize.
# Usage: run-wayland.sh <prototype binary> <output folder> <vclick binary> [prototype flags]
set -u
BIN=$1; OUT=$2; VCLICK=$3; shift 3
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
export XDG_RUNTIME_DIR="$OUT/rt"
mkdir -p "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
cat >"$OUT/sway.conf" <<'CONF'
xwayland disable
output HEADLESS-1 resolution 1400x900 position 0 0
default_border none
for_window [title="Atlas Linux layering prototype"] floating enable, move position 0 0
CONF
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman sway -c "$OUT/sway.conf" >"$OUT/sway.log" 2>&1 &
sleep 2
export WAYLAND_DISPLAY=wayland-1
unset DISPLAY
GDK_BACKEND=wayland "$BIN" --secs 16 --capture-at 6 --resize-at 10 --out "$OUT" "$@" >"$OUT/run.log" 2>&1 &
sleep 7
grim "$OUT/wayland-1.png"
sleep 1
grim "$OUT/wayland-2.png"
"$VCLICK" 1400 900 640 100 1100 300
sleep 1
grim "$OUT/wayland-after-click.png"
sleep 3
grim "$OUT/wayland-resized.png"
sleep 5
pkill -x sway
