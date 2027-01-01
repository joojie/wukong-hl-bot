use crate::policy::{self, Act, Mem};
use crate::vision::State;

/// Frozen, zero-dependency, 128-seed Heuristic Learning evaluator.
/// Runs offline in milliseconds so an agent can iterate `src/policy.rs` human-free:
///   1. Combat Arena (32 seeds): randomized boss combos, glare dropouts, heal-interrupts
///   2. Loot Hunter (32 seeds): randomized dot offset, camera drift, mid-approach ambushes
///   3. Trail & Map Maze (32 seeds): turns, rock walls, ledges, dead-ends + 1.9s/1.4s map fades
///   4. Sim2Real Perturbation Stress (32 seeds): offset map headings, sensor jitter, ambushes

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self { Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xBF58_476D_1CE4_E5B9) }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn f32(&mut self) -> f32 { ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32) }
    fn range(&mut self, lo: f32, hi: f32) -> f32 { lo + (hi - lo) * self.f32() }
    fn usize(&mut self, n: usize) -> usize { (self.next_u64() as usize) % n }
}

struct EpResult {
    seed: u64,
    passed: bool,
    score: f32,
    reason: &'static str,
    detail: String,
}

pub fn run_eval(policy_bytes: usize, verbose: bool) {
    const N: u64 = 32;
    let suites: [(&str, fn(u64) -> EpResult); 4] = [
        ("combat", eval_combat),
        ("loot", eval_loot),
        ("trail", eval_trail),
        ("perturb", eval_perturb),
    ];

    let (mut total_pass, mut total_eps, mut score_sum) = (0u32, 0u32, 0.0f32);
    println!("=== HL Offline Arena (128 seeds | policy_bytes={policy_bytes}) ===");

    for (name, f) in suites {
        let (mut pass, mut s_sum) = (0u32, 0.0f32);
        let mut worst: Option<EpResult> = None;
        for i in 0..N {
            let r = f(1000 + i);
            if r.passed { pass += 1; }
            s_sum += r.score;
            if verbose && !r.passed {
                println!("  [{name} seed={}] FAIL ({}) {}", r.seed, r.reason, r.detail);
            }
            let replace = match &worst {
                None => !r.passed,
                Some(w) => !r.passed && r.score < w.score,
            };
            if replace { worst = Some(r); }
        }
        total_pass += pass;
        total_eps += N as u32;
        score_sum += s_sum;
        let avg = s_sum / N as f32;
        print!("  {name:<8}: {pass:>2}/{N} ({:>5.1}%) | avg_score={avg:.3}", 100.0 * pass as f32 / N as f32);
        if let Some(w) = worst {
            println!(" | worst: seed={} {} ({})", w.seed, w.reason, w.detail);
        } else {
            println!(" | ALL PASS");
        }
    }

    let rate = 100.0 * total_pass as f32 / total_eps as f32;
    let mean_score = score_sum / total_eps as f32;
    // Slight tie-breaker favoring smaller policies once performance is high.
    let size_pen = (policy_bytes as f32 / 10_000.0) * 0.05;
    let hl_index = (mean_score - size_pen).max(0.0);
    println!("----------------------------------------------------------------");
    println!(
        "TOTAL: {total_pass}/{total_eps} ({rate:.1}%) | mean_score={mean_score:.4} | policy_bytes={policy_bytes} | hl_index={hl_index:.4}"
    );
}

