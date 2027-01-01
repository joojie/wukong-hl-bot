//! Zero-NN, zero-allocation 3D scene understanding for Wukong (`640x360` BGRA).
//!
//! Provides what a human player sees during `Pause -> Level -> 360° Orbit -> Commit`:
//! - 5-sector forward depth/openness scores (`sector_open[0..5]`) catching BOTH dark
//!   cave walls and sunlit close rock faces / bridge railing posts.
//! - Compact 3D Keeper's Shrine beacon detector (warm glowing statue inside a dark
//!   wooden shrine box, rejecting broad sunlit cliffs and open torches).
//! - Daylight cave-exit portal detector (bright far opening inside a dark cave).
//! - Balanced horizon pitch error (`-1` LookUp, `0` level, `+1` LookDown).

use crate::ocr::{FHD_H, FHD_W, HD_H, HD_W};
use crate::vision::{H, W};

#[derive(Clone, Copy, Debug, Default)]
pub struct SceneReading {
    pub open_depth: i16,
    pub sector_open: [i16; 5],
    pub best_path_x: f32, // -1.0 (left) .. +1.0 (right)
    pub shrine_visible: bool,
    pub shrine_x: f32,    // -1.0 .. +1.0
    pub shrine_conf: u8,
    pub cave_exit_visible: bool,
    pub cave_exit_x: f32, // -1.0 .. +1.0
    pub blocked_ahead: bool,
    pub road_conf: u8,    // 0..=255 confidence that a clear road/stair/bridge path is present
    pub wall_conf: u8,    // 0..=255 confidence that a solid wall blocks center ahead
    pub horizon_err: i8,  // -1 too down (LookUp), 0 level, +1 too up (LookDown)
    pub avg_luma: u8,
}

