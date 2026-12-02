#!/bin/bash
# Krira TV Desktop v0.1.0 VM verification driver. Starts Xvfb :97 + openbox
# + a static server on :1420 (the debug binary loads its frontend from
# devUrl, like PLAYFy) + the debug binary, saves screenshots to
# screenshots/. Run from ~/workspace/football-app/football/krira-tv/krira-desktop.
# Each step echoes a marker; screenshots are inspected afterwards (do not
# assume coordinates — check the shot). The app is left running.
set -u
BIN="$HOME/workspace/football-app/football/krira-tv/krira-desktop/src-tauri/target/debug/krira-desktop"
SHOTS="$HOME/workspace/football-app/football/krira-tv/krira-desktop/screenshots"
SRC="$HOME/workspace/football-app/football/krira-tv/krira-desktop/src"
export DISPLAY=:97
pkill -f "Xvfb :97" 2>/dev/null; sleep 1
setsid nohup Xvfb :97 -screen 0 1360x860x24 >/tmp/xvfb97.log 2>&1 < /dev/null &
sleep 2
setsid nohup openbox --sm-disable >/tmp/openbox97.log 2>&1 < /dev/null &
sleep 1
pkill -f "http.server 1420" 2>/dev/null; sleep 1
setsid nohup python3 -m http.server 1420 --directory "$SRC" >/tmp/krira-http1420.log 2>&1 < /dev/null &
sleep 1
# Fresh feed cache so the run fetches live data.
rm -rf "$HOME/.local/share/tv.krira.desktop"
setsid nohup env DISPLAY=:97 "$BIN" >/tmp/krira-vm.log 2>&1 < /dev/null &
APP_PID=$!
echo "app pid $APP_PID"
for i in $(seq 1 30); do
  WID=$(xdotool search --name "Krira TV" 2>/dev/null | head -1)
  [ -n "$WID" ] && { echo "window $WID"; break; }
  sleep 1
done
[ -z "${WID:-}" ] && { echo "NO WINDOW"; exit 1; }
xdotool windowactivate "$WID" 2>/dev/null
shot() { sleep "$1"; ffmpeg -y -f x11grab -video_size 1360x860 -i :97 -frames:v 1 "$SHOTS/$2" 2>/dev/null && echo "shot $2"; }
echo "driver ready — app pid $APP_PID window $WID"
