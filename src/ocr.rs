//! Zero-NN, zero-allocation Wukong UI & prompt OCR (`640x360` BGRA).
//!
//! Reads world-space `[E]` prompts (`Offer Incense` vs `Gather`) using real-frame
//! signed bitmask correlation (`scripts/extract_ocr_templates.py`, < 1 KB static tables),
//! classifies UI screens (`Gameplay`, `ShrineMenu`, `PauseMenu`, `MapChart`), and
//! computes a 64-bit `title_hash` for shrine/area tracking.

use crate::vision::{H, W};

pub const HD_W: usize = 1280;
pub const HD_H: usize = 720;
pub const FHD_W: usize = 1920;
pub const FHD_H: usize = 1080;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiScreen {
    Gameplay,
    ShrineMenu,
    PauseMenu,
    MapChart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    None,
    OfferIncense,
    Gather,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiReading {
    pub screen: UiScreen,
    pub prompt: PromptKind,
    pub prompt_x: u16,
    pub prompt_y: u16,
    pub prompt_score: i16,
    pub title_hash: u64,
}

impl Default for UiReading {
    fn default() -> Self {
        Self {
            screen: UiScreen::Gameplay,
            prompt: PromptKind::None,
            prompt_x: 0,
            prompt_y: 0,
            prompt_score: 0,
            title_hash: 0,
        }
    }
}

/// Real-frame `[E]` keycap template (`8x8`) extracted from ep251/254/258 & human_p1.
const TPL_E: [[i8; 8]; 8] = [
    [10, 10, 10, 10, 10, 10, 10, 10],
    [10, 10, 10,  5,  5,  5, 10, 10],
    [10, 10, 10, -5, 10, -5,  5, 10],
    [10, 10,  5, -5,  5,  5, 10, 10],
    [10,  8, 10,-10, 10,  5, 10, 10],
    [10, 10, 10, -5,  5, -2, 10,  5],
    [10, 10, 10, 10, 10,  8,  5,  5],
    [ 5, 10, 10, 10, 10,  5,  5,  2],
];

/// Real-frame `Offer Incense` word template (`48x8`, at `x+12, y`) from ep251 & human_p1/2/4.
const TPL_OFFER: [[i8; 48]; 8] = [
    [-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -5, -5,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10],
    [-10,-10,-10,-10, -2,  2, -5, -8,-10,  0, -2,  5,  5,-10,-10,-10,-10,-10,-10,-10,-10, -5,  8, -2,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10],
    [-10,-10,-10,  0,  0,-10, -5,  5,-10, -2,-10, -5,  5,-10, -5,-10, -5, -5, -8, -5,-10,-10, -2,-10, -5, -5, -5,-10,-10, -5, -8,-10, -8,-10, -5,-10, -5, -8, -5,-10, -5,-10,-10, -8,-10, -5,-10,-10],
    [-10,-10,-10,  0, -5,-10,-10,  0,-10, -2,-10, -5,  5,-10,  2, -5,  2, -5,  2,-10,-10,-10, -2,-10, -2,  0, -5,  2, -2,  0, -5,  0, -5, -5,  0, -8,  5,-10,  2, -5,  5, -5, -8, -5, -5,  0,-10,-10],
    [-10,-10,-10, -5,  2,-10,-10, -2,-10, -2,-10, -5,  2, -5,  5, -5, -5, -8,  2,-10,-10,-10,  0,-10, -5,  0, -5,  0, -5, -5,-10, -5,  5, -5, -8,-10,  0,-10, -2,-10, -5,  0, -5,  5, -5, -8,-10,-10],
    [-10,-10,-10, -8,  0, -8, -5,  0,-10, -5,-10, -2,  2,-10,  0, -5,-10, -5,  2,-10,-10,-10, -2,-10, -2,  2, -2,  2, -5,  0, -5,  0,  0, -2,-10,-10,  0,-10, -5, -5,  2, -5,  0,  0, -2,-10,-10,-10],
    [-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10],
    [-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10],
];

/// Real-frame `Gather` word template (`48x8`, at `x+12, y`) from ep254/258 & human_p3.
const TPL_GATHER: [[i8; 48]; 8] = [
    [-10,-10,-10,-10,-10, -7, -7,-10,-10,-10,-10,-10,-10,-10,-10, -7,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -3, -7, -7, -7, -3,-10, -3,-10,-10, -7,-10, -3, -7],
    [-10,-10,-10,-10,-10,  3,  3,  3,-10,-10,-10,-10, -3,-10,-10,  7,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -7, -7, -7, -7,-10, -7,-10,-10, -3, -7],
    [-10,-10,-10, -3,  3,-10,-10, -7, -3,-10,  0,-10,  7,  0,-10, 10,-10, -7,-10, -7, -7, -7,-10, -3, -7,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -7, -7, -7, -7, -7, -7, -7, -7,-10,-10, -3,-10],
    [-10,-10,-10, -3, -7,-10, -7,-10,-10, -3,  0,-10, -3,-10,-10,  7,-10, 10,-10,  3,-10,  0,-10,  3,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -3,-10,-10,-10,-10,-10, -7, -7,-10,-10,-10],
    [-10,-10,-10,-10, 10,-10,-10,  3, -3,  3,  3,-10, -3,-10,-10,  7,-10, 10,-10, 10,-10, -7,-10,  3,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -7,-10, -7,-10,-10,-10, -7, -7,-10,-10,-10, -7],
    [-10,-10,-10,-10, -3,  0,-10,  3,-10,  3,  3, -3,-10,  3,-10,  3,-10,  3,-10, -3,  3,  3,-10,  3,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -7,-10,-10,-10,-10,-10,-10, -7, -7,-10, -7,-10],
    [-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -7,-10,-10,-10, -7,-10,-10,-10,-10,-10,-10,-10],
    [-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10,-10, -7, -7, -3,-10,-10,-10,-10,-10,-10,-10,-10,-10, -7, -7, -7, -7,-10,-10],
];

#[inline(always)]
fn px(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

#[inline(always)]
fn luma(r: u8, g: u8, b: u8) -> i32 {
    (r as i32 + g as i32 + b as i32) / 3
}

/// 64-bit difference hash (dHash) of a rectangular region (`9x8` samples).
fn region_dhash(bgra: &[u8], x0: usize, y0: usize, x1: usize, y1: usize) -> u64 {
    let mut hash = 0u64;
    let dx = (x1 - x0) / 9;
    let dy = (y1 - y0) / 8;
    if dx == 0 || dy == 0 {
        return 0;
    }
    let mut bit = 0u32;
    for gy in 0..8 {
        let y = y0 + gy * dy;
        let (r0, g0, b0) = px(bgra, x0, y);
        let mut prev = luma(r0, g0, b0);
        for gx in 1..9 {
            let (r, g, b) = px(bgra, x0 + gx * dx, y);
            let cur = luma(r, g, b);
            if cur > prev {
                hash |= 1u64 << bit;
            }
            prev = cur;
            bit += 1;
        }
    }
    hash
}

/// Classify top-level Wukong UI screen from fixed-ROI signatures calibrated on live frames.
fn classify_screen(bgra: &[u8]) -> (UiScreen, u64) {
    // 1. Top dark bar occupancy (y=12..34)
    let (mut top_dark, mut top_tot) = (0u32, 0u32);
    let mut y = 12usize;
    while y < 34 {
        let mut x = 20usize;
        while x < 620 {
            let (r, g, b) = px(bgra, x, y);
            if (r as u16 + g as u16 + b as u16) < 180 {
                top_dark += 1;
            }
            top_tot += 1;
            x += 6;
        }
        y += 2;
    }
    let top_d_pct = if top_tot > 0 { top_dark * 100 / top_tot } else { 0 };

    // 2. Journeyer's Chart warm parchment occupancy (y=60..310, x=80..560)
    let (mut parch, mut parch_tot) = (0u32, 0u32);
    let mut py = 60usize;
    while py < 310 {
        let mut px_ = 80usize;
        while px_ < 560 {
            let (r, g, b) = px(bgra, px_, py);
            if r > 100 && r > g.saturating_add(8) && g > b.saturating_add(6) && r.saturating_sub(b) > 20 {
                parch += 1;
            }
            parch_tot += 1;
            px_ += 16;
        }
        py += 10;
    }
    // ep276 map6 (HD, ticks 5280/102 s) was a sunlit dirt-slope gameplay frame that passed
    // top-dark + parchment alone (HD top 80%, parch 65%) and opened a false map. Real maps
    // also have the dark bottom control strip (Place Marker/Center/Return): bottom-right
    // dark 64-96% vs 36% on the gameplay frame. Require it.
    let (mut bot_d, mut bot_t) = (0u32, 0u32);
    for by in (330..356).step_by(2) {
        for bx in (350..620).step_by(6) {
            let (r, g, b) = px(bgra, bx, by);
            if (r as u16 + g as u16 + b as u16) < 180 { bot_d += 1; }
            bot_t += 1;
        }
    }
    if top_d_pct >= 80 && parch * 100 >= parch_tot * 65 && bot_t > 0 && bot_d * 100 >= bot_t * 55 {
        let th = region_dhash(bgra, 36, 40, 216, 88);
        return (UiScreen::MapChart, th);
    }

    // 3. PauseMenu / Equipment / Settings top active tab highlight run (y=14..32, x=25..460)
    if top_d_pct >= 72 {
        let mut tab_best_run = 0u32;
        let mut ty = 14usize;
        while ty < 32 {
            let mut run = 0u32;
            let mut tx = 25usize;
            while tx < 460 {
                let (r, g, b) = px(bgra, tx, ty);
                if r > 155 && g > 150 && b > 140 && r.abs_diff(b) < 28 {
                    run += 1;
                    if run > tab_best_run {
                        tab_best_run = run;
                    }
                } else {
                    run = 0;
                }
                tx += 2;
            }
            ty += 2;
        }
        if (18..=48).contains(&tab_best_run) {
            // Confirm dark sub-tab bar (y=34..46) and dark screen body without bright cave-sky glare.
            let (mut sub_d, mut sub_t) = (0u32, 0u32);
            for sy in (34..46).step_by(2) {
                for sx in (25..460).step_by(6) {
                    let (r, g, b) = px(bgra, sx, sy);
                    if (r as u16 + g as u16 + b as u16) < 180 { sub_d += 1; }
                    sub_t += 1;
                }
            }
            let (mut mid_d, mut mid_br, mut mid_t) = (0u32, 0u32, 0u32);
            for my in (100..300).step_by(8) {
                for mx in (80..560).step_by(16) {
                    let (r, g, b) = px(bgra, mx, my);
                    let s = r as u16 + g as u16 + b as u16;
                    if s < 180 { mid_d += 1; }
                    if s > 540 { mid_br += 1; }
                    mid_t += 1;
                }
            }
            if sub_t > 0 && mid_t > 0 && sub_d * 100 >= sub_t * 80 && mid_d * 100 >= mid_t * 80 && mid_br * 100 <= mid_t * 5 {
                return (UiScreen::PauseMenu, region_dhash(bgra, 30, 10, 420, 34));
            }
        }
    }

    // 4. ShrineMenu left highlight band (y=90..260, x=25..150) over dark dimmed panel
    if top_d_pct >= 52 {
        let (mut m_run, mut m_dark, mut m_tot) = (0u32, 0u32, 0u32);
        let mut my = 90usize;
        while my < 260 {
            let mut run = 0u32;
            let mut mx = 25usize;
            while mx < 150 {
                let (r, g, b) = px(bgra, mx, my);
                if r > 180 && g > 180 && b > 175 && r.abs_diff(b) < 25 {
                    run += 1;
                    if run > m_run {
                        m_run = run;
                    }
                } else {
                    run = 0;
                }
                if (r as u16 + g as u16 + b as u16) < 180 {
                    m_dark += 1;
                }
                m_tot += 1;
                mx += 2;
            }
            my += 2;
        }
        if m_run >= 45 && m_tot > 0 && m_dark * 100 >= m_tot * 75 {
            // Shrine name banner sits at (36, 44)..(216, 76) on real Keeper's Shrine menus
            let th = region_dhash(bgra, 36, 44, 216, 76);
            return (UiScreen::ShrineMenu, th);
        }
    }

    (UiScreen::Gameplay, 0)
}

/// Correlate `48x8` word patch at `(x+12, y)` against a signed template.
fn score_word(bgra: &[u8], x0: usize, y0: usize, tpl: &[[i8; 48]; 8]) -> i32 {
    if x0 + 48 > W || y0 + 8 > H {
        return i32::MIN / 2;
    }
    let mut sum = 0i32;
    for dy in 0..8 {
        for dx in 0..48 {
            let (r, g, b) = px(bgra, x0 + dx, y0 + dy);
            let lum = luma(r, g, b);
            let val = if lum > 140 {
                1
            } else if lum < 90 {
                -1
            } else {
                0
            };
            sum += val * tpl[dy][dx] as i32;
        }
    }
    sum
}

/// Read world-space `[E]` keycap + prompt text (`Offer Incense` vs `Gather`).
fn read_prompt(bgra: &[u8]) -> (PromptKind, u16, u16, i16) {
    let mut best_cap: Option<(i32, usize, usize)> = None;
    for y in (130..300).step_by(1) {
        let mut x = 110usize;
        while x < 560 {
            let (r, g, b) = px(bgra, x, y);
            if r < 165 || g < 165 || b < 160 || r.abs_diff(b) > 25 {
                x += 2;
                continue;
            }
            // Fast 8x8 white box prefilter
            let mut w_cnt = 0i32;
            let mut e_dark = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px(bgra, x + dx, y + dy);
                    if rr.min(gg).min(bb) > 160 {
                        w_cnt += 1;
                    }
                    if (2..6).contains(&dx) && (2..6).contains(&dy) && (rr as u16 + gg as u16 + bb as u16) < 360 {
                        e_dark += 1;
                    }
                }
            }
            if w_cnt < 32 || e_dark < 1 {
                x += 1;
                continue;
            }
            // Real [E] prompt has a crisp dark vertical gap (x+9..x+13) immediately right of the keycap,
            // dark left border (x-3..x-1), and a dark translucent pill strip behind the text (x+10..x+20).
            let mut gap_dark = 0i32;
            let mut r_dark = 0i32;
            let mut l_dark = 0i32;
            let mut bot_dark = 0i32;
            for dy in 0..8 {
                for dx in 9..13 {
                    let (rr, gg, bb) = px(bgra, x + dx, y + dy);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 {
                        gap_dark += 1;
                    }
                }
                for dx in 10..20 {
                    let (rr, gg, bb) = px(bgra, x + dx, y + dy);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 {
                        r_dark += 1;
                    }
                }
                for dx in 1..4 {
                    let (rr, gg, bb) = px(bgra, x - dx, y + dy);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 {
                        l_dark += 1;
                    }
                }
            }
            // Reject tall bright sky/wall slats (sky blob in ep256 stays bright directly below/above).
            if y + 11 < H {
                for dx in 12..34 {
                    let (rr, gg, bb) = px(bgra, x + dx, y + 10);
                    if (rr as u16 + gg as u16 + bb as u16) < 260 {
                        bot_dark += 1;
                    }
                }
            }
            if gap_dark < 22 || r_dark < 42 || l_dark < 10 || bot_dark < 10 {
                x += 1;
                continue;
            }
            // Signed correlation against real `[E]` keycap template
            let mut cap_score = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px(bgra, x + dx, y + dy);
                    let val = if luma(rr, gg, bb) > 140 { 1 } else { -1 };
                    cap_score += val * TPL_E[dy][dx] as i32;
                }
            }
            let total = cap_score + r_dark * 2 + l_dark * 2;
            if best_cap.is_none() || total > best_cap.unwrap().0 {
                best_cap = Some((total, x, y));
            }
            x += 1;
        }
    }

    let Some((_, bx, by)) = best_cap else {
        return (PromptKind::None, 0, 0, 0);
    };

    // Refine exact top-left corner inside +-1 px neighborhood for sub-pixel alignment
    let (mut rx, mut ry, mut best_w) = (bx, by, -1i32);
    for oy in 0..=2usize {
        for ox in 0..=2usize {
            let cx = bx.saturating_add(ox).saturating_sub(1);
            let cy = by.saturating_add(oy).saturating_sub(1);
            if cx + 60 >= W || cy + 8 >= H {
                continue;
            }
            let mut sc = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px(bgra, cx + dx, cy + dy);
                    let val = if luma(rr, gg, bb) > 140 { 1 } else { -1 };
                    sc += val * TPL_E[dy][dx] as i32;
                }
            }
            if sc > best_w {
                best_w = sc;
                rx = cx;
                ry = cy;
            }
        }
    }

    // Score `Offer Incense` vs `Gather` with +-1 px tolerance
    let mut offer_sc = i32::MIN / 2;
    let mut gather_sc = i32::MIN / 2;
    for oy in 0..=2usize {
        for ox in 0..=2usize {
            let wx = rx + 11 + ox;
            let wy = ry.saturating_add(oy).saturating_sub(1);
            offer_sc = offer_sc.max(score_word(bgra, wx, wy, &TPL_OFFER));
            gather_sc = gather_sc.max(score_word(bgra, wx, wy, &TPL_GATHER));
        }
    }

    // Structural cross-check: active bright text columns inside near word (dx=12..34)
    // vs far word (dx=38..58) over the dark prompt pill.
    let mut near_cols = 0u32;
    let mut far_cols = 0u32;
    let mut far_dark = 0u32;
    for dx in 12..58usize {
        let mut bright_in_col = false;
        for dy in 1..7usize {
            let (r, g, b) = px(bgra, rx + dx, ry + dy);
            let l = luma(r, g, b);
            if l > 145 {
                bright_in_col = true;
            }
            if dx >= 38 && l < 85 {
                far_dark += 1;
            }
        }
        if bright_in_col {
            if dx < 36 {
                near_cols += 1;
            } else if dx >= 38 {
                far_cols += 1;
            }
        }
    }

    // A real [E] prompt MUST contain readable letters in the near word slot (rejects blank sky/dark gaps like ep256).
    if near_cols < 5 {
        return (PromptKind::None, 0, 0, 0);
    }

    let kind = if far_cols >= 7 && far_dark >= 45 && offer_sc >= gather_sc - 80 {
        PromptKind::OfferIncense
    } else if near_cols >= 6 && far_cols <= 5 {
        PromptKind::Gather
    } else if offer_sc > gather_sc + 120 && far_cols >= 5 {
        PromptKind::OfferIncense
    } else if gather_sc > offer_sc + 120 {
        PromptKind::Gather
    } else {
        PromptKind::Other
    };
    let best_sc = offer_sc.max(gather_sc).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    // Real Wukong prompts score +2550..+3220; ep267 false wood/branch hits scored <= +1122.
    if best_sc < 1800 {
        return (PromptKind::None, 0, 0, 0);
    }
    (kind, rx as u16, ry as u16, best_sc)
}