/// Evaluate 3 disjoint populations (Train / Validation / Blind) to expose overfitting vs generalization.
pub fn run_eval_splits(policy_bytes: usize, verbose: bool) {
    let suites: [(&str, fn(u64) -> EpResult); 4] = [
        ("combat", eval_combat),
        ("loot", eval_loot),
        ("trail", eval_trail),
        ("perturb", eval_perturb),
    ];
    let splits: [(&str, u64, u64); 3] = [
        ("TRAIN", 1000, 32),
        ("VAL", 2000, 32),
        ("BLIND", 9000, 64),
    ];
    println!("=== HL Split Generalization Benchmark (policy_bytes={policy_bytes}) ===");
    let size_pen = (policy_bytes as f32 / 10_000.0) * 0.05;
    let mut train_mean = 0.0f32;
    let mut blind_mean = 0.0f32;

    for (sname, base, count) in splits {
        let (mut pass_tot, mut eps_tot, mut sum_tot) = (0u32, 0u32, 0.0f32);
        let mut parts = Vec::new();
        for (name, f) in suites {
            let (mut pass, mut s_sum) = (0u32, 0.0f32);
            for i in 0..count {
                let r = f(base + i);
                if r.passed { pass += 1; }
                s_sum += r.score;
                if verbose && !r.passed {
                    println!("  [{sname}/{name} seed={}] FAIL ({}) {}", r.seed, r.reason, r.detail);
                }
            }
            pass_tot += pass;
            eps_tot += count as u32;
            sum_tot += s_sum;
            parts.push(format!("{name}={pass}/{count}"));
        }
        let mean = sum_tot / eps_tot as f32;
        let hl = (mean - size_pen).max(0.0);
        if sname == "TRAIN" { train_mean = mean; }
        if sname == "BLIND" { blind_mean = mean; }
        println!(
            "  {sname:<5}: {pass_tot:>3}/{eps_tot:<3} ({:>5.1}%) | mean={mean:.4} | hl_index={hl:.4} | {}",
            100.0 * pass_tot as f32 / eps_tot as f32,
            parts.join(" ")
        );
    }
    let gap = train_mean - blind_mean;
    println!("----------------------------------------------------------------");
    println!("GENERALIZATION GAP (TRAIN - BLIND): {gap:+.4}");
}

/// Sweep adversarial perturbation severity (level 1..=6) to find the minimal failure boundary.
pub fn run_eval_adversarial(policy_bytes: usize) {
    println!("=== HL Adversarial Boundary Finder (levels 1..=6, 32 seeds/level | policy_bytes={policy_bytes}) ===");
    let mut combat_break: Option<(u32, u32, EpResult)> = None;
    let mut trail_break: Option<(u32, u32, EpResult)> = None;

    for lvl in 1..=6u32 {
        let (mut c_pass, mut t_pass) = (0u32, 0u32);
        let mut c_fail: Option<EpResult> = None;
        let mut t_fail: Option<EpResult> = None;
        for i in 0..32u64 {
            let rc = eval_combat_adv(5000 + i, lvl);
            if rc.passed { c_pass += 1; } else if c_fail.is_none() { c_fail = Some(rc); }
            let rt = eval_trail_adv(5000 + i, lvl);
            if rt.passed { t_pass += 1; } else if t_fail.is_none() { t_fail = Some(rt); }
        }
        let windup_lo = 220u64.saturating_sub((lvl as u64 - 1) * 22).max(100);
        let stam0 = (1.0 - (lvl as f32 - 1.0) * 0.14).max(0.20);
        let glare_pct = (5 + (lvl - 1) * 6).min(38);
        let map_err_pct = (20 + (lvl - 1) * 10).min(75);
        println!(
            "  level={lvl} (windup>={windup_lo}ms stam0={stam0:.2} glare={glare_pct}% map_err={map_err_pct}%) | combat={c_pass:>2}/32 | trail={t_pass:>2}/32"
        );
        if combat_break.is_none() {
            if let Some(f) = c_fail { combat_break = Some((lvl, c_pass, f)); }
        }
        if trail_break.is_none() {
            if let Some(f) = t_fail { trail_break = Some((lvl, t_pass, f)); }
        }
    }
    println!("----------------------------------------------------------------");
    match combat_break {
        Some((lvl, pass, f)) => println!(
            "  COMBAT first breaks at level={lvl} ({pass}/32) — seed={} reason={} ({})",
            f.seed, f.reason, f.detail
        ),
        None => println!("  COMBAT survived all adversarial levels (32/32 at level 6)!"),
    }
    match trail_break {
        Some((lvl, pass, f)) => println!(
            "  TRAIL  first breaks at level={lvl} ({pass}/32) — seed={} reason={} ({})",
            f.seed, f.reason, f.detail
        ),
        None => println!("  TRAIL  survived all adversarial levels (32/32 at level 6)!"),
    }
}

