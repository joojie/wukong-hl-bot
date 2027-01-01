//! Zero-NN, stack-allocated 2D cost-weighted BFS pathfinder for Wukong's zoomed Journeyer's Chart.
//!
//! Operates on a `160x90` grid (4 px/cell, zero heap allocations):
//! - Finds the centered white player arrowhead `(px, py)` and continuous heading angle (`0..360°`).
//! - Detects all visible white circular Keeper's Shrine icons outside the player disk.
//! - Segments terrain into paved/sandy road (cost 1), smooth brown cave (cost 3), and
//!   impassable dark-ink mountain ridges (blocked), then runs Dijkstra/BFS from the player
//!   to produce a smooth continuous turn angle (`-180..+180°`) along the walkable path.

use crate::ocr::{FHD_H, FHD_W, HD_H, HD_W};
use crate::vision::{H, W};

const GW: usize = 160;
const GH: usize = 90;
const CELLS: usize = GW * GH;
const INF: u16 = u16::MAX / 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapTarget {
    None,
    Shrine,
    Frontier,
}

#[derive(Clone, Copy, Debug)]
pub struct MapPlan {
    pub valid: bool,
    pub player_x: u16,
    pub player_y: u16,
    pub heading_deg: i16,
    pub target_kind: MapTarget,
    pub target_turn_deg: i16, // relative turn -180..+180 (+ = turn right/clockwise)
    pub target_dist_px: u16,
    pub shrine_count: u8,
}

impl Default for MapPlan {
    fn default() -> Self {
        Self {
            valid: false,
            player_x: 0,
            player_y: 0,
            heading_deg: 0,
            target_kind: MapTarget::None,
            target_turn_deg: 0,
            target_dist_px: 0,
            shrine_count: 0,
        }
    }
}

