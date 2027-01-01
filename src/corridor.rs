//! Zephyr-style zero-NN corridor centerline & hazard shadow module.
//! Ported from missionhub-oss/zllm (demos/gait/policy/vision.c).
//! Standalone, zero heap allocations, log-only (never alters gameplay actions).
use crate::vision::{H, W};

const SCAN_ROWS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hazard {
    None,
    Ridge,
    Wall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Smooth,
    Textured,
    Rough,
}

#[derive(Clone, Copy, Debug)]
pub struct CorridorView {
    pub pairs: u8,
    pub inliers: u8,
    pub valid: bool,
    pub single_wall: bool,
    pub center_x: f32,
    pub slope: f32,
    pub hazard: Hazard,
    pub hazard_row: u16,
    pub surface: Surface,
}

impl Default for CorridorView {
    fn default() -> Self {
        Self {
            pairs: 0,
            inliers: 0,
            valid: false,
            single_wall: false,
            center_x: 0.0,
            slope: 0.0,
            hazard: Hazard::None,
            hazard_row: 0,
            surface: Surface::Smooth,
        }
    }
}

#[inline]
fn px(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * W + x) * 4;
    (bgra[i], bgra[i + 1], bgra[i + 2]) // (b, g, r)
}

#[inline]
fn brightness(p: (u8, u8, u8)) -> i32 {
    p.0 as i32 + p.1 as i32 + p.2 as i32
}

#[inline]
fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> i32 {
    let dr = a.2 as i32 - b.2 as i32;
    let dg = a.1 as i32 - b.1 as i32;
    let db = a.0 as i32 - b.0 as i32;
    dr.abs() + dg.abs() + db.abs() + (dr - dg).abs() + (db - dg).abs()
}

#[inline]
fn edge_score(a: (u8, u8, u8), b: (u8, u8, u8)) -> (i32, bool) {
    let score = contrast(a, b);
    let thr = 36 + (brightness(a) + brightness(b)) / 12;
    (score, score > thr)
}

/// Find the strongest boundary edge moving inward from `left` (step +4) or `right` (step -4).
fn scan_edge_inward(bgra: &[u8], y: usize, from_left: bool) -> Option<usize> {
    let skip_body = y >= 200;
    let mut prev = 0i32;
    let mut best_x = None;
    let mut best_s = 0i32;
    if from_left {
        let end = if skip_body { 268 } else { W / 2 };
        let mut x = 8usize;
        while x + 4 < end {
            let (s, hit) = edge_score(px(bgra, x, y), px(bgra, x + 4, y));
            if hit && s > best_s && prev * 2 >= s {
                best_s = s;
                best_x = Some(x + 2);
            } else if hit && best_x.is_none() {
                best_s = s;
                best_x = Some(x + 2);
            }
            if prev > 0 && best_x.is_some() && s < best_s / 2 {
                return best_x;
            }
            prev = s;
            x += 4;
        }
    } else {
        let start = if skip_body { 372 } else { W / 2 };
        let mut x = W - 9;
        while x > start + 4 {
            let (s, hit) = edge_score(px(bgra, x, y), px(bgra, x - 4, y));
            if hit && s > best_s && prev * 2 >= s {
                best_s = s;
                best_x = Some(x - 2);
            } else if hit && best_x.is_none() {
                best_s = s;
                best_x = Some(x - 2);
            }
            if prev > 0 && best_x.is_some() && s < best_s / 2 {
                return best_x;
            }
            prev = s;
            x -= 4;
        }
    }
    best_x
}

