#!/usr/bin/env bash
# Hardware smoke test: record SECONDS from the HD60 and check what came out.
# Usage: scripts/smoke.sh [SECONDS] [extra hd60 record args...]
#
# Picture brightness (average luma, YAVG) tells the three "black" cases apart:
#   ~29  = the card's own no-signal screen
#   0    = HDCP-blanked (turn HDCP off on the console, then replug HDMI)
#   else = a live picture
set -euo pipefail
secs=${1:-15}; shift || true
cd "$(dirname "$0")/.."
cargo build -q --release
out=$(mktemp --suffix=.ts)
trap 'rm -f "$out"' EXIT

target/release/hd60 record -v -o "$out" "$@" &
pid=$!
sleep "$secs"; kill -INT "$pid" 2>/dev/null || true
# Clean shutdown takes well under a second; give it 10 before calling it hung.
for _ in $(seq 100); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
if kill -0 "$pid" 2>/dev/null; then kill -KILL "$pid"; echo "FAIL: hd60 did not stop within 10 s of Ctrl+C"; exit 1; fi
wait "$pid" && rc=0 || rc=$?
[ "$rc" -eq 0 ] || { echo "FAIL: hd60 exited with $rc"; exit 1; }
[ -s "$out" ] || { echo "FAIL: nothing recorded"; exit 1; }

video=$(ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height,r_frame_rate -of csv=p=0 "$out" | grep -m1 .)
echo "video: $video   size: $(du -h "$out" | cut -f1)"
case "$video" in
  h264,1920,1080,60000/1001|h264,1280,720,60000/1001|h264,1920,1080,30000/1001) ;;
  *) echo "FAIL: unexpected video stream"; exit 1 ;;
esac
yavg=$(ffmpeg -v error -i "$out" -vf 'signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=-' \
        -frames:v 300 -f null - 2>/dev/null | grep -oE 'YAVG=[0-9.]+' | cut -d= -f2 |
       awk '{s+=$1} END {if (NR) printf "%.0f", s/NR; else print "n/a"}')
vol=$(ffmpeg -i "$out" -map 0:a -af volumedetect -f null - 2>&1 | grep -oE 'mean_volume: [-0-9.]+ dB' || echo "no audio")
echo "picture YAVG: $yavg   audio $vol"
case "$yavg" in
  0) echo "NOTE: pure black — HDCP is on (turn it off, then replug HDMI)";;
  29|28|30) echo "NOTE: the card's no-signal screen — is the console on and connected to HDMI IN?";;
esac
echo PASS
