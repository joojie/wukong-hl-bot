pub const W: usize = 640;
pub const H: usize = 360;

#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    pub hp: f32,
    pub stamina: f32,
    pub focus: u8,
    pub boss_hp: f32,
    pub threat: f32,
    pub prompt: bool,
    pub pl: bool, // prompt label is long (e.g. Keeper's Shrine "Offer Incense"): keep the 4 s settle
    pub dot_x: f32, // -1.0..+1.0 horizontal offset from center when a loot/interact dot is visible; 0.0 if none
    pub has_dot: bool,
    pub trail_dir: i8, // -1 left open, 0 center open, +1 right open
    pub world_flow: f32,
    pub map_open: bool,
    pub map_turn: u8,
    pub map_sure: bool,
    pub map_shrine: u8, // 90-degree turns to the nearest white Keeper's Shrine icon
    pub map_shrine_ok: bool,
    pub map_shrine_road: u8, // nearest shrine icon along the clearest open-road turn
    pub map_shrine_road_ok: bool,
    pub top_lock: bool,
    pub no_mana: bool,
    pub menu: bool,
    pub gourd: bool, // gourd HUD shows at least one sip remaining
    pub gourd_lvl: u8, // white fill count of the gourd HUD (0..~65)
}

pub struct Vision {
    prev_roi: [u8; 256],
    vo_ring: [[u8; 256]; 12],
    vo_idx: usize,
    vo_count: usize,
    last_flow: f32,
    primed: bool,
    tick: u64,
    last_prompt: bool,
    last_prompt_long: bool,
    last_dot: Option<f32>,
    dot_hold: u8,
    last_trail: i8,
    last_map_open: bool,
    last_map_turn: u8,
    last_map_sure: bool,
    last_map_shrine: u8,
    last_map_shrine_ok: bool,
    last_map_shrine_road: u8,
    last_map_shrine_road_ok: bool,
    map_streak: u8,
    last_enemy: bool,
    enemy_streak: u8,
    last_top_lock: bool,
    last_menu: bool,
    last_gourd_lvl: u8,
    hp_cand: f32,
    hp_hold: f32,
    hp_n: u8,
}

impl Vision {
    pub fn new() -> Self {
        Self {
            prev_roi: [0; 256],
            vo_ring: [[0; 256]; 12],
            vo_idx: 0,
            vo_count: 0,
            last_flow: 0.0,
            primed: false,
            tick: 0,
            last_prompt: false,
            last_prompt_long: false,
            last_dot: None,
            dot_hold: 0,
            last_trail: 0,
            last_map_open: false,
            last_map_turn: 0,
            last_map_sure: false,
            last_map_shrine: 0,
            last_map_shrine_ok: false,
            last_map_shrine_road: 0,
            last_map_shrine_road_ok: false,
            map_streak: 0,
            last_enemy: false,
            enemy_streak: 0,
            last_top_lock: false,
            last_menu: false,
            last_gourd_lvl: 0,
            hp_cand: 0.0,
            hp_hold: 0.0,
            hp_n: 0,
        }
    }