fn eval_combat_adv(seed: u64, level: u32) -> EpResult {
    let mut rng = Rng::new(seed ^ 0xAD71_0001 ^ (level as u64 * 97));
    let mut m = Mem::default();
    let mut hp = 1.0f32;
    let mut stam = (1.0 - (level as f32 - 1.0) * 0.14).max(0.20);
    let mut boss = rng.range(0.95, 1.25);
    let boss_init = boss;
    let mut focus = 0.0f32;
    let mut immob_until = 0u64;
    let mut next_atk = rng.range(700.0, 1800.0) as u64;
    let mut windup_end = 0u64;
    let mut combo_left = 0u8;
    let mut heal_until = 0u64;
    let mut heals = 0u32;
    let mut dodges = 0u32;
    let mut hits_taken = 0u32;
    let mut false_heals = 0u32;
    let mut self_swing_until = 0u64;
    let windup_lo = 220.0 - ((level as f32 - 1.0) * 22.0).min(120.0);
    let windup_hi = windup_lo + 110.0;
    let glare_p = (0.05 + (level as f32 - 1.0) * 0.06).min(0.38);
    let max_combo = if level >= 4 { 2u8 } else { 1u8 };

    const DT: u64 = 17;
    for tick in 0..2400u64 {
        let t = tick * DT;
        stam = (stam + 0.0082).min(1.0);
        if heal_until > 0 && t >= heal_until { hp = (hp + 0.42).min(1.0); heal_until = 0; }
        if windup_end == 0 && t >= next_atk && t >= immob_until && boss > 0.0 {
            windup_end = t + rng.range(windup_lo, windup_hi) as u64;
            if combo_left == 0 && rng.f32() < 0.45 + 0.05 * level as f32 { combo_left = max_combo; }
        }
        let mut threat = if windup_end > 0 { rng.range(0.30, 0.48) } else { rng.range(0.01, 0.08) };
        if t < self_swing_until { threat = threat.max(rng.range(0.24, 0.31)); }
        if windup_end > 0 && t >= windup_end {
            hp = (hp - rng.range(0.20, 0.30)).max(0.0);
            hits_taken += 1;
            heal_until = 0;
            windup_end = 0;
            next_atk = if combo_left > 0 { combo_left -= 1; t + rng.range(430.0, 620.0) as u64 }
                else { t + rng.range(1100.0, 2100.0) as u64 };
        }
        let glare = rng.f32() < glare_p;
        let s = State {
            hp: if glare { 0.0 } else { hp },
            stamina: stam,
            focus: (focus as u8).min(3),
            boss_hp: (boss / boss_init).clamp(0.0, 1.0),
            threat,
            world_flow: 0.12,
            ..Default::default()
        };
        match policy::step(s, t, &mut m) {
            Act::Light if t >= heal_until && stam > 0.10 => {
                stam = (stam - 0.08).max(0.0); boss = (boss - 0.032).max(0.0);
                focus = (focus + 0.34).min(3.0); self_swing_until = t + 260;
            }
            Act::Heavy if t >= heal_until && stam > 0.15 => {
                stam = (stam - 0.16).max(0.0);
                boss = (boss - 0.055 * (1.0 + 0.45 * focus.floor())).max(0.0);
                focus = 0.0; self_swing_until = t + 450;
            }
            Act::Dodge if stam > 0.12 => {
                stam = (stam - 0.14).max(0.0); dodges += 1; heal_until = 0;
                if windup_end > 0 {
                    windup_end = 0; focus = (focus + 0.55).min(3.0);
                    next_atk = if combo_left > 0 { combo_left -= 1; t + rng.range(480.0, 660.0) as u64 }
                        else { t + rng.range(1100.0, 2100.0) as u64 };
                }
            }
            Act::Cloud => { windup_end = 0; next_atk = t + 1800; }
            Act::Heal => { if glare { false_heals += 1; } else if heals < 5 { heals += 1; heal_until = t + 820; } }
            Act::Immob => { immob_until = t + 3200; windup_end = 0; }
            _ => {}
        }
        if hp <= 0.01 {
            return EpResult { seed, passed: false, score: 0.0, reason: "died",
                detail: format!("boss_left={:.2} hits={hits_taken} dodges={dodges} heals={heals}", boss / boss_init) };
        }
        if boss <= 0.01 {
            let passed = hp > 0.05 && false_heals == 0;
            return EpResult { seed, passed, score: if passed { 1.0 } else { 0.5 },
                reason: if false_heals > 0 { "false_heal" } else { "ok" },
                detail: format!("hp={hp:.2} hits={hits_taken} false_heals={false_heals}") };
        }
    }
    EpResult { seed, passed: false, score: 0.0, reason: "timeout",
        detail: format!("boss_left={:.2} hp={hp:.2}", boss / boss_init) }
}