#[inline(always)]
fn px(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

#[inline(always)]
fn is_chart_white(r: u8, g: u8, b: u8) -> bool {
    r > 170 && g > 170 && b > 165 && r.abs_diff(b) < 25
}

fn norm_deg(mut d: i32) -> i16 {
    while d > 180 { d -= 360; }
    while d <= -180 { d += 360; }
    d as i16
}

/// Detect the centered white player arrowhead `(cx, cy)` and heading angle (0=N, 90=E, 180=S, 270=W).
fn find_player_arrow(bgra: &[u8]) -> Option<(usize, usize, i16)> {
    // Player arrowhead sits near center (320, 180) on a zoomed+centered chart.
    // Find connected component closest to (320, 180) in 2px steps.
    let mut visited = [false; 36 * 36]; // [284..356) x [144..216) step 2
    let mut best_dist = u32::MAX;
    let mut best: Option<(usize, usize, i16)> = None;
    let mut qx = [0u16; 1296];
    let mut qy = [0u16; 1296];

    for gy in 0..36usize {
        for gx in 0..36usize {
            let vi = gy * 36 + gx;
            if visited[vi] { continue; }
            let x = 284 + gx * 2;
            let y = 144 + gy * 2;
            let (r, g, b) = px(bgra, x, y);
            if !is_chart_white(r, g, b) { continue; }

            let (mut head, mut tail) = (0usize, 0usize);
            visited[vi] = true;
            qx[tail] = x as u16; qy[tail] = y as u16; tail += 1;
            let (mut sx, mut sy, mut n) = (0u32, 0u32, 0u32);
            while head < tail {
                let cx = qx[head] as usize;
                let cy = qy[head] as usize;
                head += 1;
                sx += cx as u32; sy += cy as u32; n += 1;
                for &(dx, dy) in &[(2isize, 0isize), (-2, 0), (0, 2), (0, -2)] {
                    let nx = cx as isize + dx;
                    let ny = cy as isize + dy;
                    if (284..356).contains(&nx) && (144..216).contains(&ny) {
                        let ngx = (nx as usize - 284) / 2;
                        let ngy = (ny as usize - 144) / 2;
                        let nvi = ngy * 36 + ngx;
                        if !visited[nvi] {
                            let (rr, gg, bb) = px(bgra, nx as usize, ny as usize);
                            if is_chart_white(rr, gg, bb) {
                                visited[nvi] = true;
                                qx[tail] = nx as u16; qy[tail] = ny as u16; tail += 1;
                            }
                        }
                    }
                }
            }
            if n < 5 { continue; }
            let mx = (sx / n) as usize;
            let my = (sy / n) as usize;
            let dx = mx as i32 - 320;
            let dy = my as i32 - 180;
            let d2 = (dx * dx + dy * dy) as u32;
            if d2 < best_dist {
                best_dist = d2;
                // Farthest white pixel from centroid points to the arrowhead tip.
                let (mut tip_x, mut tip_y, mut max_d) = (mx as f32, my as f32 - 1.0, -1.0f32);
                for i in 0..tail {
                    let px_ = qx[i] as f32;
                    let py_ = qy[i] as f32;
                    let dist = (px_ - mx as f32).powi(2) + (py_ - my as f32).powi(2);
                    if dist > max_d {
                        max_d = dist;
                        tip_x = px_;
                        tip_y = py_;
                    }
                }
                let vx = tip_x - mx as f32;
                let vy = tip_y - my as f32;
                // Map angle: 0=North (0,-1), +90=East (+1,0), 180=South (0,+1), 270=West (-1,0)
                let deg = (vx.atan2(-vy).to_degrees().round() as i32).rem_euclid(360) as i16;
                best = Some((mx, my, deg));
            }
        }
    }
    best
}

/// Detect visible white circular Keeper's Shrine icons outside the player's center disk.
fn find_shrines(bgra: &[u8], px0: usize, py0: usize) -> ([(u16, u16); 8], u8) {
    let mut out = [(0u16, 0u16); 8];
    let mut count = 0u8;
    // Grid scan over map body (x=128..568, y=44..316, step 4 -> 110x68)
    const SW: usize = 110;
    const SH: usize = 68;
    let mut seen = [false; SW * SH];
    let mut qx = [0u16; 256];
    let mut qy = [0u16; 256];

    for gy in 0..SH {
        for gx in 0..SW {
            if seen[gy * SW + gx] { continue; }
            let x = 128 + gx * 4;
            let y = 44 + gy * 4;
            let (r, g, b) = px(bgra, x, y);
            if !is_chart_white(r, g, b) { continue; }
            let (mut h, mut t) = (0usize, 0usize);
            seen[gy * SW + gx] = true;
            qx[t] = x as u16; qy[t] = y as u16; t += 1;
            let (mut sx, mut sy, mut n) = (0u32, 0u32, 0u32);
            while h < t {
                let cx = qx[h] as usize;
                let cy = qy[h] as usize;
                h += 1;
                sx += cx as u32; sy += cy as u32; n += 1;
                for &(dx, dy) in &[(4isize, 0isize), (-4, 0), (0, 4), (0, -4)] {
                    let nx = cx as isize + dx;
                    let ny = cy as isize + dy;
                    if (128..568).contains(&nx) && (44..316).contains(&ny) {
                        let si = ((ny as usize - 44) / 4) * SW + ((nx as usize - 128) / 4);
                        if !seen[si] {
                            let (rr, gg, bb) = px(bgra, nx as usize, ny as usize);
                            if is_chart_white(rr, gg, bb) && t < 256 {
                                seen[si] = true;
                                qx[t] = nx as u16; qy[t] = ny as u16; t += 1;
                            }
                        }
                    }
                }
            }
            if !(2..=20).contains(&n) { continue; }
            let mx = (sx / n) as usize;
            let my = (sy / n) as usize;
            let ddx = mx as i32 - px0 as i32;
            let ddy = my as i32 - py0 as i32;
            if ddx * ddx + ddy * ddy < 18 * 18 {
                continue; // skip player arrowhead itself
            }
            if (count as usize) < 8 {
                out[count as usize] = (mx as u16, my as u16);
                count += 1;
            }
        }
    }
    (out, count)
}

#[inline(always)]
fn px_hd(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * HD_W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

#[inline(always)]
fn px_fhd(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * FHD_W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

/// Build a `160x90` terrain cost map directly from `1920x1080` Full HD using `3x3`
/// local min-luma ink detection over each `12x12` FHD cell so thin map ridges never alias.
pub fn plan_fhd(bgra_fhd: &[u8]) -> MapPlan {
    let mut mp = MapPlan::default();
    if bgra_fhd.len() < FHD_W * FHD_H * 4 { return mp; }
    let mut visited = [false; 36 * 36];
    let (mut best_dist, mut best) = (u32::MAX, None::<(usize, usize, i16)>);
    let (mut qx, mut qy) = ([0u16; 1296], [0u16; 1296]);
    for gy in 0..36usize {
        for gx in 0..36usize {
            let vi = gy * 36 + gx;
            if visited[vi] { continue; }
            let (x, y) = (852 + gx * 6, 432 + gy * 6);
            let (r, g, b) = px_fhd(bgra_fhd, x, y);
            if !is_chart_white(r, g, b) { continue; }
            let (mut h, mut t) = (0usize, 0usize);
            visited[vi] = true;
            qx[t] = x as u16; qy[t] = y as u16; t += 1;
            let (mut sx, mut sy, mut n) = (0u32, 0u32, 0u32);
            while h < t {
                let (cx, cy) = (qx[h] as usize, qy[h] as usize);
                h += 1;
                sx += cx as u32; sy += cy as u32; n += 1;
                for &(dx, dy) in &[(6isize, 0isize), (-6, 0), (0, 6), (0, -6)] {
                    let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                    if (852..1068).contains(&nx) && (432..648).contains(&ny) {
                        let nvi = ((ny as usize - 432) / 6) * 36 + ((nx as usize - 852) / 6);
                        if !visited[nvi] {
                            let (rr, gg, bb) = px_fhd(bgra_fhd, nx as usize, ny as usize);
                            if is_chart_white(rr, gg, bb) {
                                visited[nvi] = true;
                                qx[t] = nx as u16; qy[t] = ny as u16; t += 1;
                            }
                        }
                    }
                }
            }
            if n < 5 { continue; }
            let (mx, my) = ((sx / n) as usize, (sy / n) as usize);
            let (dx, dy) = (mx as i32 - 960, my as i32 - 540);
            let d2 = (dx * dx + dy * dy) as u32;
            if d2 < best_dist {
                best_dist = d2;
                // Refine white arrowhead centroid + tip at step=1 for ±1° compass precision (fixes 45°/90° snapping).
                let (mut rx_s, mut ry_s, mut rn) = (0u32, 0u32, 0u32);
                let x0 = mx.saturating_sub(54);
                let x1 = (mx + 54).min(FHD_W - 1);
                let y0 = my.saturating_sub(54);
                let y1 = (my + 54).min(FHD_H - 1);
                for yy in (y0..=y1).step_by(2) {
                    for xx in (x0..=x1).step_by(2) {
                        let (r, g, b) = px_fhd(bgra_fhd, xx, yy);
                        if is_chart_white(r, g, b) { rx_s += xx as u32; ry_s += yy as u32; rn += 1; }
                    }
                }
                let (rmx, rmy) = if rn >= 12 { ((rx_s / rn) as f32, (ry_s / rn) as f32) } else { (mx as f32, my as f32) };
                let (mut tip_x, mut tip_y, mut max_d) = (rmx, rmy - 1.0, -1.0f32);
                for yy in (y0..=y1).step_by(2) {
                    for xx in (x0..=x1).step_by(2) {
                        let (r, g, b) = px_fhd(bgra_fhd, xx, yy);
                        if is_chart_white(r, g, b) {
                            let dist = (xx as f32 - rmx).powi(2) + (yy as f32 - rmy).powi(2);
                            if dist > max_d { max_d = dist; tip_x = xx as f32; tip_y = yy as f32; }
                        }
                    }
                }
                let deg = ((tip_x - rmx).atan2(-(tip_y - rmy)).to_degrees().round() as i32).rem_euclid(360) as i16;
                best = Some((rmx as usize, rmy as usize, deg));
            }
        }
    }
    let Some((px0, py0, heading_deg)) = best else { return mp; };
    mp.valid = true;
    mp.player_x = (px0 / 3) as u16;
    mp.player_y = (py0 / 3) as u16;
    mp.heading_deg = heading_deg;

    const SW: usize = 110;
    const SH: usize = 68;
    let mut seen = [false; SW * SH];
    let (mut sqx, mut sqy) = ([0u16; 256], [0u16; 256]);
    let (mut shrines, mut shrine_cnt) = ([(0u16, 0u16); 8], 0u8);
    for gy in 0..SH {
        for gx in 0..SW {
            if seen[gy * SW + gx] { continue; }
            let (x, y) = (384 + gx * 12, 132 + gy * 12);
            let (r, g, b) = px_fhd(bgra_fhd, x, y);
            if !is_chart_white(r, g, b) { continue; }
            let (mut h, mut t) = (0usize, 0usize);
            seen[gy * SW + gx] = true;
            sqx[t] = x as u16; sqy[t] = y as u16; t += 1;
            let (mut sx, mut sy, mut n) = (0u32, 0u32, 0u32);
            while h < t {
                let (cx, cy) = (sqx[h] as usize, sqy[h] as usize);
                h += 1;
                sx += cx as u32; sy += cy as u32; n += 1;
                for &(dx, dy) in &[(12isize, 0isize), (-12, 0), (0, 12), (0, -12)] {
                    let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                    if (384..1704).contains(&nx) && (132..948).contains(&ny) {
                        let si = ((ny as usize - 132) / 12) * SW + ((nx as usize - 384) / 12);
                        if !seen[si] {
                            let (rr, gg, bb) = px_fhd(bgra_fhd, nx as usize, ny as usize);
                            if is_chart_white(rr, gg, bb) && t < 256 {
                                seen[si] = true;
                                sqx[t] = nx as u16; sqy[t] = ny as u16; t += 1;
                            }
                        }
                    }
                }
            }
            if !(2..=20).contains(&n) { continue; }
            let (mx, my) = ((sx / n) as usize, (sy / n) as usize);
            let (ddx, ddy) = (mx as i32 - px0 as i32, my as i32 - py0 as i32);
            if ddx * ddx + ddy * ddy < 54 * 54 { continue; }
            if (shrine_cnt as usize) < 8 {
                shrines[shrine_cnt as usize] = ((mx / 3) as u16, (my / 3) as u16);
                shrine_cnt += 1;
            }
        }
    }
    mp.shrine_count = shrine_cnt;

    let mut cost = [0u8; CELLS];
    for gy in 11..80 {
        for gx in 32..142 {
            let (bx, by) = (gx * 12, gy * 12);
            let (mut min_lum, mut lum_sum, mut r0, mut g0, mut b0) = (255u16, 0u16, 0u8, 0u8, 0u8);
            for oy in 0..3 {
                for ox in 0..3 {
                    let (r, g, b) = px_fhd(bgra_fhd, bx + 2 + ox * 4, by + 2 + oy * 4);
                    let l = (r as u16 + g as u16 + b as u16) / 3;
                    if l < min_lum { min_lum = l; }
                    lum_sum += l;
                    if ox == 1 && oy == 1 { r0 = r; g0 = g; b0 = b; }
                }
            }
            let avg_lum = lum_sum / 9;
            let idx = gy * GW + gx;
            if min_lum < 60 {
                cost[idx] = 0;
            } else if r0 > g0.saturating_add(8) && g0 > b0.saturating_add(6) && avg_lum >= 105 {
                cost[idx] = 1;
            } else if avg_lum >= 68 {
                cost[idx] = 3;
            }
        }
    }
    let sgx = (px0 / 12).clamp(32, 141);
    let sgy = (py0 / 12).clamp(11, 79);
    for dy in 0..=2usize {
        for dx in 0..=2usize {
            cost[(sgy + dy).saturating_sub(1) * GW + (sgx + dx).saturating_sub(1)] = 1;
        }
    }
    for i in 0..shrine_cnt as usize {
        cost[(shrines[i].1 as usize / 4).clamp(11, 79) * GW + (shrines[i].0 as usize / 4).clamp(32, 141)] = 1;
    }
    run_bfs_fill(&cost, sgx, sgy, (px0 / 3) as f32, (py0 / 3) as f32, heading_deg, &shrines, shrine_cnt, &mut mp);
    mp
}

/// Build a `160x90` terrain cost map directly from `1280x720` HD using 2x2 local
/// min-luma ink detection so thin 1-2 px dark mountain ridges never alias away.
pub fn plan_hd(bgra_hd: &[u8]) -> MapPlan {
    let mut mp = MapPlan::default();
    if bgra_hd.len() < HD_W * HD_H * 4 {
        return mp;
    }
    // Find player arrowhead in HD center box [568..712) x [288..432) step 4
    let mut visited = [false; 36 * 36];
    let (mut best_dist, mut best) = (u32::MAX, None::<(usize, usize, i16)>);
    let (mut qx, mut qy) = ([0u16; 1296], [0u16; 1296]);
    for gy in 0..36usize {
        for gx in 0..36usize {
            let vi = gy * 36 + gx;
            if visited[vi] { continue; }
            let (x, y) = (568 + gx * 4, 288 + gy * 4);
            let (r, g, b) = px_hd(bgra_hd, x, y);
            if !is_chart_white(r, g, b) { continue; }
            let (mut h, mut t) = (0usize, 0usize);
            visited[vi] = true;
            qx[t] = x as u16; qy[t] = y as u16; t += 1;
            let (mut sx, mut sy, mut n) = (0u32, 0u32, 0u32);
            while h < t {
                let (cx, cy) = (qx[h] as usize, qy[h] as usize);
                h += 1;
                sx += cx as u32; sy += cy as u32; n += 1;
                for &(dx, dy) in &[(4isize, 0isize), (-4, 0), (0, 4), (0, -4)] {
                    let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                    if (568..712).contains(&nx) && (288..432).contains(&ny) {
                        let nvi = ((ny as usize - 288) / 4) * 36 + ((nx as usize - 568) / 4);
                        if !visited[nvi] {
                            let (rr, gg, bb) = px_hd(bgra_hd, nx as usize, ny as usize);
                            if is_chart_white(rr, gg, bb) {
                                visited[nvi] = true;
                                qx[t] = nx as u16; qy[t] = ny as u16; t += 1;
                            }
                        }
                    }
                }
            }
            if n < 5 { continue; }
            let (mx, my) = ((sx / n) as usize, (sy / n) as usize);
            let (dx, dy) = (mx as i32 - 640, my as i32 - 360);
            let d2 = (dx * dx + dy * dy) as u32;
            if d2 < best_dist {
                best_dist = d2;
                // Refine white arrowhead centroid + tip at step=1 for ±1° compass precision (fixes 45°/90° snapping).
                let (mut rx_s, mut ry_s, mut rn) = (0u32, 0u32, 0u32);
                let x0 = mx.saturating_sub(38);
                let x1 = (mx + 38).min(HD_W - 1);
                let y0 = my.saturating_sub(38);
                let y1 = (my + 38).min(HD_H - 1);
                for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        let (r, g, b) = px_hd(bgra_hd, xx, yy);
                        if is_chart_white(r, g, b) { rx_s += xx as u32; ry_s += yy as u32; rn += 1; }
                    }
                }
                let (rmx, rmy) = if rn >= 20 { ((rx_s / rn) as f32, (ry_s / rn) as f32) } else { (mx as f32, my as f32) };
                let (mut tip_x, mut tip_y, mut max_d) = (rmx, rmy - 1.0, -1.0f32);
                for yy in y0..=y1 {
                    for xx in x0..=x1 {
                        let (r, g, b) = px_hd(bgra_hd, xx, yy);
                        if is_chart_white(r, g, b) {
                            let dist = (xx as f32 - rmx).powi(2) + (yy as f32 - rmy).powi(2);
                            if dist > max_d { max_d = dist; tip_x = xx as f32; tip_y = yy as f32; }
                        }
                    }
                }
                let deg = ((tip_x - rmx).atan2(-(tip_y - rmy)).to_degrees().round() as i32).rem_euclid(360) as i16;
                best = Some((rmx as usize, rmy as usize, deg));
            }
        }
    }
    let Some((px0, py0, heading_deg)) = best else { return mp; };
    mp.valid = true;
    mp.player_x = (px0 / 2) as u16;
    mp.player_y = (py0 / 2) as u16;
    mp.heading_deg = heading_deg;

    // Detect circular Keeper's Shrine icons at 720p outside player disk
    const SW: usize = 110;
    const SH: usize = 68;
    let mut seen = [false; SW * SH];
    let (mut sqx, mut sqy) = ([0u16; 256], [0u16; 256]);
    let (mut shrines, mut shrine_cnt) = ([(0u16, 0u16); 8], 0u8);
    for gy in 0..SH {
        for gx in 0..SW {
            if seen[gy * SW + gx] { continue; }
            let (x, y) = (256 + gx * 8, 88 + gy * 8);
            let (r, g, b) = px_hd(bgra_hd, x, y);
            if !is_chart_white(r, g, b) { continue; }
            let (mut h, mut t) = (0usize, 0usize);
            seen[gy * SW + gx] = true;
            sqx[t] = x as u16; sqy[t] = y as u16; t += 1;
            let (mut sx, mut sy, mut n) = (0u32, 0u32, 0u32);
            while h < t {
                let (cx, cy) = (sqx[h] as usize, sqy[h] as usize);
                h += 1;
                sx += cx as u32; sy += cy as u32; n += 1;
                for &(dx, dy) in &[(8isize, 0isize), (-8, 0), (0, 8), (0, -8)] {
                    let (nx, ny) = (cx as isize + dx, cy as isize + dy);
                    if (256..1136).contains(&nx) && (88..632).contains(&ny) {
                        let si = ((ny as usize - 88) / 8) * SW + ((nx as usize - 256) / 8);
                        if !seen[si] {
                            let (rr, gg, bb) = px_hd(bgra_hd, nx as usize, ny as usize);
                            if is_chart_white(rr, gg, bb) && t < 256 {
                                seen[si] = true;
                                sqx[t] = nx as u16; sqy[t] = ny as u16; t += 1;
                            }
                        }
                    }
                }
            }
            if !(2..=20).contains(&n) { continue; }
            let (mx, my) = ((sx / n) as usize, (sy / n) as usize);
            let (ddx, ddy) = (mx as i32 - px0 as i32, my as i32 - py0 as i32);
            if ddx * ddx + ddy * ddy < 36 * 36 { continue; }
            if (shrine_cnt as usize) < 8 {
                shrines[shrine_cnt as usize] = ((mx / 2) as u16, (my / 2) as u16);
                shrine_cnt += 1;
            }
        }
    }
    mp.shrine_count = shrine_cnt;

    // 160x90 cost grid with 2x2 local min-luma ink detection across each 8x8 HD cell
    let mut cost = [0u8; CELLS];
    for gy in 11..80 {
        for gx in 32..142 {
            let (bx, by) = (gx * 8, gy * 8);
            let mut min_lum = 255u16;
            let mut lum_sum = 0u16;
            let (mut r0, mut g0, mut b0) = (0u8, 0u8, 0u8);
            for oy in 0..2 {
                for ox in 0..2 {
                    let (r, g, b) = px_hd(bgra_hd, bx + 2 + ox * 4, by + 2 + oy * 4);
                    let l = (r as u16 + g as u16 + b as u16) / 3;
                    if l < min_lum { min_lum = l; }
                    lum_sum += l;
                    if ox == 0 && oy == 0 { r0 = r; g0 = g; b0 = b; }
                }
            }
            let avg_lum = lum_sum / 4;
            let idx = gy * GW + gx;
            if min_lum < 45 {
                cost[idx] = 0; // preserves crisp dark ink ridges while opening shaded cave corridors
            } else if r0 > g0.saturating_add(8) && g0 > b0.saturating_add(6) && avg_lum >= 105 {
                cost[idx] = 1;
            } else if avg_lum >= 55 && (r0 >= b0.saturating_add(8) || avg_lum >= 170) {
                cost[idx] = 3;
            }
        }
    }

    let sgx = (px0 / 8).clamp(32, 141);
    let sgy = (py0 / 8).clamp(11, 79);
    for dy in 0..=2usize {
        for dx in 0..=2usize {
            cost[(sgy + dy).saturating_sub(1) * GW + (sgx + dx).saturating_sub(1)] = 1;
        }
    }
    for i in 0..shrine_cnt as usize {
        let sx = (shrines[i].0 as usize / 4).clamp(32, 141);
        let sy = (shrines[i].1 as usize / 4).clamp(11, 79);
        cost[sy * GW + sx] = 1;
    }

    run_bfs_fill(&cost, sgx, sgy, (px0 / 2) as f32, (py0 / 2) as f32, heading_deg, &shrines, shrine_cnt, &mut mp);
    mp
}

fn run_bfs_fill(
    cost: &[u8; CELLS],
    sgx: usize,
    sgy: usize,
    px_f: f32,
    py_f: f32,
    heading_deg: i16,
    shrines: &[(u16, u16); 8],
    shrine_cnt: u8,
    mp: &mut MapPlan,
) {
    let mut dist = [INF; CELLS];
    let mut parent = [u16::MAX; CELLS];
    let mut q = [0u16; 8192];
    let (mut head, mut tail) = (0usize, 0usize);
    let start = (sgy * GW + sgx) as u16;
    dist[start as usize] = 0;
    q[tail] = start;
    tail = (tail + 1) & 8191;

    let mut pops = 0usize;
    while head != tail && pops < 24_000 {
        let u = q[head] as usize;
        head = (head + 1) & 8191;
        pops += 1;
        let (ux, uy, du) = (u % GW, u / GW, dist[u]);
        for &(dx, dy) in &[(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (ux as isize + dx, uy as isize + dy);
            if !(32..142).contains(&nx) || !(11..80).contains(&ny) { continue; }
            let v = (ny as usize) * GW + (nx as usize);
            let c = cost[v];
            if c == 0 { continue; }
            let nd = du.saturating_add(c as u16);
            if nd < dist[v] {
                dist[v] = nd;
                parent[v] = u as u16;
                let nt = (tail + 1) & 8191;
                if nt != head { q[tail] = v as u16; tail = nt; }
            }
        }
    }

    let mut goal: Option<(usize, MapTarget)> = None;
    let mut best_shrine_d = INF;
    for i in 0..shrine_cnt as usize {
        let sx = (shrines[i].0 as usize / 4).clamp(32, 141);
        let sy = (shrines[i].1 as usize / 4).clamp(11, 79);
        let idx = sy * GW + sx;
        if dist[idx] < best_shrine_d {
            // Skip a shrine right behind Wukong's heels (< 65px and > 95° turn), e.g., just rested!
            let sdx = shrines[i].0 as f32 - px_f;
            let sdy = shrines[i].1 as f32 - py_f;
            let dpx = (sdx * sdx + sdy * sdy).sqrt();
            let sdeg = sdx.atan2(-sdy).to_degrees().round() as i32;
            let sturn = norm_deg(sdeg - heading_deg as i32);
            // Skip a shrine right behind Wukong's heels (< 95px and > 95° turn), e.g., just rested!
            if dpx < 95.0 && sturn.abs() > 95 {
                continue;
            }
            best_shrine_d = dist[idx];
            goal = Some((idx, MapTarget::Shrine));
        }
    }
    if goal.is_none() {
        let hx = (heading_deg as f32).to_radians().sin();
        let hy = -(heading_deg as f32).to_radians().cos();
        let mut best_fr = i32::MIN;
        for gy in 14..77 {
            for gx in 35..139 {
                let idx = gy * GW + gx;
                if cost[idx] == 1 && dist[idx] < INF && dist[idx] >= 12 {
                    let dot = (gx as f32 - sgx as f32) * hx + (gy as f32 - sgy as f32) * hy;
                    let align = (dot * 3.0) as i32 + if dot < 0.0 { -120 } else { 0 };
                    let score = dist[idx] as i32 + align;
                    if score > best_fr { best_fr = score; goal = Some((idx, MapTarget::Frontier)); }
                }
            }
        }
    }

    let Some((g_idx, target_kind)) = goal else { return; };
    mp.target_kind = target_kind;
    let (gx_f, gy_f) = ((g_idx % GW) as f32 * 4.0, (g_idx / GW) as f32 * 4.0);
    mp.target_dist_px = ((gx_f - px_f).powi(2) + (gy_f - py_f).powi(2)).sqrt() as u16;
    let (mut cur, mut steps, mut path_buf) = (g_idx, 0usize, [0u16; 256]);
    while cur != start as usize && parent[cur] != u16::MAX && steps < 256 {
        path_buf[steps] = cur as u16;
        cur = parent[cur] as usize;
        steps += 1;
    }
    let wp = if steps >= 10 { path_buf[steps - 10] as usize } else if steps > 0 { path_buf[0] as usize } else { g_idx };
    let desired_deg = (((wp % GW) as f32 * 4.0) - px_f).atan2(-(((wp / GW) as f32 * 4.0) - py_f)).to_degrees().round() as i32;
    mp.target_turn_deg = norm_deg(desired_deg - heading_deg as i32);
}

/// Build a `160x90` terrain cost map and run cost-weighted BFS to find the next waypoint turn.
pub fn plan(bgra: &[u8]) -> MapPlan {
    let mut mp = MapPlan::default();
    if bgra.len() < W * H * 4 {
        return mp;
    }
    let Some((px0, py0, heading_deg)) = find_player_arrow(bgra) else {
        return mp;
    };
    mp.valid = true;
    mp.player_x = px0 as u16;
    mp.player_y = py0 as u16;
    mp.heading_deg = heading_deg;

    let (shrines, shrine_cnt) = find_shrines(bgra, px0, py0);
    mp.shrine_count = shrine_cnt;

    // Terrain cost: 0=blocked (dark ink ridge/UI), 1=bright road/bridge, 3=smooth cave floor
    let mut cost = [0u8; CELLS];
    for gy in 11..80 {
        for gx in 32..142 {
            let (r, g, b) = px(bgra, gx * 4, gy * 4);
            let lum = (r as u16 + g as u16 + b as u16) / 3;
            let idx = gy * GW + gx;
            if lum < 64 {
                cost[idx] = 0; // dark ink mountain ridge line
            } else if r > g.saturating_add(8) && g > b.saturating_add(6) && lum >= 105 {
                cost[idx] = 1; // bright paved/sandy road or bridge
            } else if lum >= 68 {
                cost[idx] = 3; // navigable brown cave floor / transition
            }
        }
    }

    // Ensure player cell & immediate 3x3 ring are traversable even over white arrowhead ink
    let sgx = (px0 / 4).clamp(32, 141);
    let sgy = (py0 / 4).clamp(11, 79);
    for dy in 0..=2usize {
        for dx in 0..=2usize {
            let x = (sgx + dx).saturating_sub(1);
            let y = (sgy + dy).saturating_sub(1);
            cost[y * GW + x] = 1;
        }
    }
    // Also mark detected shrine icon cells traversable (white icons can sit on dark borders)
    for i in 0..shrine_cnt as usize {
        let sx = (shrines[i].0 as usize / 4).clamp(32, 141);
        let sy = (shrines[i].1 as usize / 4).clamp(11, 79);
        cost[sy * GW + sx] = 1;
    }

    // Dial-like bucket queue / simple zero-alloc ring BFS relaxing by terrain cost (up to 4800 pops)
    let mut dist = [INF; CELLS];
    let mut parent = [u16::MAX; CELLS];
    let mut q = [0u16; 8192];
    let (mut head, mut tail) = (0usize, 0usize);
    let start = (sgy * GW + sgx) as u16;
    dist[start as usize] = 0;
    q[tail] = start;
    tail = (tail + 1) & 8191;

    let mut pops = 0usize;
    while head != tail && pops < 24_000 {
        let u = q[head] as usize;
        head = (head + 1) & 8191;
        pops += 1;
        let ux = u % GW;
        let uy = u / GW;
        let du = dist[u];
        for &(dx, dy) in &[(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
            let nx = ux as isize + dx;
            let ny = uy as isize + dy;
            if !(32..142).contains(&nx) || !(11..80).contains(&ny) {
                continue;
            }
            let v = (ny as usize) * GW + (nx as usize);
            let c = cost[v];
            if c == 0 {
                continue;
            }
            let nd = du.saturating_add(c as u16);
            if nd < dist[v] {
                dist[v] = nd;
                parent[v] = u as u16;
                let nt = (tail + 1) & 8191;
                if nt != head {
                    q[tail] = v as u16;
                    tail = nt;
                }
            }
        }
    }

    // Pick goal: nearest reachable Shrine if any; else farthest bright road Frontier
    let mut goal: Option<(usize, MapTarget)> = None;
    let mut best_shrine_d = INF;
    for i in 0..shrine_cnt as usize {
        let sx = (shrines[i].0 as usize / 4).clamp(32, 141);
        let sy = (shrines[i].1 as usize / 4).clamp(11, 79);
        let idx = sy * GW + sx;
        if dist[idx] < best_shrine_d {
            // Skip a shrine right behind Wukong's heels (< 65px and > 95° turn), e.g., just rested!
            let sdx = shrines[i].0 as f32 - px0 as f32;
            let sdy = shrines[i].1 as f32 - py0 as f32;
            let dpx = (sdx * sdx + sdy * sdy).sqrt();
            let sdeg = sdx.atan2(-sdy).to_degrees().round() as i32;
            let sturn = norm_deg(sdeg - heading_deg as i32);
            // Skip a shrine right behind Wukong's heels (< 95px and > 95° turn), e.g., just rested!
            if dpx < 95.0 && sturn.abs() > 95 {
                continue;
            }
            best_shrine_d = dist[idx];
            goal = Some((idx, MapTarget::Shrine));
        }
    }
    if goal.is_none() {
        let hx = (heading_deg as f32).to_radians().sin();
        let hy = -(heading_deg as f32).to_radians().cos();
        let mut best_fr = i32::MIN;
        for gy in 14..77 {
            for gx in 35..139 {
                let idx = gy * GW + gx;
                if cost[idx] == 1 && dist[idx] < INF && dist[idx] >= 12 {
                    let dot = (gx as f32 - sgx as f32) * hx + (gy as f32 - sgy as f32) * hy;
                    let align = (dot * 3.0) as i32 + if dot < 0.0 { -120 } else { 0 };
                    let score = dist[idx] as i32 + align;
                    if score > best_fr {
                        best_fr = score;
                        goal = Some((idx, MapTarget::Frontier));
                    }
                }
            }
        }
    }

    let Some((g_idx, target_kind)) = goal else {
        return mp;
    };
    mp.target_kind = target_kind;
    let gx_f = (g_idx % GW) as f32 * 4.0;
    let gy_f = (g_idx / GW) as f32 * 4.0;
    mp.target_dist_px = ((gx_f - px0 as f32).powi(2) + (gy_f - py0 as f32).powi(2)).sqrt() as u16;

    // Walk back along parent pointers to choose a waypoint ~12 cells ahead of the player
    let mut cur = g_idx;
    let mut steps = 0usize;
    let mut path_buf = [0u16; 256];
    while cur != start as usize && parent[cur] != u16::MAX && steps < 256 {
        path_buf[steps] = cur as u16;
        cur = parent[cur] as usize;
        steps += 1;
    }
    let wp = if steps >= 10 {
        path_buf[steps - 10] as usize
    } else if steps > 0 {
        path_buf[0] as usize
    } else {
        g_idx
    };
    let wx = (wp % GW) as f32 * 4.0;
    let wy = (wp / GW) as f32 * 4.0;
    let desired_deg = (wx - px0 as f32).atan2(-(wy - py0 as f32)).to_degrees().round() as i32;
    mp.target_turn_deg = norm_deg(desired_deg - heading_deg as i32);
    mp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(buf: &mut [u8], r: u8, g: u8, b: u8) {
        for p in buf.chunks_exact_mut(4) {
            p[0] = b; p[1] = g; p[2] = r; p[3] = 255;
        }
    }

    fn set(buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8) {
        let i = (y * W + x) * 4;
        buf[i] = b; buf[i + 1] = g; buf[i + 2] = r; buf[i + 3] = 255;
    }

    #[test]
    fn bfs_paths_around_ink_wall_to_shrine() {
        let mut f = vec![0u8; W * H * 4];
        fill(&mut f, 165, 125, 80); // bright walkable road
        // Vertical dark ink ridge blocking direct East path from player (320,180) to shrine (420,180)
        for y in 110..260 {
            for x in 360..376 {
                set(&mut f, x, y, 25, 20, 16);
            }
        }
        // White player arrowhead at (320,180) pointing North
        for y in 176..186 { for x in 316..324 { set(&mut f, x, y, 235, 235, 230); } }
        for y in 168..176 { set(&mut f, 320, y, 235, 235, 230); set(&mut f, 321, y, 235, 235, 230); }
        // White shrine circle at (420,180)
        for y in 174..186 { for x in 414..426 { set(&mut f, x, y, 235, 235, 230); } }

        let p = plan(&f);
        assert!(p.valid, "expected valid map plan: {p:?}");
        assert_eq!(p.shrine_count, 1);
        assert_eq!(p.target_kind, MapTarget::Shrine);
        assert!(p.target_dist_px > 90, "expected dist > 90, got {}", p.target_dist_px);
    }

    #[test]
    fn hd_720p_bfs_catches_thin_ink_ridge() {
        let mut f = vec![0u8; HD_W * HD_H * 4];
        for p in f.chunks_exact_mut(4) { p[0] = 80; p[1] = 125; p[2] = 165; p[3] = 255; }
        // Player arrowhead at (640,360) pointing North
        for y in 352..372 { for x in 632..648 { let i = (y * HD_W + x) * 4; f[i] = 230; f[i + 1] = 235; f[i + 2] = 235; } }
        for y in 336..352 { for x in 638..642 { let i = (y * HD_W + x) * 4; f[i] = 230; f[i + 1] = 235; f[i + 2] = 235; } }
        // Shrine icon at (840,360)
        for y in 348..372 { for x in 828..852 { let i = (y * HD_W + x) * 4; f[i] = 230; f[i + 1] = 235; f[i + 2] = 235; } }
        // Thin 3px dark ink wall
        for y in 220..520 { for x in 720..724 { let i = (y * HD_W + x) * 4; f[i] = 16; f[i + 1] = 20; f[i + 2] = 25; } }
        let p = plan_hd(&f);
        assert!(p.valid && p.shrine_count == 1 && p.target_kind == MapTarget::Shrine, "{p:?}");
    }

    #[test]
    fn fhd_1080p_bfs_catches_thin_ink_ridge() {
        let mut f = vec![0u8; FHD_W * FHD_H * 4];
        for p in f.chunks_exact_mut(4) { p[0] = 80; p[1] = 125; p[2] = 165; p[3] = 255; }
        for y in 528..558 { for x in 948..972 { let i = (y * FHD_W + x) * 4; f[i] = 230; f[i + 1] = 235; f[i + 2] = 235; } }
        for y in 504..528 { for x in 957..963 { let i = (y * FHD_W + x) * 4; f[i] = 230; f[i + 1] = 235; f[i + 2] = 235; } }
        for y in 522..558 { for x in 1242..1278 { let i = (y * FHD_W + x) * 4; f[i] = 230; f[i + 1] = 235; f[i + 2] = 235; } }
        for y in 330..780 { for x in 1080..1084 { let i = (y * FHD_W + x) * 4; f[i] = 16; f[i + 1] = 20; f[i + 2] = 25; } }
        let p = plan_fhd(&f);
        assert!(p.valid && p.shrine_count == 1 && p.target_kind == MapTarget::Shrine, "{p:?}");
    }
}
