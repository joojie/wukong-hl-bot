# Heuristic-Mimic Breakdown & Actionable Gems for `wukong-bot`

> Architecture notes from 2026-12-30 after `f123cf2`.
> Source repo studied: [`JiahuiLei/Heuristic-Mimic`](https://github.com/JiahuiLei/Heuristic-Mimic) (plain C++, zero-NN Unitree R1 humanoid dance controller, written & released by an AI agent on Dec 30, 2026).

## Context: Current `wukong-bot` State (`f123cf2`)
Awesome progress on desktop:
- Upgraded to **`640x360`** PipeWire capture (`scripts/pw_capture.py`) + native Linux `uinput` (`src/io.rs`).
- Added **`hud_ok` dark-separator guard** (prevents false bright-sand heals).
- Added **vision-gated `[E]` Interact detector** (`0` false positives on `urn_frame.ppm`).
- Added **two-step loot dot detector + anti-orbit nav** (`AimL`/`AimR` -> `Fwd` -> `E`, `Grab=1` verified!).
- Added **3-lane open-trail steerer + stuck detector** + odometry (`odom: end_pos=(x, y) yaw=...deg`).
- `src/policy.rs` is **`4,569 B`** — right inside the **1–5 KB** sweet spot of Jiayi Weng's *"solved JEPA"* HL demos (`@cheng_zhenglin` 999 B, `@yq_acc` 1,593 B RGB-only, `@Evan_THU` 3,517 B, `@ZenghaoTang` 4,868 B).

---

## 4 Transferable Gems from `Heuristic-Mimic` (`controller/runtime/runtime.cc`)

### 1. p50 / p99 / max Latency Tracking + Stale-Frame Guard *(highest ROI, ~15 lines)*
- **What Heuristic-Mimic does:** Tracks **`p50 / p99 / max`** via `Timing<1000>` — never just averages — and rejects actions on `stale_tick`, `stale_plan`, and `expired(t, last_plan, stride)`.
- **How to apply in `src/main.rs`:**
  - Record per-tick `vision + policy` duration into a fixed `[u32; 1024]` ring buffer (zero heap allocations).
  - Print `p50`, `p99`, and `max` alongside `avg_vision_policy_us` on the HL Scoreboard.
  - Add a **stale-frame guard**: measure `capture_us` around `backend.capture(&mut frame)`. If PipeWire stalls past a threshold (e.g., `> 50 ms`), skip firing offensive/heal inputs (`Light`, `Heavy`, `Heal`, `Fwd`, `AimL`/`AimR`) for that tick so the bot never acts on frozen pixels.

### 2. Two-Speed Architecture (Fast Reflex + Slow Planner)
- **What Heuristic-Mimic does:** Runs a **250 Hz inner reflex/error-correction loop** (`feedback.tick`) decoupled from a **25 Hz asynchronous planner** (`mpc.cc`, ~17 ms median).
- **How to apply as `wukong-bot` grows:**
  - Keep **tier 1 (60 Hz hot path)** tiny and lock-free: `hud_ok`, `hp`, `stamina`, `threat`, `Dodge` / `Cloud` / `Heal`.
  - Run **tier 2 (5–10 Hz / strided)** only every `N` ticks: `find_dot` loot scan, 3-lane open-trail steering, odometry updates, and any future boss-phase/template checks. Even though `640x360` is fast today, striding navigation/loot vision guarantees combat dodges stay sub-millisecond as perception gets richer.

### 3. Monotonic Arming Epoch (`t_ms` drift-free timing)
- **What Heuristic-Mimic does:** Uses `CLOCK_MONOTONIC` absolute deadlines (`TIMER_ABSTIME`) anchored to the real stream epoch (`reference.epoch`), absorbing transport jitter without drifting.
- **How to apply in `src/main.rs`:**
  - Right now `t0` starts *before* `--delay` finishes (`src/main.rs:42,57`), so `run.csv` timestamps begin at `delay_s * 1000`.
  - Reset `t0 = Instant::now()` when the `--delay` deadline expires (first armed tick) so every `run.csv` starts cleanly at `t_ms = 0` — making cross-run comparisons and dodge-timing diffs much easier.

### 4. "Honest Scoreboard" (Sim vs. Real Reality Check)
- **What Heuristic-Mimic does:** Reports simulation accuracy (`3.2–4.1 deg` mean joint error) right beside live real-robot outcomes (`12/26` dances finished, `dance_81` failed `2/2`).
- **How to apply:** Keep running `cargo test` (`SimBackend`) for quick regression checks, and record real `run.csv` milestones (boss damage, damage taken, grabs, stuck count, `policy_bytes`, `p99_us`) alongside it.

---

## Bonus Insights from the Dec 30 X Screenshots (Pure-RGB HL)
- **`@yq_acc` (1,593 B Python, RGB alone, 2,100/2,100 trials):** Proved pure pixels → actions with zero task IDs or privileged state works at ~1.5 KB.
- **`@cheng_zhenglin` (999 B, 99.8% perturbed):** Survived color/position shifts using **geometric/structural invariance** instead of brittle RGB thresholds. As we iterate `src/vision.rs`, favor relative deltas, edge/contrast energy, and bar-fill ratios over absolute RGB values.
- **`@ZenghaoTang` (4,868 B, 998/1,000):** Praised for *readability*. Keep `src/policy.rs` clean and inspectable while discovering what wins fights; compress later once behavior stabilizes.

## Suggested Single-Change Order (Next Steps)
1. **Change 1 (`src/main.rs`):** Reset `t0` after `--delay` + add `p50/p99/max` ring buffer + `capture_ms` stale-frame guard.
2. **Change 2 (`src/vision.rs` / `src/main.rs`):** Optional striding (e.g., 10 Hz) for heavy navigation/dot scans if `p99` rises.
3. **Change 3 (`src/policy.rs`):** Once combat + trail nav are reliable on live runs, prune/compress dead branches and tune thresholds from `run.csv`.
