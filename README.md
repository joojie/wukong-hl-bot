# `wukong-hl-bot` — Zero-NN Heuristic Learning Bot for *Black Myth: Wukong*

> **Work in progress.** A live, pure-Rust **Heuristic Learning (HL)** bot with **zero neural networks**, **zero runtime LLM tokens**, and **zero external crate dependencies** (`Cargo.toml` uses only `std` + direct OS FFI).

Current reflex policy size (`src/policy.rs`): **`4,988 bytes`** (still under 5 KB after **144+ HL iterations / 274 live episodes**!).

---

## Why This Exists

Inspired by Jiayi Weng's (`@Trinkle23897`) **Heuristic Learning** (*"Beating Neural Nets with Code"*), Jiahui Lei's (`@JiahuiLei1998`) real-world [`Heuristic-Mimic`](https://github.com/JiahuiLei/Heuristic-Mimic), [`sqc-cyh/SwiftVO`](https://github.com/sqc-cyh/SwiftVO), [`missionhub-oss/zllm`](https://github.com/missionhub-oss/zllm/tree/main/demos/gait), and Miles Cranmer's (`@MilesCranmer`) 154-byte zero-NN spectral vision classifier: instead of training a neural network on pixels, a coding agent runs a closed feedback loop directly in **program space** — observing live combat/navigation trajectories (`run.csv`), diagnosing real failures, and iteratively editing a tiny deterministic policy (`src/policy.rs`).

> *"Seen this way, a reflex might just be a cache for intelligence."*

---

## Architecture (Zero External Crates)

| File | Role |
|---|---|
| `src/policy.rs` | **The evolvable reflex program** (`step(obs, t_ms, mem) -> Act`, **`4,988 B`**). Byte count is compiled in via `include_bytes!` and printed on every run. |
| `src/vision.rs` | Zero-allocation BGRA HUD/combat perception (`640×360` base + **`1280×720` HD** / **`1920×1080` FHD `--fhd`** capture pyramid). |
| `src/corridor.rs` | Zephyr-style RANSAC trail centerline, `Hazard::Wall` / stair-aware hazard check, Monarch `open_score` + `pitch_hint` (`REL_Y`). |
| `src/scene.rs` | 3D scene depth/shrine beacon detector + Stanley-style underfoot road & horizontal stair-tread scoring (`road_servo`, `shrine_servo`). |
| `src/map_nav.rs` | 2D BFS Journeyer's Chart pathfinder (forward frontier, skip-shrine-behind BFS, lock turn). |
| `src/orbit.rs` | Human-style **Pause → Level → 360° Orbit → Commit** active camera scanner. |
| `src/ocr.rs` | Standalone zero-NN UI/shrine/prompt OCR (`scripts/extract_ocr_templates.py`). |
| `src/micro_vis.rs` | 108 B `64×24` zero-NN Cranmer-style spectral ridge scorer (`e_shrine` / prompt verification). |
| `src/io.rs` | Native Linux `uinput` + `--stdin` PipeWire backend (`pan_x`, `pan_y`, strafe-heal, `Act::Back`), Win32 FFI, and `SimBackend`. |
| `src/main.rs` | Fixed-rate loop, `p50/p99/max` latency ring buffer, stale-frame guard, `--fhd`, `--observe`, `--trace`, and `--eval`. |
| `src/eval.rs` | Frozen 128-seed offline HL arena (`combat`, `loot`, `trail`, `perturb`) running in ~4 ms. |
| `scripts/` | `pw_capture.py`, `hl_loop.sh`, `live_run.sh`, `fit_micro_vis.py`, `extract_ocr_templates.py`. |
| `docs/` | `HEURISTIC_MIMIC_NOTES.md`, `PATH_NAV_NOTES.md`, `HL_AUTOLOOP.md`, `MICRO_VISION_DESIGN.md`, `ZEPHYR_CAMERA_NOTES.md`, `MONARCH_ACTIVE_VISION.md`, `REFERENCES.md`. |

---

## Current Capabilities

- **Combat reflexes:** Threat-gated `Dodge`, `Cloud Step` fallback, low-HP `Heal` (white & pink/red low-HP bar detection), `Immob`, `Light`/`Heavy` focus attacks, and target `Lock` (middle-click).
- **World interaction & loot:** Vision-gated `[E]` prompt grab (`Grab`), two-step loot dot detector (`AimL`/`AimR` → `Fwd` → `E`) with anti-orbit aiming.
- **Navigation:** 3-lane open-trail steerer, stuck detector with `esc_guard` + 2-check `free_streak`, and periodic **Journeyer's Chart** map-check navigation (`Tab` → Center → 8-ray scan → turn).

---

## HL Iteration Trail (Before → After from Live Traces)

Every major change came directly from inspecting live PipeWire `run.csv` traces and calibration frames:

| Step | Failure / Observation | Fix Applied |
|---|---|---|
| Initial baseline | Synthetic `SimBackend` boss defeated (`0.00` dmg taken), `1,100 B` | Initial zero-NN reflex + Win32 FFI + dry-run harness |
| Linux/Proton pipeline | Host runs **Bazzite (KDE Wayland)** + Steam/Proton | Added `scripts/pw_capture.py` + native Linux `uinput` backend; calibrated `hp`/`stamina` probes on real 16:9 frames |
| Run #3 (`t=10508ms`) | Committed to slow `Heal` while attack was incoming | Reordered **dodge before heal** + low-HP red/pink bar detection |
| Bright sand / urns | False low-HP `Heal` triggers on bright terrain | Added **`hud_ok` dark-separator guard** + vision-gated `[E]` interact detector (`0` false positives on `urn_frame.ppm`) |
| Loot orbiting | Bot circled around shiny loot dots instead of grabbing | Upgraded to **`640×360`** + anti-orbit aiming (`AimL`/`AimR` → `Fwd` → `E`, `Grab=1` verified) |
| Trail stuck recovery | Premature `escape_stage` reset while still blocked | Added **`esc_guard` + 2-check `free_streak`** |
| Blind trail wandering | Local 3-lane view lacked macro heading | Added **Journeyer's Chart** map-check (`Tab` → Center → 8-ray scan → turn, checked every 6 s in Trail mode) |

---

## Quick Start & Reproduction

### 1. Dry-Run Simulation Test (Any OS, No Game Needed)

```bash
cargo test
cargo run --release -- --dry-run --trace dry.csv
```

### 2. Live Linux (KDE Wayland / PipeWire + `uinput`, Steam/Proton)

Requirements: Rust toolchain, Python 3 with PipeWire/D-Bus bindings (for `scripts/pw_capture.py`), and write access to `/dev/uinput`.

```bash
cargo build --release
python3 scripts/pw_capture.py | ./target/release/wukong-bot --stdin --delay 5 --trace run.csv
```

- Switch to *Black Myth: Wukong* (**16:9 Borderless Windowed**) during the `--delay 5` countdown.
- **`F8`** — Pause / Resume
- **`END`** — Emergency quit

### 3. Live Windows (Direct Win32 FFI)

```powershell
cargo build --release
.\target\release\wukong-bot.exe --delay 5 --trace run.csv
```

---

## Evaluation Protocol & Sim-to-Live Tracking (WIP)

Following the HL evaluation discipline:
- **Zero-shot `SimBackend` → Live:** `cargo test` verifies the synthetic boss fight cleanly; real-world HUD lighting, camera pitch, and frame pacing required the live iterations logged above.
- **Frozen-commit live benchmark *(pending)*:** Define target task (e.g., 10 consecutive boss or trail-to-shrine runs on one frozen commit hash), log every run including failures (`boss_dmg_dealt`, `player_dmg_taken`, `Grab`, `end_pos`, `policy_bytes`, `avg_vision_policy_us`), and record exact runtime flags.

---

## Part 2 — Timestamped Field Update (`2026-12-30 15:24 PST`)

We already hit the *"Tesla-killer FSD"* wall of **pure light/pixel path navigation**: steering solely from live first-person lighting and 3-lane RGB brightness breaks down fast on real 3D terrain (shadows, glare, blind corners, and look-alike open ground).

Our current workaround in progress is **macro navigation via the in-game map (Journeyer's Chart)** — periodically opening the map (`Tab`), centering, running an **8-ray scan** for open warm-colored trail directions, turning onto the heading, and closing with Right-Click (`Return`) while keeping the local 3-lane steerer and stuck detector running between checks.

---

## Part 3 — Timestamped Field Update (`2026-12-31 06:25 PST`)

27 live HL iterations in — and `src/policy.rs` is **still only `4,904 bytes`** (smaller than yesterday's `4,930 B`!) with **8/8 unit tests passing**:

- **SwiftVO-inspired optical flow (`src/vision.rs`):** Replaced raw edge diffs with green-channel upper/lower strip flow (`f4.min(f12) * upper_mad`) that cancels camera yaw and rejects swaying grass flicker.
- **Real-world stuck & map fixes:** Added `Act::Back` (`KEY_S` 750 ms + 120° turn) for rocky V-crevices, made Journeyer's Chart strictly on-demand (stuck escape stage 3), tightened parchment thresholds, debounced `map_open` across 3 consecutive scans (eliminating sunlit `Heavy` blips), and wired the 3-lane open-trail compass (`trail_dir`) into stage-0 escape.
- **Combat & HUD hardening from real traces:**
  - Floating thin crimson enemy HP bar detector (zero fire false positives) + calibrated Focus pips.
  - Elevated cliff lock-on (`top_lock`) detection & break so `Back`/`Sweep` can pan free.
  - Combat-gated `Dodge`/`Cloud`, raised threat-only engage threshold (`0.085 → 0.22`) to stop post-victory fiery-staff shadowboxing, animation-lock gated `Act::Heal` (no dropped gourd presses), blue **Mana bar probe** (`no_mana`) to skip empty-mana `Immob`/`Cloud` casts, and relaxed `hud_ok` separator ceiling (`240 → 320`) for sunlit rocks.
- **Human-free HL loop:** Added frozen 128-seed offline arena (`./target/release/wukong-bot --eval`, ~4 ms) + hands-free multi-episode live runner (`scripts/hl_loop.sh`).

---

## Part 4 — Timestamped Field Update (`2027-01-01 03:15 PST`, HL #137 / ep220)

- **Scale & reliability:** **137 HL iterations**, **220 live episodes**, **81/81 unit tests passing (0 warnings)**, **128/128 (100.0%)** on the offline HL Arena (`hl_index=0.9545+`), and `src/policy.rs` still squeezed under 5 KB at **`4,994 bytes`**.
- **Live gameplay highlights (`ep215–ep220`):**
  - **36,000 consecutive ticks with 0 deaths** across `ep215–ep219`, autonomously navigating from Crouching Tiger Temple cliff into Sandgate Village.
  - **Combat upgrades:** `320 ms` dodge cooldown for fast combo follow-ups (`#132`), Cloud Step cast before Heal when Immobilize is on cooldown (`#137`), gourd-sip tracking, and HP stability filtering.
  - **Shrine & loot upgrades:** Gourd-empty periodic Journeyer's Chart shrine seeking (`36 px` close off-road shrine fallback, `#135`), HUD-gated loot-dot scan (`#133`), `450 ms` dot-aim settle (`#136`), and left-border `[E]` prompt guard (`#134`).
- **Next frontier — Micro Visual Categorization (Zero-NN):** Hand-tuned RGB rules in `src/vision.rs` have grown to **~840 lines** fighting sunlit fence slits, rocks, and glints one patch at a time. Next step: a **Cranmer-style micro visual categorizer** ($S = X \cdot \nabla\nabla X \to$ low-frequency 2D cosine/DCT basis $\to$ closed-form ridge weights `W @ f`, quantized to a few hundred bytes, running in `<10 µs` in pure Rust) — see `docs/MICRO_VISION_DESIGN.md` and `scripts/fit_micro_vis.py`.

---

## Part 5 — Timestamped Field Update (`2027-01-01 12:35 PST`, `ep274` / **112/112 tests**)

- **Scale:** **46 new commits** (`ep221–ep274`), **`src/policy.rs` still `4,988 bytes`** (under 5 KB!), and **112/112 unit tests passing**.
- **Monarch active vision (`ep249–ep264`):** Live symmetric **`+10° / -20°` active micro-glance** steering (`open_score` + `60°` pivot on WALLED) and bounded **`REL_Y` horizon pitch** (`[-3, +3]`, decoupled after glances/map).
- **108 B micro-vision & combat hardening (`HL #138–#144`):** `src/micro_vis.rs` (`89.7%` i8 CV on real prompts), damage-lag-excluded HP fill (`g > 120`), `800 ms` post-Dodge heal gate, and threat-spike engage (`> 0.40`).
- **Vision Overhaul Stage 1–2 (`ep265–ep274`):**
  - Native **`1280×720` HD** & **`1920×1080` FHD (`--fhd`)** capture pyramid (`scripts/pw_capture.py`).
  - Standalone zero-NN **OCR** (`src/ocr.rs`), **2D BFS map pathfinder** (`src/map_nav.rs`, skip-shrine-behind BFS), and **Pause → Level → 360° Orbit → Commit** (`src/orbit.rs`).
  - **Stanley-style underfoot road + horizontal stair-tread** scene scoring (`src/scene.rs`), stair-aware `corridor.rs` hazard check, sunlit sandstone strata cliff penalty, red-orange brazier veto, and `12 s` post-rest shrine departure.

---

## References & Credits

- **Heuristic Learning paradigm:** Jiayi Weng (`@Trinkle23897`) — [*Beating Neural Nets with Code*](https://trinkle23897.github.io/beating-neural-nets/)
- **Real-world HL runtime patterns:** Jiahui Lei (`@JiahuiLei1998`) — [`JiahuiLei/Heuristic-Mimic`](https://github.com/JiahuiLei/Heuristic-Mimic)
- **Monocular visual odometry (green-channel upper/lower strip flow):** [`sqc-cyh/SwiftVO`](https://github.com/sqc-cyh/SwiftVO)
- **Pure-CPU Zephyr head-camera corridor/hazard vision:** [`missionhub-oss/zllm`](https://github.com/missionhub-oss/zllm/tree/main/demos/gait)
- **Navigation & retreat heuristics:** [`koriyoshi2041/heuristic-learning-experiments`](https://github.com/koriyoshi2041/heuristic-learning-experiments)
- **Micro zero-NN spectral vision (`X * ∇∇X` + cosine basis + linear weights):** Miles Cranmer (`@MilesCranmer`, 154-byte MNIST classifier)
- **Original contribution here:** Pure-Rust, zero-dependency, zero-NN live screen-capture & input bot (`640×360` / `720p` / `1080p` PipeWire/`uinput` + Win32) combining SwiftVO-style optical flow, Zephyr corridor RANSAC, Monarch active glance/pitch, zero-NN OCR, 2D BFS map pathfinding, and 360° active orbit in **`4,988 B`** of `policy.rs`.