    /// Extract combat state from a 640x360 top-down BGRA frame (zero allocations).
    /// Two-speed (Heuristic-Mimic): fast combat probes every tick; heavy loot/trail scans strided (1/4 ticks).
    pub fn extract(&mut self, bgra: &[u8]) -> State {
        // Row 166 (scaled) is the thin dark separator between HP and Mana; bright sand breaks it.
        // The separator is over a translucent HUD panel: bright scenes bleed it up to
        // ~420 (ep135 bright wood: HP bar fully visible, separator/mana row sum ~420),
        // while empty bright sand glare is ~570. 450 keeps the HUD readable and still
        // rejects the sand-glare false positives.
        let hud_ok = bar_fill(bgra, 0.113, 0.276, 0.928, |r, g, b| {
            (r as u16 + g as u16 + b as u16) < 450
        }) >= 0.77;
        // Calibrated from real 16:9 Black Myth: Wukong PipeWire frames (2026-12-30).
        // HP bar turns from white (healthy) to pink/red (low HP); empty bar is dark (~40,20,19).
        let is_white = |r: u8, g: u8, b: u8| r > 175 && g > 175 && b > 175 && r.abs_diff(b) < 25;
        // The low-HP bar is a mild pink-white (measured ~211/190/187), not saturated red;
        // accept any clear red-over-green/blue tint (healthy bars are neutral ~217/217/214).
        // The real low-HP bar is a red-tinted white: g and b stay close (measured
        // 202/140/137 and 211/190/187, g-b = 3), while sunlit warm wood has g >> b
        // (ep164 HUD-hidden wood matched the old r>g+12/r>b+12 test with g-b 33-62,
        // producing phantom low HP 0.08-0.16 while the HUD was actually hidden).
        // ep167 HUD-hidden warm temple stone read phantom HP 0.055-0.092 with
        // g-b 18-23 (pixels 172/147/126, 200/169/147, 212/187/169), so g-b < 25
        // was not tight enough. The real bar stays at g-b ~3, so require < 12.
        let is_pink = |r: u8, g: u8, b: u8| {
            r > 170 && r > g.saturating_add(12) && r > b.saturating_add(12)
                && g.saturating_sub(b) < 12
        };
        let mut hp_raw = if hud_ok {
            // ep275: the game paints a saturated-red damage-lag segment to the right of the
            // light-pink current HP after a hit (lowhp1: 4 px light pink + 21 px red 172/82/76).
            // Counting it reported 0.257 while the real bar was ~0.04, so the critical heal
            // never started and the bot died. The current HP is the light pink (g >= 140 in
            // every saved low-HP frame); the lag red has g <= 82. Require g > 120 for the fill.
            bar_fill(bgra, 0.110, 0.279, 0.918, |r, g, b| is_white(r, g, b) || (is_pink(r, g, b) && g > 120))
        } else {
            0.0
        };
        // Low-HP confidence: below ~25% the game paints the HP bar pink/red (dot_640: 31% pink bar).
        // A white-only low reading is HUD-fade/occlusion noise (ep49: hp 0.03..0.12 while real HP
        // was 0.789, costing a gourd) -> reject to 0 so it can never trigger Heal/hp_drop.
        if hp_raw < 0.25 && hud_ok && bar_fill(bgra, 0.110, 0.279, 0.918, is_pink) < 0.05 {
            hp_raw = 0.0;
        }
        // Temporal HP stability filter: Wukong's HUD auto-hides/fades (bar wipes and brightness
        // ramps), producing 1-2 tick phantom drops (e.g. 1.000 -> 0.018 -> 1.000) that otherwise
        // cause fake hp_drop Dodges/engagement. Accept a new level only after 3 stable ticks.
        if (hp_raw - self.hp_cand).abs() <= 0.02 {
            self.hp_n = self.hp_n.saturating_add(1);
        } else {
            self.hp_cand = hp_raw;
            self.hp_n = 1;
        }
        // ep276: during the critical fight the low-HP bar blinks (the light-pink current
        // segment disappears for ~0.1-0.2 s while the HUD panel/stamina stays visible), so
        // the raw fill reads 0.0 and the 3-tick filter dropped hp to 0, disabling the heal
        // branch (0.156 <-> 0.000 for the whole 1.5 s before death). Hold the last HP
        // through a brief 0 while the HUD is up; a sustained hide/death still reports 0.
        let stable = if hp_raw == 0.0 && hud_ok && self.hp_hold > 0.05 { 8 } else { 3 };
        if self.hp_n >= stable { self.hp_hold = hp_raw; }
        let hp = self.hp_hold;
        let stamina = if hud_ok {
            bar_fill(bgra, 0.110, 0.279, 0.947, |r, g, b| {
                r > 160 && g > 130 && b < 120 && r > b.saturating_add(55)
            })
        } else {
            0.0
        };
        if self.tick.is_multiple_of(4) {
            let (mo, mt, ms) = map_scan(bgra, hp > 0.05 || stamina > 0.05);
            self.map_streak = if mo { self.map_streak.saturating_add(1) } else { 0 };
            self.last_map_open = self.map_streak >= 3;
            self.last_map_turn = mt;
            self.last_map_sure = ms;
            if mo {
                let (st, so, rt, ro) = map_shrine_scan(bgra, mt);
                self.last_map_shrine = st;
                self.last_map_shrine_ok = so;
                self.last_map_shrine_road = rt;
                self.last_map_shrine_road_ok = ro;
            } else {
                self.last_map_shrine_ok = false;
                self.last_map_shrine_road_ok = false;
            }
            let eb = if mo { false } else { has_enemy_bar(bgra) };
            self.enemy_streak = if eb { self.enemy_streak.saturating_add(1) } else { 0 };
            self.last_enemy = self.enemy_streak >= 2;
            let wall_ahead = !mo && crate::corridor::scan(bgra).hazard == crate::corridor::Hazard::Wall;
            if self.last_enemy && wall_ahead {
                self.last_enemy = false;
                self.last_top_lock = true;
            } else {
                self.last_top_lock = if mo || eb || self.last_enemy { false } else { has_top_lock(bgra) };
            }
            self.last_menu = if self.last_map_open || eb { false } else { has_menu(bgra) };
            let (pr, pl) = if mo { (false, false) } else { has_e_prompt(bgra) };
            self.last_prompt = pr;
            self.last_prompt_long = pl;
            // ep197/ep213: with the HUD hidden (map-close transition, death screen) the white
            // map icons / death-screen glints produced phantom dots (ep213: 4 Fwds and 2 AimRs
            // while hp=0 on the death screen; ep197: a -0.62 dot on the map-close frame). Only
            // scan for a loot dot while the HUD is readable.
            let hud = hp > 0.05 || stamina > 0.05;
            if mo || eb || self.last_enemy || self.last_top_lock || !hud {
                self.last_dot = None;
                self.dot_hold = 0;
            } else if let Some(x) = find_dot(bgra, self.last_dot) {
                self.last_dot = Some(x);
                self.dot_hold = 3;
            } else if self.dot_hold > 0 {
                // ep188: the dot detection ended 180 ms before the bot's next 280 ms
                // Fwd; hold a briefly-lost dot for 3 heavy scans so the approach
                // (and the policy's aim counter) survives small detection gaps.
                self.dot_hold -= 1;
            } else {
                self.last_dot = None;
            }
            self.last_trail = open_trail(bgra);
            self.last_gourd_lvl = gourd_fill(bgra);
        }
        self.tick = self.tick.wrapping_add(1);
        let dot = self.last_dot;
        let flow = self.swift_flow(bgra);
        let no_mana = (hp > 0.05 || stamina > 0.05)
            && bar_fill(bgra, 0.110, 0.279, 0.933, |r, _, b| {
                b > 90 && b > r.saturating_add(25)
            }) < 0.12;
        State {
            hp,
            stamina,
            // Neutral white or deep crimson only (rejects warm yellow/tan sunlit rocks),
            // or floating thin crimson regular-enemy HP bar.
            boss_hp: {
                let is_boss = |r: u8, g: u8, b: u8| {
                    (r > 185 && g > 185 && b > 185 && r.abs_diff(b) < 22)
                        || (r > 185 && g < 70 && b < 70)
                };
                let b = if bar_fill(bgra, 0.25, 0.30, 0.865, is_boss) >= 0.60 {
                    let sx = (0.25 * (W - 1) as f32) as usize;
                    let ex = (0.75 * (W - 1) as f32) as usize;
                    let y = (0.865 * (H - 1) as f32) as usize;
                    let (mut fills, mut run, mut best) = (0u32, 0u32, 0u32);
                    for x in sx..=ex {
                        let (pr, pg, pb) = px(bgra, x, y);
                        if is_boss(pr, pg, pb) {
                            fills += 1;
                            run += 1;
                            if run > best { best = run; }
                        } else {
                            run = 0;
                        }
                    }
                    // A real boss fill is one solid segment. Bright scenery seen through
                    // branches fragments into short runs (ep135: best 37 of 128 white),
                    // so require at least half of the white pixels in a single run.
                    if fills > 0 && best * 2 >= fills {
                        fills as f32 / (ex - sx + 1) as f32
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };
                if self.last_enemy { b.max(0.25) } else { b }
            },
            focus: if hp > 0.05 || stamina > 0.05 { focus_pips(bgra) } else { 0 },
            threat: self.threat_energy(bgra),
            prompt: self.last_prompt,
            pl: self.last_prompt_long,
            dot_x: dot.unwrap_or(0.0),
            has_dot: dot.is_some(),
            trail_dir: self.last_trail,
            world_flow: flow,
            map_open: self.last_map_open,
            map_turn: self.last_map_turn,
            map_sure: self.last_map_sure,
            map_shrine: self.last_map_shrine,
            map_shrine_ok: self.last_map_shrine_ok,
            map_shrine_road: self.last_map_shrine_road,
            map_shrine_road_ok: self.last_map_shrine_road_ok,
            top_lock: self.last_top_lock,
            no_mana,
            menu: self.last_menu,
            gourd: self.last_gourd_lvl >= 25,
            gourd_lvl: self.last_gourd_lvl,
        }
    }

    fn threat_energy(&mut self, bgra: &[u8]) -> f32 {
        let (mut diff_sum, mut flash_hits, mut idx) = (0u32, 0u32, 0usize);
        for gy in 0..16 {
            let y = ((0.30 + gy as f32 * (0.35 / 15.0)) * (H - 1) as f32) as usize;
            for gx in 0..16 {
                let x = ((0.35 + gx as f32 * (0.30 / 15.0)) * (W - 1) as f32) as usize;
                let (r, g, b) = px(bgra, x, y);
                let luma = ((r as u16 * 3 + g as u16 * 4 + b as u16) >> 3) as u8;
                let diff = if self.primed { luma.abs_diff(self.prev_roi[idx]) } else { 0 };
                diff_sum += diff as u32;
                if diff > 28 && ((r > 215 && g < 110 && b < 110) || luma > 235) {
                    flash_hits += 1;
                }
                self.prev_roi[idx] = luma;
                idx += 1;
            }
        }
        self.primed = true;
        let motion = (diff_sum as f32 / (256.0 * 96.0)).min(1.0);
        let flash = (flash_hits as f32 / 32.0).min(1.0);
        (motion * 0.65 + flash * 0.55).min(1.0)
    }

    /// SwiftVO-inspired green-channel upper/lower strip optical flow (zero allocations).
    /// Upper 2 bands measure camera yaw (g); subtracting g from outer lower bands isolates
    /// radial forward expansion (h), canceling camera pans, strafes, and center-body motion.
    fn swift_flow(&mut self, bgra: &[u8]) -> f32 {
        let mut raw = [0u8; 256];
        for b in 0..4 {
            let y_start = 28 + b * 72;
            let row_off = b * 64;
            for c in 0..64 {
                let x0 = c * 10 + 2;
                let x1 = c * 10 + 7;
                let mut gsum = 0u32;
                for r in 0..9 {
                    let base = (y_start + r * 8) * W;
                    gsum += bgra[(base + x0) * 4 + 1] as u32;
                    gsum += bgra[(base + x1) * 4 + 1] as u32;
                }
                raw[row_off + c] = (gsum / 18) as u8;
            }
        }
        let mut cur = raw;
        for b in 0..4 {
            let row_off = b * 64;
            for c in 1..63 {
                let v = raw[row_off + c - 1] as u16
                    + 2 * raw[row_off + c] as u16
                    + raw[row_off + c + 1] as u16;
                cur[row_off + c] = (v >> 2) as u8;
            }
        }

        if self.tick.is_multiple_of(2) && self.vo_count >= 12 {
            let p4 = &self.vo_ring[(self.vo_idx + 12 - 4) % 12];
            let (_, h4) = vo_pair(p4, &cur);
            let f4 = (h4.max(0.0) / 2.5).min(1.0);
            let p12 = &self.vo_ring[self.vo_idx];
            let (_, h12) = vo_pair(p12, &cur);
            let f12 = (h12.max(0.0) / 4.0).min(1.0);
            // Gate on 12-frame upper-band structural change (rejects swaying grass on a static wall/post).
            // Dark scenes (indoor temples, caves) have no swaying grass and low absolute contrast,
            // so the absolute-MAD gate would zero real forward motion: relax it when the upper
            // bands are dark (mean green < 48; daylight scenes are ~60-160).
            let mut umad = 0u32;
            for i in 0..128 { umad += cur[i].abs_diff(p12[i]) as u32; }
            let umean = cur[..128].iter().map(|&v| v as u32).sum::<u32>() / 128;
            let gate = if umean < 48 { 1.0 } else { ((umad as f32 / 128.0 - 1.5).max(0.0) / 3.0).min(1.0) };
            self.last_flow = f4.min(f12) * gate;
        } else if self.vo_count < 12 {
            self.last_flow = 0.0;
        }

        self.vo_ring[self.vo_idx] = cur;
        self.vo_idx = (self.vo_idx + 1) % 12;
        self.vo_count = (self.vo_count + 1).min(12);
        self.last_flow
    }
}

/// Match 4x64 green-channel strips across shifts j in -6..=6 with soft-argmin subpixel fit.
/// Returns (yaw_g, fwd_h) in strip-column units.
fn vo_pair(prev: &[u8; 256], cur: &[u8; 256]) -> (f32, f32) {
    let mut z = [[0.0f32; 8]; 4];
    for b in 0..4 {
        let row_off = b * 64;
        for k in 0..8 {
            let c0 = 8 + k * 6;
            let mut d = [0.0f32; 13];
            let mut d_sum = 0.0f32;
            for j in -6..=6isize {
                let off_p = (j + 1) >> 1;
                let off_c = j >> 1;
                let mut sq = 0.0f32;
                for c in c0..c0 + 6 {
                    let pv = prev[row_off + (c as isize + off_p) as usize] as f32;
                    let cv = cur[row_off + (c as isize - off_c) as usize] as f32;
                    let diff = pv - cv;
                    sq += diff * diff;
                }
                let val = (sq / 6.0) + 1.0;
                d[(j + 6) as usize] = val;
                d_sum += val;
            }
            let d_mean = d_sum / 13.0;
            let bias = 0.16 * d_mean;
            let mut w_sum = 0.0f32;
            let mut num = 0.0f32;
            for idx in 0..13 {
                let inv = d_mean / (d[idx] + bias);
                let w2 = inv * inv;
                let w = w2 * w2 * w2;
                let sub = if idx > 0 && idx < 12 {
                    let e = d[idx - 1] - d[idx + 1];
                    let curv = d[idx - 1] + d[idx + 1] - 2.0 * d[idx];
                    e / (2.0 * e.abs().max(curv) + 1e-6)
                } else {
                    0.0
                };
                let j = idx as f32 - 6.0;
                num += w * (j + sub);
                w_sum += w;
            }
            z[b][k] = num / (w_sum + 1e-9);
        }
    }
    let mut g_sum = 0.0f32;
    for b in 0..2 {
        for k in 0..8 {
            g_sum += z[b][k];
        }
    }
    let g = g_sum / 16.0;
    let mut left_sum = 0.0f32;
    let mut right_sum = 0.0f32;
    for b in 2..4 {
        for k in 0..3 { left_sum += z[b][k] - g; }
        for k in 5..8 { right_sum += z[b][k] - g; }
    }
    (g, (left_sum - right_sum) / 6.0)
}

#[inline]
fn px(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

fn bar_fill(bgra: &[u8], x0: f32, x1: f32, ny: f32, pred: impl Fn(u8, u8, u8) -> bool) -> f32 {
    let y = (ny * (H - 1) as f32) as usize;
    let sx = (x0 * (W - 1) as f32) as usize;
    let ex = (x1 * (W - 1) as f32) as usize;
    let mut hits = 0usize;
    for x in sx..=ex {
        let (r, g, b) = px(bgra, x, y);
        if pred(r, g, b) {
            hits += 1;
        }
    }
    hits as f32 / (ex - sx + 1) as f32
}

fn focus_pips(bgra: &[u8]) -> u8 {
    const PIPS: [(f32, f32); 3] = [(0.949, 0.927), (0.941, 0.952), (0.933, 0.968)];
    PIPS.iter()
        .filter(|&&(nx, ny)| {
            let (r, g, b) = px(bgra, (nx * (W - 1) as f32) as usize, (ny * (H - 1) as f32) as usize);
            r > 200 && g > 190 && b > 140
        })
        .count() as u8
}

/// Detect floating thin crimson enemy HP bar (e.g. 24x2 px, rgb~(166,65,64)).
/// Rejects orange fire/staff glow via |g - b| < 15 and tall blobs via y+-3 check.
fn has_enemy_bar(bgra: &[u8]) -> bool {
    let is_red = |x, y| {
        let (r, g, b) = px(bgra, x, y);
        r > 140 && g < 85 && b < 85 && r > g.saturating_add(70) && g.abs_diff(b) < 15
    };
    for y in (50..230).step_by(2) {
        let mut run = 0u16;
        for x in 140..500 {
            if is_red(x, y) {
                run += 1;
                if run == 12 && !is_red(x - 6, y - 3) && !is_red(x - 6, y + 3) {
                    return true;
                }
            } else {
                run = 0;
            }
        }
    }
    false
}

/// Detect active Lock-On to an elevated/unreachable enemy (bar y=10..50 + white reticle dot below).
fn has_top_lock(bgra: &[u8]) -> bool {
    let is_red = |x, y| {
        let (r, g, b) = px(bgra, x, y);
        r > 140 && g < 85 && b < 85 && r > g.saturating_add(70) && g.abs_diff(b) < 15
    };
    let luma = |x, y| { let (r, g, b) = px(bgra, x, y); (r as u16 + g as u16 + b as u16) / 3 };
    for y in (10..50).step_by(2) {
        let mut run = 0u16;
        for x in 240..400 {
            if is_red(x, y) {
                run += 1;
                if run == 12 && !is_red(x - 6, y - 3) && !is_red(x - 6, y + 3) {
                    let bx = x - 6;
                    for ly in (y + 6)..(y + 65).min(H - 4) {
                        for lx in (bx - 16)..=(bx + 16) {
                            let (r, g, b) = px(bgra, lx, ly);
                            if r > 180 && g > 180 && b > 175 && r.abs_diff(b) < 20 {
                                let dark = [(lx - 3, ly), (lx + 3, ly), (lx, ly - 3), (lx, ly + 3)]
                                    .iter()
                                    .filter(|&&(nx, ny)| luma(nx, ny) < 110)
                                    .count();
                                if dark >= 3 { return true; }
                            }
                        }
                    }
                }
            } else {
                run = 0;
            }
        }
    }
    false
}

/// Detect world-space [E] interact keycap + dark pill (calibrated on urn_frame, scaled to 640x360).
fn has_e_prompt(bgra: &[u8]) -> (bool, bool) {
    let is_w = |x, y| { let (r, g, b) = px(bgra, x, y); r > 180 && g > 175 && b > 170 && r.abs_diff(b) < 20 };
    let is_d = |x, y| { let (r, g, b) = px(bgra, x, y); (r as u16 + g as u16 + b as u16) < 210 };
    let mut found = false;
    for y in (125..300).step_by(2) {
        for x in (110..560).step_by(2) {
            if !is_w(x, y) { continue; }
            let mut top_w = 0;
            let mut bot_w = 0;
            for dx in 0..4 {
                if is_w(x + dx * 2, y) { top_w += 1; }
                if is_w(x + dx * 2, y + 6) { bot_w += 1; }
            }
            if top_w < 3 || bot_w < 1 { continue; }
            let mut w_cnt = 0;
            let mut r_dark = 0;
            let mut l_dark = 0;
            for dy in 0..4 {
                for dx in 0..4 {
                    if is_w(x + dx * 2, y + dy * 2) { w_cnt += 1; }
                    if is_d(x + (4 + dx) * 2, y + dy * 2) { r_dark += 1; }
                }
                if is_d(x - 2, y + dy * 2) { l_dark += 1; }
                if is_d(x - 4, y + dy * 2) { l_dark += 1; }
            }
            if w_cnt < 10 || r_dark < 13 || l_dark < 6 { continue; }
            // A real [E] keycap is a compact white block; bright vertical slats/window gaps
            // continue white above/below the 4x4 sample grid and are not interactive prompts.
            let (mut up_w, mut dn_w) = (0u8, 0u8);
            for dx in 0..4 {
                if is_w(x + dx * 2, y - 4) { up_w += 1; }
                if is_w(x + dx * 2, y - 2) { up_w += 1; }
                if is_w(x + dx * 2, y + 8) { dn_w += 1; }
                if is_w(x + dx * 2, y + 10) { dn_w += 1; }
            }
            if up_w > 0 || dn_w > 0 { continue; }
            // A real prompt also has a short white text label ("Offer Incense") to the
            // right of the keycap; bare bright blobs (e.g. character armour highlights)
            // have no label and must not trigger Interact.
            let (mut tw, mut tc) = (0u8, 0u8);
            for dx in 0..24 {
                let mut col = false;
                for dy in 0..5 {
                    if is_w(x + 8 + dx * 2, y + dy * 2) { tw += 1; col = true; }
                }
                if col { tc += 1; }
            }
            if tw < 4 || tc < 2 { continue; }
            // ep179_prompt1: bright window slats behind a white block produced a dense
            // "label" (tw=40) and a false prompt; real prompt text is sparse (ep115/168/173
            // "Offer Incense" tw=9-17, ep153/187 "Gather" tw=5-8). Reject the dense case.
            if tw > 28 { continue; }
            // Label length separates "Gather"/"Open" (short; ep153/ep187 white text reaches
            // dx<=10) from the Keeper's Shrine "Offer Incense" (ep115/168/173 reach dx 21-24).
            // Scan all candidates: a spurious short match earlier in the frame must not mask
            // a real long shrine label later in the frame (the 1.5 s settle is only safe for
            // short labels), so a found long label returns at once and short ones are recorded.
            // ep203/ep204 start (idle, faded HUD): "Offer Incense" text pixels are dim
            // (130-150, only a few >=180) and sit on odd rows; the 2px is_w stride missed
            // the far letters, misreading the shrine label as short. Sample every row with a
            // looser gray threshold. ep208 prompt2 ("Gather" in a sparkling scene) had just
            // 2 isolated bright scene pixels beyond the label, which read it as long (4 s);
            // the 7 known "Offer Incense" frames all have 6-7 far columns, the 3 "Gather"
            // frames 0-2. Require at least 3 far text columns.
            let mut farcols = 0u8;
            for dx in 16..48usize {
                let xx = x + 8 + dx * 2;
                if xx >= W { break; }
                let mut col = false;
                for dy in 0..=10 {
                    let (r, g, b) = px(bgra, xx, (y + dy) as usize);
                    if r > 120 && g > 115 && b > 110 && r.abs_diff(b) < 25 { col = true; }
                }
                if col { farcols += 1; }
            }
            if farcols >= 3 { return (true, true); }
            found = true;
        }
    }
    (found, false)
}

/// Detect the small far-away interact target dot (3x3 neutral-white core + 8-neighbor dark ring).
/// Returns normalized horizontal offset -1.0..+1.0 from screen center. Calibrated on dot_640.ppm.
fn find_dot(bgra: &[u8], prev: Option<f32>) -> Option<f32> {
    let is_w = |x, y| { let (r, g, b) = px(bgra, x, y); r > 180 && g > 180 && b > 175 && r.abs_diff(b) <= 16 };
    let luma = |x, y| { let (r, g, b) = px(bgra, x, y); (r as u16 + g as u16 + b as u16) / 3 };
    const RING: [(isize, isize); 8] = [(-3,0),(3,0),(0,-3),(0,3),(-2,-2),(2,-2),(-2,2),(2,2)];
    // ep190: a loot-heavy area has several white sparkles; returning the first
    // scan hit made AimL/AimR flip between them (dot_x jumped -0.22 -> -0.41 ->
    // -0.56 while other AimL moved toward the center). Pick the candidate nearest
    // the previous dot_x (or the most centered when there is none) so the aim
    // keeps tracking the same sparkle.
    let mut best: Option<(f32, f32)> = None;
    for y in (70..260).step_by(2) {
        for x in (110..530).step_by(2) {
            if !is_w(x, y) { continue; }
            let mut core = 0u8;
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    if is_w((x as isize + dx) as usize, (y as isize + dy) as usize) { core += 1; }
                }
            }
            // ep196/199/200: the white glints on the player's own model (armour, staff) are
            // only 1x4 or L-shaped 3-pixel clusters (core 3) yet have a dark ring; the bot
            // aimed at / walked toward them. The real calibration glint (2x2) and ep198's
            // ledge sparkle both have a core of >= 4 white pixels. Require 4..=7.
            if !(4..=7).contains(&core) { continue; }
            // ep196: a 1-px-wide, 4-px-tall white sliver on the player's own model (armour/staff
            // highlight in shadow) gives a 3-4 px vertical core with a dark ring and matched the
            // old core test, producing phantom loot dots that the bot chased with Fwd into walls
            // (ep190 89.5 s, ep193 29.4 s, ep196 51.9 s). Real glints are not that thin: the
            // dot_640 calibration glint has a 2x2 white core and the ep198 ledge sparkle is ~4x5,
            // both with horizontally adjacent white pixels. Require such a pair.
            let mut wide = false;
            for dy in -1..=1isize {
                for dx in -1..=0isize {
                    let yy = (y as isize + dy) as usize;
                    if is_w((x as isize + dx) as usize, yy)
                        && is_w((x as isize + dx + 1) as usize, yy) { wide = true; }
                }
            }
            if !wide { continue; }
            let mut dark = 0u8;
            for (dx, dy) in RING {
                if luma((x as isize + dx) as usize, (y as isize + dy) as usize) < 85 { dark += 1; }
            }
            if dark >= 7 {
                let xn = (x as f32 / (W as f32 * 0.5)) - 1.0;
                let d = match prev { Some(p) => (p - xn).abs(), None => xn.abs() };
                if best.map_or(true, |(_, bd)| d < bd) { best = Some((xn, d)); }
            }
        }
    }
    best.map(|(x, _)| x)
}

