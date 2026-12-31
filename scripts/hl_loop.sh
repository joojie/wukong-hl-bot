#!/usr/bin/env bash
set -euo pipefail

# Hands-free live HL episode runner for Linux (Wayland PipeWire + uinput).
# Uses cached KDE portal restore_token (/tmp/wukong_pw_token) so episodes run
# back-to-back with zero manual clicking or F8/END toggling.
#
# Usage:
#   bash scripts/hl_loop.sh [episodes=5] [seconds_per_ep=45] [rest_between_s=8]
# Watch live progress in another terminal:
#   tail -f runs/hl_loop.log

EPISODES="${1:-5}"
EP_SEC="${2:-45}"
REST_SEC="${3:-8}"
HZ="${HZ:-60}"
DELAY_S="${DELAY_S:-5}"
TICKS=$((EP_SEC * HZ))

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
mkdir -p runs

COMMIT="$(git rev-parse --short HEAD 2>/dev/null || echo nogit)"
STAMP="$(date +%Y%m%d_%H%M%S)"
LOG="runs/hl_loop.log"

echo "=== HL Live Loop | commit=$COMMIT | episodes=$EPISODES x ${EP_SEC}s | rest=${REST_SEC}s ===" | tee -a "$LOG"
echo "Watch live: tail -f $ROOT/$LOG"

# 1. Build release & verify offline 128-seed HL arena first (fast gate).
cargo build --release
./target/release/wukong-bot --eval | tee -a "$LOG"

# 2. Run N bounded live episodes unattended.
for ((ep=1; ep<=EPISODES; ep++)); do
  CSV="runs/${STAMP}_${COMMIT}_ep${ep}.csv"
  DLY="$DELAY_S"
  (( ep > 1 )) && DLY=1
  echo "[ep $ep/$EPISODES] starting (${TICKS} ticks, trace=$CSV)..." | tee -a "$LOG"

  python3 scripts/pw_capture.py \
    | ./target/release/wukong-bot --stdin --hz "$HZ" --delay "$DLY" --ticks "$TICKS" --trace "$CSV" \
    2>&1 | tee -a "$LOG" || true

  if (( ep < EPISODES )); then
    echo "[ep $ep/$EPISODES] cooling down ${REST_SEC}s (allows Shrine respawn / stamina settle)..." | tee -a "$LOG"
    sleep "$REST_SEC"
  fi
done

echo "=== HL Live Loop finished ($EPISODES episodes, commit=$COMMIT) ===" | tee -a "$LOG"