/// Detect jumpable ridge vs solid wall ahead across the center strip (avoiding player body low down).
fn scan_hazards(bgra: &[u8]) -> (Hazard, u16) {
    // Textured rock-wall density check first: close dark rock/stone walls with
    // mortar seams would otherwise return Ridge on a single seam row before
    // reaching the wall fallback.
    let (mut v_hits, mut h_hits, mut total, mut luma_sum) = (0u32, 0u32, 0u32, 0u32);
    let mut ty = 130usize;
    while ty <= 202 {
        let mut tx = 220usize;
        while tx <= 420 {
            let a = px(bgra, tx, ty);
            let b = px(bgra, tx, ty + 4);
            let c = px(bgra, tx + 4, ty);
            let ba = brightness(a);
            let thr = 36 + ba / 12;
            let dy = contrast(a, b);
            let dx = contrast(a, c);
            luma_sum += (ba / 3) as u32;
            // Distinguish horizontal stair treads/planks from vertical/craggy rock walls.
            if dy > thr && dy * 10 >= dx * 13 {
                h_hits += 1;
            } else if dx > thr || (dy > thr && dx * 10 >= dy * 9) {
                v_hits += 1;
            }
            total += 1;
            tx += 10;
        }
        ty += 8;
    }
    if total > 0 {
        let mean_luma = luma_sum / total;
        let (mut up_sum, mut up_cnt) = (0u32, 0u32);
        let mut uy = 30usize;
        while uy <= 80 {
            let mut ux = 140usize;
            while ux <= 500 {
                up_sum += (brightness(px(bgra, ux, uy)) / 3) as u32;
                up_cnt += 1;
                ux += 20;
            }
            uy += 10;
        }
        let up_luma = if up_cnt > 0 { up_sum / up_cnt } else { 0 };
        // Close impassable walls also occlude the upper frame (no bright sky above: up_luma < 75).
        if v_hits * 100 >= total * 14 && v_hits * 10 >= h_hits * 7 && mean_luma > 15 && mean_luma < 60 && up_luma < 75 {
            return (Hazard::Wall, 170);
        }
    }

    let mut y = 210usize;
    while y >= 100 {
        let mut wall_cols = 0u8;
        let mut ridge_cols = 0u8;
        let mut ridge_var = 0u8;
        let mut prev_luma = -1i32;
        let mut x = 220usize;
        while x <= 420 {
            // Skip player silhouette in the very center on lower rows.
            if y >= 195 && (284..=356).contains(&x) {
                x += 8;
                continue;
            }
            let p = px(bgra, x, y);
            let above = px(bgra, x, y - 3);
            let below = px(bgra, x, y + 3);
            let far_above = px(bgra, x, y - 8);
            let far_below = px(bgra, x, y + 8);
            let bg = contrast(above, below);
            let far_bg = contrast(far_above, far_below);
            let limit = 45 + (brightness(above) + brightness(below)) / 9;
            if bg > limit && far_bg > limit {
                wall_cols += 1;
            } else if far_bg < limit / 2 && contrast(p, far_above) > limit + far_bg && contrast(p, far_below) > limit + far_bg {
                ridge_cols += 1;
                let lv = brightness(p) / 3;
                if prev_luma >= 0 && (lv - prev_luma).abs() > 35 {
                    ridge_var += 1;
                }
                prev_luma = lv;
            }
            x += 8;
        }
        if wall_cols >= 14 {
            return (Hazard::Wall, y as u16);
        }
        if ridge_cols >= 4 && ridge_var <= 3 {
            return (Hazard::Ridge, y as u16);
        }
        y -= 2;
    }
    (Hazard::None, 0)
}

/// Classify near-ground texture via horizontal local contrast hit density.
fn scan_surface(bgra: &[u8]) -> Surface {
    let (mut hits, mut total) = (0u32, 0u32);
    let mut y = 240usize;
    while y < 300 {
        let mut x = 140usize;
        while x < 500 {
            if !(280..=360).contains(&x) {
                let a = px(bgra, x, y);
                let b = px(bgra, x + 4, y);
                let light = (brightness(a) + brightness(b)) / 2;
                if contrast(a, b) > 16 + light / 16 {
                    hits += 1;
                }
                total += 1;
            }
            x += 12;
        }
        y += 10;
    }
    if total == 0 {
        return Surface::Smooth;
    }
    let ratio = hits as f32 / total as f32;
    if ratio < 0.18 {
        Surface::Smooth
    } else if ratio < 0.45 {
        Surface::Textured
    } else {
        Surface::Rough
    }
}