/// 3-lane open-trail compass (48 pixel reads total, ~1 us): -1 left, 0 center, +1 right.
fn open_trail(bgra: &[u8]) -> i8 {
    let lane = |x0: f32, x1: f32| -> i32 {
        let mut sum = 0i32;
        for gy in 0..4 {
            let y = ((0.58 + gy as f32 * 0.046) * (H - 1) as f32) as usize;
            for gx in 0..4 {
                let x = ((x0 + gx as f32 * ((x1 - x0) / 3.0)) * (W - 1) as f32) as usize;
                let (r, g, b) = px(bgra, x, y);
                sum += (r as i32 + g as i32 + b as i32) / 3;
            }
        }
        sum / 16
    };
    let (l, c, r) = (lane(0.18, 0.34), lane(0.42, 0.58), lane(0.66, 0.82));
    if l > c + 18 && l >= r { -1 } else if r > c + 18 && r > l { 1 } else { 0 }
}

/// Detect a context menu/screen (e.g. Keeper's Shrine Rest/Travel list) by the column of
/// near-white text lines over the dimmed left panel. Calibrated on live ep42 menu frame:
/// menu white=7.8% / 18 text rows vs <=0.3% / <=2 rows on gameplay and map frames.
fn has_menu(bgra: &[u8]) -> bool {
    let is_w = |x, y| { let (r, g, b) = px(bgra, x, y); r > 180 && g > 180 && b > 175 && r.abs_diff(b) < 25 };
    let (mut white, mut rows, mut maxrow, mut maxrun, mut dark, mut tot) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    for y in (90..280).step_by(2) {
        let (mut cnt, mut run) = (0u32, 0u32);
        for x in (25..150).step_by(2) {
            if is_w(x, y) {
                cnt += 1;
                run += 1;
                if run > maxrun { maxrun = run; }
            } else {
                run = 0;
            }
            let (r, g, b) = px(bgra, x, y);
            if (r as u16 + g as u16 + b as u16) < 180 { dark += 1; }
            tot += 1;
        }
        if cnt >= 6 { rows += 1; }
        if cnt > maxrow { maxrow = cnt; }
        white += cnt;
    }
    // A real context menu has a solid white title/selection band on a dark dimmed panel
    // (real reference ~92% dark; false bright wood interiors were 65-73% dark).
    // The band must be contiguous: real Rest menus run 52-57 samples wide; the ep132
    // bright-rock false positive peaked at 24 and ep257 sunlit cliff/sky at 36.
    white >= 150 && rows >= 4 && maxrow >= 20 && maxrun >= 42 && dark * 5 >= tot * 4
}

/// The white liquid area of the gourd HUD icon shows remaining sip charges.
/// Charged frames have ~63-65 white pixels; each sip drops the count by ~8; empty ~7.
fn gourd_fill(bgra: &[u8]) -> u8 {
    let mut w = 0u32;
    for y in 313..331 {
        for x in 36..55 {
            let (r, g, b) = px(bgra, x, y);
            if r > 180 && g > 175 && b > 170 && r.abs_diff(b) < 20 { w += 1; }
        }
    }
    w.min(255) as u8
}

