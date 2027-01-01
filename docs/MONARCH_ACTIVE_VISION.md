# Monarch Active-Glance & Horizon-Pitch Steering (`wukong-bot`)

> Bio-inspired active vision design (2027-01-01): like a monarch butterfly's central complex continuously comparing *"where I am pointing"* against *"where the open path goes"*, replace passive "sprint until hitting a rock" with **live active camera saccades (`+10°` right → `-20°` left)** and **horizon pitch stabilization (`REL_Y` up/down)**.

## Why This Fits Right Onto Our Existing Stack

All building blocks already exist in the repo:
1. **`src/corridor.rs` (`ff9e005`)** already computes `CorridorView { valid, inliers, single_wall, center_x, slope, hazard, hazard_row, surface }` with **6/6 wall recall and 0/6 FPR** on real Wukong frames.
2. **`src/io.rs` (`uinput`)** already registers **`REL_Y`** alongside `REL_X` (`line 381`), and already keeps `Shift+W` sprint held across `AimL`/`AimR` (`line 482`) while enforcing the `ep185` minimum `>= 30` counts per relative event (`pan_x`).
3. **`src/micro_vis.rs` (`26d8d9e`)** provides a 108 B zero-NN scene score in shadow mode.

---

## Component 1 — Live Active Micro-Glance (`+10°` Right → `-20°` Left)

Instead of sprinting blind until SwiftVO flow stalls (`1.44 s`), actively sample the visual stream across three bearings (`0°`, `+10°`, `-10°`) while moving forward:

### 1.1 Openness Score (`open_score(v: CorridorView) -> i32` in `src/corridor.rs`)
Compute a single signed clearance score per settled frame (zero allocations):
- **Wall penalty:** If `v.hazard == Hazard::Wall`, strongly penalize proportional to proximity (`-(100 + v.hazard_row as i32)`).
- **Ridge penalty (mild):** If `v.hazard == Hazard::Ridge`, small penalty (`-25`) — jumpable step, not a dead-end.
- **Corridor reward:** If `v.valid`, reward `inliers * 12` minus centering penalty `(|v.center_x| * 40.0) as i32`.
- **Surface bonus:** `Smooth => +15`, `Textured => +5`, `Rough => -15`.

### 1.2 Trigger Condition (Calm Trail Mode Only)
Start a glance cycle (`glance_step = 1`) when `!engaged && !map_open && !prompt && !has_dot` and **any** of:
- `corridor.hazard == Hazard::Wall` (proactive steer *before* collision!), **OR**
- `!corridor.valid` (lost corridor edges), **OR**
- Periodic probe every `~2.5 s` while sprinting so heading continuously tracks gentle curves.

### 1.3 3-Step Saccade While Moving Forward (`Shift+W` stays held!)
Keep `pan_guard` active for `~220–260 ms` after each mouse move (calibrated from `HL #136` so PipeWire delivers the rotated frame before scoring; `~110` mouse counts ≈ `10°`, since `Sweep = 960` counts ≈ `90°`):

1. **Sample Center (`0°`):** Save `s_c = open_score(cur)`, emit **`GlanceR` (`+110` counts, `+10°`)**, wait `~240 ms`.
2. **Sample Right (`+10°`):** Save `s_r = open_score(cur)`.
   - **Fast-path early exit:** If `cur.hazard == Hazard::None && s_r > s_c + 20`, **commit right immediately** (keep sprinting on `+10°`, skip looking left!).
   - Otherwise emit **`GlanceL2` (`-220` counts, `-20°` total → now at `-10°`)**, wait `~260 ms`.
3. **Sample Left (`-10°`) & Commit:** Save `s_l = open_score(cur)`.
   - If `s_l >= s_c && s_l >= s_r` and `s_l > WALL_FLOOR`: **stay on `-10°`** and keep sprinting!
   - Else if `s_c >= s_r` and `s_c > WALL_FLOOR`: emit **`GlanceR` (`+110` counts)** back to `0°`.
   - Else if `s_r > WALL_FLOOR`: emit **`GlanceR2` (`+220` counts)** back to `+10°`.
   - **All 3 bearings walled (`max(s_l, s_c, s_r) <= WALL_FLOOR`):** Dead-end confirmed immediately — jump straight to `Back` / `Sweep` / `Map` without wasting 1.44 s running into the wall!

---

## Component 2 — Active Horizon Pitch Control (`LookUp` / `LookDown` via `REL_Y`)

In *Black Myth: Wukong*, camera pitch frequently drifts downward after combat lock-on, jumps, or slopes — shrinking forward look-ahead to a couple meters of dirt.

### 2.1 Horizon Estimator (`pitch_hint(bgra) -> i8` in `src/corridor.rs`)
Measure how much open distance/sky sits in the upper half of the `640×360` frame (zero allocations, strided `1/4` ticks):
- Divide the upper half (`y = 16..180`) into horizontal bands and measure sky/haze/low-texture ratio vs. high-contrast ground/rock texture.
- **`pitch_hint = -1` (camera pitched too far DOWN — can't see far enough ahead):**
  - Upper band (`y = 16..72`) is filled with near-ground texture / high contrast or `hazard_row` starts very high, leaving almost no open horizon → emit **`LookUp`** (`pan_y(-90)` — verify exact sign on live game first!).
- **`pitch_hint = +1` (camera pitched too far UP — staring at sky/ceiling):**
  - Low-texture bright sky extends past `y = 155` (>45% of screen height) → emit **`LookDown`** (`pan_y(+90)`).
- **`pitch_hint = 0` (sweet spot):** Horizon sits cleanly around `y = 70..130` (`20%–36%` from top) → hold pitch steady.

### 2.2 Safety Rails (Prevent Sky-Spinning / Ground-Lock)
- Only fire `LookUp` / `LookDown` in calm Trail mode (`!engaged && !map_open && !prompt`), with cooldown `>= 1500 ms`.
- Track bounded software pitch offset `pitch_steps: i8` clamped to `[-3, +3]` (reset to `0` on `Act::Lock` or `Act::Map`).
- Use `pan_y(dy)` with the same `>= 30` count chunk rule as `pan_x` (`ep185`).

---

## Byte-Budget & Standalone Rollout Plan (Zero Risk to 82/82 Core)

Notice `src/policy.rs` is currently **`4,994 B`** (6 bytes below 5 KB). Keep `policy.rs` tiny by placing `open_score()` and `pitch_hint()` inside `src/corridor.rs` / `src/vision.rs`, exposing only 2 compact fields on `State` (`pub open_score: i16`, `pub pitch_hint: i8`)!

1. **Step 1 (Shadow-only in `src/corridor.rs`):** Add `open_score()` + `pitch_hint()` + unit tests on synthetic and real saved `.ppm` frames (`ep215–ep221`). Log both columns to `run.csv` for 2 live episodes — verify `pitch_hint` fires on downward-pitched frames and `open_score` ranks open trails well above walls.
2. **Step 2 (`src/io.rs` `pan_y` calibration):** Add `pan_y(dy)` (reusing `REL_Y` already enabled in `uinput`) and verify in a quick live test that negative `REL_Y` pitches the camera UP (and `±110` `REL_X` ≈ `±10°`).
3. **Step 3 (Wire into `src/policy.rs`, staying `< 5,000 B`):** Compress ~300 B of redundant expressions in `src/policy.rs` if needed, wire `LookUp`/`LookDown` first (one change at a time!), then wire the `+10° / -20°` active micro-glance state machine and test on both 128-seed `--eval` and live episodes!