/// Compute Zephyr-style 16-scanline corridor RANSAC centerline + hazards (zero heap allocs).
pub fn scan(bgra: &[u8]) -> CorridorView {
    let mut view = CorridorView::default();
    if bgra.len() < W * H * 4 {
        return view;
    }

    let mut ys = [0.0f32; SCAN_ROWS];
    let mut mids = [0.0f32; SCAN_ROWS];
    let mut np = 0usize;

    let mut left_only_sum = 0.0f32;
    let mut left_only_n = 0u8;
    let mut right_only_sum = 0.0f32;
    let mut right_only_n = 0u8;

    for i in 0..SCAN_ROWS {
        let y = 140 + i * 9; // 140..=275
        let lx = scan_edge_inward(bgra, y, true);
        let rx = scan_edge_inward(bgra, y, false);
        match (lx, rx) {
            (Some(l), Some(r)) if r > l && (64..=600).contains(&(r - l)) => {
                ys[np] = y as f32;
                mids[np] = 0.5 * (l as f32 + r as f32);
                np += 1;
            }
            (Some(l), None) => {
                left_only_sum += l as f32;
                left_only_n += 1;
            }
            (None, Some(r)) => {
                right_only_sum += r as f32;
                right_only_n += 1;
            }
            _ => {}
        }
    }
    view.pairs = np as u8;

    if np >= 5 {
        let half = np / 2;
        let mut best_inliers = 0usize;
        let (mut best_m, mut best_b) = (0.0f32, W as f32 * 0.5);
        for a in 0..half {
            for b in half..np {
                let dy = ys[b] - ys[a];
                if dy.abs() < 1.0 {
                    continue;
                }
                let m = (mids[b] - mids[a]) / dy;
                let c = mids[a] - m * ys[a];
                let mut cnt = 0usize;
                for k in 0..np {
                    if (mids[k] - (m * ys[k] + c)).abs() <= 24.0 {
                        cnt += 1;
                    }
                }
                if cnt > best_inliers {
                    best_inliers = cnt;
                    best_m = m;
                    best_b = c;
                }
            }
        }
        if best_inliers >= 5 {
            // Least-squares refit on RANSAC inliers
            let (mut sy, mut sx, mut syy, mut sxy, mut n) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for k in 0..np {
                if (mids[k] - (best_m * ys[k] + best_b)).abs() <= 24.0 {
                    sy += ys[k];
                    sx += mids[k];
                    syy += ys[k] * ys[k];
                    sxy += ys[k] * mids[k];
                    n += 1.0;
                }
            }
            let denom = n * syy - sy * sy;
            let (m, c) = if denom.abs() > 1e-3 {
                let mm = (n * sxy - sy * sx) / denom;
                let cc = (sx - mm * sy) / n;
                (mm, cc)
            } else {
                (best_m, best_b)
            };
            let ref_y = 208.0f32;
            let cx_px = m * ref_y + c;
            view.valid = true;
            view.inliers = best_inliers as u8;
            view.center_x = ((cx_px / (W as f32 * 0.5)) - 1.0).clamp(-1.0, 1.0);
            view.slope = m;
        }
    }

    // Single-wall cliff fallback when only one boundary edge is visible.
    if !view.valid {
        let safe_margin = 160.0f32;
        if left_only_n >= 3 && right_only_n == 0 {
            let avg_l = left_only_sum / left_only_n as f32;
            let target_x = (avg_l + safe_margin).min(W as f32 - 1.0);
            view.valid = true;
            view.single_wall = true;
            view.inliers = left_only_n;
            view.center_x = ((target_x / (W as f32 * 0.5)) - 1.0).clamp(-1.0, 1.0);
        } else if right_only_n >= 3 && left_only_n == 0 {
            let avg_r = right_only_sum / right_only_n as f32;
            let target_x = (avg_r - safe_margin).max(0.0);
            view.valid = true;
            view.single_wall = true;
            view.inliers = right_only_n;
            view.center_x = ((target_x / (W as f32 * 0.5)) - 1.0).clamp(-1.0, 1.0);
        }
    }

    let (hz, hrow) = scan_hazards(bgra);
    view.hazard = hz;
    view.hazard_row = hrow;
    view.surface = scan_surface(bgra);
    view
}

/// Monarch active-vision clearance score: higher means a clearer, centered open path.
pub fn open_score(v: CorridorView) -> i16 {
    let mut s = 0i16;
    match v.hazard {
        Hazard::Wall => s -= 100 + v.hazard_row as i16,
        Hazard::Ridge => s -= 25,
        Hazard::None => {}
    }
    if v.valid {
        s += v.inliers as i16 * 12 - (v.center_x.abs() * 40.0) as i16;
    }
    s += match v.surface {
        Surface::Smooth => 15,
        Surface::Textured => 5,
        Surface::Rough => -15,
    };
    s
}