/// Find the nearest white Keeper's Shrine icon on the centered Journeyer's Chart and
/// return the 90-degree turns from the player's arrow heading toward it.
fn map_shrine_scan(bgra: &[u8], want: u8) -> (u8, bool, u8, bool) {
    let (mut sx_sum, mut sy_sum, mut n) = (0.0f32, 0.0f32, 0u32);
    for y in 166..194 {
        for x in 306..334 {
            let (r, _, b) = px(bgra, x, y);
            if r > 130 && r.abs_diff(b) < 18 { sx_sum += x as f32; sy_sum += y as f32; n += 1; }
        }
    }
    if n < 3 { return (0, false, 0, false); }
    let (cx, cy) = (sx_sum / n as f32, sy_sum / n as f32);
    let (mut tx, mut ty, mut max_d2) = (cx, cy, -1.0f32);
    for y in 166..194 {
        for x in 306..334 {
            let (r, _, b) = px(bgra, x, y);
            if r > 130 && r.abs_diff(b) < 18 {
                let d2 = (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2);
                if d2 > max_d2 { max_d2 = d2; tx = x as f32; ty = y as f32; }
            }
        }
    }
    let tri_deg = (tx - cx).atan2(-(ty - cy)).to_degrees().rem_euclid(360.0);
    let is_wi = |x: usize, y: usize| {
        let (r, g, b) = px(bgra, x, y);
        r > 175 && g > 175 && b > 170 && r.abs_diff(b) < 30
    };
    let (mut best_d2, mut best_turn, mut best_m_d2, mut best_m_turn) = (f32::MAX, 0u8, f32::MAX, 0u8);
    for y in (60..270).step_by(2) {
        for x in (155..585).step_by(2) {
            if !is_wi(x, y) { continue; }
            if (300..340).contains(&x) && (160..200).contains(&y) { continue; }
            let (mut c, mut wx_sum, mut wy_sum) = (0u32, 0.0f32, 0.0f32);
            for yy in y.saturating_sub(6)..=(y + 6).min(H - 1) {
                for xx in x.saturating_sub(7)..=(x + 7).min(W - 1) {
                    if is_wi(xx, yy) { c += 1; wx_sum += xx as f32; wy_sum += yy as f32; }
                }
            }
            if c < 12 || c > 120 { continue; }
            let (wx, wy) = (wx_sum / c as f32, wy_sum / c as f32);
            let d2 = (wx - cx).powi(2) + (wy - cy).powi(2);
            let bearing = (wx - cx).atan2(-(wy - cy)).to_degrees().rem_euclid(360.0);
            let delta = (bearing - tri_deg).rem_euclid(360.0);
            let turn = (((delta + 45.0) / 90.0) as u8) % 4;
            if d2 < best_d2 { best_d2 = d2; best_turn = turn; }
            if turn == want && d2 < best_m_d2 { best_m_d2 = d2; best_m_turn = turn; }
        }
    }
    if best_d2 == f32::MAX { return (0, false, 0, false); }
    // The policy's empty-gourd maps use the road-aligned shrine target. A close
    // off-road shrine (<= 30 px) was otherwise ignored while the bot circled it
    // (ep178: the same 27.5-28.8 px shrine across five charts, gourd empty, HP
    // down to 0.064). Fold a close shrine into that target; the policy still
    // gates its use on the empty gourd, so full-gourd ladder maps keep following
    // the open road.
    // ep215 map6: with an empty gourd and 0.35 HP, the bridge shrine was 31.4 px
    // away, just outside 30 px. Use 36 px so adjacent shrines are folded in
    // while distant ~62 px across-canyon shrines stay ignored.
    if best_m_d2 == f32::MAX && best_d2 <= 36.0 * 36.0 {
        best_m_turn = best_turn;
        best_m_d2 = best_d2;
    }
    (best_turn, true, best_m_turn, best_m_d2 != f32::MAX)
}

/// Detect Journeyer's Chart map open & compute 90° clockwise turns to the brightest open road.
fn map_scan(bgra: &[u8], hud_ok: bool) -> (bool, u8, bool) {
    if hud_ok { return (false, 0, false); }
    let lsum = |x, y| { let (r, g, b) = px(bgra, x, y); r as u16 + g as u16 + b as u16 };
    let top_dark = (100..540).step_by(10).filter(|&x| lsum(x, 18) < 150).count();
    let bot_dark = (440..620).step_by(8).filter(|&x| lsum(x, 348) < 180).count();
    // Dense parchment coverage (16x9 grid over the chart interior): a real Journeyer's Chart
    // is ~72-88% warm parchment (104-126/144 across saved maps), while sunlit-rock gameplay
    // frames during HUD fade-in are ~33-38%. ep274 map6 (HUD-hidden map-close tail, warm=90/144,
    // top=40, bot=14) false-fired at the old >=90 bound; 100 keeps every real chart with margin.
    let mut warm = 0u8;
    for gy in 0..9 {
        for gx in 0..16 {
            let (r, g, b) = px(bgra, 64 + gx * 32, 56 + gy * 28);
            if r > 90 && g > 55 && r > b.saturating_add(20) { warm += 1; }
        }
    }
    // A zoomed/panned chart can fill the bottom row with light parchment: live
    // ep154 failed maps had bot_dark 6-7 while top_dark/warm were high. Keep a
    // small bottom-dark requirement (bright-bottom scenes have ~0) but do not
    // require the old dark border (>=10).
    let open = top_dark >= 28 && bot_dark >= 4 && warm >= 100;

    // Player arrowhead heading first (used to break near-tie road directions toward the
    // current heading so the chosen road does not flip between two equally bright directions).
    let (mut sx_sum, mut sy_sum, mut n) = (0.0f32, 0.0f32, 0u32);
    for y in 166..194 {
        for x in 306..334 {
            let (r, _, b) = px(bgra, x, y);
            if r > 130 && r.abs_diff(b) < 18 { sx_sum += x as f32; sy_sum += y as f32; n += 1; }
        }
    }
    let mut tri_deg = 0.0f32;
    if n >= 3 {
        let (cx, cy) = (sx_sum / n as f32, sy_sum / n as f32);
        let (mut tx, mut ty, mut max_d2) = (cx, cy, -1.0f32);
        for y in 166..194 {
            for x in 306..334 {
                let (r, _, b) = px(bgra, x, y);
                if r > 130 && r.abs_diff(b) < 18 {
                    let d2 = (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2);
                    if d2 > max_d2 { max_d2 = d2; tx = x as f32; ty = y as f32; }
                }
            }
        }
        tri_deg = (tx - cx).atan2(-(ty - cy)).to_degrees().rem_euclid(360.0);
    }

    let (mut best_deg, mut best_score) = (0.0f32, -1.0e9f32);
    for step in 0..8 {
        let deg = (step * 45) as f32;
        let rad = deg.to_radians();
        let (mut sum, mut cnt, mut run, mut best_run) = (0u32, 0u32, 0u32, 0u32);
        for dist in [14.0f32, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 30.0, 32.0, 34.0, 36.0, 38.0] {
            let sx = (320.0 + rad.sin() * dist) as usize;
            let sy = (180.0 - rad.cos() * dist) as usize;
            if sx < W && sy < H {
                let l = (lsum(sx, sy) / 3) as u32;
                sum += l;
                cnt += 1;
                if l >= 80 { run += 1; if run > best_run { best_run = run; } } else { run = 0; }
            }
        }
        let avg = if cnt > 0 { sum as f32 / cnt as f32 } else { 0.0 };
        let diff = (deg - tri_deg).rem_euclid(360.0);
        let diff = if diff > 180.0 { 360.0 - diff } else { diff };
        // Clearance (longest bright run along the ray) dominates: a dark wall/contour line
        // crossing the ray breaks the run, so the bright courtyard BEHIND a cliff is no longer
        // preferred over the open path (ep69 audit: mean-best 315deg run 6 vs 225deg run 12).
        // Mean brightness and the heading bias only break ties among equally clear rays.
        let score = best_run as f32 * 100.0 + avg - if n >= 3 { 0.06 * diff } else { 0.0 };
        if score > best_score { best_score = score; best_deg = deg; }
    }
    if n < 3 { return (open, 1, false); }
    let delta = (best_deg - tri_deg).rem_euclid(360.0);
    let turns = (((delta + 45.0) / 90.0) as u8) % 4;
    // A well-formed arrow aligned with the chosen road is a confident "straight ahead" reading.
    let sure = n >= 12 && turns == 0;
    (open, turns, sure)
}

#[cfg(test)]
mod tests {
    #[test]
    fn find_dot_rejects_a_three_pixel_character_glint() {
        // ep199/ep200: a small 3-pixel L-shaped white glint on the player's own back/staff
        // (core 3) passed the old 3..=7 core test and even the horizontal-pair check, and the
        // bot aimed at it. Requiring a core of >= 4 white pixels rejects it.
        let mut l = vec![10u8; W * H * 4];
        for i in (0..l.len()).step_by(4) { l[i]=10; l[i+1]=10; l[i+2]=10; l[i+3]=255; }
        for (x, y) in [(320usize, 180usize), (321, 180), (320, 181)] {
            let i = (y * W + x) * 4;
            l[i]=220; l[i+1]=220; l[i+2]=220;
        }
        assert_eq!(find_dot(&l, None), None, "a 3-pixel character glint must not be a loot dot");
        // The 2x2 core is still detected.
        let mut g2 = vec![10u8; W * H * 4];
        for i in (0..g2.len()).step_by(4) { g2[i]=10; g2[i+1]=10; g2[i+2]=10; g2[i+3]=255; }
        for (x, y) in [(320usize, 180usize), (321, 180), (320, 181), (321, 181)] {
            let i = (y * W + x) * 4;
            g2[i]=220; g2[i+1]=220; g2[i+2]=220;
        }
        assert!(find_dot(&g2, None).is_some(), "a 2x2 white core must remain detectable");
    }

    #[test]
    fn find_dot_rejects_a_one_pixel_wide_vertical_glint() {
        // ep196: a 1-px-wide, 4-px-tall white sliver on the player's own model matched the
        // 3..=7 core test (3 vertical whites) and dark ring, creating a phantom loot dot that
        // the policy chased with Fwd into a wall. A horizontal white pair is now required.
        let mut sliver = vec![10u8; W * H * 4];
        for i in (0..sliver.len()).step_by(4) { sliver[i]=10; sliver[i+1]=10; sliver[i+2]=10; sliver[i+3]=255; }
        for y in 178..=181usize {
            let i = (y * W + 320) * 4;
            sliver[i]=220; sliver[i+1]=220; sliver[i+2]=220;
        }
        assert_eq!(find_dot(&sliver, None), None, "a 1-px vertical sliver must not be a loot glint");
        // A 2x2 white core (as in the dot_640 calibration glint) is still detected.
        let mut glint = vec![10u8; W * H * 4];
        for i in (0..glint.len()).step_by(4) { glint[i]=10; glint[i+1]=10; glint[i+2]=10; glint[i+3]=255; }
        for (x, y) in [(320usize, 180usize), (321, 180), (320, 181), (321, 181)] {
            let i = (y * W + x) * 4;
            glint[i]=220; glint[i+1]=220; glint[i+2]=220;
        }
        assert!(find_dot(&glint, None).is_some(), "a 2x2 white core with a dark ring must still be detected");
    }