#[inline(always)]
fn px_hd(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * HD_W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

/// 64-bit difference hash (dHash) over a `1280x720` HD rectangle (`9x8` samples).
fn region_dhash_hd(bgra: &[u8], x0: usize, y0: usize, x1: usize, y1: usize) -> u64 {
    let mut hash = 0u64;
    let dx = (x1 - x0) / 9;
    let dy = (y1 - y0) / 8;
    if dx == 0 || dy == 0 {
        return 0;
    }
    let mut bit = 0u32;
    for gy in 0..8 {
        let y = y0 + gy * dy;
        let (r0, g0, b0) = px_hd(bgra, x0, y);
        let mut prev = luma(r0, g0, b0);
        for gx in 1..9 {
            let (r, g, b) = px_hd(bgra, x0 + gx * dx, y);
            let cur = luma(r, g, b);
            if cur > prev {
                hash |= 1u64 << bit;
            }
            prev = cur;
            bit += 1;
        }
    }
    hash
}

fn classify_screen_hd(bgra: &[u8]) -> (UiScreen, u64) {
    let (mut top_dark, mut top_tot) = (0u32, 0u32);
    let mut y = 24usize;
    while y < 68 {
        let mut x = 40usize;
        while x < 1240 {
            let (r, g, b) = px_hd(bgra, x, y);
            if (r as u16 + g as u16 + b as u16) < 180 {
                top_dark += 1;
            }
            top_tot += 1;
            x += 12;
        }
        y += 4;
    }
    let top_d_pct = if top_tot > 0 { top_dark * 100 / top_tot } else { 0 };

    let (mut parch, mut parch_tot) = (0u32, 0u32);
    let mut py = 120usize;
    while py < 620 {
        let mut px_ = 160usize;
        while px_ < 1120 {
            let (r, g, b) = px_hd(bgra, px_, py);
            if r > 100 && r > g.saturating_add(8) && g > b.saturating_add(6) && r.saturating_sub(b) > 20 {
                parch += 1;
            }
            parch_tot += 1;
            px_ += 32;
        }
        py += 20;
    }
    // The Journeyer's Chart bottom control strip: see the SD classifier note; ep276 map6
    // gameplay had bottom-dark 36% vs 77-94% on the seven real HD maps.
    let (mut bot_d, mut bot_t) = (0u32, 0u32);
    let mut by = 660usize;
    while by < 704 {
        let mut bx = 700usize;
        while bx < 1230 {
            let (r, g, b) = px_hd(bgra, bx, by);
            if (r as u16 + g as u16 + b as u16) < 180 { bot_d += 1; }
            bot_t += 1;
            bx += 12;
        }
        by += 4;
    }
    if top_d_pct >= 80 && parch * 100 >= parch_tot * 65 && bot_t > 0 && bot_d * 100 >= bot_t * 55 {
        return (UiScreen::MapChart, region_dhash_hd(bgra, 72, 80, 432, 176));
    }

    if top_d_pct >= 72 {
        let mut tab_best_run = 0u32;
        let mut ty = 28usize;
        while ty < 64 {
            let mut run = 0u32;
            let mut tx = 50usize;
            while tx < 920 {
                let (r, g, b) = px_hd(bgra, tx, ty);
                if r > 155 && g > 150 && b > 140 && r.abs_diff(b) < 28 {
                    run += 1;
                    if run > tab_best_run {
                        tab_best_run = run;
                    }
                } else {
                    run = 0;
                }
                tx += 4;
            }
            ty += 4;
        }
        if (18..=48).contains(&tab_best_run) {
            let (mut sub_d, mut sub_t) = (0u32, 0u32);
            for sy in (68..92).step_by(4) {
                for sx in (50..920).step_by(12) {
                    let (r, g, b) = px_hd(bgra, sx, sy);
                    if (r as u16 + g as u16 + b as u16) < 180 { sub_d += 1; }
                    sub_t += 1;
                }
            }
            let (mut mid_d, mut mid_br, mut mid_t) = (0u32, 0u32, 0u32);
            for my in (200..600).step_by(16) {
                for mx in (160..1120).step_by(32) {
                    let (r, g, b) = px_hd(bgra, mx, my);
                    let s = r as u16 + g as u16 + b as u16;
                    if s < 180 { mid_d += 1; }
                    if s > 540 { mid_br += 1; }
                    mid_t += 1;
                }
            }
            if sub_t > 0 && mid_t > 0 && sub_d * 100 >= sub_t * 80 && mid_d * 100 >= mid_t * 80 && mid_br * 100 <= mid_t * 5 {
                return (UiScreen::PauseMenu, region_dhash_hd(bgra, 60, 20, 840, 68));
            }
        }
    }

    if top_d_pct >= 52 {
        let (mut m_run, mut m_dark, mut m_tot) = (0u32, 0u32, 0u32);
        let mut my = 180usize;
        while my < 520 {
            let mut run = 0u32;
            let mut mx = 50usize;
            while mx < 300 {
                let (r, g, b) = px_hd(bgra, mx, my);
                if r > 180 && g > 180 && b > 175 && r.abs_diff(b) < 25 {
                    run += 1;
                    if run > m_run {
                        m_run = run;
                    }
                } else {
                    run = 0;
                }
                if (r as u16 + g as u16 + b as u16) < 180 {
                    m_dark += 1;
                }
                m_tot += 1;
                mx += 4;
            }
            my += 4;
        }
        if m_run >= 45 && m_tot > 0 && m_dark * 100 >= m_tot * 75 {
            return (UiScreen::ShrineMenu, region_dhash_hd(bgra, 72, 88, 432, 152));
        }
    }
    (UiScreen::Gameplay, 0)
}

fn score_word_hd(bgra: &[u8], x0: usize, y0: usize, tpl: &[[i8; 48]; 8]) -> i32 {
    if x0 + 96 > HD_W || y0 + 16 > HD_H {
        return i32::MIN / 2;
    }
    let mut sum = 0i32;
    for dy in 0..8 {
        for dx in 0..48 {
            // Average crisp 2x2 HD subpixels per template cell for anti-aliased matching.
            let (r0, g0, b0) = px_hd(bgra, x0 + dx * 2, y0 + dy * 2);
            let (r1, g1, b1) = px_hd(bgra, x0 + dx * 2 + 1, y0 + dy * 2);
            let (r2, g2, b2) = px_hd(bgra, x0 + dx * 2, y0 + dy * 2 + 1);
            let (r3, g3, b3) = px_hd(bgra, x0 + dx * 2 + 1, y0 + dy * 2 + 1);
            let mx = luma(r0, g0, b0).max(luma(r1, g1, b1)).max(luma(r2, g2, b2)).max(luma(r3, g3, b3));
            let val = if mx > 145 {
                1
            } else if mx < 95 {
                -1
            } else {
                0
            };
            sum += val * tpl[dy][dx] as i32;
        }
    }
    sum
}

/// Read world-space `[E]` keycap + prompt text at native `1280x720` HD (zero allocs).
fn read_prompt_hd(bgra: &[u8]) -> (PromptKind, u16, u16, i16) {
    let mut best_cap: Option<(i32, usize, usize)> = None;
    for y in (260..600).step_by(2) {
        let mut x = 220usize;
        while x < 1120 {
            let (r, g, b) = px_hd(bgra, x, y);
            if r < 165 || g < 165 || b < 160 || r.abs_diff(b) > 25 {
                x += 4;
                continue;
            }
            // Fast 16x16 white box check sampled at stride 2 (8x8 samples)
            let mut w_cnt = 0i32;
            let mut e_dark = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px_hd(bgra, x + dx * 2, y + dy * 2);
                    if rr.min(gg).min(bb) > 160 {
                        w_cnt += 1;
                    }
                    if (2..6).contains(&dx) && (2..6).contains(&dy) && (rr as u16 + gg as u16 + bb as u16) < 360 {
                        e_dark += 1;
                    }
                }
            }
            if w_cnt < 32 || e_dark < 1 {
                x += 2;
                continue;
            }
            let (mut gap_dark, mut r_dark, mut l_dark, mut bot_dark) = (0i32, 0i32, 0i32, 0i32);
            for dy in 0..8 {
                for dx in 9..13 {
                    let (rr, gg, bb) = px_hd(bgra, x + dx * 2, y + dy * 2);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 { gap_dark += 1; }
                }
                for dx in 10..20 {
                    let (rr, gg, bb) = px_hd(bgra, x + dx * 2, y + dy * 2);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 { r_dark += 1; }
                }
                for dx in 1..4 {
                    let (rr, gg, bb) = px_hd(bgra, x - dx * 2, y + dy * 2);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 { l_dark += 1; }
                }
            }
            if y + 22 < HD_H {
                for dx in 12..34 {
                    let (rr, gg, bb) = px_hd(bgra, x + dx * 2, y + 20);
                    if (rr as u16 + gg as u16 + bb as u16) < 260 { bot_dark += 1; }
                }
            }
            if gap_dark < 22 || r_dark < 42 || l_dark < 10 || bot_dark < 10 {
                x += 2;
                continue;
            }
            let mut cap_score = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px_hd(bgra, x + dx * 2, y + dy * 2);
                    let val = if luma(rr, gg, bb) > 140 { 1 } else { -1 };
                    cap_score += val * TPL_E[dy][dx] as i32;
                }
            }
            let total = cap_score + r_dark * 2 + l_dark * 2;
            if best_cap.is_none() || total > best_cap.unwrap().0 {
                best_cap = Some((total, x, y));
            }
            x += 2;
        }
    }

    let Some((_, bx, by)) = best_cap else {
        return (PromptKind::None, 0, 0, 0);
    };

    // Refine exact HD corner inside +-2 px
    let (mut rx, mut ry, mut best_w) = (bx, by, -1i32);
    for oy in 0..=4usize {
        for ox in 0..=4usize {
            let cx = bx.saturating_add(ox).saturating_sub(2);
            let cy = by.saturating_add(oy).saturating_sub(2);
            if cx + 120 >= HD_W || cy + 16 >= HD_H {
                continue;
            }
            let mut sc = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px_hd(bgra, cx + dx * 2, cy + dy * 2);
                    let val = if luma(rr, gg, bb) > 140 { 1 } else { -1 };
                    sc += val * TPL_E[dy][dx] as i32;
                }
            }
            if sc > best_w {
                best_w = sc;
                rx = cx;
                ry = cy;
            }
        }
    }

    let mut offer_sc = i32::MIN / 2;
    let mut gather_sc = i32::MIN / 2;
    for oy in 0..=2usize {
        for ox in 0..=2usize {
            let wx = rx + 22 + ox * 2;
            let wy = ry.saturating_add(oy * 2).saturating_sub(2);
            offer_sc = offer_sc.max(score_word_hd(bgra, wx, wy, &TPL_OFFER));
            gather_sc = gather_sc.max(score_word_hd(bgra, wx, wy, &TPL_GATHER));
        }
    }

    let (mut near_cols, mut far_cols, mut far_dark) = (0u32, 0u32, 0u32);
    for dx in 12..58usize {
        let mut bright_in_col = false;
        for dy in 2..14usize {
            let (r, g, b) = px_hd(bgra, rx + dx * 2, ry + dy);
            let l = luma(r, g, b);
            if l > 148 {
                bright_in_col = true;
            }
            if dx >= 38 && dy % 2 == 0 && l < 88 {
                far_dark += 1;
            }
        }
        if bright_in_col {
            if dx < 36 { near_cols += 1; } else if dx >= 38 { far_cols += 1; }
        }
    }
    if near_cols < 5 {
        return (PromptKind::None, 0, 0, 0);
    }
    let kind = if far_cols >= 7 && far_dark >= 45 && offer_sc >= gather_sc - 80 {
        PromptKind::OfferIncense
    } else if near_cols >= 6 && far_cols <= 5 {
        PromptKind::Gather
    } else if offer_sc > gather_sc + 120 && far_cols >= 5 {
        PromptKind::OfferIncense
    } else if gather_sc > offer_sc + 120 {
        PromptKind::Gather
    } else {
        PromptKind::Other
    };
    let best_sc = offer_sc.max(gather_sc).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    if best_sc < 1800 {
        return (PromptKind::None, 0, 0, 0);
    }
    (kind, rx as u16, ry as u16, best_sc)
}

