#!/bin/sh
# Second Wayland compositor (#120): headless Weston (pixman renderer), the
# prototype, two screenshots through weston-screenshooter (needs --debug).
# No input is sent. Usage: run-weston.sh <prototype binary> <output folder> [prototype flags]
set -u
BIN=$1; OUT=$2; shift 2
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
export XDG_RUNTIME_DIR="$OUT/rt"
mkdir -p "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
weston --backend=headless --renderer=pixman --width=1400 --height=900 --socket=wayland-w --debug --idle-time=0 >"$OUT/weston.log" 2>&1 &
sleep 2
export WAYLAND_DISPLAY=wayland-w
unset DISPLAY
GDK_BACKEND=wayland "$BIN" --secs 14 --capture-at 6 --resize-at 10 --out "$OUT" "$@" >"$OUT/run.log" 2>&1 &
sleep 7
(cd "$OUT" && weston-screenshooter)
sleep 5
(cd "$OUT" && weston-screenshooter)
sleep 4
pkill -x weston
i=1
for f in "$OUT"/wayland-screenshot-*.png; do [ -e "$f" ] || continue; mv "$f" "$OUT/weston-$i.png"; i=$((i+1)); done