    #[test]
    fn find_dot_tracks_the_candidate_nearest_the_previous_dot() {
        let mut buf = vec![10u8; W * H * 4];
        for i in (0..buf.len()).step_by(4) { buf[i]=10; buf[i+1]=10; buf[i+2]=10; buf[i+3]=255; }
        for (cx, cy) in [(250usize, 180usize), (400, 180)] {
            for (dx, dy) in [(0isize, 0isize), (-1, 0), (1, 0), (0, -1), (0, 1)] {
                let i = (((cy as isize + dy) as usize) * W + ((cx as isize + dx) as usize)) * 4;
                buf[i]=220; buf[i+1]=220; buf[i+2]=220; buf[i+3]=255;
            }
        }
        let left = 250.0 / (W as f32 * 0.5) - 1.0;
        let right = 400.0 / (W as f32 * 0.5) - 1.0;
        assert_eq!(find_dot(&buf, Some(right)), Some(right), "must keep the right sparkle");
        assert_eq!(find_dot(&buf, Some(left)), Some(left), "must keep the left sparkle");
        assert_eq!(find_dot(&buf, None), Some(left), "with no history prefer the centered sparkle");
    }

    #[test]
    fn loot_dot_is_held_across_a_short_detection_gap() {
        // A readable HUD (white HP bar at y=329, x=70..160) is needed for the dot scan now.
        let hud = |mut buf: Vec<u8>| {
            for x in 70..160 {
                let i = (329 * W + x) * 4;
                buf[i]=220; buf[i+1]=220; buf[i+2]=220; buf[i+3]=255;
            }
            buf
        };
        let mut dot = vec![10u8; W * H * 4];
        for i in (0..dot.len()).step_by(4) { dot[i]=10; dot[i+1]=10; dot[i+2]=10; dot[i+3]=255; }
        for (x, y) in [(320usize, 180usize), (319, 180), (321, 180), (320, 179), (320, 181)] {
            let i = (y * W + x) * 4;
            dot[i]=220; dot[i+1]=220; dot[i+2]=220; dot[i+3]=255;
        }
        let dot = hud(dot);
        let blank = hud({
            let mut b = vec![10u8; W * H * 4];
            for i in (0..b.len()).step_by(4) { b[i]=10; b[i+1]=10; b[i+2]=10; b[i+3]=255; }
            b
        });
        let mut v = Vision::new();
        let mut s = State::default();
        for _ in 0..8 { s = v.extract(&dot); } // HP filter settles by tick 2; heavy scan at 4
        assert!(s.has_dot, "white core with dark ring must be detected as the loot dot");
        for _ in 0..12 { s = v.extract(&blank); }
        assert!(s.has_dot, "a brief detection gap must keep the dot");
        for _ in 0..8 { s = v.extract(&blank); }
        assert!(!s.has_dot, "the held dot must clear after the hold expires");
    }

    use super::*;

    fn tex(x: f32) -> u8 {
        let v = 128.0
            + 55.0 * (x * 0.047).sin()
            + 38.0 * (x * 0.113 + 1.3).cos()
            + 22.0 * (x * 0.021 + 2.7).sin();
        v.clamp(0.0, 255.0) as u8
    }

    fn fill_scene(buf: &mut [u8], pan_x: f32, upper_zoom: f32, lower_zoom: f32) {
        for y in 0..H {
            for x in 0..W {
                let sx = if y < H / 2 {
                    320.0 + (x as f32 - 320.0) / upper_zoom + pan_x
                } else {
                    320.0 + (x as f32 - 320.0) / lower_zoom + pan_x
                };
                let g = tex(sx);
                let i = (y * W + x) * 4;
                buf[i] = g;
                buf[i + 1] = g;
                buf[i + 2] = g;
                buf[i + 3] = 255;
            }
        }
    }

    #[test]
    fn swift_flow_cancels_yaw_and_detects_forward_expansion() {
        let mut buf = vec![0u8; W * H * 4];

        // 1. Static textured frame -> near zero flow
        let mut v_static = Vision::new();
        let mut s = State::default();
        fill_scene(&mut buf, 0.0, 1.0, 1.0);
        for _ in 0..16 { s = v_static.extract(&buf); }
        assert!(s.world_flow < 0.08, "static flow too high: {}", s.world_flow);

        // 2. Pure horizontal camera pan (2 px/frame) -> yaw cancels, near zero forward flow
        let mut v_pan = Vision::new();
        for t in 0..16 {
            fill_scene(&mut buf, (t * 2) as f32, 1.0, 1.0);
            s = v_pan.extract(&buf);
        }
        assert!(s.world_flow < 0.08, "pure pan leaked into fwd flow: {}", s.world_flow);

        // 3. Frozen upper scene (fence post/wall) + oscillating lower grass -> rejected
        let mut v_grass = Vision::new();
        for t in 0..16 {
            fill_scene(&mut buf, 0.0, 1.0, 1.0 + 0.04 * (t as f32 * 0.9).sin());
            s = v_grass.extract(&buf);
        }
        assert!(s.world_flow < 0.08, "grass flicker leaked into fwd flow: {}", s.world_flow);

        // 4. True 3D forward motion (upper + lower expand) -> clearly above 0.14 stuck threshold
        let mut v_fwd = Vision::new();
        for t in 0..16 {
            fill_scene(&mut buf, 0.0, 1.0 + 0.008 * t as f32, 1.0 + 0.025 * t as f32);
            s = v_fwd.extract(&buf);
        }
        assert!(s.world_flow > 0.20, "forward expansion too low: {}", s.world_flow);
    }

    #[test]
    fn dark_scene_forward_motion_is_not_gated_away() {
        // Scale the test texture into a dark indoor range (mean ~32, small contrast).
        let mut buf = vec![0u8; W * H * 4];
        let fill = |buf: &mut [u8], upper_zoom: f32, lower_zoom: f32| {
            for y in 0..H {
                for x in 0..W {
                    let sx = if y < H / 2 {
                        320.0 + (x as f32 - 320.0) / upper_zoom
                    } else {
                        320.0 + (x as f32 - 320.0) / lower_zoom
                    };
                    let g = (tex(sx) as f32 * 0.22) as u8; // dark: 3..47
                    let i = (y * W + x) * 4;
                    buf[i] = g; buf[i + 1] = g; buf[i + 2] = g; buf[i + 3] = 255;
                }
            }
        };
        let mut v = Vision::new();
        let mut s = State::default();
        for t in 0..16 {
            fill(&mut buf, 1.0 + 0.008 * t as f32, 1.0 + 0.025 * t as f32);
            s = v.extract(&buf);
        }
        assert!(s.world_flow > 0.20, "dark forward motion was gated away: {}", s.world_flow);
        // static dark scene must still read near zero
        let mut v2 = Vision::new();
        fill(&mut buf, 1.0, 1.0);
        for _ in 0..16 { s = v2.extract(&buf); }
        assert!(s.world_flow < 0.08, "static dark scene leaked flow: {}", s.world_flow);
    }

    #[test]
    fn map_scan_rejects_dim_brown_wall_and_accepts_parchment() {
        let make = |r: u8, g: u8, b: u8| {
            let mut buf = vec![0u8; W * H * 4];
            for y in 0..H {
                let (cr, cg, cb) = if y <= 30 || y >= 338 { (15, 15, 15) } else { (r, g, b) };
                for x in 0..W {
                    let i = (y * W + x) * 4;
                    buf[i] = cb;
                    buf[i + 1] = cg;
                    buf[i + 2] = cr;
                    buf[i + 3] = 255;
                }
            }
            buf
        };
        let wall = make(64, 55, 41);
        assert!(!map_scan(&wall, false).0, "dim mud-brick wall should not trigger map_open");
        let parchment = make(135, 100, 67);
        assert!(map_scan(&parchment, false).0, "parchment chart with no HUD should trigger map_open");
        assert!(!map_scan(&parchment, true).0, "hud_ok=true must suppress map_open");
    }

    #[test]
    fn map_scan_rejects_hud_hidden_rock_frame_at_the_old_warm_threshold() {
        // ep274 map6: during the HUD-hidden map-close tail a sunlit rock/branch frame
        // passed the old warm>=90 bound (warm=90/144, top=40, bot=14) and false-fired
        // map_open, making the bot send a spurious Heavy. Real charts measured 104..126.
        let mut buf = vec![0u8; W * H * 4];
        for y in 0..H {
            for x in 0..W {
                let dark = y <= 30 || y >= 338;
                let (r, g, b) = if dark { (15, 15, 15) } else { (135, 100, 67) };
                let i = (y * W + x) * 4;
                buf[i] = b; buf[i + 1] = g; buf[i + 2] = r; buf[i + 3] = 255;
            }
        }
        // Dim 54 of the 144 chart-grid samples (rock/branch shadow field) -> warm=90.
        for gy in 0..9 { for gx in 0..6 {
            let (x, y) = (64 + gx * 32, 56 + gy * 28);
            let i = (y * W + x) * 4;
            buf[i] = 30; buf[i + 1] = 25; buf[i + 2] = 20;
        }}
        assert!(!map_scan(&buf, false).0, "HUD-hidden gameplay frame at warm=90 must not open the map");
        // A real chart keeps >=100 warm samples.
        for gy in 0..9 { for gx in 0..6 {
            let (x, y) = (64 + gx * 32, 56 + gy * 28);
            let i = (y * W + x) * 4;
            buf[i] = 67; buf[i + 1] = 100; buf[i + 2] = 135;
        }}
        assert!(map_scan(&buf, false).0, "the dense parchment chart must still open the map");
    }

    #[test]
    fn map_scan_rejects_gameplay_frames_that_only_hit_the_old_sparse_warm_samples() {
        let mut buf = vec![50u8; W * H * 4]; // dark brown-ish background: top/bottom dark checks pass
        for i in (0..buf.len()).step_by(4) { buf[i]=40; buf[i+1]=45; buf[i+2]=50; buf[i+3]=255; }
        // Paint parchment only around the old 4x4 sparse sample points so sparse warm=16,
        // the exact pattern that false-triggered map_open during live HUD fade-in frames.
        for gy in 0..4 { for gx in 0..4 {
            let cx = 120 + gx * 120; let cy = 80 + gy * 65;
            for y in (cy-4)..=(cy+4) { for x in (cx-4)..=(cx+4) {
                let i = (y * W + x) * 4;
                buf[i]=67; buf[i+1]=100; buf[i+2]=135; buf[i+3]=255;
            }}
        }}
        assert!(!map_scan(&buf, false).0, "sparse-parchment gameplay frame must not trigger map_open");
    }

    #[test]
    fn menu_detector_catches_shrine_text_list_and_ignores_dark_gameplay() {
        let mut buf = vec![0u8; W * H * 4];
        for i in (0..buf.len()).step_by(4) { buf[i]=25; buf[i+1]=25; buf[i+2]=25; buf[i+3]=255; }
        assert!(!has_menu(&buf), "dark gameplay frame must not trigger menu");
        for line in 0..8usize {
            let y0 = 100 + line * 20;
            for y in y0..y0 + 8 {
                for x in 40..110 {
                    if (x / 6 + y / 3) % 3 != 0 {
                        let i = (y * W + x) * 4;
                        buf[i]=215; buf[i+1]=215; buf[i+2]=210; buf[i+3]=255;
                    }
                }
            }
        }
        assert!(!has_menu(&buf), "text list without a solid selection band must not trigger menu");
        // A real Rest menu highlights one row with a solid white selection band.
        for y in 100..108 {
            for x in 34..120 {
                let i = (y * W + x) * 4;
                buf[i]=215; buf[i+1]=215; buf[i+2]=210; buf[i+3]=255;
            }
        }
        assert!(has_menu(&buf), "shrine menu text list with selection band must trigger menu");
        let mut bright = buf.clone();
        for i in (0..bright.len()).step_by(4) {
            if bright[i] == 25 {
                bright[i] = 80; bright[i + 1] = 70; bright[i + 2] = 60; bright[i + 3] = 255;
            }
        }
        assert!(!has_menu(&bright), "bright wood background must not trigger the shrine-menu branch");
    }