fn eval_trail_adv(seed: u64, level: u32) -> EpResult {
    let mut rng = Rng::new(seed ^ 0xAD71_7A11 ^ (level as u64 * 131));
    let mut m = Mem::default();
    let mut seg_dir = [0i32; 5];
    let mut seg_obs = [0u8; 5];
    let mut seg_len = [0.0f32; 5];
    for i in 0..5 {
        seg_dir[i] = if i == 0 { 0 } else { (seg_dir[i - 1] + 1 + rng.usize(3) as i32) % 4 };
        seg_obs[i] = if i == 0 { 1 } else { rng.usize(4) as u8 };
        seg_len[i] = rng.range(5.0, 8.0);
    }
    let (mut seg, mut seg_prog, mut total_prog, mut heading, mut obs_cleared) = (0usize, 0.0f32, 0.0f32, 0i32, false);
    let (mut hp, mut stam) = (1.0f32, (1.0 - (level as f32 - 1.0) * 0.14).max(0.20));
    let (mut map_open, mut map_open_at, mut map_close_at, mut map_centered, mut false_heals) = (false, 0u64, 0u64, false, 0u32);
    let ambush_at = rng.range(3500.0, 12000.0) as u64;
    let (mut ambush_windup, mut enemy_hp) = (0u64, 0.35 + 0.06 * level as f32);
    let map_err_p = (0.20 + (level as f32 - 1.0) * 0.10).min(0.75);
    let glare_p = (0.05 + (level as f32 - 1.0) * 0.06).min(0.38);

    const DT: u64 = 17;
    for tick in 0..2100u64 {
        let t = tick * DT;
        stam = (stam + 0.0085).min(1.0);
        if map_open_at > 0 && t >= map_open_at { map_open = true; map_open_at = 0; map_centered = false; }
        if map_close_at > 0 && t >= map_close_at { map_open = false; map_close_at = 0; map_centered = false; }
        let mut threat = 0.02;
        if t >= ambush_at && enemy_hp > 0.0 {
            if ambush_windup == 0 { ambush_windup = t + 300; }
            threat = 0.38;
            if t >= ambush_windup { hp = (hp - 0.24).max(0.0); ambush_windup = t + 1200; }
        }
        let want = seg_dir[seg];
        let obs = if obs_cleared { 0 } else { seg_obs[seg] };
        let blocked = heading != want || obs != 0;
        let diff = (want - heading).rem_euclid(4);
        let trail_dir = if !blocked { 0 } else if diff == 1 { 1 } else if diff == 3 { -1 } else if obs == 1 { 1 } else { -1 };
        let mut map_turn = diff as u8;
        if map_centered && rng.f32() < map_err_p {
            map_turn = ((map_turn as i32 + if rng.f32() < 0.5 { 1 } else { -1 }).rem_euclid(4)) as u8;
        }
        let flow = (if blocked { 0.04 } else { 0.25 } + rng.range(-0.05, 0.05)).max(0.0);
        let glare = rng.f32() < glare_p;
        let s = State {
            hp: if glare || map_open { 0.0 } else { hp },
            stamina: stam,
            boss_hp: if t >= ambush_at && enemy_hp > 0.0 { enemy_hp } else { 0.0 },
            threat: if map_open { 0.0 } else { threat },
            trail_dir,
            world_flow: if map_open { 0.0 } else { flow },
            map_open,
            map_turn: if map_centered { map_turn } else { 0 },
            ..Default::default()
        };
        match policy::step(s, t, &mut m) {
            Act::Map if !map_open && map_open_at == 0 => { map_open_at = t + 1850; }
            Act::Lock if map_open => { map_centered = true; }
            Act::Heavy if map_open => { map_close_at = t + 1050; }
            Act::Sweep if !map_open => { heading = (heading + 1) % 4; if obs == 3 { obs_cleared = true; } }
            Act::Right | Act::Left if !map_open => {
                if obs == 1 { obs_cleared = true; } else if obs != 2 && heading != want { heading = (heading + 1) % 4; }
            }
            Act::Jump if !map_open => { if obs == 2 { obs_cleared = true; } }
            Act::Sprint | Act::Fwd if !map_open && !blocked => {
                if obs == 0 {
                    seg_prog += 1.45; total_prog += 1.45;
                    if seg_prog >= seg_len[seg] { seg_prog = 0.0; obs_cleared = false; seg += 1; if seg >= 5 { break; } }
                }
            }
            Act::Dodge if stam > 0.12 => { stam = (stam - 0.14).max(0.0); if ambush_windup > 0 { ambush_windup = t + 1200; } }
            Act::Light | Act::Heavy if !map_open && enemy_hp > 0.0 && t >= ambush_at => {
                enemy_hp = (enemy_hp - 0.08).max(0.0); if enemy_hp <= 0.0 { ambush_windup = 0; }
            }
            Act::Heal => { if glare || map_open { false_heals += 1; } else { hp = (hp + 0.40).min(1.0); } }
            _ => {}
        }
        if hp <= 0.01 { break; }
    }
    let goal = 16.0;
    let passed = total_prog >= goal && hp > 0.05 && false_heals == 0;
    EpResult {
        seed, passed, score: if passed { 1.0 } else { 0.0 },
        reason: if passed { "ok" } else if hp <= 0.05 { "died" } else if false_heals > 0 { "false_heal" } else { "stuck" },
        detail: format!("prog={total_prog:.1}/{goal:.0} seg={seg}/5 hp={hp:.2} false_heals={false_heals}"),
    }
}

