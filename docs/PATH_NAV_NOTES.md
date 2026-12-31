# Path & Navigation HL Notes (for Journeyer's Chart + Trail Mode)

> Notes from 2026-12-30 distilled from [`koriyoshi2041/heuristic-learning-experiments`](https://github.com/koriyoshi2041/heuristic-learning-experiments) (`extensions/drone`, `extensions/racing`, `extensions/traffic`, `extensions/roadpriority`).

## 4 Transferable Navigation Gems for `wukong-bot`

### 1. `extensions/drone` — Map + Local Sensor Blending
- **What worked:** In LSY Drone Racing, the map gives only an *approximate* gate position (offset/drifted from reality). Inside `70 cm`, the drone sees the true gate center and **smoothly shifts its local target waypoints** while keeping the base map route fixed.
- **Measured gain:** **3/32 → 26/32** (frozen PPO), **1/32 → 31/32** (handwritten controller), **99/100** (racing controller).
- **Apply to `wukong-bot`:**
  - Use **Journeyer's Chart** (`Tab` → 8-ray scan → `map_turn`) strictly as the **coarse macro heading prior**.
  - Once back in 3D, let the **local 3-lane steerer** make bounded corrections around that heading rather than letting lighting glare/shadows spin the camera 180° off the map bearing.

### 2. `extensions/racing` — Adaptive Speed from Visible Road (Pure RGB)
- **What worked:** On `96×96` RGB frames in `CarRacing-v3`, accelerating **only when the road ahead stays clear and steering is nearly straight** beat fixed speed decisively.
- **Measured gain:** **17/24 → 24/24** paired tracks; **99/100** overall.
- **Apply to `wukong-bot`:**
  - Gate **`Act::Run` (sprint)** on: center trail lane clearly open **and** no active turn/escape/loot-aim (`map_turns == 0`).
  - Walking through turns reduces overshooting narrow paths and wedging into rock corners.

### 3. `extensions/traffic` — Allow a Temporary Retreat
- **What worked:** In **547 of 560** hard sliding-block puzzles, the optimal path *required* moving **away** from the goal first before going forward.
- **Apply to `wukong-bot`:**
  - In stuck recovery (`fwd_max < 0.16`), consider a brief **backstep (`S`)** before re-turning — often un-wedges from corners faster than alternating left/right/forward against geometry.

### 4. `extensions/roadpriority` — Check Side Detours Before Full Replan
- **What worked:** Testing whether a blocker actually disconnects *all* routes (vs. just sitting on one shortest path) raised first-pass MAPF completion from **154 → 184** (`198/200` total) and cut unnecessary departures/retreats from **1,080 → 197**.
- **Apply to `wukong-bot`:**
  - Because opening and closing Journeyer's Chart costs **`~3.3 s`** (`1.9s` fade-in + `1.4s` fade-out), check if **any** side lane is still open locally before triggering a full map re-scan.

## 3 Visual Odometry Gems from [`sqc-cyh/SwiftVO`](https://github.com/sqc-cyh/SwiftVO)
*(9,093 B HL monocular VO, 91.13 FPS on 1 CPU thread, zero GPU/NN — we only need the 3 structural ideas, not its 1,065 dataset-fitted coefficients.)*

### 1. Upper Image = Yaw, Lower Image = Forward/Lateral Motion
- **How SwiftVO does it:** Estimates **yaw** from horizontal shift in the **upper image** (distant walls/sky shift uniformly when rotating), then **subtracts that yaw** from the **lower image** (ground plane/trail) to separate forward and lateral motion.
- **Apply to `wukong-bot`:** Cleanly distinguishes *"camera turned"*, *"walking forward"*, and *"running into a rock wall while animating"* — upgrading `mem.pos_x, mem.pos_y, mem.yaw_deg` from key-press dead-reckoning to real pixel-verified motion.

### 2. Green-Channel Strip Matching on a Coarse Grid (`18×30`)
- **How SwiftVO does it:** Uses **only the green channel** (sharpest luminance SNR), compensates for vertical offset, and estimates horizontal displacement on an `18×30` grid.
- **Apply to `wukong-bot`:** In zero-alloc Rust on our `640×360` BGRA buffer, this runs in tens of microseconds with zero external crates.

### 3. Multi-Stride Matching (`1, 4, and 12 frames`)
- **How SwiftVO does it:** Compares against **1, 4, and 12 frames ago** alongside running motion stats.
- **Apply to `wukong-bot`:** Captures both **fast flicks/dodges** (1-frame) and **slow wall-sliding / creep** (12-frame) that single-frame diffs miss.

## Suggested Single-Change Order
1. **Sprint gating (`src/policy.rs`):** Only `Act::Run` when center lane is open and `map_turns == 0`.
2. **Stuck backstep (`src/io.rs` / `src/policy.rs`):** Optional brief `Back` (`S`) step before jumping/re-opening map when wedged.
3. **Side-lane detour check before map reopen:** Already partially landed (`eec035e` on-demand map nav on stuck stage 3 only).
4. **Minimal SwiftVO yaw + forward check (`src/vision.rs`):** ~30–40 lines of zero-alloc green-channel upper/lower strip matching to sharpen `fwd_max` stuck detection and measure actual camera turn angle.