    #[test]
    fn prompt_detector_accepts_shield_shaped_keycap_with_narrow_base() {
        // The [E] keycap is a shield/pentagon: its top row is wide but the bottom row
        // tapers to only ~1-2 white samples on the 2px detector grid. Real Windrest
        // Bridge prompt frames (ep147) failed the old bot_w>=3 requirement even though
        // the prompt was clearly visible; a 1-sample bottom edge must still be accepted.
        let mut buf = vec![20u8; W * H * 4];
        let (x0, y0) = (290usize, 181usize);
        for y in y0..=y0 + 6 {
            for x in x0..=x0 + 6 {
                if y == y0 + 6 && !(x == x0 + 2 || x == x0 + 4) { continue; }
                let i = (y * W + x) * 4;
                buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
            }
        }
        for y in (y0 + 2)..=(y0 + 4) {
            for x in (x0 + 20)..=(x0 + 44) {
                if (x % 4) < 2 {
                    let i = (y * W + x) * 4;
                    buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
                }
            }
        }
        assert!(has_e_prompt(&buf).0, "shield-shaped keycap with a narrow bottom row must be accepted");
    }

    #[test]
    fn prompt_detector_rejects_tall_white_slats() {
        let make = |tall: bool, label: bool| {
            let mut buf = vec![20u8; W * H * 4];
            let (x0, y0) = (290usize, 181usize);
            let (lo, hi) = if tall { (140usize, 230usize) } else { (y0, y0 + 6) };
            for y in lo..=hi {
                for x in x0..=x0 + 6 {
                    let i = (y * W + x) * 4;
                    buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
                }
            }
            if label {
                for y in (y0 + 2)..=(y0 + 4) {
                    for x in (x0 + 20)..=(x0 + 44) {
                        if (x % 4) < 2 {
                            let i = (y * W + x) * 4;
                            buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
                        }
                    }
                }
            }
            buf
        };
        assert!(has_e_prompt(&make(false, true)).0, "compact white keycap plus label must be accepted");
        assert!(!has_e_prompt(&make(false, false)).0, "a bare white blob with no prompt text must be rejected");
        assert!(!has_e_prompt(&make(true, true)).0, "tall bright slat must not trigger Interact");
    }

    #[test]
    fn prompt_detector_rejects_bright_strip_continuing_left_of_keycap() {
        // ep215 prompt2/3/4: sunlit fence gaps and floor slits matched the 4x4 keycap
        // and dark right neighbor, but stayed bright (l_dark=0/8) immediately left of x.
        let mut buf = vec![20u8; W * H * 4];
        let (x0, y0) = (290usize, 181usize);
        for y in y0..=y0 + 6 {
            for x in (x0 - 12)..=x0 + 6 {
                let i = (y * W + x) * 4;
                buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
            }
        }
        for y in (y0 + 2)..=(y0 + 4) {
            for x in (x0 + 20)..=(x0 + 44) {
                if (x % 4) < 2 {
                    let i = (y * W + x) * 4;
                    buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
                }
            }
        }
        assert!(!has_e_prompt(&buf).0, "bright sunlit strip continuing left must not trigger Interact");
    }

    #[test]
    fn prompt_label_length_distinguishes_gather_from_offer_incense() {
        let make = |label_end: usize, dense: bool| {
            let mut buf = vec![20u8; W * H * 4];
            let (x0, y0) = (290usize, 181usize);
            for y in y0..=y0 + 6 {
                for x in x0..=x0 + 6 {
                    let i = (y * W + x) * 4;
                    buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
                }
            }
            for y in (y0 + 2)..=(y0 + 4) {
                for x in (x0 + 20)..=label_end {
                    if dense || (x % 4) < 2 {
                        let i = (y * W + x) * 4;
                        buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
                    }
                }
            }
            buf
        };
        let (p, long) = has_e_prompt(&make(324, false)); // x0+34: short label like "Gather"
        assert!(p && !long, "short label must be a prompt but not long (p={p}, long={long})");
        let (p2, long2) = has_e_prompt(&make(390, false)); // x0+100: long label like "Offer Incense"
        assert!(p2 && long2, "long label must be flagged long (p={p2}, long={long2})");
        let (p3, _) = has_e_prompt(&make(390, true)); // dense bright "window" area to the right
        assert!(!p3, "a dense white background to the right must not be a prompt");
        // ep208 prompt2: a short "Gather" label plus two isolated bright scene pixels beyond
        // it (dx 36 and 42) was read as long; fewer than 3 far columns must stay short.
        let mut sparse = make(324, false);
        for (px, py) in [(370usize, 184usize), (382, 184)] {
            let i = (py * W + px) * 4;
            sparse[i] = 210; sparse[i + 1] = 210; sparse[i + 2] = 210; sparse[i + 3] = 255;
        }
        let (p4, long4) = has_e_prompt(&sparse);
        assert!(p4 && !long4, "two isolated far sparkles must not make a short label long (p={p4}, long={long4})");
    }

    #[test]
    fn gourd_hud_white_fill_indicates_remaining_sips() {
        let mut buf = vec![0u8; W * H * 4];
        assert_eq!(gourd_fill(&buf), 0, "dark gourd must report no fill");
        for y in 313..331 {
            for x in 36..55 {
                let i = (y * W + x) * 4;
                buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
            }
        }
        assert!(gourd_fill(&buf) >= 25, "white gourd fill must report sips");
    }

    #[test]
    fn map_shrine_scan_falls_back_to_a_close_off_road_shrine() {
        let mut buf = vec![0u8; W * H * 4];
        for i in (0..buf.len()).step_by(4) {
            buf[i] = 67; buf[i + 1] = 100; buf[i + 2] = 135; buf[i + 3] = 255;
        }
        for y in 166..=194 {
            let i = (y * W + 320) * 4;
            buf[i] = 195; buf[i + 1] = 150; buf[i + 2] = 200; buf[i + 3] = 255;
        }
        // A close shrine to the right (348,180), ~28 px from the arrow, not on
        // the requested left-turn road (3): it must become the road target.
        for y in 177..=183 {
            for x in 345..=351 {
                let i = (y * W + x) * 4;
                buf[i] = 220; buf[i + 1] = 220; buf[i + 2] = 220; buf[i + 3] = 255;
            }
        }
        let (turn, ok, rt, ro) = map_shrine_scan(&buf, 3);
        assert!(ok, "close shrine must be detected");
        assert_eq!(turn, 1, "close right-side shrine should be turn 1, got {turn}");
        assert!(ro, "a close off-road shrine must be folded into the road target");
        assert_eq!(rt, 1, "folded target must be the close shrine's turn, got {rt}");
        // ep215 map6: ~32 px right-side shrine must also fold in; ~62 px must not.
        let make_at = |cx_i: usize| {
            let mut b = vec![0u8; W * H * 4];
            for i in (0..b.len()).step_by(4) { b[i] = 67; b[i + 1] = 100; b[i + 2] = 135; b[i + 3] = 255; }
            for y in 166..=194 { let i = (y * W + 320) * 4; b[i] = 195; b[i + 1] = 150; b[i + 2] = 200; b[i + 3] = 255; }
            for y in 177..=183 {
                for x in (cx_i - 3)..=(cx_i + 3) {
                    let i = (y * W + x) * 4;
                    b[i] = 220; b[i + 1] = 220; b[i + 2] = 220; b[i + 3] = 255;
                }
            }
            b
        };
        assert_eq!(map_shrine_scan(&make_at(352), 3), (1, true, 1, true), "32 px shrine must fold into road target");
        assert!(!map_shrine_scan(&make_at(382), 3).3, "62 px off-road shrine must stay ignored");
    }

    #[test]
    fn map_shrine_scan_targets_nearest_white_icon() {
        let mut buf = vec![0u8; W * H * 4];
        for i in (0..buf.len()).step_by(4) {
            buf[i] = 67; buf[i + 1] = 100; buf[i + 2] = 135; buf[i + 3] = 255;
        }
        for y in 166..=194 {
            let i = (y * W + 320) * 4;
            buf[i] = 195; buf[i + 1] = 150; buf[i + 2] = 200; buf[i + 3] = 255;
        }
        assert_eq!(map_shrine_scan(&buf, 1), (0, false, 0, false), "no icon -> no shrine target");
        for y in 137..=143 {
            for x in 387..=393 {
                let i = (y * W + x) * 4;
                buf[i] = 220; buf[i + 1] = 220; buf[i + 2] = 220; buf[i + 3] = 255;
            }
        }
        let (turn, ok, rt, ro) = map_shrine_scan(&buf, 1);
        assert!(ok, "white shrine icon must be detected");
        assert_eq!(turn, 1, "upper-right shrine should be one 90-degree turn, got {turn}");
        assert!(ro, "upper-right shrine lies along the right-turn road");
        assert_eq!(rt, 1);
        let (_, _, _, ro0) = map_shrine_scan(&buf, 0);
        assert!(!ro0, "no shrine icon lies along the straight-ahead road");
        for y in 137..=143 {
            for x in 387..=393 {
                let i = (y * W + x) * 4;
                buf[i] = 67; buf[i + 1] = 100; buf[i + 2] = 135; buf[i + 3] = 255;
            }
        }
        for y in 137..=143 {
            for x in 247..=253 {
                let i = (y * W + x) * 4;
                buf[i] = 220; buf[i + 1] = 220; buf[i + 2] = 220; buf[i + 3] = 255;
            }
        }
        let (turn, ok, rt, ro) = map_shrine_scan(&buf, 3);
        assert!(ok, "left shrine icon must be detected");
        assert_eq!(turn, 3, "upper-left shrine should be three 90-degree turns, got {turn}");
        assert!(ro, "upper-left shrine lies along the left-turn road");
        assert_eq!(rt, 3);
        let (_, _, _, ro1) = map_shrine_scan(&buf, 1);
        assert!(!ro1, "no shrine icon lies along the right-turn road");
        // Add a nearer icon straight ahead; the road-aligned result must still be the
        // farther left icon, while the plain nearest result is the straight-ahead one.
        for y in 130..=138 {
            for x in 316..=324 {
                let i = (y * W + x) * 4;
                buf[i] = 220; buf[i + 1] = 220; buf[i + 2] = 220; buf[i + 3] = 255;
            }
        }
        let (turn, ok, rt, ro) = map_shrine_scan(&buf, 3);
        assert!(ok);
        assert_eq!(turn, 0, "nearest shrine should now be straight ahead, got {turn}");
        assert!(ro, "left shrine must still be found along the left-turn road");
        assert_eq!(rt, 3, "road-aligned target must skip the nearer straight-ahead icon");
    }

