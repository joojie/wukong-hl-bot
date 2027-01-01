# Zephyr Camera Vision Porting Blueprint (`zllm/demos/gait/policy/vision.c`)

> Source studied: [`missionhub-oss/zllm`](https://github.com/missionhub-oss/zllm/tree/main/demos/gait) — specifically [`policy/vision.c`](https://github.com/missionhub-oss/zllm/blob/main/demos/gait/policy/vision.c), [`firmware/perception.c`](https://github.com/missionhub-oss/zllm/blob/main/demos/gait/firmware/perception.c), and [`camera.md`](https://github.com/missionhub-oss/zllm/blob/main/demos/gait/camera.md).
> Zero neural networks, zero GPU/NPU, zero preset road color or road width — ~280 lines of pure CPU C running on a 160×120 head camera.

## Why This Matters for `wukong-bot`

We don't need Zephyr RTOS or QEMU (those emulate the AX650 MCU). Porting **`policy/vision.c`** into a standalone zero-dependency Rust module (e.g. `src/corridor.rs`, shadow-logged first just like `src/micro_vis.rs`!) directly attacks our Part 2 pure-light path-navigation wall across dark temples, sunlit yellow sand, and cliff trails — complementing `src/micro_vis.rs` (`108 B` discrete scene/object scorer).

---

## The 4 Core Primitives to Port (on `640×360` BGRA → `160×90` stride-4 sampling)

### 1. Brightness-Adaptive Color + Luma Contrast (`contrast()` + `edge()`)
```rust
#[inline]
fn brightness(b: u8, g: u8, r: u8) -> i32 { r as i32 + g as i32 + b as i32 }

#[inline]
fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> i32 {
    let dr = a.2 as i32 - b.2 as i32;
    let dg = a.1 as i32 - b.1 as i32;
    let db = a.0 as i32 - b.0 as i32;
    dr.abs() + dg.abs() + db.abs() + (dr - dg).abs() + (db - dg).abs()
}
```
- **Edge trigger:** `score > 36 + (brightness(p) + brightness(q)) / 12` (with 1-step peak refinement `prev * 2 >= score`).
- **Why it beats fixed RGB rules:** Scales automatically with local illumination and blends luma + chroma differences (`|dr-dg| + |db-dg|`), so no fixed road color is ever assumed.

### 2. 16-Scanline Corridor Centerline + RANSAC Fit + Single-Wall Fallback (`lane()` + `hw_corridor()`)
- Sweep **16 horizontal scanlines** across the lower-mid ground plane (skipping the bottom HUD band and Wukong's back in the lower center — e.g. `y = 140..280` on `640×360`, avoiding the player silhouette column around `x = 270..370` in the bottom rows).
- On each row, scan inward from both sides (or outward from center for bright borders as in `hw_corridor()`) to find `(left_x, right_x)`.
- Reject implausibly narrow/wide pairs, compute row midpoints `(y, mid_x)`, and run a tiny **RANSAC support vote** over `(top_half, bottom_half)` pairs followed by **least-squares line fit** (requiring `>= 5` inlier rows):
  - **`center_offset` (`f32`, `-1.0..+1.0`):** continuous lateral drift from trail center.
  - **`trail_slope` (`f32`):** upcoming curve direction (steer smoothly *before* hitting the wall!).
- **Single-wall cliff fallback (`hw_corridor`):** If only *one* boundary edge is visible (e.g. Crouching Tiger Temple cliff edge with sky on the other side), aim away from that visible wall (`edge_x ± safe_margin`) instead of dropping to zero signal!

### 3. Center-Corridor Ridge vs. Solid Wall Detector (`hazards()`)
Scan bottom-to-top across a center band (excluding Wukong's own torso pixels), comparing row `p` against `above` (`row - 3`) and `below` (`row + 3`):
- `bg = contrast(above, below)`
- `limit = 45 + (brightness(above) + brightness(below)) / 9`
- **Narrow ridge / jumpable ledge (`RIDGE`):** `bg < limit / 2 && contrast(p, above) > limit + bg` across `>= 4` columns, with low horizontal clutter (`variation <= 3`) → candidate **jumpable step/ledge**, with proximity given by `row`!
- **Solid wall / cliff / dead-end (`BOUNDARY`):** `bg > limit` across `>= 6` columns → **wall detected *ahead* before waiting 1.44 s for SwiftVO flow to stall!**

### 4. Ground Texture (`surface()`) + 120 ms Stale-View Expiry (`perception.c`)
- Count local horizontal contrast hits (`contrast(p, p + dx) > 16 + light / 16`) in the near-ground patch to distinguish `SMOOTH` trail vs. `TEXTURED` vs. `ROUGH` rocks/brush.
- Stamp each vision result with `t_ms` and decay/ignore any corridor steering older than `120 ms` (matches `camera.md`).

---

## Standalone-First Rollout Plan (Zero Risk to 81/81 Core)

1. **Create `src/corridor.rs` (log-only shadow mode first, just like `src/micro_vis.rs`):**
   - Implement `corridor_scan(bgra: &[u8]) -> CorridorView { pairs, center_x, slope, hazard, hazard_row, surface }`.
   - Zero heap allocations, strided (`1/4` ticks) so `p99_us` stays untouched.
   - Add unit tests on synthetic trail, single-wall cliff, jumpable ridge, and solid-wall frames (plus real dumped `.ppm` frames from `ep215–ep221`!).
2. **Log shadow fields to `run.csv`** on 2–3 live episodes and inspect whether `CorridorView` predicts `stuck` walls *earlier* than SwiftVO flow and gives cleaner steering than the 3-lane `open_trail()` buckets.
3. **Only after shadow validation:** wire `center_x` / `slope` / `hazard` into `src/vision.rs` (`trail_dir` / early wall warning) while keeping `src/policy.rs` under **5,000 B** and all unit tests + 128/128 `--eval` passing.
