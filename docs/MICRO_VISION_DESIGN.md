# Cranmer-Style Micro Visual Categorizer for `wukong-bot` (Zero-NN)

> Inspired by Miles Cranmer's (`@MilesCranmer`) **154-byte MNIST classifier** (`S = X * ∇∇X` → low-frequency cosine/Fourier basis → compact linear weights `W @ f`) and Jiayi Weng's closed-form ridge classification in *Beating Neural Nets with Code*.

## Why We Need This Now (After HL #137 / ep220)

- `src/policy.rs` is still **`4,994 B`** and passes **128/128** offline arena seeds + **81/81** unit tests.
- However, `src/vision.rs` has grown to **~840 lines of hand-tuned RGB/pixel rules** fighting sunlit fence slits (`#134`), rock glare (`#27`), vertical glints, dim brown walls vs. map parchment (`#17`), and distant shrine icons (`#135`) one edge case at a time.
- Every new lighting angle or biome adds more brittle `if r > ... && g < ...` patches.

A **zero-NN micro visual categorizer** replaces brittle threshold trees with a **tiny, lighting-invariant mathematical fingerprint + closed-form linear classifier** that runs in **`<15 µs`** in zero-dependency Rust and takes only **~250–600 bytes of quantized `i8` weights**.

---

## The Exact 3-Step Math (Zero NN, Zero Backprop, Zero Crates)

### Step 1 — Lighting-Invariant Patch `X` (`16×16`)
Downsample a candidate ROI (or the full `640×360` frame) to a `16×16` luminance grid `X` and normalize to zero-mean, unit-std:
$$\tilde{X} = \frac{X - \mu(X)}{\sigma(X) + \epsilon}$$
This immediately kills flat sunlit-wood vs. shadow brightness shifts.

### Step 2 — Curvature-Weighted Spectral Features (`S = X · ∇∇X` → Low-Freq 2D Cosine Basis)
Just like Cranmer's `fft.irfftn(X * gradient(gradient(X)))`:
1. Compute second spatial derivatives via central differences:
   - $S_{xx} = \tilde{X} \cdot (\tilde{X}_{y,x+1} - 2\tilde{X}_{y,x} + \tilde{X}_{y,x-1})$
   - $S_{yy} = \tilde{X} \cdot (\tilde{X}_{y+1,x} - 2\tilde{X}_{y,x} + \tilde{X}_{y-1,x})$
   - $S_{xy} = \tilde{X} \cdot \tfrac{1}{4}(\tilde{X}_{y+1,x+1} - \tilde{X}_{y+1,x-1} - \tilde{X}_{y-1,x+1} + \tilde{X}_{y-1,x-1})$
2. Project each curvature map onto the first $M \times M$ low-frequency 2D cosine (DCT) modes ($M = 3 \text{ or } 4 \implies 27 \text{ or } 48$ features):
   $$f_{c,u,v} = \sum_{y=0}^{15}\sum_{x=0}^{15} S_c(y,x)\cos\!\left(\frac{\pi u (x + \tfrac{1}{2})}{16}\right)\cos\!\left(\frac{\pi v (y + \tfrac{1}{2})}{16}\right)$$
   - Pure Rust: precompute a tiny `[f32; 16]` cosine table per mode (zero FFT crates, zero heap allocations!).
3. Append optional coarse `4×4` color-opponent means (`R - G`, `B - R`) when color separates classes (e.g., crimson enemy HP bars, gold parchment map, blue mana, white `[E]` keycap).

### Step 3 — Closed-Form Ridge Regression + `i8` Quantization (`W @ f`)
Offline (`scripts/fit_micro_vis.py`), fit all classes in one closed-form matrix solve (zero gradient descent, `<0.1 s` on CPU):
$$W = (F^\top F + \lambda I)^{-1} F^\top Y$$
Quantize `W` to `i8` (`[-127, 127]`):
- **6 classes × 43 features = `258 bytes` of weights!**
- Runtime classification in Rust is a single `6 × 43` dot product (`argmax(W @ f)`) — **`<5 µs`**, deterministic, and auditable.

---

## High-ROI Rollout Plan (Standalone First!)

Follow *standalone mastery before core integration* — do **not** tear out working `src/vision.rs` code until the micro classifier beats it on real saved `.ppm` / `.png` frames!

### Phase 1 — Candidate Patch Verifier (`24×24` crop around `[E]` / dot candidates)
- **Classes (4):** `0: false_bg` (sunlit fence slits, floor planks, character glints), `1: e_gather`, `2: e_shrine`, `3: loot_dot`.
- **Workflow:** Export 50–200 real positive & false-positive crops from saved desktop episode frames (`ep1..ep220`), run `python3 scripts/fit_micro_vis.py --data ./crops --modes 3 --emit-rust`, check held-out accuracy & false-positive rate.
- **Integration:** Use as a fast second-stage verifier inside `has_e_prompt` / `find_dot` first; once proven 0-FP on live runs, delete the brittle hand-tuned border/slat hacks!

### Phase 2 — Full-Frame Scene Categorizer (`16×16` thumbnail)
- **Classes (6):** `0: open_trail`, `1: wall_or_cliff_blocked`, `2: combat_enemy_ahead`, `3: map_chart`, `4: shrine_menu`, `5: death_or_banner`.
- **Big unlock:** Lets `policy.rs` recognize `wall_or_cliff_blocked` **before** sprinting into a wall for 1.44 s, and cleanly distinguishes `map_chart` / `shrine_menu` / `Cannot Access Journeyer's Chart` banners without 3-scan RGB debounce hacks.

---

## Quick Test (Runs Anywhere Right Now)

```bash
python3 scripts/fit_micro_vis.py --self-test
```

When you have real labeled frame folders on Desktop (`dataset/<class>/*.ppm` or `*.png`):

```bash
python3 scripts/fit_micro_vis.py --data /path/to/dataset --modes 3 --emit-rust
```