#[inline(always)]
fn px_fhd(bgra: &[u8], x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * FHD_W + x) * 4;
    (bgra[i + 2], bgra[i + 1], bgra[i])
}

fn region_dhash_fhd(bgra: &[u8], x0: usize, y0: usize, x1: usize, y1: usize) -> u64 {
    let mut hash = 0u64;
    let dx = (x1 - x0) / 9;
    let dy = (y1 - y0) / 8;
    if dx == 0 || dy == 0 { return 0; }
    let mut bit = 0u32;
    for gy in 0..8 {
        let y = y0 + gy * dy;
        let (r0, g0, b0) = px_fhd(bgra, x0, y);
        let mut prev = luma(r0, g0, b0);
        for gx in 1..9 {
            let (r, g, b) = px_fhd(bgra, x0 + gx * dx, y);
            let cur = luma(r, g, b);
            if cur > prev { hash |= 1u64 << bit; }
            prev = cur;
            bit += 1;
        }
    }
    hash
}

fn classify_screen_fhd(bgra: &[u8]) -> (UiScreen, u64) {
    let (mut top_dark, mut top_tot) = (0u32, 0u32);
    let mut y = 36usize;
    while y < 102 {
        let mut x = 60usize;
        while x < 1860 {
            let (r, g, b) = px_fhd(bgra, x, y);
            if (r as u16 + g as u16 + b as u16) < 180 { top_dark += 1; }
            top_tot += 1;
            x += 18;
        }
        y += 6;
    }
    let top_d_pct = if top_tot > 0 { top_dark * 100 / top_tot } else { 0 };

    let (mut parch, mut parch_tot) = (0u32, 0u32);
    let mut py = 180usize;
    while py < 930 {
        let mut px_ = 240usize;
        while px_ < 1680 {
            let (r, g, b) = px_fhd(bgra, px_, py);
            if r > 100 && r > g.saturating_add(8) && g > b.saturating_add(6) && r.saturating_sub(b) > 20 {
                parch += 1;
            }
            parch_tot += 1;
            px_ += 48;
        }
        py += 30;
    }
    // The Journeyer's Chart bottom control strip (geometry x1.5 from HD).
    let (mut bot_d, mut bot_t) = (0u32, 0u32);
    let mut by = 990usize;
    while by < 1056 {
        let mut bx = 1050usize;
        while bx < 1845 {
            let (r, g, b) = px_fhd(bgra, bx, by);
            if (r as u16 + g as u16 + b as u16) < 180 { bot_d += 1; }
            bot_t += 1;
            bx += 18;
        }
        by += 6;
    }
    if top_d_pct >= 80 && parch * 100 >= parch_tot * 65 && bot_t > 0 && bot_d * 100 >= bot_t * 55 {
        return (UiScreen::MapChart, region_dhash_fhd(bgra, 108, 120, 648, 264));
    }

    if top_d_pct >= 72 {
        let mut tab_best_run = 0u32;
        let mut ty = 42usize;
        while ty < 96 {
            let (mut run, mut tx) = (0u32, 75usize);
            while tx < 1380 {
                let (r, g, b) = px_fhd(bgra, tx, ty);
                if r > 155 && g > 150 && b > 140 && r.abs_diff(b) < 28 {
                    run += 1;
                    if run > tab_best_run { tab_best_run = run; }
                } else { run = 0; }
                tx += 6;
            }
            ty += 6;
        }
        if (18..=48).contains(&tab_best_run) {
            let (mut sub_d, mut sub_t) = (0u32, 0u32);
            for sy in (102..138).step_by(6) {
                for sx in (75..1380).step_by(18) {
                    let (r, g, b) = px_fhd(bgra, sx, sy);
                    if (r as u16 + g as u16 + b as u16) < 180 { sub_d += 1; }
                    sub_t += 1;
                }
            }
            let (mut mid_d, mut mid_br, mut mid_t) = (0u32, 0u32, 0u32);
            for my in (300..900).step_by(24) {
                for mx in (240..1680).step_by(48) {
                    let (r, g, b) = px_fhd(bgra, mx, my);
                    let s = r as u16 + g as u16 + b as u16;
                    if s < 180 { mid_d += 1; }
                    if s > 540 { mid_br += 1; }
                    mid_t += 1;
                }
            }
            if sub_t > 0 && mid_t > 0 && sub_d * 100 >= sub_t * 80 && mid_d * 100 >= mid_t * 80 && mid_br * 100 <= mid_t * 5 {
                return (UiScreen::PauseMenu, region_dhash_fhd(bgra, 90, 30, 1260, 102));
            }
        }
    }

    if top_d_pct >= 52 {
        let (mut m_run, mut m_dark, mut m_tot) = (0u32, 0u32, 0u32);
        let mut my = 270usize;
        while my < 780 {
            let (mut run, mut mx) = (0u32, 75usize);
            while mx < 450 {
                let (r, g, b) = px_fhd(bgra, mx, my);
                if r > 180 && g > 180 && b > 175 && r.abs_diff(b) < 25 {
                    run += 1;
                    if run > m_run { m_run = run; }
                } else { run = 0; }
                if (r as u16 + g as u16 + b as u16) < 180 { m_dark += 1; }
                m_tot += 1;
                mx += 6;
            }
            my += 6;
        }
        if m_run >= 45 && m_tot > 0 && m_dark * 100 >= m_tot * 75 {
            return (UiScreen::ShrineMenu, region_dhash_fhd(bgra, 108, 132, 648, 228));
        }
    }
    (UiScreen::Gameplay, 0)
}