/// Suite 1: Randomized boss fight (combos, telegraph jitter, self-swing noise, heal-interrupts, glare dropouts).
fn eval_combat(seed: u64) -> EpResult {
    let mut rng = Rng::new(seed ^ 0xC0B4_7001);
    let mut m = Mem::default();
    let mut hp = 1.0f32;
    let mut stam = 1.0f32;
    let mut boss = rng.range(0.85, 1.15);
    let boss_init = boss;
    let mut focus = 0.0f32;
    let mut immob_until = 0u64;
    let mut next_atk = rng.range(900.0, 2200.0) as u64;
    let mut windup_end = 0u64;
    let mut combo_left = 0u8;
    let mut heal_until = 0u64;
    let mut heals = 0u32;
    let mut dodges = 0u32;
    let mut hits_taken = 0u32;
    let mut false_heals = 0u32;
    let mut self_swing_until = 0u64;

    const DT: u64 = 17; // ~60 Hz
    for tick in 0..2400u64 {
        let t = tick * DT;
        stam = (stam + 0.0085).min(1.0);

        if heal_until > 0 && t >= heal_until {
            hp = (hp + 0.42).min(1.0);
            heal_until = 0;
        }
        if windup_end == 0 && t >= next_atk && t >= immob_until && boss > 0.0 {
            let dur = rng.range(220.0, 380.0) as u64;
            windup_end = t + dur;
            if combo_left == 0 && rng.f32() < 0.40 { combo_left = 1; }
        }
        let mut threat = if windup_end > 0 { rng.range(0.30, 0.48) } else { rng.range(0.01, 0.07) };
        if t < self_swing_until { threat = threat.max(rng.range(0.24, 0.31)); } // self-animation motion

        // Attack lands if not dodged before windup_end
        if windup_end > 0 && t >= windup_end {
            hp = (hp - rng.range(0.18, 0.28)).max(0.0);
            hits_taken += 1;
            heal_until = 0; // hit interrupts slow heal
            windup_end = 0;
            next_atk = if combo_left > 0 {
                combo_left -= 1;
                t + rng.range(480.0, 680.0) as u64
            } else {
                t + rng.range(1300.0, 2600.0) as u64
            };
        }

        let glare = rng.f32() < 0.03; // occasional HUD occlusion dropout
        let s = State {
            hp: if glare { 0.0 } else { hp },
            stamina: stam,
            focus: (focus as u8).min(3),
            boss_hp: (boss / boss_init).clamp(0.0, 1.0),
            threat,
            world_flow: 0.12,
            ..Default::default()
        };

        let act = policy::step(s, t, &mut m);
        match act {
            Act::Light if t >= heal_until && stam > 0.10 => {
                stam = (stam - 0.08).max(0.0);
                boss = (boss - 0.032).max(0.0);
                focus = (focus + 0.34).min(3.0);
                self_swing_until = t + 260;
            }
            Act::Heavy if t >= heal_until && stam > 0.15 => {
                stam = (stam - 0.16).max(0.0);
                let mult = 1.0 + 0.45 * (focus.floor());
                boss = (boss - 0.055 * mult).max(0.0);
                focus = 0.0;
                self_swing_until = t + 450;
            }
            Act::Dodge if stam > 0.12 => {
                stam = (stam - 0.14).max(0.0);
                dodges += 1;
                heal_until = 0;
                if windup_end > 0 {
                    windup_end = 0;
                    focus = (focus + 0.55).min(3.0); // perfect dodge builds focus
                    next_atk = if combo_left > 0 {
                        combo_left -= 1;
                        t + rng.range(520.0, 720.0) as u64
                    } else {
                        t + rng.range(1200.0, 2400.0) as u64
                    };
                }
            }
            Act::Cloud => {
                windup_end = 0;
                next_atk = t + 1800;
            }
            Act::Heal => {
                if glare { false_heals += 1; }
                else if heals < 5 { heals += 1; heal_until = t + 820; }
            }
            Act::Immob => {
                immob_until = t + 3200;
                windup_end = 0;
            }
            _ => {}
        }

        if hp <= 0.01 {
            let dealt = (boss_init - boss) / boss_init;
            return EpResult {
                seed, passed: false, score: dealt * 0.4,
                reason: "died",
                detail: format!("boss_left={:.2} hits={hits_taken} dodges={dodges} heals={heals}", boss / boss_init),
            };
        }
        if boss <= 0.01 {
            let score = (0.65 + 0.35 * hp - 0.05 * false_heals as f32).clamp(0.0, 1.0);
            return EpResult {
                seed, passed: hp > 0.05 && false_heals == 0, score,
                reason: if false_heals > 0 { "false_heal" } else { "ok" },
                detail: format!("hp={hp:.2} hits={hits_taken} dodges={dodges} ticks={tick}"),
            };
        }
    }
    let dealt = (boss_init - boss) / boss_init;
    EpResult {
        seed, passed: false, score: dealt * 0.5,
        reason: "timeout",
        detail: format!("boss_left={:.2} hp={hp:.2} hits={hits_taken} dodges={dodges}", boss / boss_init),
    }
}

