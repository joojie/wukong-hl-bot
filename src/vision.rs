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
    pub trail_dir: i8, // -1 left open, 0 center open, +1 right open
    pub world_flow: f32,
    pub map_open: bool,
    pub map_turn: u8,
    pub top_lock: bool,
    pub no_mana: bool,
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
    last_dot: Option<f32>,
    last_trail: i8,
    last_map_open: bool,
    last_map_turn: u8,
    map_streak: u8,
    last_enemy: bool,
    last_top_lock: bool,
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
            last_dot: None,
            last_trail: 0,
            last_map_open: false,
            last_map_turn: 0,
            map_streak: 0,
            last_enemy: false,
            last_top_lock: false,
        }
    }

    /// Extract combat state from a 640x360 top-down BGRA frame (zero allocations).
    /// Two-speed (Heuristic-Mimic): fast combat probes every tick; heavy loot/trail scans strided (1/4 ticks).
    pub fn extract(&mut self, bgra: &[u8]) -> State {
        // Row 166 (scaled) is the thin dark separator between HP and Mana; bright sand breaks it.
        let hud_ok = bar_fill(bgra, 0.113, 0.276, 0.928, |r, g, b| {
            (r as u16 + g as u16 + b as u16) < 320
        }) >= 0.77;
        // Calibrated from real 16:9 Black Myth: Wukong PipeWire frames (2026-12-30).
        // HP bar turns from white (healthy) to pink/red (low HP); empty bar is dark (~40,20,19).
        let hp = if hud_ok {
            bar_fill(bgra, 0.110, 0.279, 0.918, |r, g, b| {
                (r > 175 && g > 175 && b > 175 && r.abs_diff(b) < 25)
                    || (r > 165 && g < 165 && b < 165 && r > g.saturating_add(40))
            })
        } else {
            0.0
        };
        let stamina = if hud_ok {
            bar_fill(bgra, 0.110, 0.279, 0.947, |r, g, b| {
                r > 160 && g > 130 && b < 120 && r > b.saturating_add(55)
            })
        } else {
            0.0
        };
        if self.tick.is_multiple_of(4) {
            let (mo, mt) = map_scan(bgra, hp > 0.05 || stamina > 0.05);
            self.map_streak = if mo { self.map_streak.saturating_add(1) } else { 0 };
            self.last_map_open = self.map_streak >= 3;
            self.last_map_turn = mt;
            self.last_enemy = if mo { false } else { has_enemy_bar(bgra) };
            self.last_top_lock = if mo || self.last_enemy { false } else { has_top_lock(bgra) };
            self.last_prompt = if mo { false } else { has_e_prompt(bgra) };
            self.last_dot = if mo || self.last_enemy || self.last_top_lock { None } else { find_dot(bgra) };
            self.last_trail = open_trail(bgra);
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
                let b = bar_fill(bgra, 0.25, 0.75, 0.865, |r, g, b| {
                    (r > 185 && g > 185 && b > 185 && r.abs_diff(b) < 22)
                        || (r > 185 && g < 70 && b < 70)
                });
                if self.last_enemy { b.max(0.25) } else { b }
            },
            focus: if hp > 0.05 || stamina > 0.05 { focus_pips(bgra) } else { 0 },
            threat: self.threat_energy(bgra),
            prompt: self.last_prompt,
            dot_x: dot.unwrap_or(0.0),
            has_dot: dot.is_some(),
            trail_dir: self.last_trail,
            world_flow: flow,
            map_open: self.last_map_open,
            map_turn: self.last_map_turn,
            top_lock: self.last_top_lock,
            no_mana,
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
            let mut umad = 0u32;
            for i in 0..128 { umad += cur[i].abs_diff(p12[i]) as u32; }
            let gate = ((umad as f32 / 128.0 - 1.5).max(0.0) / 3.0).min(1.0);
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
fn has_e_prompt(bgra: &[u8]) -> bool {
    let is_w = |x, y| { let (r, g, b) = px(bgra, x, y); r > 180 && g > 175 && b > 170 && r.abs_diff(b) < 20 };
    let is_d = |x, y| { let (r, g, b) = px(bgra, x, y); (r as u16 + g as u16 + b as u16) < 210 };
    for y in (125..300).step_by(2) {
        for x in (110..560).step_by(2) {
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
    let bot_dark = (440..620).step_by(8).filter(|&x| lsum(x, 348) < 180).count();
    let mut warm = 0u8;
    for gy in 0..4 {
        for gx in 0..4 {
            let (r, g, b) = px(bgra, 120 + gx * 120, 80 + gy * 65);
            if r > 90 && g > 55 && r > b.saturating_add(20) { warm += 1; }
        }
    }
    let open = top_dark >= 28 && bot_dark >= 10 && warm >= 9;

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
    if n < 3 { return (open, 1); }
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
    (open, turns)
}

#[cfg(test)]
mod tests {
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
        assert!(Vision::new().extract(&mk(true, 0.046)).no_mana, "4.6% cap must report no_mana");
        assert!(!Vision::new().extract(&mk(true, 0.50)).no_mana, "50% mana must report usable");
        assert!(!Vision::new().extract(&mk(false, 0.0)).no_mana, "hidden HUD must not report no_mana");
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
        assert!(Vision::new().extract(&mk(100, 95, 85)).hp > 0.9, "semi-lit rock (sum=280) must keep hud_ok");
        assert!(Vision::new().extract(&mk(200, 190, 180)).hp == 0.0, "bright sand glare (sum=570) must trip hud_ok");
    }
}
