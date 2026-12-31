#!/usr/bin/env bash
set -eu
TICKS="${1:-600}"
TRACE="${2:-/tmp/trail_run.csv}"
DELAY="${3:-3}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
(python3 scripts/pw_capture.py 60 || true) \
  | ./target/release/wukong-bot --stdin --hz 60 --delay "$DELAY" --ticks "$TICKS" --dump-frame /tmp/live_frame.ppm --trace "$TRACE"