/// Monarch horizon pitch hint (zero allocs, strided):
/// -1 => pitched too far DOWN (LookUp), +1 => pitched too far UP (LookDown), 0 => sweet spot.
pub fn pitch_hint(bgra: &[u8]) -> i8 {
    if bgra.len() < W * H * 4 {
        return 0;
    }
    let band_stats = |y0: usize, y1: usize| -> (u32, u32) {
        let (mut luma_sum, mut tex_hits, mut cnt) = (0u32, 0u32, 0u32);
        let mut y = y0;
        while y < y1 {
            let mut x = 80usize;
            while x < W - 80 {
                let a = px(bgra, x, y);
                let b = px(bgra, x + 8, y);
                let ba = brightness(a);
                luma_sum += (ba / 3) as u32;
                if contrast(a, b) > 36 + ba / 12 {
                    tex_hits += 1;
                }
                cnt += 1;
                x += 16;
            }
            y += 8;
        }
        if cnt == 0 { (0, 0) } else { (luma_sum / cnt, tex_hits * 100 / cnt) }
    };
    let (up_luma, up_tex) = band_stats(16, 72);
    let (mid_luma, mid_tex) = band_stats(100, 160);
    let (lo_luma, _) = band_stats(220, 300);
    // Bright sky (open or behind tree branches) extending into mid-frame -> pitched too far UP (LookDown).
    if (up_luma >= 125 && mid_luma >= 115 && up_tex <= 15 && mid_tex <= 15)
        || (up_luma >= 100 && mid_luma >= 75 && up_luma >= lo_luma + 30 && mid_luma >= lo_luma + 10)
    {
        1
    // Upper frame packed with dark textured near-ground (not bright sky/branches) -> LookUp.
    } else if up_luma > 15 && up_luma < 90 && up_luma < mid_luma + 15 && up_tex >= 30 {
        -1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_bg(buf: &mut [u8], b: u8, g: u8, r: u8) {
        for p in buf.chunks_exact_mut(4) {
            p[0] = b; p[1] = g; p[2] = r; p[3] = 255;
        }
    }

    fn set_px(buf: &mut [u8], x: usize, y: usize, b: u8, g: u8, r: u8) {
        let i = (y * W + x) * 4;
        buf[i] = b; buf[i + 1] = g; buf[i + 2] = r; buf[i + 3] = 255;
    }

    #[test]
    fn centered_open_corridor_has_near_zero_offset_and_no_wall() {
        let mut frame = vec![0u8; W * H * 4];
        fill_bg(&mut frame, 30, 35, 45);
        for y in 0..H {
            for x in 180..460 {
                set_px(&mut frame, x, y, 110, 140, 175);
            }
        }
        let v = scan(&frame);
        assert!(v.valid, "expected valid corridor: {v:?}");
        assert!(!v.single_wall);
        assert!(v.inliers >= 10, "expected strong RANSAC inliers: {v:?}");
        assert!(v.center_x.abs() < 0.08, "expected centered offset, got {}", v.center_x);
        assert!(v.slope.abs() < 0.08, "expected near-zero slope, got {}", v.slope);
        assert_eq!(v.hazard, Hazard::None);
    }

    #[test]
    fn shifted_angled_corridor_tracks_center_and_slope() {
        let mut frame = vec![0u8; W * H * 4];
        fill_bg(&mut frame, 25, 25, 30);
        for y in 120..300 {
            let cx = 360isize + ((y as isize - 208) / 2);
            let l = (cx - 100).max(0) as usize;
            let r = (cx + 100).min(W as isize - 1) as usize;
            for x in l..r {
                set_px(&mut frame, x, y, 120, 160, 195);
            }
        }
        let v = scan(&frame);
        assert!(v.valid && !v.single_wall, "expected dual-edge corridor: {v:?}");
        assert!(v.center_x > 0.05, "expected positive right shift, got {}", v.center_x);
        assert!(v.slope > 0.2, "expected positive slope, got {}", v.slope);
    }

    #[test]
    fn single_wall_cliff_fallback_steers_away_from_wall() {
        let mut frame = vec![0u8; W * H * 4];
        fill_bg(&mut frame, 120, 140, 165);
        // Solid dark wall only on the left side (x < 180)
        for y in 120..300 {
            for x in 0..180 {
                set_px(&mut frame, x, y, 25, 25, 30);
            }
        }
        let v = scan(&frame);
        assert!(v.valid, "expected fallback to stay valid: {v:?}");
        assert!(v.single_wall, "expected single_wall fallback: {v:?}");
        assert!(v.center_x > -0.2, "expected target steered away from left wall: {}", v.center_x);
    }

    #[test]
    fn hazards_distinguish_ridge_from_solid_wall() {
        // Narrow horizontal bright ridge on uniform ground
        let mut ridge = vec![0u8; W * H * 4];
        fill_bg(&mut ridge, 60, 70, 80);
        for y in 168..=171 {
            for x in 200..440 {
                set_px(&mut ridge, x, y, 190, 200, 215);
            }
        }
        let vr = scan(&ridge);
        assert_eq!(vr.hazard, Hazard::Ridge, "expected Ridge hazard: {vr:?}");

        // Tall solid dark-to-bright horizon/wall boundary
        let mut wall = vec![0u8; W * H * 4];
        fill_bg(&mut wall, 140, 150, 165);
        for y in 0..170 {
            for x in 0..W {
                set_px(&mut wall, x, y, 25, 25, 30);
            }
        }
        let vw = scan(&wall);
        assert_eq!(vw.hazard, Hazard::Wall, "expected Wall hazard: {vw:?}");
    }

    #[test]
    fn textured_rock_wall_triggers_wall_hazard() {
        let mut frame = vec![0u8; W * H * 4];
        fill_bg(&mut frame, 35, 38, 42);
        // Alternating dark rock/mortar bands across y=120..220 (mean luma ~55)
        for y in 120..220 {
            let band = (y / 4) % 2;
            let (b, g, r) = if band == 0 { (28, 32, 38) } else { (68, 76, 86) };
            for x in 180..460 {
                set_px(&mut frame, x, y, b, g, r);
            }
        }
        let v = scan(&frame);
        assert_eq!(v.hazard, Hazard::Wall, "expected textured rock wall to trigger Wall hazard: {v:?}");
    }

    #[test]
    fn open_score_prefers_open_corridor_over_wall() {
        let open = CorridorView {
            pairs: 12, inliers: 12, valid: true, single_wall: false,
            center_x: 0.0, slope: 0.0, hazard: Hazard::None, hazard_row: 0, surface: Surface::Smooth,
        };
        let wall = CorridorView {
            pairs: 10, inliers: 8, valid: true, single_wall: false,
            center_x: 0.1, slope: 0.0, hazard: Hazard::Wall, hazard_row: 170, surface: Surface::Rough,
        };
        assert!(open_score(open) > 100);
        assert!(open_score(wall) < -100);
        assert!(open_score(open) > open_score(wall));
    }

    #[test]
    fn pitch_hint_detects_downward_and_upward_camera_drift() {
        // Pitched too far UP: bright smooth sky extending past y=155 -> +1 (LookDown)
        let mut sky = vec![0u8; W * H * 4];
        fill_bg(&mut sky, 200, 190, 180);
        assert_eq!(pitch_hint(&sky), 1);

        // Pitched too far DOWN: high-contrast ground texture filling y=16..72 -> -1 (LookUp)
        let mut ground = vec![0u8; W * H * 4];
        fill_bg(&mut ground, 45, 50, 55);
        for y in 16..180 {
            for x in 0..W {
                if ((x / 8) + (y / 8)) % 2 == 0 {
                    set_px(&mut ground, x, y, 100, 110, 120);
                }
            }
        }
        assert_eq!(pitch_hint(&ground), -1);

        // Sweet spot: bright smooth sky on top, textured ground lower down -> 0
        let mut level = vec![0u8; W * H * 4];
        fill_bg(&mut level, 180, 175, 165);
        for y in 100..H {
            for x in 0..W {
                if ((x / 8) + (y / 8)) % 2 == 0 {
                    set_px(&mut level, x, y, 50, 55, 60);
                } else {
                    set_px(&mut level, x, y, 90, 95, 105);
                }
            }
        }
        assert_eq!(pitch_hint(&level), 0);
    }
}
