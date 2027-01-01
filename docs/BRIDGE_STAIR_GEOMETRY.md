# Ordered Stone-Block Bridge & Stair Periodicity Lock (`wukong-bot`)

> Zero-NN geometric cue (2027-01-01): **Color and brightness keep getting fooled by sunlight, shadows, and canyon drop-offs — periodicity does not.**
> Bridges paved with ordered stone blocks and stairs built from linear wood/stone treads produce **regular, repeating horizontal edge peaks** that vanish abruptly outside the left/right edges of the walkway.

## Why Wukong Currently Runs Off Bridges

On a bridge, the canyon/sky drop-off to the left or right looks **bright, smooth, and "open"**, while the paved walkway underfoot is narrow and textured. Any score that rewards "openness" or "smoothness" in the distance **pulls the bot straight toward the railing and off the side**.

---

## The Zero-NN Solution: 1D Vertical-Gradient Periodicity Across Horizontal Bands

No neural net, no preset stone/wood color, zero heap allocations. Works directly on the **green channel (`G`)** of `640×360` BGRA (already highest luminance SNR, same as `SwiftVO`).

### Step 1 — Split the Lower-Mid Ground Plane into `B` Vertical Bands
Sample the walkway region (`y = 180..320`, skipping the HUD bar and Wukong's immediate feet/staff silhouette if needed) across e.g. **`B = 8` horizontal columns** (`x` bins of width ~80 px, or finer 16 bins of 40 px).

For each band `b`, compute the **row-wise vertical-edge energy profile**:
```rust
// Zero-alloc fixed array for rows y = 180..320 (step 2 -> 70 rows)
row_e[b][r] = sum_{x in band b, step 4} |G(y, x) - G(y - 2, x)|
```
Subtract the band's mean (`d[r] = row_e[b][r] - mean`) so flat glare cancels out completely.

### Step 2 — Autocorrelation Periodicity Score (Ordered vs. Chaotic)
On a **man-made bridge or staircase**, the stone-block mortar lines and stair treads create **repeating horizontal peaks** spaced by `lag` rows (accounting for perspective, typical `lag = 3..14` in `step=2` coordinates, i.e., `6..28 px` apart).

Compute normalized autocorrelation over candidate lags:
```rust
let mut best_ac: f32 = 0.0;
for lag in 3..=14 {
    let mut num = 0.0f32;
    let mut den = 0.0f32;
    for r in 0..(R - lag) {
        num += d[r] * d[r + lag];
        den += d[r] * d[r];
    }
    if den > 1e-3 {
        let ac = num / den;
        if ac > best_ac { best_ac = ac; }
    }
}
```
- **Ordered stone blocks / wooden stairs:** Strong positive autocorrelation peak (`best_ac` typically `> 0.35–0.50`) because mortar lines / tread edges repeat rhythmically down the band.
- **Natural rocks, cliffs, dirt, grass, canyon air:** Low, noisy autocorrelation (`best_ac` near `0` or negative).

### Step 3 — Find the Walkway Centerline & Hard Drop-Off Boundaries
Across the `B` horizontal bands, mark each band with `band_ok[b] = best_ac[b] >= THR && mean_energy[b] >= MIN_E`:
1. Find the **longest contiguous run** `[b_lo..=b_hi]` of `band_ok == true`.
2. **`walkway_valid`:** true when run width `>= 2` bands.
3. **`walkway_center_x` (`-1.0..+1.0`):** center of `[b_lo, b_hi]`, mapped to screen X!
4. **Drop-off walls:** treat any band **outside** `[b_lo..=b_hi]` when `walkway_valid == true` as a **hard boundary penalty** (never steer toward bright canyon air off the side of a bridge!).

### Step 4 — Optional Underfoot Continuity Cross-Check
When `best_ac` is borderline (e.g., worn or shadowed stone), compare each candidate band's mean `(R-G, B-R, luma_var)` against the **exact reference patch directly under Wukong's feet** (`underfoot_ref`). If a side band mismatches `underfoot_ref` sharply in color/texture variance, treat it as a drop-off or wall.

---

## Unified Bearing Cost (Lesson from `Optimax14/robotics-in-977-bytes`)

Instead of stacking more competing `if/else` override patches, combine the walkway, wall, drop-off, and heading signals into **one single signed bearing score**:
```text
score(b) = +w_period * periodicity(b)     // ordered stone blocks / stair treads
           +w_match  * underfoot_sim(b)   // matches planks/stone right under feet
           -w_wall   * wall_penalty(b)    // solid wall ahead (corridor::Hazard::Wall)
           -w_drop   * dropoff_penalty(b) // outside contiguous walkway run
           +w_head   * map_heading(b)     // coarse Journeyer's Chart prior
```

---

## Persistent Memory: 49-Byte `7×7` Ego-Centric Local Footing Map (from [`rpm-lab-umn/perceptive-locomotion`](https://rpm-lab-umn.github.io/perceptive-locomotion/))

Right now our vision reacts *memorylessly* to single frames — the moment Wukong glances right, it **forgets** the rock wall or bridge drop-off it just saw on its left.

Inspired by UMN's *Old Ideas, New Authors* (two tiny `7×7` ground grids, zero RL/MPC), keep a **single `7×7` ego-centric cost map (`[i8; 49]` — 49 bytes!)** centered on Wukong's upcoming path:
- **Positive cell score (`> 0`):** supported ground (ordered stone-block/stair periodicity + `underfoot_sim` match + clear corridor).
- **Negative cell score (`< 0`):** poor support / canyon drop-off or solid wall (`Hazard::Wall`).
- **Decay + yaw shift:** Each frame decays stale cells slightly toward `0` (unknown) and shifts/rotates the grid using SwiftVO yaw / action turn (`Left`/`Right`/`Glance`).
- **Decision:** Sample the forward cone of cells right where Wukong is about to step — pick the highest-support contiguous lane and **never step into negative (drop-off / wall) cells** even after a glance moves them off-screen!

This ties the whole zero-NN stack together:
- **SwiftVO** → tracks turn/motion delta
- **Zephyr Camera (`src/corridor.rs`)** → finds corridor edges & walls
- **Periodicity Lock** → locks onto ordered stone bridges & linear stairs
- **`7×7` Local Map (`[i8; 49]`)** → remembers walls, drop-offs, and safe blocks across camera turns

---

## Standalone-First Rollout Plan (Zero Risk to Working Core)

1. **Prototype in a standalone shadow module (or inside `src/scene.rs` / `src/bridge.rs`):**
   - Zero heap allocations, strided `1/4` ticks.
   - Return `WalkwayView { valid: bool, center_x: f32, width_bands: u8, best_ac: f32, left_drop: bool, right_drop: bool }`.
2. **Test offline FIRST on real saved `.ppm` / `.png` frames:**
   - Positive set: stone-block bridge frames + wood/stone stair frames.
   - Negative set: canyon drop-off side frames, flat sunlit sandstone cliffs (`ep274`), rocky corners (`ep280`), open dirt trails.
   - Target: crisp separation between bridge/stair bands and canyon drop-off/cliff bands **before** altering steering.
3. **Wire gently into live steering** (keep `src/policy.rs` `< 5,000 B`):
   - When `WalkwayView.valid`, override "openness" steering so Wukong follows `walkway_center_x` straight down the ordered blocks/stairs and never turns out through a railing.