fn score_word_fhd(bgra: &[u8], x0: usize, y0: usize, tpl: &[[i8; 48]; 8]) -> i32 {
    if x0 + 144 > FHD_W || y0 + 24 > FHD_H {
        return i32::MIN / 2;
    }
    let mut sum = 0i32;
    for dy in 0..8 {
        for dx in 0..48 {
            let (cx, cy) = (x0 + dx * 3, y0 + dy * 3);
            let (r0, g0, b0) = px_fhd(bgra, cx, cy);
            let (r1, g1, b1) = px_fhd(bgra, cx + 2, cy);
            let (r2, g2, b2) = px_fhd(bgra, cx, cy + 2);
            let (r3, g3, b3) = px_fhd(bgra, cx + 2, cy + 2);
            let mx = luma(r0, g0, b0).max(luma(r1, g1, b1)).max(luma(r2, g2, b2)).max(luma(r3, g3, b3));
            let val = if mx > 145 { 1 } else if mx < 95 { -1 } else { 0 };
            sum += val * tpl[dy][dx] as i32;
        }
    }
    sum
}

/// Read world-space `[E]` keycap + prompt text at native `1920x1080` Full HD (zero allocs).
fn read_prompt_fhd(bgra: &[u8]) -> (PromptKind, u16, u16, i16) {
    let mut best_cap: Option<(i32, usize, usize)> = None;
    for y in (390..900).step_by(3) {
        let mut x = 330usize;
        while x < 1680 {
            let (r, g, b) = px_fhd(bgra, x, y);
            if r < 165 || g < 165 || b < 160 || r.abs_diff(b) > 25 {
                x += 6;
                continue;
            }
            let (mut w_cnt, mut e_dark) = (0i32, 0i32);
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px_fhd(bgra, x + dx * 3, y + dy * 3);
                    if rr.min(gg).min(bb) > 160 { w_cnt += 1; }
                    if (2..6).contains(&dx) && (2..6).contains(&dy) && (rr as u16 + gg as u16 + bb as u16) < 360 {
                        e_dark += 1;
                    }
                }
            }
            if w_cnt < 32 || e_dark < 1 { x += 3; continue; }
            let (mut gap_dark, mut r_dark, mut l_dark, mut bot_dark) = (0i32, 0i32, 0i32, 0i32);
            for dy in 0..8 {
                for dx in 9..13 {
                    let (rr, gg, bb) = px_fhd(bgra, x + dx * 3, y + dy * 3);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 { gap_dark += 1; }
                }
                for dx in 10..20 {
                    let (rr, gg, bb) = px_fhd(bgra, x + dx * 3, y + dy * 3);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 { r_dark += 1; }
                }
                for dx in 1..4 {
                    let (rr, gg, bb) = px_fhd(bgra, x - dx * 3, y + dy * 3);
                    if (rr as u16 + gg as u16 + bb as u16) < 250 { l_dark += 1; }
                }
            }
            if y + 33 < FHD_H {
                for dx in 12..34 {
                    let (rr, gg, bb) = px_fhd(bgra, x + dx * 3, y + 30);
                    if (rr as u16 + gg as u16 + bb as u16) < 260 { bot_dark += 1; }
                }
            }
            if gap_dark < 22 || r_dark < 42 || l_dark < 10 || bot_dark < 10 { x += 3; continue; }
            let mut cap_score = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px_fhd(bgra, x + dx * 3, y + dy * 3);
                    let val = if luma(rr, gg, bb) > 140 { 1 } else { -1 };
                    cap_score += val * TPL_E[dy][dx] as i32;
                }
            }
            let total = cap_score + r_dark * 2 + l_dark * 2;
            if best_cap.is_none() || total > best_cap.unwrap().0 {
                best_cap = Some((total, x, y));
            }
            x += 3;
        }
    }
    let Some((_, bx, by)) = best_cap else { return (PromptKind::None, 0, 0, 0); };
    let (mut rx, mut ry, mut best_w) = (bx, by, -1i32);
    for oy in 0..=6usize {
        for ox in 0..=6usize {
            let cx = bx.saturating_add(ox).saturating_sub(3);
            let cy = by.saturating_add(oy).saturating_sub(3);
            if cx + 180 >= FHD_W || cy + 24 >= FHD_H { continue; }
            let mut sc = 0i32;
            for dy in 0..8 {
                for dx in 0..8 {
                    let (rr, gg, bb) = px_fhd(bgra, cx + dx * 3, cy + dy * 3);
                    sc += if luma(rr, gg, bb) > 140 { 1 } else { -1 } * TPL_E[dy][dx] as i32;
                }
            }
            if sc > best_w { best_w = sc; rx = cx; ry = cy; }
        }
    }
    let (mut offer_sc, mut gather_sc) = (i32::MIN / 2, i32::MIN / 2);
    for oy in 0..=2usize {
        for ox in 0..=2usize {
            let wx = rx + 33 + ox * 3;
            let wy = ry.saturating_add(oy * 3).saturating_sub(3);
            offer_sc = offer_sc.max(score_word_fhd(bgra, wx, wy, &TPL_OFFER));
            gather_sc = gather_sc.max(score_word_fhd(bgra, wx, wy, &TPL_GATHER));
        }
    }
    let (mut near_cols, mut far_cols, mut far_dark) = (0u32, 0u32, 0u32);
    for dx in 12..58usize {
        let mut bright_in_col = false;
        for dy in 3..21usize {
            let (r, g, b) = px_fhd(bgra, rx + dx * 3, ry + dy);
            let l = luma(r, g, b);
            if l > 148 { bright_in_col = true; }
            if dx >= 38 && dy % 3 == 0 && l < 88 { far_dark += 1; }
        }
        if bright_in_col {
            if dx < 36 { near_cols += 1; } else if dx >= 38 { far_cols += 1; }
        }
    }
    if near_cols < 5 { return (PromptKind::None, 0, 0, 0); }
    let kind = if far_cols >= 7 && far_dark >= 45 && offer_sc >= gather_sc - 80 {
        PromptKind::OfferIncense
    } else if near_cols >= 6 && far_cols <= 5 {
        PromptKind::Gather
    } else if offer_sc > gather_sc + 120 && far_cols >= 5 {
        PromptKind::OfferIncense
    } else if gather_sc > offer_sc + 120 {
        PromptKind::Gather
    } else {
        PromptKind::Other
    };
    let best_sc = offer_sc.max(gather_sc).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    if best_sc < 1800 { return (PromptKind::None, 0, 0, 0); }
    (kind, rx as u16, ry as u16, best_sc)
}

