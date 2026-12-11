#!/bin/sh
# X11 case (#120): Xvfb plus picom (skipped with NO_COMPOSITOR=1), the
# prototype, two screenshots a second apart, one XTEST click at (640, 100),
# one XTEST click on the opaque right panel at (1100, 300), the prototype's own resize, and an XGetImage capture of the window alone.
# Usage: run-x11.sh <prototype binary> <output folder> [prototype flags]
set -u
BIN=$1; OUT=$2; shift 2
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
Xvfb :91 -screen 0 1400x900x24 >"$OUT/xvfb.log" 2>&1 &
sleep 1
if [ -z "${NO_COMPOSITOR:-}" ]; then
  DISPLAY=:91 picom --backend xrender >"$OUT/picom.log" 2>&1 &
fi
sleep 1
DISPLAY=:91 "$BIN" --secs 16 --capture-at 6 --resize-at 10 --out "$OUT" "$@" >"$OUT/run.log" 2>&1 &
sleep 7
DISPLAY=:91 import -window root "$OUT/x11-1.png"
sleep 1
DISPLAY=:91 import -window root "$OUT/x11-2.png"
DISPLAY=:91 xdotool mousemove 640 100 click 1
sleep 0.5
DISPLAY=:91 xdotool mousemove 1100 300 click 1
sleep 1
DISPLAY=:91 import -window root "$OUT/x11-after-clicks.png"
sleep 3
DISPLAY=:91 import -window root "$OUT/x11-resized.png"
WID=$(DISPLAY=:91 xdotool search --name "layering prototype" | head -1)
DISPLAY=:91 import -window "$WID" "$OUT/x11-window-xgetimage.png"
sleep 5
pkill -f "Xvfb :91"