    #[test]
    fn map_scan_accepts_a_chart_with_a_partly_light_bottom_row() {
        // Live ep154: the Journeyer's Chart was zoomed/panned so its bottom-right
        // row was light parchment (bot_dark 6-7 of 23), and the old bot_dark>=10
        // gate rejected real map screens. A small dark patch in the bottom row
        // (6 samples) must still be recognized; a uniformly bright bottom row must
        // remain rejected.
        let make = |dark_cols: usize| {
            let mut buf = vec![0u8; W * H * 4];
            for y in 0..H {
                for x in 0..W {
                    let dark = y <= 30 || (y >= 338 && x >= 440 && x < 440 + dark_cols);
                    let (r, g, b) = if dark { (20, 20, 20) } else { (135, 100, 67) };
                    let i = (y * W + x) * 4;
                    buf[i] = b; buf[i + 1] = g; buf[i + 2] = r; buf[i + 3] = 255;
                }
            }
            buf
        };
        assert!(map_scan(&make(48), false).0, "chart with a partly light bottom row must be recognized");
        assert!(!map_scan(&make(0), false).0, "uniformly bright bottom with dark top must not be the chart");
    }

    #[test]
    fn confident_forward_map_heading_is_marked_sure_only_with_a_real_arrow() {
        let mut buf = vec![0u8; W * H * 4];
        for y in 0..H {
            let dark = y <= 30 || y >= 338;
            for x in 0..W {
                let (b, g, r) = if dark { (15, 15, 15) } else { (67, 100, 135) };
                let i = (y * W + x) * 4;
                buf[i] = b; buf[i + 1] = g; buf[i + 2] = r; buf[i + 3] = 255;
            }
        }
        // A player arrow pointing straight up (0 deg) at the chart center.
        for y in 166..=194 {
            let i = (y * W + 320) * 4;
            buf[i] = 195; buf[i + 1] = 150; buf[i + 2] = 200; buf[i + 3] = 255;
        }
        let (open, turns, sure) = map_scan(&buf, false);
        assert!(open, "chart must be detected");
        assert_eq!(turns, 0, "straight-ahead road should need zero 90-degree turns");
        assert!(sure, "a real aligned arrow must make a zero-turn reading trustworthy");

        // Without an arrow the scan falls back to one 90-degree turn and must not be "sure".
        for y in 166..=194 {
            let i = (y * W + 320) * 4;
            buf[i] = 67; buf[i + 1] = 100; buf[i + 2] = 135; buf[i + 3] = 255;
        }
        let (_, _, sure) = map_scan(&buf, false);
        assert!(!sure, "no arrow -> fallback turn must not be trusted as sure");
    }

    #[test]
    fn top_lock_detects_elevated_locked_enemy_only() {
        let mk = |bar_y: usize, dot: Option<(usize, usize)>| {
            let mut buf = vec![40u8; W * H * 4];
            for y in bar_y..=bar_y + 1 {
                for x in 308..=334 {
                    let i = (y * W + x) * 4;
                    buf[i] = 64; buf[i + 1] = 65; buf[i + 2] = 166; buf[i + 3] = 255;
                }
            }
            if let Some((dx, dy)) = dot {
                let i = (dy * W + dx) * 4;
                buf[i] = 211; buf[i + 1] = 212; buf[i + 2] = 212; buf[i + 3] = 255;
            }
            buf
        };
        assert!(has_top_lock(&mk(16, Some((317, 38)))), "elevated bar + dot must trigger top_lock");
        assert!(!has_top_lock(&mk(16, None)), "elevated bar without dot must not trigger top_lock");
        let ground = mk(132, Some((319, 182)));
        assert!(!has_top_lock(&ground), "ground bar must not trigger top_lock");
        assert!(has_enemy_bar(&ground), "ground bar must trigger has_enemy_bar");
    }

    #[test]
    fn map_open_debounces_brief_flicker_and_confirms_on_third_scan() {
        let solid = |r: u8, g: u8, b: u8| {
            let mut buf = vec![0u8; W * H * 4];
            for y in 0..H {
                let (cr, cg, cb) = if y <= 30 || y >= 338 { (15, 15, 15) } else { (r, g, b) };
                for x in 0..W {
                    let i = (y * W + x) * 4;
                    buf[i] = cb; buf[i + 1] = cg; buf[i + 2] = cr; buf[i + 3] = 255;
                }
            }
            buf
        };
        let chart = solid(135, 100, 67);
        let wall = solid(64, 55, 41);
        let mut v = Vision::new();
        for t in 0..8 {
            assert!(!v.extract(&chart).map_open, "flicker tick {t} must stay false");
        }
        for _ in 0..4 {
            assert!(!v.extract(&wall).map_open, "wall reset must stay false");
        }
        for t in 12..20 {
            assert!(!v.extract(&chart).map_open, "pre-confirm tick {t} must stay false");
        }
        assert!(v.extract(&chart).map_open, "3rd consecutive scan (tick 20) must confirm map_open");
        for _ in 0..3 { let _ = v.extract(&chart); }
        assert!(!v.extract(&wall).map_open, "closing scan (tick 24) must reset map_open immediately");
    }

    #[test]
    fn mana_probe_detects_empty_vs_usable_mana() {
        let mk = |show_hp: bool, mana_frac: f32| {
            let mut buf = vec![20u8; W * H * 4]; // dark background keeps hud_ok=true
            if show_hp {
                let hy = (0.918 * (H - 1) as f32) as usize;
                for x in 70..=178 {
                    let i = (hy * W + x) * 4;
                    buf[i] = 210; buf[i + 1] = 210; buf[i + 2] = 210; buf[i + 3] = 255;
                }
            }
            let my = (0.933 * (H - 1) as f32) as usize;
            let end_x = 70 + (109.0 * mana_frac) as usize;
            for x in 70..end_x.min(179) {
                let i = (my * W + x) * 4;
                buf[i] = 173; buf[i + 1] = 114; buf[i + 2] = 66; buf[i + 3] = 255;
            }
            buf
        };
        let run = |frame: &[u8]| { let mut v = Vision::new(); let mut s = State::default(); for _ in 0..4 { s = v.extract(frame); } s };
        assert!(run(&mk(true, 0.046)).no_mana, "4.6% cap must report no_mana");
        assert!(!run(&mk(true, 0.50)).no_mana, "50% mana must report usable");
        assert!(!run(&mk(false, 0.0)).no_mana, "hidden HUD must not report no_mana");
    }

    #[test]
    fn hud_ok_survives_sunlit_rock_glare_behind_separator() {
        let mk = |sr: u8, sg: u8, sb: u8| {
            let mut buf = vec![0u8; W * H * 4];
            let sy = (0.928 * (H - 1) as f32) as usize;
            let hy = (0.918 * (H - 1) as f32) as usize;
            for x in 70..=178 {
                let si = (sy * W + x) * 4;
                buf[si] = sb; buf[si + 1] = sg; buf[si + 2] = sr; buf[si + 3] = 255;
                let hi = (hy * W + x) * 4;
                buf[hi] = 210; buf[hi + 1] = 210; buf[hi + 2] = 210; buf[hi + 3] = 255;
            }
            buf
        };
        let run = |frame: &[u8]| { let mut v = Vision::new(); let mut s = State::default(); for _ in 0..4 { s = v.extract(frame); } s };
        assert!(run(&mk(100, 95, 85)).hp > 0.9, "semi-lit rock (sum=280) must keep hud_ok");
        assert!(run(&mk(140, 139, 137)).hp > 0.9, "overexposed HUD separator (~416) must keep the visible HP bar");
        assert!(run(&mk(200, 190, 180)).hp == 0.0, "bright sand glare (sum=570) must trip hud_ok");
    }

    #[test]
    fn low_hp_requires_pink_fill_rejecting_white_fade_noise() {
        let mk = |frac: f32, white: bool| {
            let mut buf = vec![20u8; W * H * 4];
            let hy = (0.918 * (H - 1) as f32) as usize;
            let sx = (0.110 * (W - 1) as f32) as usize;
            let ex = (0.279 * (W - 1) as f32) as usize;
            let n = ((ex - sx) as f32 * frac) as usize;
            for x in sx..sx + n {
                let i = (hy * W + x) * 4;
                if white { buf[i]=210; buf[i+1]=210; buf[i+2]=210; }
                else { buf[i]=137; buf[i+1]=140; buf[i+2]=202; } // pink r=202,g=140,b=137
                buf[i+3]=255;
            }
            buf
        };
        let mut v = Vision::new();
        let mut s = State::default();
        let w = mk(0.10, true);
        for _ in 0..4 { s = v.extract(&w); }
        assert_eq!(s.hp, 0.0, "white low fill without pink must be rejected");
        let mut v2 = Vision::new();
        let p = mk(0.15, false);
        for _ in 0..4 { s = v2.extract(&p); }
        assert!((s.hp - 0.15).abs() < 0.05, "pink low fill must be accepted, got {}", s.hp);

        // Real low-HP bar can be only mildly pink (ep81 frames: RGB ~211/190/187).
        // It must not be discarded as white-fade noise.
        let mut mild = vec![20u8; W * H * 4];
        let hy = (0.918 * (H - 1) as f32) as usize;
        let sx = (0.110 * (W - 1) as f32) as usize;
        let ex = (0.279 * (W - 1) as f32) as usize;
        let n = ((ex - sx) as f32 * 0.17) as usize;
        for x in sx..sx + n {
            let i = (hy * W + x) * 4;
            mild[i] = 187; mild[i + 1] = 190; mild[i + 2] = 211; mild[i + 3] = 255;
        }
        let mut v3 = Vision::new();
        for _ in 0..4 { s = v3.extract(&mild); }
        assert!((s.hp - 0.17).abs() < 0.05, "mild-pink low fill must be accepted, got {}", s.hp);
    }

    #[test]
    fn low_hp_fill_excludes_the_red_damage_lag_segment() {
        // ep275 lowhp1: the HP bar showed ~4 px of light-pink current HP followed by
        // a 21 px saturated-red damage-lag segment (172/82/76). Counting the red as HP
        // reported 0.257 when the real bar was ~0.04, so the critical heal never fired.
        let mut buf = vec![20u8; W * H * 4];
        let hy = (0.918 * (H - 1) as f32) as usize;
        let sx = (0.110 * (W - 1) as f32) as usize;
        let ex = (0.279 * (W - 1) as f32) as usize;
        let cur = ((ex - sx) as f32 * 0.10) as usize;
        let lag = ((ex - sx) as f32 * 0.15) as usize;
        for x in sx..sx + cur {
            let i = (hy * W + x) * 4;
            buf[i] = 177; buf[i + 1] = 180; buf[i + 2] = 210; buf[i + 3] = 255; // light pink
        }
        for x in sx + cur..sx + cur + lag {
            let i = (hy * W + x) * 4;
            buf[i] = 76; buf[i + 1] = 82; buf[i + 2] = 172; buf[i + 3] = 255; // red lag
        }
        let mut v = Vision::new();
        let mut s = State::default();
        for _ in 0..5 { s = v.extract(&buf); }
        assert!((s.hp - 0.10).abs() < 0.05, "HP fill must count only the light-pink current segment, got {}", s.hp);
        assert!(s.hp < 0.20, "the red damage-lag segment must not be counted as remaining HP, got {}", s.hp);
    }