/// Full zero-NN UI + prompt OCR pass on a `1920x1080` Full HD BGRA frame (zero heap allocations).
pub fn read_screen_fhd(bgra_fhd: &[u8]) -> UiReading {
    if bgra_fhd.len() < FHD_W * FHD_H * 4 {
        return UiReading::default();
    }
    let (screen, title_hash) = classify_screen_fhd(bgra_fhd);
    if screen != UiScreen::Gameplay {
        return UiReading { screen, title_hash, ..UiReading::default() };
    }
    let (prompt, prompt_x, prompt_y, prompt_score) = read_prompt_fhd(bgra_fhd);
    UiReading { screen, prompt, prompt_x, prompt_y, prompt_score, title_hash: 0 }
}

/// Full zero-NN UI + prompt OCR pass on a `1280x720` HD BGRA frame (zero heap allocations).
pub fn read_screen_hd(bgra_hd: &[u8]) -> UiReading {
    if bgra_hd.len() < HD_W * HD_H * 4 {
        return UiReading::default();
    }
    let (screen, title_hash) = classify_screen_hd(bgra_hd);
    if screen != UiScreen::Gameplay {
        return UiReading { screen, title_hash, ..UiReading::default() };
    }
    let (prompt, prompt_x, prompt_y, prompt_score) = read_prompt_hd(bgra_hd);
    UiReading { screen, prompt, prompt_x, prompt_y, prompt_score, title_hash: 0 }
}

