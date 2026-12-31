# Human-Free Heuristic Learning (HL) Loop

True Heuristic Learning removes the human bottleneck from day-to-day policy iteration while keeping evaluation honest and reproducible.

`wukong-bot` now uses a **two-layer human-free loop**:

---

## Layer 1 — Offline 128-Seed HL Arena (`--eval`, ~4 ms per run)

Runs anywhere (remote VM or desktop) with zero game launch and zero human input:

```bash
cargo build --release && ./target/release/wukong-bot --eval
# Add --eval-verbose to print every failing seed:
./target/release/wukong-bot --eval --eval-verbose
```

### Frozen Suites (`src/eval.rs` — do NOT weaken to game the score)
1. **`combat` (32 seeds):** Randomized boss HP, attack windups (`220–380 ms`), 2-hit combos, self-swing motion noise, slow-heal interrupts, and glare `hp=0` dropouts.
2. **`loot` (32 seeds):** Randomized dot offsets (`-0.85..+0.85`), varying camera sensitivity, anti-orbit alignment, and mid-approach enemy ambushes.
3. **`trail` (32 seeds):** Multi-segment 3D trail with turns (`trail_dir`), side-rock blocks, jump ledges, dead-ends, and Journeyer's Chart (`1.9 s` fade-in + `Lock` center + `1.4 s` fade-out).
4. **`perturb` (32 seeds):** Sim2Real stress — offset map headings (like `extensions/drone`), `world_flow` jitter, bright-sand glare dropouts, and surprise trail ambushes.

### Autonomous Offline Iteration Protocol (Agent Loop)
1. Run `./target/release/wukong-bot --eval` and record baseline (`TOTAL`, `mean_score`, `policy_bytes`, `hl_index`, worst failure seeds).
2. Inspect the worst failing seeds and form **one** clear hypothesis.
3. Edit **only `src/policy.rs`** (never weaken `src/eval.rs`!).
4. Run `cargo test && cargo build --release && ./target/release/wukong-bot --eval`.
5. **Accept** the edit only if:
   - `TOTAL` pass rate and `hl_index` improve with zero regression on existing passing suites, **OR**
   - Equal score with smaller `policy_bytes` (compression pass).
   - Otherwise `git checkout -- src/policy.rs` and try the next hypothesis.
6. Repeat until plateau, then commit the winning `src/policy.rs` with before/after `--eval` numbers in the commit message.

---

## Layer 2 — Hands-Free Live Desktop Episodes (`scripts/hl_loop.sh`)

Once an offline candidate beats baseline, validate it unattended against live *Black Myth: Wukong* on Linux (Wayland PipeWire + `uinput`):

```bash
# Run 5 hands-free 45-second episodes (reuses cached /tmp/wukong_pw_token):
bash scripts/hl_loop.sh 5 45 8
```

Watch live in a second terminal (or after stepping away):
```bash
tail -f runs/hl_loop.log
```

- Each episode saves `runs/<timestamp>_<commit>_ep<k>.csv` and appends its **HL Scoreboard** to `runs/hl_loop.log`.
- If Wukong dies, the game automatically respawns at the last Keeper's Shrine during the cooldown window — acting as a built-in environment reset.
- When live traces reveal a *new* failure mode not yet captured by `src/eval.rs`, add that failure mode to `src/eval.rs` as a new regression seed so future offline loops never re-introduce it!