/// Suite 2: Loot aiming & grabbing without orbiting, including occasional ambush mid-approach.
fn eval_loot(seed: u64) -> EpResult {
    let mut rng = Rng::new(seed ^ 0x1007_5EED);
    let mut m = Mem::default();
    let mut dot_x = rng.range(-0.85, 0.85);
    if dot_x.abs() < 0.18 { dot_x = if dot_x < 0.0 { -0.45 } else { 0.45 }; }
    let mut dist = rng.range(2.2, 5.5);
    let turn_gain = rng.range(0.14, 0.28); // varies per camera sensitivity
    let ambush_at = if rng.f32() < 0.45 { rng.range(1200.0, 3500.0) as u64 } else { u64::MAX };
    let mut ambush_windup = 0u64;
    let mut hp = 1.0f32;
    let mut stam = 1.0f32;
    let mut grabbed = false;
    let mut aims = 0u32;
    let mut fwds = 0u32;

    const DT: u64 = 17;
    for tick in 0..900u64 {
        let t = tick * DT;
        stam = (stam + 0.01).min(1.0);
        if t >= ambush_at && ambush_windup == 0 && t < ambush_at + 100 {
            ambush_windup = t + 300;
        }
        let mut threat = 0.02;
        if ambush_windup > 0 {
            threat = 0.38;
            if t >= ambush_windup {
                hp = (hp - 0.30).max(0.0);
                ambush_windup = 0;
            }
        }
        let prompt = dist <= 0.75 && dot_x.abs() <= 0.28;
        let has_dot = !prompt && dist > 0.4 && dot_x.abs() <= 0.95;

        let s = State {
            hp, stamina: stam, threat, prompt,
            has_dot, dot_x: if has_dot { dot_x } else { 0.0 },
            world_flow: 0.18,
            ..Default::default()
        };

        match policy::step(s, t, &mut m) {
            Act::AimL => { dot_x += turn_gain; aims += 1; }
            Act::AimR => { dot_x -= turn_gain; aims += 1; }
            Act::Fwd | Act::Sprint => {
                fwds += 1;
                if dot_x.abs() < 0.25 {
                    dist = (dist - 0.95).max(0.0);
                    dot_x *= 1.08; // perspective widens slightly as you close in
                } else {
                    // Walking off-angle orbits past the item!
                    dist = (dist - 0.25).max(0.4);
                    dot_x += dot_x.signum() * 0.12;
                }
            }
            Act::Interact if prompt => { grabbed = true; break; }
            Act::Dodge if stam > 0.12 => {
                stam = (stam - 0.14).max(0.0);
                ambush_windup = 0;
            }
            _ => {}
        }
        if hp <= 0.01 { break; }
    }

    let passed = grabbed && hp > 0.5;
    let score = if passed { (1.0 - (aims as f32 / 40.0).min(0.3)) * hp } else { (1.0 - (dist / 6.0).min(1.0)) * 0.4 };
    EpResult {
        seed, passed, score,
        reason: if passed { "ok" } else if hp <= 0.5 { "ambushed" } else if dot_x.abs() > 0.95 { "lost_dot" } else { "orbit_timeout" },
        detail: format!("dist={dist:.2} dot_x={dot_x:.2} hp={hp:.2} aims={aims} fwds={fwds}"),
    }
}