/// Full zero-NN UI + prompt OCR pass on a `640x360` BGRA frame (zero heap allocations).
pub fn read_screen(bgra: &[u8]) -> UiReading {
    if bgra.len() < W * H * 4 {
        return UiReading::default();
    }
    let (screen, title_hash) = classify_screen(bgra);
    if screen != UiScreen::Gameplay {
        return UiReading {
            screen,
            title_hash,
            ..UiReading::default()
        };
    }
    let (prompt, prompt_x, prompt_y, prompt_score) = read_prompt(bgra);
    UiReading {
        screen,
        prompt,
        prompt_x,
        prompt_y,
        prompt_score,
        title_hash: 0,
    }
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
    fn classifies_pause_shrine_map_and_gameplay() {
        let mut f = vec![0u8; W * H * 4];
        fill(&mut f, 60, 55, 50);
        assert_eq!(read_screen(&f).screen, UiScreen::Gameplay);

        // MapChart: dark top strip + warm parchment body + dark bottom control strip
        fill(&mut f, 165, 120, 75);
        for y in 0..38 { for x in 0..W { set(&mut f, x, y, 18, 16, 15); } }
        for y in 330..H { for x in 0..W { set(&mut f, x, y, 18, 16, 15); } }
        assert_eq!(read_screen(&f).screen, UiScreen::MapChart);
        // ep276 map6: warm sunlit gameplay with a dark top bar but NO dark bottom control
        // strip must stay Gameplay (top-dark + parchment alone is not a map).
        for y in 330..H { for x in 0..W { set(&mut f, x, y, 165, 120, 75); } }
        assert_eq!(read_screen(&f).screen, UiScreen::Gameplay);

        // PauseMenu: dark top strip + active bright tab box (~54px wide -> run=27)
        fill(&mut f, 28, 26, 24);
        for y in 14..30 { for x in 180..234 { set(&mut f, x, y, 195, 190, 180); } }
        assert_eq!(read_screen(&f).screen, UiScreen::PauseMenu);

        // Dark cave mouth opening onto bright sky (ep268_end FP) must NOT trigger PauseMenu.
        for y in 90..260 { for x in 200..440 { set(&mut f, x, y, 245, 240, 230); } }
        assert_eq!(read_screen(&f).screen, UiScreen::Gameplay);

        // ShrineMenu: dark panel + wide white highlight band
        fill(&mut f, 24, 22, 20);
        for y in 118..134 { for x in 28..148 { set(&mut f, x, y, 215, 212, 205); } }
        assert_eq!(read_screen(&f).screen, UiScreen::ShrineMenu);
    }

    #[test]
    fn distinguishes_gather_vs_offer_incense_prompts() {
        let draw_prompt = |long: bool| -> Vec<u8> {
            let mut f = vec![0u8; W * H * 4];
            fill(&mut f, 95, 85, 70);
            let (bx, by) = (320usize, 220usize);
            // Dark translucent pill
            let pw = if long { 66 } else { 42 };
            for y in by.saturating_sub(2)..(by + 10) {
                for x in bx.saturating_sub(5)..(bx + pw) {
                    set(&mut f, x, y, 22, 20, 18);
                }
            }
            // White [E] keycap with dark E stroke
            for dy in 0..8 {
                for dx in 0..8 {
                    let dark_e = dx == 3 && (2..6).contains(&dy);
                    if dark_e { set(&mut f, bx + dx, by + dy, 30, 30, 30); }
                    else { set(&mut f, bx + dx, by + dy, 215, 215, 210); }
                }
            }
            // Word text columns
            let cols: &[usize] = if long {
                &[15,18,21,22,25,28,33,36,39,40,43,46,49,52,55]
            } else {
                &[15,18,21,24,26,29,32]
            };
            for &dx in cols {
                for dy in 2..6 {
                    set(&mut f, bx + dx, by + dy, 220, 220, 215);
                }
            }
            f
        };
        assert_eq!(read_screen(&draw_prompt(false)).prompt, PromptKind::Gather);
        assert_eq!(read_screen(&draw_prompt(true)).prompt, PromptKind::OfferIncense);
    }

    #[test]
    fn hd_720p_classifies_screens_and_prompts() {
        let mut f = vec![0u8; HD_W * HD_H * 4];
        for p in f.chunks_exact_mut(4) { p[0] = 50; p[1] = 55; p[2] = 60; p[3] = 255; }
        assert_eq!(read_screen_hd(&f).screen, UiScreen::Gameplay);

        // PauseMenu at 1280x720
        for p in f.chunks_exact_mut(4) { p[0] = 24; p[1] = 26; p[2] = 28; p[3] = 255; }
        for y in 28..60 {
            for x in 360..468 {
                let i = (y * HD_W + x) * 4;
                f[i] = 180; f[i + 1] = 190; f[i + 2] = 195; f[i + 3] = 255;
            }
        }
        assert_eq!(read_screen_hd(&f).screen, UiScreen::PauseMenu);

        // MapChart at 1280x720 needs the dark top strip AND the dark bottom control strip.
        for p in f.chunks_exact_mut(4) { p[0] = 75; p[1] = 120; p[2] = 165; p[3] = 255; }
        for y in 0..76 { for x in 0..HD_W {
            let i = (y * HD_W + x) * 4;
            f[i] = 15; f[i + 1] = 16; f[i + 2] = 18;
        }}
        assert_eq!(read_screen_hd(&f).screen, UiScreen::Gameplay,
            "warm gameplay with a dark top bar but no bottom control strip is not a map");
        for y in 660..HD_H { for x in 0..HD_W {
            let i = (y * HD_W + x) * 4;
            f[i] = 15; f[i + 1] = 16; f[i + 2] = 18;
        }}
        assert_eq!(read_screen_hd(&f).screen, UiScreen::MapChart);

        // Gather vs OfferIncense at 1280x720
        let draw_hd = |long: bool| -> Vec<u8> {
            let mut g = vec![0u8; HD_W * HD_H * 4];
            for p in g.chunks_exact_mut(4) { p[0] = 70; p[1] = 85; p[2] = 95; p[3] = 255; }
            let (bx, by) = (640usize, 440usize);
            let pw = if long { 132 } else { 84 };
            for y in (by - 4)..(by + 24) {
                for x in (bx - 10)..(bx + pw) {
                    let i = (y * HD_W + x) * 4;
                    g[i] = 18; g[i + 1] = 20; g[i + 2] = 22; g[i + 3] = 255;
                }
            }
            for dy in 0..16 {
                for dx in 0..16 {
                    let dark_e = (6..8).contains(&dx) && (4..12).contains(&dy);
                    let i = ((by + dy) * HD_W + bx + dx) * 4;
                    if dark_e { g[i] = 30; g[i + 1] = 30; g[i + 2] = 30; }
                    else { g[i] = 210; g[i + 1] = 215; g[i + 2] = 215; }
                }
            }
            let cols: &[usize] = if long {
                &[15,18,21,22,25,28,33,36,39,40,43,46,49,52,55]
            } else {
                &[15,18,21,24,26,29,32]
            };
            for &dx in cols {
                for dy in 4..12 {
                    let i = ((by + dy) * HD_W + bx + dx * 2) * 4;
                    g[i] = 215; g[i + 1] = 220; g[i + 2] = 220;
                    g[i + 4] = 215; g[i + 5] = 220; g[i + 6] = 220;
                }
            }
            g
        };
        assert_eq!(read_screen_hd(&draw_hd(false)).prompt, PromptKind::Gather);
        assert_eq!(read_screen_hd(&draw_hd(true)).prompt, PromptKind::OfferIncense);
    }

    #[test]
    fn fhd_1080p_classifies_screens_and_prompts() {
        let mut f = vec![0u8; FHD_W * FHD_H * 4];
        for p in f.chunks_exact_mut(4) { p[0] = 50; p[1] = 55; p[2] = 60; p[3] = 255; }
        assert_eq!(read_screen_fhd(&f).screen, UiScreen::Gameplay);

        for p in f.chunks_exact_mut(4) { p[0] = 24; p[1] = 26; p[2] = 28; p[3] = 255; }
        for y in 42..90 {
            for x in 540..702 {
                let i = (y * FHD_W + x) * 4;
                f[i] = 180; f[i + 1] = 190; f[i + 2] = 195; f[i + 3] = 255;
            }
        }
        assert_eq!(read_screen_fhd(&f).screen, UiScreen::PauseMenu);
    }
}
