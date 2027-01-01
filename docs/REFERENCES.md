# External Heuristic Learning References (For Second Review)

> Consolidated list of external repos, files, and writeups reviewed for `wukong-bot` / `wukong-hl-bot`. Designed for quick inspection by the Desktop **Neon Orchestrator** during architectural reviews.

## Primary Code Repositories to Inspect

| Repo | Key File(s) to Review | What to Look For (`wukong-bot` Relevance) |
|---|---|---|
| [`JiahuiLei/Heuristic-Mimic`](https://github.com/JiahuiLei/Heuristic-Mimic) | `controller/runtime/runtime.cc`, `controller/cpp/online/mpc.cc` | Real-world zero-NN Unitree R1 controller. Two-speed reflex/planner split, `Timing<1000>` (`p50`/`p99`/`max`), `stale_tick`/`stale_plan` guards, `CLOCK_MONOTONIC` absolute deadlines. See [`HEURISTIC_MIMIC_NOTES.md`](HEURISTIC_MIMIC_NOTES.md). |
| [`koriyoshi2041/heuristic-learning-experiments`](https://github.com/koriyoshi2041/heuristic-learning-experiments) | `extensions/drone/USAGE.md`, `extensions/racing/USAGE.md`, `extensions/traffic/USAGE.md`, `extensions/roadpriority/USAGE.md` | **Drone:** map + local sensor waypoint blending (`3/32 → 26/32`, `1/32 → 31/32`). **Racing:** pure-RGB adaptive speed (`17/24 → 24/24`, `99/100`). **Traffic:** temporary retreat (`547/560`). **Roadpriority:** connectivity check before full replan (`1,080 → 197`). See [`PATH_NAV_NOTES.md`](PATH_NAV_NOTES.md). |
| [`sqc-cyh/SwiftVO`](https://github.com/sqc-cyh/SwiftVO) | `swiftvo.py`, `README.md` | **9,093 B** HL monocular visual odometry, **91.13 FPS** single CPU thread, zero GPU/NN. Upper/lower image split (yaw vs. forward/lateral), green-channel `18×30` strip matching, multi-stride (`1, 4, 12` frames). See [`PATH_NAV_NOTES.md`](PATH_NAV_NOTES.md). |
| [`missionhub-oss/zllm`](https://github.com/missionhub-oss/zllm/tree/main/demos/gait) | `demos/gait/policy/vision.c`, `demos/gait/camera.md`, `demos/gait/firmware/perception.c` | Pure-CPU zero-NN Zephyr head-camera vision (~280 lines C). Brightness-adaptive color+luma `contrast()`, 16-scanline corridor RANSAC centerline + single-wall fallback (`hw_corridor`), center-strip ridge vs. solid wall `hazards()`, ground `surface()` texture, 120 ms stale-view expiry. See [`ZEPHYR_CAMERA_NOTES.md`](ZEPHYR_CAMERA_NOTES.md). |
| [`Optimax14/robotics-in-977-bytes`](https://github.com/Optimax14/robotics-in-977-bytes) | `walk.py`, `README.md` | **977 B** zero-NN whole-body controller walking 12+ MuJoCo robots (919/1,040 tests, 10/18 unseen) via one unified least-squares objective (sim-only, perfect state, straight ahead). Key lesson: collapse competing `if/else` overrides into one unified bearing cost. See [`BRIDGE_STAIR_GEOMETRY.md`](BRIDGE_STAIR_GEOMETRY.md). |
| [`rpm-lab-umn/perceptive-locomotion`](https://rpm-lab-umn.github.io/perceptive-locomotion/) | [`index.html`](https://github.com/rpm-lab-umn/perceptive-locomotion) (`Old Ideas, New Authors`) | **1,599 lines C++, 44 tunable params, zero RL, zero MPC** — competitive with *Watch Your Step* RL on stairs/gaps/stones. Key gem: tiny **ego-centric `7×7` local terrain patch** (support minus obstructing edges) so the controller remembers walls/drop-offs right where it's about to step. See [`BRIDGE_STAIR_GEOMETRY.md`](BRIDGE_STAIR_GEOMETRY.md). |

## Foundational Writeups & Benchmarks

- **Jiayi Weng (`@Trinkle23897`) — [*Beating Neural Nets with Code*](https://trinkle23897.github.io/beating-neural-nets/)**
  - Core framing: *"A reflex might just be a cache for intelligence."* Program-space search, zero runtime tokens, byte-size reporting.
  - Companion repo (referenced in post; may require access / Git LFS): `https://github.com/Trinkle23897/beating-neural-nets`
- **Additional Pure-RGB / ~1–5 KB HL Demos Cited in Notes**
  - `@MilesCranmer` — `154 B` MNIST classifier (`S = X * ∇∇X` → low-freq cosine basis → `W @ f`). See [`MICRO_VISION_DESIGN.md`](MICRO_VISION_DESIGN.md).
  - [`cheng-haha.github.io/DemoParty/`](https://cheng-haha.github.io/DemoParty/) (`@z_code68632`, RGB + joints only, `97.75%` under random geometry)
  - `@yq_acc` — `1,593 B` Python, RGB alone, all 5 tasks, `2,100/2,100` fresh trials (X)
  - `@cheng_zhenglin` — `999 B`, point-cloud clustering, `99.8%` perturbed (X)
  - `@ZenghaoTang` — `4,868 B`, `998/1,000` held-out trials, readable layout (X)

## Suggested Second-Review Prompt for Desktop Neon Orchestrator

```text
Run `git pull origin main` and read `docs/REFERENCES.md`, `docs/PATH_NAV_NOTES.md`, and `docs/HEURISTIC_MIMIC_NOTES.md`.
Fetch/inspect the key files in `sqc-cyh/SwiftVO` (`swiftvo.py`) and `koriyoshi2041/heuristic-learning-experiments` (`extensions/drone`, `extensions/racing`, `extensions/traffic`, `extensions/roadpriority`) directly if helpful, then recommend the single highest-ROI next change for `src/vision.rs` / `src/policy.rs`.
```