    #[test]
    fn hud_hidden_sunlit_wood_is_not_phantom_low_hp() {
        // ep164: out of combat the game auto-hides the HUD; the scene was sunlit
        // wood. hud_ok stayed true (the row-166 separator was dark wood) and the
        // old pink test matched the warm wood pixels (g-b 33-62), reading phantom
        // HP 0.08-0.16 while no health bar existed. With the g-b<25 pink
        // constraint the wood must read hp 0, while a real mildly pink bar still
        // reads low HP.
        let mut buf = vec![0u8; W * H * 4];
        for i in (0..buf.len()).step_by(4) {
            buf[i] = 100; buf[i+1] = 160; buf[i+2] = 200; buf[i+3] = 255; // warm wood b=100,g=160,r=200
        }
        let mut v = Vision::new();
        let mut s = State::default();
        for _ in 0..6 { s = v.extract(&buf); }
        assert_eq!(s.hp, 0.0, "HUD-hidden sunlit wood must not read phantom low HP, got {}", s.hp);
        // And the real room tone: dark scene with a real mild pink bar.
        let mut realb = vec![20u8; W * H * 4];
        let hy = (0.918 * (H - 1) as f32) as usize;
        let sx = (0.110 * (W - 1) as f32) as usize;
        let ex = (0.279 * (W - 1) as f32) as usize;
        let n = ((ex - sx) as f32 * 0.17) as usize;
        for x in sx..sx + n {
            let i = (hy * W + x) * 4;
            realb[i] = 187; realb[i+1] = 190; realb[i+2] = 211; realb[i+3] = 255;
        }
        let mut v2 = Vision::new();
        let mut s2 = State::default();
        for _ in 0..4 { s2 = v2.extract(&realb); }
        assert!((s2.hp - 0.17).abs() < 0.05, "real mild-pink low bar must still read low, got {}", s2.hp);
    }

    #[test]
    fn hud_hidden_warm_temple_stone_is_not_phantom_low_hp() {
        // ep167: while the HUD was hidden, warm temple stone read phantom HP
        // 0.055-0.092. Its pixels are 172/147/126 (g-b 21), 200/169/147 (g-b 22),
        // 212/187/169 (g-b 18): all passed the g-b<25 pink test. The real low-HP
        // bar has g-b ~3, so g-b<12 must reject this scene while keeping the bar.
        let mut buf = vec![0u8; W * H * 4];
        for i in (0..buf.len()).step_by(4) {
            buf[i] = 126; buf[i+1] = 147; buf[i+2] = 172; buf[i+3] = 255; // b=126,g=147,r=172
        }
        let mut v = Vision::new();
        let mut s = State::default();
        for _ in 0..6 { s = v.extract(&buf); }
        assert_eq!(s.hp, 0.0, "HUD-hidden warm stone must not read phantom low HP, got {}", s.hp);
        // Real mild pink bar still reads low.
        let mut realb = vec![20u8; W * H * 4];
        let hy = (0.918 * (H - 1) as f32) as usize;
        let sx = (0.110 * (W - 1) as f32) as usize;
        let ex = (0.279 * (W - 1) as f32) as usize;
        let n = ((ex - sx) as f32 * 0.17) as usize;
        for x in sx..sx + n {
            let i = (hy * W + x) * 4;
            realb[i] = 187; realb[i+1] = 190; realb[i+2] = 211; realb[i+3] = 255;
        }
        let mut v2 = Vision::new();
        let mut s2 = State::default();
        for _ in 0..4 { s2 = v2.extract(&realb); }
        assert!((s2.hp - 0.17).abs() < 0.05, "real mild-pink low bar must still read low, got {}", s2.hp);
    }

    #[test]
    fn hp_stability_filter_rejects_hud_fade_glitches_and_accepts_real_drops() {
        let mk = |hp_frac: f32| {
            let mut buf = vec![20u8; W * H * 4];
            let hy = (0.918 * (H - 1) as f32) as usize;
            let sx = (0.110 * (W - 1) as f32) as usize;
            let ex = (0.279 * (W - 1) as f32) as usize;
            let n = ((ex - sx) as f32 * hp_frac) as usize;
            for x in sx..sx + n {
                let i = (hy * W + x) * 4;
                buf[i]=210; buf[i+1]=210; buf[i+2]=210; buf[i+3]=255;
            }
            buf
        };
        let mut v = Vision::new();
        let full = mk(1.0);
        let mut s = State::default();
        for _ in 0..5 { s = v.extract(&full); }
        assert!(s.hp > 0.9, "primed hp must read full, got {}", s.hp);
        s = v.extract(&mk(0.018));
        assert!(s.hp > 0.9, "single-tick hp glitch must be rejected, got {}", s.hp);
        s = v.extract(&full);
        assert!(s.hp > 0.9, "hp must recover after glitch, got {}", s.hp);
        let low = mk(0.30);
        for _ in 0..4 { s = v.extract(&low); }
        assert!((s.hp - 0.30).abs() < 0.05, "sustained hp drop must be accepted, got {}", s.hp);
    }

    #[test]
    fn brief_low_hp_bar_blinks_do_not_report_zero_hp() {
        // ep276: the low-HP bar blinked off for 0.1-0.2 s while stamina stayed visible;
        // the 3-tick filter dropped hp to 0 and the heal branch could not fire (death).
        let mut bar = vec![20u8; W * H * 4];
        let hy = (0.918 * (H - 1) as f32) as usize;
        let sx = (0.110 * (W - 1) as f32) as usize;
        let ex = (0.279 * (W - 1) as f32) as usize;
        let n = ((ex - sx) as f32 * 0.156) as usize;
        for x in sx..sx + n {
            let i = (hy * W + x) * 4;
            bar[i] = 177; bar[i + 1] = 180; bar[i + 2] = 210; bar[i + 3] = 255; // light pink
        }
        let blank = vec![20u8; W * H * 4];
        let mut v = Vision::new();
        let mut s = State::default();
        for _ in 0..5 { s = v.extract(&bar); }
        assert!((s.hp - 0.156).abs() < 0.06, "primed low hp must read ~0.156, got {}", s.hp);
        for _ in 0..5 { s = v.extract(&blank); }
        assert!(s.hp > 0.10, "a brief low-HP bar blink must not report zero hp, got {}", s.hp);
        for _ in 0..5 { s = v.extract(&bar); }
        for _ in 0..10 { s = v.extract(&blank); }
        assert_eq!(s.hp, 0.0, "a sustained HUD hide must still report zero hp, got {}", s.hp);
    }

    #[test]
    fn boss_bar_requires_left_anchor_and_enemy_bar_debounces_single_scan() {
        let with_boss = |x0: f32, x1: f32| {
            let mut buf = vec![20u8; W * H * 4];
            let by = (0.865 * (H - 1) as f32) as usize;
            let sx = (x0 * (W - 1) as f32) as usize;
            let ex = (x1 * (W - 1) as f32) as usize;
            for x in sx..=ex {
                let i = (by * W + x) * 4;
                buf[i] = 220; buf[i + 1] = 220; buf[i + 2] = 220; buf[i + 3] = 255;
            }
            buf
        };
        assert_eq!(Vision::new().extract(&with_boss(0.50, 0.58)).boss_hp, 0.0, "mid-bar white patch must be rejected");
        assert!(Vision::new().extract(&with_boss(0.25, 0.50)).boss_hp > 0.45, "left-anchored boss bar must register");
        // Bright branches behind the boss bar fragment the white into short runs; the left
        // cap is still majority white (cap gate passes), but this is not a solid bar.
        let mut frag = vec![20u8; W * H * 4];
        let by = (0.865 * (H - 1) as f32) as usize;
        let sx = (0.25 * (W - 1) as f32) as usize;
        let ex = (0.75 * (W - 1) as f32) as usize;
        for x in sx..=ex {
            let rel = x - sx;
            if rel < 10 || (21..=32).contains(&rel) || (60..=92).contains(&rel) || (110..=130).contains(&rel) {
                let i = (by * W + x) * 4;
                frag[i] = 220; frag[i + 1] = 220; frag[i + 2] = 220; frag[i + 3] = 255;
            }
        }
        assert_eq!(Vision::new().extract(&frag).boss_hp, 0.0,
            "fragmented bright background must not register as a boss bar");

        let mut ebar = vec![20u8; W * H * 4];
        for y in 132..=133 {
            for x in 307..=330 {
                let i = (y * W + x) * 4;
                ebar[i] = 64; ebar[i + 1] = 64; ebar[i + 2] = 166; ebar[i + 3] = 255;
            }
        }
        let blank = vec![20u8; W * H * 4];
        let mut v = Vision::new();
        for t in 0..4 {
            assert_eq!(v.extract(&ebar).boss_hp, 0.0, "single-scan enemy bar tick {t} must stay debounced");
        }
        assert_eq!(v.extract(&blank).boss_hp, 0.0, "blank scan resets streak");
        for _ in 0..3 { let _ = v.extract(&blank); }
        for _ in 0..4 {
            assert_eq!(v.extract(&ebar).boss_hp, 0.0, "1st scan after reset must stay debounced");
        }
        assert!(v.extract(&ebar).boss_hp >= 0.25, "2nd consecutive scan must confirm enemy bar");
    }

    #[test]
    fn asymmetric_forward_expansion_is_not_classified_as_stuck() {
        let fill = |buf: &mut [u8], t: f32| {
            for y in 0..H {
                for x in 0..W {
                    // Forward motion expands features on both sides, but a wall / cliff on the
                    // right makes the right half expand faster than the left half.
                    let zoom = 1.0 + if x < W / 2 { 0.010 } else { 0.028 } * t;
                    let sx = 320.0 + (x as f32 - 320.0) / zoom;
                    let g = tex(sx);
                    let i = (y * W + x) * 4;
                    buf[i] = g; buf[i + 1] = g; buf[i + 2] = g; buf[i + 3] = 255;
                }
            }
        };
        let mut buf = vec![0u8; W * H * 4];
        let mut v = Vision::new();
        let mut s = State::default();
        for t in 0..16 {
            fill(&mut buf, t as f32);
            s = v.extract(&buf);
        }
        assert!(s.world_flow > 0.14, "asymmetric forward motion read as stuck: {}", s.world_flow);
    }

    #[test]
    fn wall_occluded_enemy_is_promoted_to_top_lock_by_corridor_wall() {
        let mut frame = vec![0u8; W * H * 4];
        for i in (0..frame.len()).step_by(4) {
            frame[i] = 35; frame[i + 1] = 38; frame[i + 2] = 42; frame[i + 3] = 255;
        }
        // Close textured dark rock wall across y=120..220 (mean luma ~55)
        for y in 120..220 {
            let (b, g, r) = if (y / 4) % 2 == 0 { (28, 32, 38) } else { (68, 76, 86) };
            for x in 180..460 {
                let i = (y * W + x) * 4;
                frame[i] = b; frame[i + 1] = g; frame[i + 2] = r; frame[i + 3] = 255;
            }
        }
        // Thin crimson regular-enemy HP bar at y=80, x=300..320
        for x in 300..320 {
            let i = (80 * W + x) * 4;
            frame[i] = 40; frame[i + 1] = 40; frame[i + 2] = 210; frame[i + 3] = 255;
        }
        let mut v = Vision::new();
        let mut s = State::default();
        for _ in 0..5 {
            s = v.extract(&frame);
        }
        assert!(s.top_lock, "wall-occluded enemy must be promoted to top_lock");
        assert_eq!(s.boss_hp, 0.0, "wall-occluded enemy must not hold active boss_hp");
    }
}
