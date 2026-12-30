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
    pub dot_x: f32, // -1.0..+1.0 horizontal offset from center when a loot/interact dot is visible; 0.0 if none
    pub has_dot: bool,
    #[allow(dead_code)]
    pub trail_dir: i8, // -1 left open, 0 center open, +1 right open
    pub world_flow: f32,
    pub map_open: bool,
    pub map_turn: u8,
}

pub struct Vision {
    prev_roi: [u8; 256],
    prev_edge: [u8; 32],
    primed: bool,
    tick: u64,
    last_prompt: bool,
    last_dot: Option<f32>,
    last_trail: i8,
    last_map_open: bool,
    last_map_turn: u8,
}

impl Vision {
    pub fn new() -> Self {
        Self {
            prev_roi: [0; 256],
            prev_edge: [0; 32],
            primed: false,
            tick: 0,
            last_prompt: false,
            last_dot: None,
            last_trail: 0,
            last_map_open: false,
            last_map_turn: 0,
        }
    }

    /// Extract combat state from a 640x360 top-down BGRA frame (zero allocations).
    /// Two-speed (Heuristic-Mimic): fast combat probes every tick; heavy loot/trail scans strided (1/4 ticks).
    pub fn extract(&mut self, bgra: &[u8]) -> State {
        // Row 166 (scaled) is the thin dark separator between HP and Mana; bright sand breaks it.
        let hud_ok = bar_fill(bgra, 0.113, 0.276, 0.928, |r, g, b| {
            (r as u16 + g as u16 + b as u16) < 240
        }) >= 0.77;
        if self.tick.is_multiple_of(4) {
            let (mo, mt) = map_scan(bgra, hud_ok);
            self.last_map_open = mo;
            self.last_map_turn = mt;
            self.last_prompt = if mo { false } else { has_e_prompt(bgra) };
            self.last_dot = if mo { None } else { find_dot(bgra) };
            self.last_trail = open_trail(bgra);
        }
        self.tick = self.tick.wrapping_add(1);
        let dot = self.last_dot;
        let flow = self.edge_flow(bgra);
        State {
            // Calibrated from real 16:9 Black Myth: Wukong PipeWire frames (2026-12-30).
            // HP bar turns from white (healthy) to pink/red (low HP); empty bar is dark (~40,20,19).
            hp: if hud_ok {
                bar_fill(bgra, 0.110, 0.279, 0.918, |r, g, b| {
                    (r > 175 && g > 175 && b > 175 && r.abs_diff(b) < 25)
                        || (r > 165 && g < 165 && b < 165 && r > g.saturating_add(40))
                })
            } else {
                0.0
            },
            stamina: if hud_ok {
                bar_fill(bgra, 0.110, 0.279, 0.947, |r, g, b| {
                    r > 160 && g > 130 && b < 120 && r > b.saturating_add(55)
                })
            } else {
                0.0
            },
            // Neutral white or deep crimson only (rejects warm yellow/tan sunlit rocks).
            boss_hp: bar_fill(bgra, 0.25, 0.75, 0.865, |r, g, b| {
                (r > 185 && g > 185 && b > 185 && r.abs_diff(b) < 22)
                    || (r > 185 && g < 70 && b < 70)
            }),
            focus: focus_pips(bgra),
            threat: self.threat_energy(bgra),
            prompt: self.last_prompt,
            dot_x: dot.unwrap_or(0.0),
            has_dot: dot.is_some(),
            trail_dir: self.last_trail,
            world_flow: flow,
            map_open: self.last_map_open,
            map_turn: self.last_map_turn,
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

    fn edge_flow(&mut self, bgra: &[u8]) -> f32 {
        let (mut diff_sum, mut idx) = (0u32, 0usize);
        let update_anchor = !self.primed || self.tick.is_multiple_of(32);
        for x0 in [0.06f32, 0.80f32] {
            for gy in 0..4 {
                let y = ((0.25 + gy as f32 * 0.10) * (H - 1) as f32) as usize;
                for gx in 0..4 {
                    let x = ((x0 + gx as f32 * (0.14 / 3.0)) * (W - 1) as f32) as usize;
                    let mut lsum = 0u32;
                    for dx in [-2isize, 0, 2] {
                        let sx = (x as isize + dx).clamp(0, (W - 1) as isize) as usize;
                        let (r, g, b) = px(bgra, sx, y);
                        lsum += (r as u32 * 3 + g as u32 * 4 + b as u32) >> 3;
                    }
                    let luma = (lsum / 3) as u8;
                    if self.primed {
                        diff_sum += luma.abs_diff(self.prev_edge[idx]) as u32;
                    }
                    if update_anchor {
                        self.prev_edge[idx] = luma;
                    }
                    idx += 1;
                }
            }
        }
        (diff_sum as f32 / (32.0 * 64.0)).min(1.0)
    }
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
    const PIPS: [(f32, f32); 3] = [(0.885, 0.905), (0.905, 0.895), (0.922, 0.882)];
    PIPS.iter()
        .filter(|&&(nx, ny)| {
            let (r, g, b) = px(bgra, (nx * (W - 1) as f32) as usize, (ny * (H - 1) as f32) as usize);
            r > 200 && g > 190 && b > 140
        })
        .count() as u8
}

/// Detect world-space [E] interact keycap + dark pill (calibrated on urn_frame, scaled to 640x360).
fn has_e_prompt(bgra: &[u8]) -> bool {
    let is_w = |x, y| { let (r, g, b) = px(bgra, x, y); r > 180 && g > 175 && b > 170 && r.abs_diff(b) < 20 };
    let is_d = |x, y| { let (r, g, b) = px(bgra, x, y); (r as u16 + g as u16 + b as u16) < 210 };
    for y in (120..290).step_by(2) {
        for x in (170..450).step_by(2) {
            if !is_w(x, y) { continue; }
            let mut top_w = 0;
            let mut bot_w = 0;
            for dx in 0..4 {
                if is_w(x + dx * 2, y) { top_w += 1; }
                if is_w(x + dx * 2, y + 6) { bot_w += 1; }
            }
            if top_w < 3 || bot_w < 3 { continue; }
            let mut w_cnt = 0;
            let mut r_dark = 0;
            for dy in 0..4 {
                for dx in 0..4 {
                    if is_w(x + dx * 2, y + dy * 2) { w_cnt += 1; }
                    if is_d(x + (4 + dx) * 2, y + dy * 2) { r_dark += 1; }
                }
            }
            if w_cnt >= 10 && r_dark >= 13 { return true; }
        }
    }
    false
}

/// Detect the small far-away interact target dot (3x3 neutral-white core + 8-neighbor dark ring).
/// Returns normalized horizontal offset -1.0..+1.0 from screen center. Calibrated on dot_640.ppm.
fn find_dot(bgra: &[u8]) -> Option<f32> {
    let is_w = |x, y| { let (r, g, b) = px(bgra, x, y); r > 180 && g > 180 && b > 175 && r.abs_diff(b) <= 16 };
    let luma = |x, y| { let (r, g, b) = px(bgra, x, y); (r as u16 + g as u16 + b as u16) / 3 };
    const RING: [(isize, isize); 8] = [(-3,0),(3,0),(0,-3),(0,3),(-2,-2),(2,-2),(-2,2),(2,2)];
    for y in (70..260).step_by(2) {
        for x in (110..530).step_by(2) {
            if !is_w(x, y) { continue; }
            let mut core = 0u8;
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    if is_w((x as isize + dx) as usize, (y as isize + dy) as usize) { core += 1; }
                }
            }
            if !(3..=7).contains(&core) { continue; }
            let mut dark = 0u8;
            for (dx, dy) in RING {
                if luma((x as isize + dx) as usize, (y as isize + dy) as usize) < 85 { dark += 1; }
            }
            if dark >= 7 {
                return Some((x as f32 / (W as f32 * 0.5)) - 1.0);
            }
        }
    }
    None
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

/// Detect Journeyer's Chart map open & compute 90° clockwise turns to the brightest open road.
fn map_scan(bgra: &[u8], hud_ok: bool) -> (bool, u8) {
    if hud_ok { return (false, 0); }
    let lsum = |x, y| { let (r, g, b) = px(bgra, x, y); r as u16 + g as u16 + b as u16 };
    let top_dark = (100..540).step_by(10).filter(|&x| lsum(x, 18) < 150).count();
    let bot_dark = (440..620).step_by(8).filter(|&x| lsum(x, 348) < 160).count();
    let mut warm = 0u8;
    for gy in 0..4 {
        for gx in 0..4 {
            let (r, _, b) = px(bgra, 120 + gx * 120, 80 + gy * 65);
            if r > b.saturating_add(25) && r > 80 { warm += 1; }
        }
    }
    if top_dark < 30 || bot_dark < 16 || warm < 10 { return (false, 0); }

    let (mut best_deg, mut best_luma) = (0.0f32, -1.0f32);
    for step in 0..8 {
        let deg = (step * 45) as f32;
        let rad = deg.to_radians();
        let (mut sum, mut cnt) = (0u32, 0u32);
        for dist in [14.0f32, 20.0, 26.0, 32.0, 38.0] {
            let sx = (320.0 + rad.sin() * dist) as usize;
            let sy = (180.0 - rad.cos() * dist) as usize;
            if sx < W && sy < H { sum += (lsum(sx, sy) / 3) as u32; cnt += 1; }
        }
        let avg = if cnt > 0 { sum as f32 / cnt as f32 } else { 0.0 };
        if avg > best_luma { best_luma = avg; best_deg = deg; }
    }

    let (mut sx_sum, mut sy_sum, mut n) = (0.0f32, 0.0f32, 0u32);
    for y in 166..194 {
        for x in 306..334 {
            let (r, _, b) = px(bgra, x, y);
            if r > 130 && r.abs_diff(b) < 18 { sx_sum += x as f32; sy_sum += y as f32; n += 1; }
        }
    }
    if n < 3 { return (true, 1); }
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
    let delta = (best_deg - tri_deg).rem_euclid(360.0);
    let turns = (((delta + 45.0) / 90.0) as u8) % 4;
    (true, turns)
}