/// Suite 3: Trail + Obstacle + Journeyer's Chart maze (turns, rock blocks, ledges, dead-ends).
fn eval_trail(seed: u64) -> EpResult { run_trail_sim(seed, false) }

/// Suite 4: Sim2Real perturbations (offset map heading, sensor jitter, glare dropouts, trail ambush).
fn eval_perturb(seed: u64) -> EpResult { run_trail_sim(seed ^ 0x51A2_BEEF, true) }

fn run_trail_sim(seed: u64, perturbed: bool) -> EpResult {
    let mut rng = Rng::new(seed ^ 0x7A11_0001);
    let mut m = Mem::default();

    // Generate 5 trail segments: each has a required heading (0..3 in 90-deg units),
    // length, and an obstacle type: 0=clear, 1=side-rock (Left/Right clears), 2=ledge (Jump clears), 3=dead-end (Map reveals new heading).
    let mut seg_dir = [0i32; 5];
    let mut seg_obs = [0u8; 5];
    let mut seg_len = [0.0f32; 5];
    for i in 0..5 {
        seg_dir[i] = if i == 0 { 0 } else { (seg_dir[i - 1] + 1 + rng.usize(3) as i32) % 4 };
        seg_obs[i] = if i == 0 { 1 } else { rng.usize(4) as u8 };
        seg_len[i] = rng.range(4.5, 7.5);
    }

    let mut seg = 0usize;
    let mut seg_prog = 0.0f32;
    let mut total_prog = 0.0f32;
    let mut heading = 0i32; // 0..3
    let mut obs_cleared = false;
    let mut hp = 1.0f32;
    let mut stam = 1.0f32;
    let mut map_open = false;
    let mut map_open_at = 0u64;
    let mut map_close_at = 0u64;
    let mut map_centered = false;
    let mut map_opens = 0u32;
    let mut false_heals = 0u32;
    let mut ambush_at = if perturbed { rng.range(4000.0, 14000.0) as u64 } else { u64::MAX };
    let mut ambush_windup = 0u64;
    let mut enemy_hp = if perturbed { 0.35 } else { 0.0 };

    const DT: u64 = 17;
    for tick in 0..2100u64 {
        let t = tick * DT;
        stam = (stam + 0.009).min(1.0);

        if map_open_at > 0 && t >= map_open_at { map_open = true; map_open_at = 0; map_centered = false; }
        if map_close_at > 0 && t >= map_close_at { map_open = false; map_close_at = 0; map_centered = false; }

        // Optional mid-trail ambush in perturbed suite
        let mut threat = 0.02;
        if perturbed && t >= ambush_at && enemy_hp > 0.0 {
            if ambush_windup == 0 { ambush_windup = t + 320; }
            threat = 0.35;
            if t >= ambush_windup {
                hp = (hp - 0.22).max(0.0);
                ambush_windup = t + 1400;
            }
        }

        let want = seg_dir[seg];
        let blocked_by_heading = heading != want;
        let obs = if obs_cleared { 0 } else { seg_obs[seg] };
        let blocked = blocked_by_heading || obs != 0;

        // Real 3-lane trail signal: -1 left open, 0 center open, +1 right open
        let diff = (want - heading).rem_euclid(4);
        let trail_dir = if !blocked { 0 } else if diff == 1 { 1 } else if diff == 3 { -1 } else if obs == 1 { 1 } else { -1 };

        // Map turn count (in 90-deg sweeps), optionally offset by ±1 in perturbed mode (like extensions/drone!)
        let mut map_turn = diff as u8;
        if perturbed && map_centered && rng.f32() < 0.20 {
            map_turn = ((map_turn as i32 + if rng.f32() < 0.5 { 1 } else { -1 }).rem_euclid(4)) as u8;
        }

        // World flow drops when wedged, with sensor jitter in perturbed mode
        let base_flow = if blocked { 0.05 } else { 0.28 };
        let flow = (base_flow + if perturbed { rng.range(-0.04, 0.06) } else { rng.range(-0.02, 0.02) }).max(0.0);
        let glare = perturbed && rng.f32() < 0.05;

        let s = State {
            hp: if glare || map_open { 0.0 } else { hp },
            stamina: stam,
            boss_hp: if perturbed && t >= ambush_at && enemy_hp > 0.0 { enemy_hp } else { 0.0 },
            threat: if map_open { 0.0 } else { threat },
            trail_dir,
            world_flow: if map_open { 0.0 } else { flow },
            map_open,
            map_turn: if map_centered { map_turn } else { 0 },
            ..Default::default()
        };

        match policy::step(s, t, &mut m) {
            Act::Map if !map_open && map_open_at == 0 => {
                map_open_at = t + 1850; // matches real 1.9s fade-in
                map_opens += 1;
            }
            Act::Lock if map_open => { map_centered = true; }
            Act::Heavy if map_open => { map_close_at = t + 1050; } // right-click Return closes map
            Act::Sweep if !map_open => { heading = (heading + 1) % 4; if obs == 3 { obs_cleared = true; } }
            Act::Right | Act::Left if !map_open => {
                if obs == 1 { obs_cleared = true; }
                else if obs != 2 && blocked_by_heading { heading = (heading + 1) % 4; }
            }
            Act::Jump if !map_open => { if obs == 2 { obs_cleared = true; } }
            Act::Sprint | Act::Fwd if !map_open => {
                if !blocked {
                    let step_d = if matches!(obs, 0) { 1.45 } else { 0.0 };
                    seg_prog += step_d;
                    total_prog += step_d;
                    if seg_prog >= seg_len[seg] {
                        seg_prog = 0.0;
                        obs_cleared = false;
                        seg += 1;
                        if seg >= 5 { break; }
                    }
                }
            }
            Act::Dodge if stam > 0.12 => {
                stam = (stam - 0.14).max(0.0);
                if ambush_windup > 0 { ambush_windup = t + 1300; }
            }
            Act::Light | Act::Heavy if !map_open && enemy_hp > 0.0 && t >= ambush_at => {
                enemy_hp = (enemy_hp - 0.08).max(0.0);
                if enemy_hp <= 0.0 { ambush_at = u64::MAX; ambush_windup = 0; }
            }
            Act::Heal => {
                if glare || map_open { false_heals += 1; }
                else { hp = (hp + 0.40).min(1.0); }
            }
            _ => {}
        }
        if hp <= 0.01 { break; }
    }

    let goal = if perturbed { 16.0 } else { 22.0 };
    let passed = total_prog >= goal && hp > 0.05 && false_heals == 0;
    let score = ((total_prog / goal).min(1.0) * 0.85 + 0.15 * hp - 0.1 * false_heals as f32).clamp(0.0, 1.0);
    EpResult {
        seed, passed, score,
        reason: if passed { "ok" } else if hp <= 0.05 { "died" } else if false_heals > 0 { "false_heal" } else { "stuck" },
        detail: format!("prog={total_prog:.1}/{goal:.0} seg={seg}/5 hp={hp:.2} maps={map_opens}"),
    }
}