#[inline(always)]
fn px(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

#[inline(always)]
fn luma(r: u8, g: u8, b: u8) -> i32 {
    (r as i32 + g as i32 + b as i32) / 3
}

#[inline(always)]
fn color_diff(a: (u8, u8, u8), b: (u8, u8, u8)) -> i32 {
    (a.0 as i32 - b.0 as i32).abs()
        + (a.1 as i32 - b.1 as i32).abs()
        + (a.2 as i32 - b.2 as i32).abs()
}

/// Detect compact golden glowing Keeper's Shrine statue framed by its dark wooden box.
fn detect_shrine_beacon(bgra: &[u8]) -> (bool, f32, u8) {
    // 10x4 coarse accumulator grid across x=80..560, y=120..280 (cell 48x40)
    const NX: usize = 10;
    const NY: usize = 4;
    let mut bins = [0u16; NX * NY];
    let mut sx = [0u32; NX * NY];
    let mut total_gold = 0u32;

    for y in (120..280).step_by(2) {
        let gy = (y - 120) / 40;
        for x in (80..560).step_by(2) {
            // Skip Wukong's flaming staff / shoulder armor region near screen center
            if (255..=330).contains(&x) && (160..=280).contains(&y) {
                continue;
            }
            let (r, g, b) = px(bgra, x, y);
            // Rich yellow-gold glowing shrine statue (excludes muted brown rock and pale sparks)
            if r > 195 && g > 135 && b < 86 && r.saturating_sub(b) > 115 && r > g.saturating_add(15) {
                let gx = (x - 80) / 48;
                let idx = gy * NX + gx;
                bins[idx] += 1;
                sx[idx] += x as u32;
                total_gold += 1;
            }
        }
    }
    // Broad sunlit sandstone cliffs light up hundreds of warm pixels across the whole frame.
    if total_gold == 0 || total_gold > 180 {
        return (false, 0.0, 0);
    }

    let mut best_conf = 0u8;
    let mut best_x = 0.0f32;
    for gy in 0..NY {
        for gx in 0..NX {
            let idx = gy * NX + gx;
            let n = bins[idx];
            if !(6..=85).contains(&n) {
                continue;
            }
            let cx = (sx[idx] / n as u32) as usize;
            let cy = 120 + gy * 40 + 20;
            // Require a dark wooden enclosure framing the golden statue
            let (mut dark, mut tot) = (0u32, 0u32);
            let (mut flame_core, mut top_bright, mut red_orange) = (0u32, 0u32, 0u32);
            let y0 = cy.saturating_sub(32);
            let y1 = (cy + 28).min(H - 1);
            let x0 = cx.saturating_sub(32);
            let x1 = (cx + 32).min(W - 1);
            let mut yy = y0;
            while yy <= y1 {
                let mut xx = x0;
                while xx <= x1 {
                    let (r, g, b) = px(bgra, xx, yy);
                    let l = luma(r, g, b);
                    if l < 65 {
                        dark += 1;
                    }
                    // Brazier/torch flames have a bright white-yellow core or saturated red-orange rim.
                    if r > 235 && g > 205 && b > 120 {
                        flame_core += 1;
                    }
                    if r > 230 && g < 165 && b < 60 {
                        red_orange += 1;
                    }
                    if yy < cy.saturating_sub(14) && r > 210 && g > 150 && b < 110 {
                        top_bright += 1;
                    }
                    tot += 1;
                    xx += 4;
                }
                yy += 4;
            }
            if tot == 0 {
                continue;
            }
            let dark_pct = dark * 100 / tot;
            if dark_pct < 55 || flame_core >= 3 || top_bright >= 4 || red_orange >= 4 {
                continue;
            }
            let conf = (dark_pct.min(99)) as u8;
            if conf > best_conf {
                best_conf = conf;
                best_x = (cx as f32 / (W as f32 * 0.5)) - 1.0;
            }
        }
    }
    (best_conf >= 55, best_x, best_conf)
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

#[inline(always)]
fn score_road_sectors<F>(
    bgra: &[u8],
    w: usize,
    scale: usize,
    px_fn: F,
    out: &mut SceneReading,
) where
    F: Fn(&[u8], usize, usize) -> (u8, u8, u8),
{
    // 1. Self-supervised underfoot ground model flanking Wukong's feet (Stanley-style road continuity).
    let (mut rs, mut gs, mut bs, mut gn) = (0i32, 0i32, 0i32, 0i32);
    let mut gy = 258 * scale;
    while gy < 324 * scale {
        let mut gx = 185 * scale;
        while gx < 265 * scale {
            let (r, g, b) = px_fn(bgra, gx, gy);
            rs += r as i32; gs += g as i32; bs += b as i32; gn += 1;
            gx += 8 * scale;
        }
        let mut gx = 375 * scale;
        while gx < 455 * scale {
            let (r, g, b) = px_fn(bgra, gx, gy);
            rs += r as i32; gs += g as i32; bs += b as i32; gn += 1;
            gx += 8 * scale;
        }
        gy += 6 * scale;
    }
    let (mr, mg, mb) = if gn > 0 { (rs / gn, gs / gn, bs / gn) } else { (60, 55, 50) };
    let mut mad_sum = 0i32;
    let mut gy = 258 * scale;
    while gy < 324 * scale {
        let mut gx = 185 * scale;
        while gx < 265 * scale {
            let (r, g, b) = px_fn(bgra, gx, gy);
            mad_sum += (r as i32 - mr).abs() + (g as i32 - mg).abs() + (b as i32 - mb).abs();
            gx += 8 * scale;
        }
        let mut gx = 375 * scale;
        while gx < 455 * scale {
            let (r, g, b) = px_fn(bgra, gx, gy);
            mad_sum += (r as i32 - mr).abs() + (g as i32 - mg).abs() + (b as i32 - mb).abs();
            gx += 8 * scale;
        }
        gy += 6 * scale;
    }
    let mad = if gn > 0 { mad_sum / gn } else { 30 };
    let tol = ((mad * 18) / 10).clamp(40, 95);

    // 2. Per-sector road continuity + horizontal stair treads vs vertical wall cracks.
    let mut best_sec = 2usize;
    let mut best_score = i16::MIN;
    let mut bright_exit_best = 0u32;
    let mut bright_exit_x = 0.0f32;
    let wf = w as f32 * 0.5;

    for s in 0..5usize {
        let sx0 = (60 + s * 104) * scale;
        let sx1 = sx0 + 104 * scale;
        let (mut ml_s, mut ml_n) = (0i32, 0i32);
        let (mut h_e, mut v_e) = (0i32, 0i32);
        let (mut stair_rows, mut reach, mut miss) = (0i32, 0i32, 0i32);
        let mut far_bright = 0u32;

        let mut y = 256 * scale;
        while y >= 108 * scale {
            let (mut g_match, mut h_dom, mut rcnt) = (0i32, 0i32, 0i32);
            let mut x = sx0;
            while x + 6 * scale < sx1 {
                if s == 2 && (282 * scale..=358 * scale).contains(&x) && y >= 205 * scale {
                    x += 8 * scale;
                    continue;
                }
                let a = px_fn(bgra, x, y);
                let b = px_fn(bgra, x, y + 4 * scale);
                let c = px_fn(bgra, x + 4 * scale, y);
                let la = luma(a.0, a.1, a.2);
                let dy = color_diff(a, b);
                let dx = color_diff(a, c);
                let lim = 24 + la / 4;
                if y <= 216 * scale {
                    ml_s += la;
                    ml_n += 1;
                    if dx > lim && dx * 10 >= dy * 12 { v_e += 1; }
                    if dy > lim && dy * 10 >= dx * 13 { h_e += 1; }
                    if la >= 115 { far_bright += 1; }
                }
                let dist = (a.0 as i32 - mr).abs() + (a.1 as i32 - mg).abs() + (a.2 as i32 - mb).abs();
                if dist <= tol { g_match += 1; }
                if dy > 20 && dy * 10 >= dx * 13 { h_dom += 1; }
                rcnt += 1;
                x += 8 * scale;
            }
            if rcnt > 0 {
                if g_match * 100 >= rcnt * 35 && miss < 3 {
                    reach += 1;
                    miss = 0;
                } else {
                    miss += 1;
                }
                if h_dom * 100 >= rcnt * 28 {
                    stair_rows += 1;
                }
            }
            y -= 8 * scale;
        }
        let ml = if ml_n > 0 { ml_s / ml_n } else { 0 };
        let v_pct = if ml_n > 0 { v_e * 100 / ml_n } else { 0 };
        let h_pct = if ml_n > 0 { h_e * 100 / ml_n } else { 0 };

        // Upper opening check (sky/archway horizon vs close overhead rock).
        let (mut ul_s, mut ul_n, mut uv_e) = (0i32, 0i32, 0i32);
        let mut uy = 50 * scale;
        while uy < 110 * scale {
            let mut ux = sx0;
            while ux + 6 * scale < sx1 {
                let a = px_fn(bgra, ux, uy);
                let c = px_fn(bgra, ux + 6 * scale, uy);
                let la = luma(a.0, a.1, a.2);
                ul_s += la;
                ul_n += 1;
                if color_diff(a, c) > 30 + la / 4 { uv_e += 1; }
                ux += 10 * scale;
            }
            uy += 10 * scale;
        }
        let ul = if ul_n > 0 { ul_s / ul_n } else { 0 };
        let uv_pct = if ul_n > 0 { uv_e * 100 / ul_n } else { 0 };

        let mut sc = reach * 8 + stair_rows * 6 + h_pct - v_pct * 4 - uv_pct * 2;
        if ul > ml + 12 && uv_pct < 25 { sc += 45; }
        if ml >= 85 && v_pct < 15 { sc += 35; }
        if reach <= 4 { sc -= 45; }
        if v_pct >= 20 && h_pct <= v_pct { sc -= 85; }
        if ml < 45 && v_pct >= 12 && (v_pct >= h_pct || reach < 8 || stair_rows <= 12) { sc -= 65; }
        // Flat close sandstone/cliff walls with horizontal strata stay textured & bright right to the top (no sky horizon).
        if ml >= 85 && ul >= 70 && ul <= ml + 15 && uv_pct >= 18 { sc -= 75; }
        if s == 2 { sc += 6; }

        let score = sc.clamp(-300, 300) as i16;
        out.sector_open[s] = score;
        if score > best_score {
            best_score = score;
            best_sec = s;
        }
        if far_bright > bright_exit_best {
            bright_exit_best = far_bright;
            bright_exit_x = ((sx0 + 52 * scale) as f32 / wf) - 1.0;
        }
    }
    out.open_depth = out.sector_open[2];
    out.best_path_x = (((60 + best_sec * 104 + 52) * scale) as f32 / wf) - 1.0;
    out.blocked_ahead = out.sector_open[2] < 25;
    out.wall_conf = ((25 - out.open_depth as i32).max(0) * 255 / 140).clamp(0, 255) as u8;
    let best_s = best_score as i32;
    let margin = (best_s - out.open_depth as i32).max(0);
    out.road_conf = if best_s > 0 {
        ((best_s * 3) / 2 + margin).clamp(0, 255) as u8
    } else {
        0
    };
    if out.avg_luma < 40 && bright_exit_best >= 14 {
        out.cave_exit_visible = true;
        out.cave_exit_x = bright_exit_x;
    }
}

/// Analyze a native `1920x1080` Full HD BGRA gameplay frame (zero heap allocations).
pub fn analyze_fhd(bgra_fhd: &[u8]) -> SceneReading {
    let mut out = SceneReading::default();
    if bgra_fhd.len() < FHD_W * FHD_H * 4 { return out; }
    let band_stats = |y0: usize, y1: usize| -> (i32, i32) {
        let (mut lsum, mut th, mut cnt) = (0i32, 0i32, 0i32);
        let mut y = y0;
        while y < y1 {
            let mut x = 240usize;
            while x < FHD_W - 240 {
                let a = px_fhd(bgra_fhd, x, y);
                let b = px_fhd(bgra_fhd, x + 24, y);
                let ba = a.0 as i32 + a.1 as i32 + a.2 as i32;
                lsum += ba / 3;
                if color_diff(a, b) > 36 + ba / 12 { th += 1; }
                cnt += 1;
                x += 48;
            }
            y += 24;
        }
        if cnt == 0 { (0, 0) } else { (lsum / cnt, th * 100 / cnt) }
    };
    let (up_luma, up_tex) = band_stats(48, 216);
    let (mid_luma, mid_tex) = band_stats(300, 480);
    let (lo_luma, _) = band_stats(660, 900);
    out.avg_luma = ((up_luma + mid_luma + lo_luma) / 3).clamp(0, 255) as u8;
    out.horizon_err = if (up_luma >= 125 && mid_luma >= 115 && up_tex <= 15 && mid_tex <= 15)
        || (up_luma >= 100 && mid_luma >= 75 && up_luma >= lo_luma + 30 && mid_luma >= lo_luma + 10)
    { 1 } else if (up_luma > 15 && up_luma < 90 && up_luma < mid_luma + 15 && up_tex >= 30)
        || (lo_luma > up_luma + 12 && up_luma < 55 && up_tex >= 20)
    { -1 } else { 0 };

    score_road_sectors(bgra_fhd, FHD_W, 3, px_fhd, &mut out);

    const NX: usize = 10;
    const NY: usize = 4;
    let (mut bins, mut sx, mut total_gold) = ([0u16; NX * NY], [0u32; NX * NY], 0u32);
    for y in (360..840).step_by(6) {
        let gy = (y - 360) / 120;
        for x in (240..1680).step_by(6) {
            if (765..=990).contains(&x) && (480..=840).contains(&y) { continue; }
            let (r, g, b) = px_fhd(bgra_fhd, x, y);
            if r > 195 && g > 135 && b < 86 && r.saturating_sub(b) > 115 && r > g.saturating_add(15) {
                let idx = gy * NX + (x - 240) / 144;
                bins[idx] += 1;
                sx[idx] += x as u32;
                total_gold += 1;
            }
        }
    }
    if total_gold > 0 && total_gold <= 180 {
        let (mut best_conf, mut best_x) = (0u8, 0.0f32);
        for gy in 0..NY {
            for gx in 0..NX {
                let idx = gy * NX + gx;
                let n = bins[idx];
                if !(10..=85).contains(&n) { continue; }
                let cx = (sx[idx] / n as u32) as usize;
                let cy = 360 + gy * 120 + 60;
                let (mut dark, mut tot, mut flame_core, mut top_bright, mut red_orange) = (0u32, 0u32, 0u32, 0u32, 0u32);
                let mut yy = cy.saturating_sub(96);
                let y1 = (cy + 84).min(FHD_H - 1);
                let x0 = cx.saturating_sub(96);
                let x1 = (cx + 96).min(FHD_W - 1);
                while yy <= y1 {
                    let mut xx = x0;
                    while xx <= x1 {
                        let (r, g, b) = px_fhd(bgra_fhd, xx, yy);
                        if luma(r, g, b) < 65 { dark += 1; }
                        if r > 235 && g > 205 && b > 120 { flame_core += 1; }
                        if r > 230 && g < 165 && b < 60 { red_orange += 1; }
                        if yy < cy.saturating_sub(42) && r > 210 && g > 150 && b < 110 { top_bright += 1; }
                        tot += 1;
                        xx += 12;
                    }
                    yy += 12;
                }
                if tot == 0 { continue; }
                let dark_pct = dark * 100 / tot;
                if dark_pct < 78 || flame_core >= 3 || top_bright >= 4 || red_orange >= 4 { continue; }
                let conf = dark_pct.min(99) as u8;
                if conf > best_conf {
                    best_conf = conf;
                    best_x = (cx as f32 / (FHD_W as f32 * 0.5)) - 1.0;
                }
            }
        }
        out.shrine_visible = best_conf >= 78;
        out.shrine_x = best_x;
        out.shrine_conf = best_conf;
    }
    out
}

/// Analyze a native `1280x720` HD BGRA gameplay frame (zero heap allocations).
/// Uses sharper 720p sampling for the 5-sector depth bands, distant golden Keeper's
/// Shrine beacon detection, cave-exit portal, and balanced horizon error.
pub fn analyze_hd(bgra_hd: &[u8]) -> SceneReading {
    let mut out = SceneReading::default();
    if bgra_hd.len() < HD_W * HD_H * 4 {
        return out;
    }
    let band_stats = |y0: usize, y1: usize| -> (i32, i32) {
        let (mut lsum, mut th, mut cnt) = (0i32, 0i32, 0i32);
        let mut y = y0;
        while y < y1 {
            let mut x = 160usize;
            while x < HD_W - 160 {
                let a = px_hd(bgra_hd, x, y);
                let b = px_hd(bgra_hd, x + 16, y);
                let ba = a.0 as i32 + a.1 as i32 + a.2 as i32;
                lsum += ba / 3;
                if color_diff(a, b) > 36 + ba / 12 { th += 1; }
                cnt += 1;
                x += 32;
            }
            y += 16;
        }
        if cnt == 0 { (0, 0) } else { (lsum / cnt, th * 100 / cnt) }
    };
    let (up_luma, up_tex) = band_stats(32, 144);
    let (mid_luma, mid_tex) = band_stats(200, 320);
    let (lo_luma, _) = band_stats(440, 600);
    out.avg_luma = ((up_luma + mid_luma + lo_luma) / 3).clamp(0, 255) as u8;
    out.horizon_err = if (up_luma >= 125 && mid_luma >= 115 && up_tex <= 15 && mid_tex <= 15)
        || (up_luma >= 100 && mid_luma >= 75 && up_luma >= lo_luma + 30 && mid_luma >= lo_luma + 10)
    {
        1
    } else if (up_luma > 15 && up_luma < 90 && up_luma < mid_luma + 15 && up_tex >= 30)
        || (lo_luma > up_luma + 12 && up_luma < 55 && up_tex >= 20)
    {
        -1
    } else {
        0
    };

    score_road_sectors(bgra_hd, HD_W, 2, px_hd, &mut out);

    // Sharper 720p golden Keeper's Shrine beacon (spots smaller/farther shrines cleanly)
    const NX: usize = 10;
    const NY: usize = 4;
    let mut bins = [0u16; NX * NY];
    let mut sx = [0u32; NX * NY];
    let mut total_gold = 0u32;
    for y in (240..560).step_by(4) {
        let gy = (y - 240) / 80;
        for x in (160..1120).step_by(4) {
            if (510..=660).contains(&x) && (320..=560).contains(&y) { continue; }
            let (r, g, b) = px_hd(bgra_hd, x, y);
            if r > 195 && g > 135 && b < 86 && r.saturating_sub(b) > 115 && r > g.saturating_add(15) {
                let gx = (x - 160) / 96;
                let idx = gy * NX + gx;
                bins[idx] += 1;
                sx[idx] += x as u32;
                total_gold += 1;
            }
        }
    }
    if total_gold > 0 && total_gold <= 180 {
        let (mut best_conf, mut best_x) = (0u8, 0.0f32);
        for gy in 0..NY {
            for gx in 0..NX {
                let idx = gy * NX + gx;
                let n = bins[idx];
                if !(10..=85).contains(&n) { continue; }
                let cx = (sx[idx] / n as u32) as usize;
                let cy = 240 + gy * 80 + 40;
                let (mut dark, mut tot, mut flame_core, mut top_bright, mut red_orange) = (0u32, 0u32, 0u32, 0u32, 0u32);
                let mut yy = cy.saturating_sub(64);
                let y1 = (cy + 56).min(HD_H - 1);
                let x0 = cx.saturating_sub(64);
                let x1 = (cx + 64).min(HD_W - 1);
                while yy <= y1 {
                    let mut xx = x0;
                    while xx <= x1 {
                        let (r, g, b) = px_hd(bgra_hd, xx, yy);
                        if luma(r, g, b) < 65 { dark += 1; }
                        if r > 235 && g > 205 && b > 120 { flame_core += 1; }
                        if r > 230 && g < 165 && b < 60 { red_orange += 1; }
                        if yy < cy.saturating_sub(28) && r > 210 && g > 150 && b < 110 { top_bright += 1; }
                        tot += 1;
                        xx += 8;
                    }
                    yy += 8;
                }
                if tot == 0 { continue; }
                let dark_pct = dark * 100 / tot;
                if dark_pct < 78 || flame_core >= 3 || top_bright >= 4 || red_orange >= 4 { continue; }
                let conf = dark_pct.min(99) as u8;
                if conf > best_conf {
                    best_conf = conf;
                    best_x = (cx as f32 / (HD_W as f32 * 0.5)) - 1.0;
                }
            }
        }
        out.shrine_visible = best_conf >= 78;
        out.shrine_x = best_x;
        out.shrine_conf = best_conf;
    }
    out
}

/// Analyze a `640x360` BGRA gameplay frame into 5-sector depth, shrine beacon, cave exit, and horizon error.
pub fn analyze(bgra: &[u8]) -> SceneReading {
    let mut out = SceneReading::default();
    if bgra.len() < W * H * 4 {
        return out;
    }

    // 1. Global brightness + balanced horizon pitch error
    let band_stats = |y0: usize, y1: usize| -> (i32, i32) {
        let (mut lsum, mut th, mut cnt) = (0i32, 0i32, 0i32);
        let mut y = y0;
        while y < y1 {
            let mut x = 80usize;
            while x < W - 80 {
                let a = px(bgra, x, y);
                let b = px(bgra, x + 8, y);
                let ba = a.0 as i32 + a.1 as i32 + a.2 as i32;
                lsum += ba / 3;
                if color_diff(a, b) > 36 + ba / 12 {
                    th += 1;
                }
                cnt += 1;
                x += 16;
            }
            y += 8;
        }
        if cnt == 0 { (0, 0) } else { (lsum / cnt, th * 100 / cnt) }
    };
    let (up_luma, up_tex) = band_stats(16, 72);
    let (mid_luma, mid_tex) = band_stats(100, 160);
    let (lo_luma, _) = band_stats(220, 300);
    out.avg_luma = ((up_luma + mid_luma + lo_luma) / 3).clamp(0, 255) as u8;
    out.horizon_err = if (up_luma >= 125 && mid_luma >= 115 && up_tex <= 15 && mid_tex <= 15)
        || (up_luma >= 100 && mid_luma >= 75 && up_luma >= lo_luma + 30 && mid_luma >= lo_luma + 10)
    {
        1
    } else if (up_luma > 15 && up_luma < 90 && up_luma < mid_luma + 15 && up_tex >= 30)
        || (lo_luma > up_luma + 12 && up_luma < 55 && up_tex >= 20)
    {
        -1
    } else {
        0
    };

    // 2. 5-sector forward road/stair continuity vs vertical walls (x=60..580, 104px per sector)
    score_road_sectors(bgra, W, 1, px, &mut out);

    // 3. Compact 3D Keeper's Shrine beacon
    let (sv, sx, sc) = detect_shrine_beacon(bgra);
    out.shrine_visible = sv;
    out.shrine_x = sx;
    out.shrine_conf = sc;
    out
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
    fn spots_open_left_lane_over_blocked_right_pillar() {
        let mut f = vec![0u8; W * H * 4];
        // Bright open floor and receding horizon on the left
        fill(&mut f, 130, 120, 100);
        // Dark textured wall blocking center + right
        for y in 100..290 {
            for x in 270..W {
                if ((x / 6) + (y / 6)) % 2 == 0 {
                    set(&mut f, x, y, 25, 22, 20);
                } else {
                    set(&mut f, x, y, 75, 65, 55);
                }
            }
        }
        let s = analyze(&f);
        assert!(s.sector_open[0] > s.sector_open[3], "left open {:?} should beat right wall", s.sector_open);
        assert!(s.best_path_x < -0.3, "expected left target, got {}", s.best_path_x);
    }

    #[test]
    fn detects_golden_shrine_in_dark_box_and_ignores_sunlit_cliff() {
        // Positive: dark shrine enclosure with compact glowing gold statue
        let mut f = vec![0u8; W * H * 4];
        fill(&mut f, 65, 60, 55);
        for y in 190..265 { for x in 380..455 { set(&mut f, x, y, 20, 18, 16); } }
        for y in 222..248 { for x in 412..424 { set(&mut f, x, y, 225, 165, 45); } }
        let s = analyze(&f);
        assert!(s.shrine_visible, "expected shrine visible: {s:?}");
        assert!(s.shrine_x > 0.2, "expected shrine on right side: {}", s.shrine_x);

        // Negative: broad sunlit sandstone cliff (no dark box, huge gold area)
        let mut cliff = vec![0u8; W * H * 4];
        fill(&mut cliff, 210, 145, 70);
        assert!(!analyze(&cliff).shrine_visible);
    }

    #[test]
    fn detects_bright_cave_exit_inside_dark_cave() {
        let mut f = vec![0u8; W * H * 4];
        fill(&mut f, 20, 18, 16);
        for y in 110..210 { for x in 80..150 { set(&mut f, x, y, 185, 175, 155); } }
        let s = analyze(&f);
        assert!(s.cave_exit_visible, "expected cave exit visible: {s:?}");
        assert!(s.cave_exit_x < -0.4, "expected cave exit left: {}", s.cave_exit_x);
    }

    #[test]
    fn hd_720p_detects_distant_shrine_and_open_lane() {
        let mut f = vec![0u8; HD_W * HD_H * 4];
        for p in f.chunks_exact_mut(4) { p[0] = 55; p[1] = 60; p[2] = 65; p[3] = 255; }
        for y in 380..530 {
            for x in 760..910 {
                let i = (y * HD_W + x) * 4;
                f[i] = 16; f[i + 1] = 18; f[i + 2] = 20;
            }
        }
        for y in 448..480 {
            for x in 824..848 {
                let i = (y * HD_W + x) * 4;
                f[i] = 45; f[i + 1] = 165; f[i + 2] = 225;
            }
        }
        let s = analyze_hd(&f);
        assert!(s.shrine_visible, "expected HD shrine visible: {s:?}");
        assert!(s.shrine_x > 0.2);
    }

    #[test]
    fn stairs_and_treads_score_higher_than_vertical_wall() {
        let mut stairs = vec![0u8; W * H * 4];
        fill(&mut stairs, 38, 34, 30);
        // Horizontal wooden/stone stair treads alternating shadow/highlight every 4 px
        for y in 100..330 {
            let (r, g, b) = if (y / 4) % 2 == 0 { (62, 54, 44) } else { (24, 21, 18) };
            for x in 0..W { set(&mut stairs, x, y, r, g, b); }
        }
        let mut vwall = vec![0u8; W * H * 4];
        fill(&mut vwall, 38, 34, 30);
        // Vertical cracked rock wall with identical mean brightness
        for y in 100..330 {
            for x in 0..W {
                let (r, g, b) = if (x / 4) % 2 == 0 { (62, 54, 44) } else { (24, 21, 18) };
                set(&mut vwall, x, y, r, g, b);
            }
        }
        let ss = analyze(&stairs);
        let ws = analyze(&vwall);
        assert!(ss.open_depth > ws.open_depth + 100, "stairs {:?} must beat vertical wall {:?}", ss.sector_open, ws.sector_open);
        assert!(ss.open_depth > 25 && ws.blocked_ahead, "stairs open={} wall blocked={}", ss.open_depth, ws.blocked_ahead);
    }

    #[test]
    fn fhd_1080p_detects_shrine_beacon() {
        let mut f = vec![0u8; FHD_W * FHD_H * 4];
        for p in f.chunks_exact_mut(4) { p[0] = 55; p[1] = 60; p[2] = 65; p[3] = 255; }
        for y in 570..795 {
            for x in 1140..1365 {
                let i = (y * FHD_W + x) * 4;
                f[i] = 16; f[i + 1] = 18; f[i + 2] = 20;
            }
        }
        for y in 672..720 {
            for x in 1236..1272 {
                let i = (y * FHD_W + x) * 4;
                f[i] = 45; f[i + 1] = 165; f[i + 2] = 225;
            }
        }
        let s = analyze_fhd(&f);
        assert!(s.shrine_visible && s.shrine_x > 0.2, "{s:?}");
    }
}
