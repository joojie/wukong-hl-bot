#!/usr/bin/env bash
set -eu
TICKS="${1:-600}"
TRACE="${2:-/tmp/trail_run.csv}"
DELAY="${3:-3}"
RES="${4:-720p}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if [ "$RES" = "1080p" ]; then
  W=1920; H=1080; FLAG="--fhd"
else
  W=1280; H=720; FLAG="--hd"
fi
(python3 scripts/pw_capture.py 60 --width "$W" --height "$H" || true) \
  | ./target/release/wukong-bot --stdin "$FLAG" --hz 60 --delay "$DELAY" --ticks "$TICKS" --dump-frame /tmp/live_frame.ppm --trace "$TRACE"
