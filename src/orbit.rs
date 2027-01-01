//! Human-style `Pause -> Level -> 360° Orbit -> Commit` + Shrine-first + OCR UI controller.
//!
//! Pure Rust, zero heap allocations, `0 B` inside `src/policy.rs`. Replaces the reactive
//! Roomba `±10°` glance with deliberate spatial surveying and shrine checkpoint locking.

use crate::map_nav::{MapPlan, MapTarget};
use crate::ocr::{PromptKind, UiReading, UiScreen};
use crate::scene::SceneReading;

/// Counts of `REL_X` corresponding to ~30° horizontal camera rotation (calibrated in Wukong).
const YAW_30_DEG: i32 = 320;
/// Maximum `REL_X` chunk emitted per tick while smoothly rotating to the winning heading.
const MAX_YAW_CHUNK: i32 = 640;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbitCmd {
    PassThrough,
    OverrideIdle,
    ForceInteract,
    ClosePauseMenu,
    YawStep(i32),
    PitchStep(i32),
    StopAndWait,
}

#[derive(Clone, Copy, Debug)]
enum OrbitPhase {
    Cruise,
    Leveling { steps: u8, due_ms: u64 },
    Scanning { idx: u8, due_ms: u64, scores: [i32; 12], reasons: [u8; 12] },
    Turning { rem_dx: i32, due_ms: u64 },
}

pub struct OrbitController {
    phase: OrbitPhase,
    last_orbit_ms: u64,
    completed_any_orbit: bool,
    commit_until_ms: u64,
    pause_menu_streak: u8,
    last_pause_esc_ms: u64,
    shrine_menu_since_ms: Option<u64>,
    last_shrine_esc_ms: u64,
    shrine_leave_until_ms: u64,
    pending_map_turn: Option<(i16, u64)>,
    map_turn_locked: bool,
    last_map_turn_deg: Option<i16>,
    rested_shrines: [u64; 16],
    rested_n: usize,
    blocked_since_ms: Option<u64>,
    low_flow_since_ms: Option<u64>,
    last_interact_ms: u64,
    last_logged_map_ms: u64,
    last_shrine_servo_ms: u64,
    last_road_servo_ms: u64,
    last_sky_down_ms: u64,
    low_flow_override_ms: u64,
}

impl OrbitController {
    pub fn new() -> Self {
        Self {
            phase: OrbitPhase::Cruise,
            last_orbit_ms: 0,
            completed_any_orbit: false,
            commit_until_ms: 0,
            pause_menu_streak: 0,
            last_pause_esc_ms: 0,
            shrine_menu_since_ms: None,
            last_shrine_esc_ms: 0,
            shrine_leave_until_ms: 0,
            pending_map_turn: None,
            map_turn_locked: false,
            last_map_turn_deg: None,
            rested_shrines: [0; 16],
            rested_n: 0,
            blocked_since_ms: None,
            low_flow_since_ms: None,
            last_interact_ms: 0,
            last_logged_map_ms: 0,
            last_shrine_servo_ms: 0,
            last_road_servo_ms: 0,
            last_sky_down_ms: 0,
            low_flow_override_ms: 2500,
        }
    }

    /// True while the controller is actively settling/leveling/scanning/turning the camera.
    pub fn is_busy(&self) -> bool {
        !matches!(self.phase, OrbitPhase::Cruise)
    }

    fn record_shrine(&mut self, hash: u64) {
        if hash == 0 { return; }
        for i in 0..self.rested_n {
            // Dedup flickering incense/dust titles within Hamming distance 18/64 bits.
            if (self.rested_shrines[i] ^ hash).count_ones() <= 18 { return; }
        }
        if self.rested_n < self.rested_shrines.len() {
            self.rested_shrines[self.rested_n] = hash;
            self.rested_n += 1;
            eprintln!("[shrine_ckpt] recorded rested shrine hash={hash:#018x} total={}", self.rested_n);
        }
    }

    fn abort_to_cruise(&mut self) {
        self.phase = OrbitPhase::Cruise;
        self.blocked_since_ms = None;
        self.low_flow_since_ms = None;
    }

    fn score_view(
        idx: u8,
        ui: UiReading,
        sc: SceneReading,
        map_turn_deg: Option<i16>,
        allow_shrine: bool,
    ) -> (i32, u8) {
        // ep280: the stone stair at the Windrest nook was in the far-right sector
        // (sector_open[4]=79..103, best_path_x=0.65, road_conf=255) while s1/s3 were
        // negative; scoring only the near sides made every one of the 14 orbit scans
        // all-negative and the bot backed off for 197 s. Count the outer sectors too.
        let mut score = sc.open_depth as i32
            + (sc.sector_open[1] as i32 + sc.sector_open[3] as i32) / 4
            + (sc.sector_open[0] as i32 + sc.sector_open[4] as i32) / 4;
        let mut reason = 0u8; // 0=open_depth, 1=cave_exit, 2=map_align, 3=shrine
        if allow_shrine && (ui.prompt == PromptKind::OfferIncense || (sc.shrine_visible && sc.shrine_conf >= 78)) {
            score += 500;
            reason = 3;
        } else if sc.cave_exit_visible && sc.avg_luma < 40 {
            score += 250;
            reason = 1;
        }
        if let Some(target_deg) = map_turn_deg {
            let view_deg = (idx as i32) * 30;
            let mut diff = (view_deg - target_deg as i32).rem_euclid(360);
            if diff > 180 { diff = 360 - diff; }
            if diff <= 30 {
                score += 90;
                if reason == 0 { reason = 2; }
            }
        }
        // Strongly penalize immediately backtracking 150..210 deg behind unless shrine/exit spotted.
        if (5..=7).contains(&idx) && reason == 0 {
            score -= 120;
        }
        (score, reason)
    }

    /// Update state machine and emit one camera/UI command for the current frame.
    pub fn update(
        &mut self,
        t_ms: u64,
        ticks: u64,
        in_combat: bool,
        world_flow: f32,
        ui: UiReading,
        sc: SceneReading,
        map_plan: Option<MapPlan>,
    ) -> OrbitCmd {
        if ui.screen != UiScreen::MapChart {
            self.map_turn_locked = false;
        }
        // 1. Combat always preempts surveying/turning immediately.
        if in_combat {
            self.pause_menu_streak = 0;
            self.abort_to_cruise();
            return OrbitCmd::PassThrough;
        }

        // 2. OCR PauseMenu auto-close (prevents accidental Equipment/Settings traps like ep253),
        //    with a 1s cooldown so a strange frame can never flicker-toggle Esc open/closed.
        if ui.screen == UiScreen::PauseMenu {
            self.abort_to_cruise();
            self.pause_menu_streak = self.pause_menu_streak.saturating_add(1);
            if self.pause_menu_streak >= 3
                && (self.last_pause_esc_ms == 0 || t_ms.saturating_sub(self.last_pause_esc_ms) >= 1000)
            {
                self.pause_menu_streak = 0;
                self.last_pause_esc_ms = t_ms;
                eprintln!("[ocr_ui] tick={ticks} closing PauseMenu with Esc");
                return OrbitCmd::ClosePauseMenu;
            }
            return OrbitCmd::StopAndWait;
        }
        self.pause_menu_streak = 0;

        // 3. OCR ShrineMenu checkpoint recording + 2.5s auto-exit (never idle 60s in a rested shrine).
        if ui.screen == UiScreen::ShrineMenu {
            self.abort_to_cruise();
            self.record_shrine(ui.title_hash);
            let since = *self.shrine_menu_since_ms.get_or_insert(t_ms);
            if t_ms.saturating_sub(since) >= 2500
                && t_ms.saturating_sub(self.last_shrine_esc_ms) >= 1200
            {
                self.last_shrine_esc_ms = t_ms;
                self.shrine_leave_until_ms = t_ms + 12_000;
                eprintln!("[shrine_ckpt] tick={ticks} exiting ShrineMenu after Rest with Esc");
                return OrbitCmd::ClosePauseMenu;
            }
            return OrbitCmd::PassThrough;
        }
        if self.shrine_menu_since_ms.take().is_some() {
            self.shrine_leave_until_ms = self.shrine_leave_until_ms.max(t_ms + 12_000);
        }
        let allow_shrine = t_ms >= self.shrine_leave_until_ms;

        // 4. OCR MapChart continuous BFS path plan (latch only the first clean post-zoom frame).
        if ui.screen == UiScreen::MapChart {
            self.abort_to_cruise();
            if !self.map_turn_locked {
                if let Some(mp) = map_plan {
                    if mp.valid && mp.target_kind != MapTarget::None {
                        self.map_turn_locked = true;
                        self.pending_map_turn = Some((mp.target_turn_deg, t_ms + 8000));
                        self.last_map_turn_deg = Some(mp.target_turn_deg);
                        if t_ms.saturating_sub(self.last_logged_map_ms) >= 500 {
                            self.last_logged_map_ms = t_ms;
                            eprintln!(
                                "[map_bfs] tick={ticks} tgt={:?} hdg={}deg turn={}deg dist={}px shrines={}",
                                mp.target_kind, mp.heading_deg, mp.target_turn_deg, mp.target_dist_px, mp.shrine_count
                            );
                        }
                    }
                }
            }
            return OrbitCmd::PassThrough;
        }

        // 5. OCR `[E] Offer Incense` immediate priority intercept (never walk past a shrine!).
        if allow_shrine
            && ui.prompt == PromptKind::OfferIncense
            && t_ms.saturating_sub(self.last_interact_ms) >= 1200
        {
            self.abort_to_cruise();
            self.last_interact_ms = t_ms;
            eprintln!("[ocr_prompt] tick={ticks} OfferIncense x={} y={} sc={} -> ForceInteract", ui.prompt_x, ui.prompt_y, ui.prompt_score);
            return OrbitCmd::ForceInteract;
        }

        // 5b. OCR `[E] Gather`: yield to the policy's prompt branch (settle + Interact).
        // ep278: 25 Gather prompt ticks at 3 plants were missed because the shrine/road
        // yaw servos and surveys returned before PassThrough; the trace showed Idle, 0 Interact.
        if ui.prompt == PromptKind::Gather {
            return OrbitCmd::PassThrough;
        }

        // 6. Execute pending continuous BFS map turn right after returning to Gameplay.
        if matches!(self.phase, OrbitPhase::Cruise) {
            if let Some((deg, exp)) = self.pending_map_turn.take() {
                if t_ms < exp && deg.abs() >= 15 {
                    let rem_dx = ((deg as i32) * YAW_30_DEG / 30).clamp(-1920, 1920);
                    eprintln!("[map_bfs] tick={ticks} executing continuous turn {deg}deg (dx={rem_dx})");
                    self.phase = OrbitPhase::Turning { rem_dx, due_ms: t_ms };
                    self.commit_until_ms = t_ms + 5000;
                    return OrbitCmd::StopAndWait;
                }
            }
        }

        // 7. 3D Keeper's Shrine beacon visual servoing while cruising.
        if allow_shrine
            && matches!(self.phase, OrbitPhase::Cruise)
            && sc.shrine_visible
            && sc.shrine_conf >= 82
            && sc.shrine_x.abs() > 0.14
            && t_ms.saturating_sub(self.last_shrine_servo_ms) >= 350
        {
            self.last_shrine_servo_ms = t_ms;
            let dx = (sc.shrine_x * 220.0).round() as i32;
            eprintln!("[shrine_servo] tick={ticks} x={:.2} conf={} dx={dx}", sc.shrine_x, sc.shrine_conf);
            return OrbitCmd::YawStep(dx);
        }

        // 7b. Smooth sky-unlock pitch recovery when camera drifts up into bright sky/arches.
        if matches!(self.phase, OrbitPhase::Cruise)
            && sc.horizon_err == 1
            && t_ms.saturating_sub(self.last_sky_down_ms) >= 500
        {
            self.last_sky_down_ms = t_ms;
            return OrbitCmd::PitchStep(180);
        }

        // 8. Confidence-gated live road/stair-following yaw servo while cruising.
        if matches!(self.phase, OrbitPhase::Cruise) {
            let best_sec = sc.sector_open.into_iter().max().unwrap_or(0);
            if best_sec >= 50
                && sc.road_conf >= 90
                && best_sec >= sc.open_depth + 45
                && sc.best_path_x.abs() >= 0.35
                && t_ms.saturating_sub(self.last_road_servo_ms) >= 600
            {
                self.last_road_servo_ms = t_ms;
                let dx = (sc.best_path_x * 130.0).clamp(-110.0, 110.0).round() as i32;
                return OrbitCmd::YawStep(dx);
            }
        }

        // 9. Human `Pause -> Level -> 360° Orbit -> Commit` state machine.
        match self.phase {
            OrbitPhase::Cruise => {
                if sc.blocked_ahead {
                    if self.blocked_since_ms.is_none() {
                        self.blocked_since_ms = Some(t_ms);
                    }
                } else {
                    self.blocked_since_ms = None;
                }
                if world_flow < 0.08 {
                    if self.low_flow_since_ms.is_none() {
                        self.low_flow_since_ms = Some(t_ms);
                    }
                } else {
                    self.low_flow_since_ms = None;
                }
                let block_wait = if sc.wall_conf >= 180 { 850 } else { 1200 };
                let blocked_long = self
                    .blocked_since_ms
                    .is_some_and(|s| t_ms.saturating_sub(s) >= block_wait)
                    && t_ms >= self.commit_until_ms;
                let stuck_low_flow = self
                    .low_flow_since_ms
                    .is_some_and(|s| {
                        let dur = t_ms.saturating_sub(s);
                        (dur >= 1400 && t_ms >= self.commit_until_ms) || dur >= self.low_flow_override_ms
                    });
                let init_survey = !self.completed_any_orbit && ticks >= 30 && t_ms >= 500;
                let junction_survey = t_ms >= self.last_orbit_ms + 14_000 && sc.open_depth < 80;
                if init_survey || blocked_long || stuck_low_flow || junction_survey {
                    self.blocked_since_ms = None;
                    self.low_flow_since_ms = None;
                    self.last_orbit_ms = t_ms;
                    self.phase = OrbitPhase::Leveling { steps: 0, due_ms: t_ms + 120 };
                    return OrbitCmd::StopAndWait;
                }
                OrbitCmd::PassThrough
            }
            OrbitPhase::Leveling { steps, due_ms } => {
                if t_ms < due_ms {
                    return OrbitCmd::OverrideIdle;
                }
                if sc.horizon_err != 0 && steps < 3 {
                    let dy = if sc.horizon_err < 0 { -180 } else { 180 };
                    self.phase = OrbitPhase::Leveling { steps: steps + 1, due_ms: t_ms + 220 };
                    return OrbitCmd::PitchStep(dy);
                }
                self.phase = OrbitPhase::Scanning {
                    idx: 0,
                    due_ms: t_ms + 60,
                    scores: [0; 12],
                    reasons: [0; 12],
                };
                OrbitCmd::OverrideIdle
            }
            OrbitPhase::Scanning { idx, due_ms, mut scores, mut reasons } => {
                if t_ms < due_ms {
                    return OrbitCmd::OverrideIdle;
                }
                let (s, r) = Self::score_view(idx, ui, sc, self.last_map_turn_deg, allow_shrine);
                scores[idx as usize] = s;
                reasons[idx as usize] = r;
                if idx + 1 < 12 {
                    self.phase = OrbitPhase::Scanning {
                        idx: idx + 1,
                        due_ms: t_ms + 150,
                        scores,
                        reasons,
                    };
                    return OrbitCmd::YawStep(YAW_30_DEG);
                }
                // Completed 360° (12 x 30°); pick the winning view and shortest turn back to it.
                let mut best_k = 0usize;
                for k in 1..12 {
                    if scores[k] > scores[best_k] { best_k = k; }
                }
                let reason_name = match reasons[best_k] {
                    3 => "shrine",
                    1 => "cave_exit",
                    2 => "map_align",
                    _ => "open_depth",
                };
                let winner_deg = (best_k as i32) * 30;
                // Wrap net turn from idx=11 into shortest signed path [-6..=6] * 30 deg.
                let net_views = (best_k as i32 + 1).rem_euclid(12);
                let signed_views = if net_views > 6 { net_views - 12 } else { net_views };
                let rem_dx = signed_views * YAW_30_DEG;
                let best_score = scores[best_k];
                eprintln!("[orbit_360] tick={ticks} winner={winner_deg}deg reason={reason_name} scores={scores:?}");
                self.completed_any_orbit = true;
                self.last_orbit_ms = t_ms;
                if best_score <= 0 && reasons[best_k] == 0 {
                    // ep277: at the Windrest tree/fence dead end all 12 sector scores were
                    // negative (-130..-6); the old code turned to the arbitrary least-bad
                    // sector and re-surveyed after the 6 s commit, 11 times in 55 s while the
                    // HUD was auto-hidden and Map presses failed. With no open sector, skip
                    // the arbitrary turn and give the policy's escape ladder a 12 s window.
                    // Only for reason=open_depth: a map_align/shrine/cave_exit target is a
                    // real direction even when the local view is blocked (ep278 tick 6779).
                    self.commit_until_ms = t_ms + 12_000;
                    self.low_flow_override_ms = 12_000;
                    self.phase = OrbitPhase::Cruise;
                    return OrbitCmd::OverrideIdle;
                }
                self.commit_until_ms = t_ms + 6000;
                self.low_flow_override_ms = 2500;
                self.phase = OrbitPhase::Turning { rem_dx, due_ms: t_ms + 80 };
                OrbitCmd::OverrideIdle
            }
            OrbitPhase::Turning { rem_dx, due_ms } => {
                if t_ms < due_ms {
                    return OrbitCmd::OverrideIdle;
                }
                if rem_dx.abs() < 40 {
                    self.phase = OrbitPhase::Cruise;
                    return OrbitCmd::PassThrough;
                }
                let step = rem_dx.clamp(-MAX_YAW_CHUNK, MAX_YAW_CHUNK);
                self.phase = OrbitPhase::Turning { rem_dx: rem_dx - step, due_ms: t_ms + 80 };
                OrbitCmd::YawStep(step)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closes_pause_menu_on_third_consecutive_ocr_read() {
        let mut o = OrbitController::new();
        let pause = UiReading { screen: UiScreen::PauseMenu, ..Default::default() };
        let sc = SceneReading::default();
        assert_eq!(o.update(100, 1, false, 0.2, pause, sc, None), OrbitCmd::StopAndWait);
        assert_eq!(o.update(150, 2, false, 0.2, pause, sc, None), OrbitCmd::StopAndWait);
        assert_eq!(o.update(200, 3, false, 0.2, pause, sc, None), OrbitCmd::ClosePauseMenu);
    }

    #[test]
    fn combat_preempts_active_orbit_and_offer_incense_forces_interact() {
        let mut o = OrbitController::new();
        let ui = UiReading::default();
        let sc = SceneReading::default();
        // Trigger initial survey at tick 30
        assert_eq!(o.update(600, 30, false, 0.2, ui, sc, None), OrbitCmd::StopAndWait);
        assert!(o.is_busy());
        // Combat immediately preempts
        assert_eq!(o.update(650, 31, true, 0.2, ui, sc, None), OrbitCmd::PassThrough);
        assert!(!o.is_busy());
        // OfferIncense intercepts immediately
        let offer = UiReading { prompt: PromptKind::OfferIncense, prompt_score: 2900, ..Default::default() };
        assert_eq!(o.update(2000, 40, false, 0.2, offer, sc, None), OrbitCmd::ForceInteract);
    }

    #[test]
    fn sustained_low_flow_triggers_orbit_on_bright_sunlit_wall() {
        let mut o = OrbitController::new();
        o.completed_any_orbit = true;
        o.last_orbit_ms = 1000;
        let ui = UiReading::default();
        // Bright sunlit wall looks "open" (> 80) to raw brightness, not blocked_ahead.
        let sunlit = SceneReading { open_depth: 105, blocked_ahead: false, ..Default::default() };
        assert_eq!(o.update(2000, 100, false, 0.02, ui, sunlit, None), OrbitCmd::PassThrough);
        assert_eq!(o.update(3900, 200, false, 0.02, ui, sunlit, None), OrbitCmd::StopAndWait);
        assert!(o.is_busy());
    }

    #[test]
    fn post_rest_cooldown_suppresses_immediate_shrine_reinteract() {
        let mut o = OrbitController::new();
        o.completed_any_orbit = true;
        o.last_orbit_ms = 1000;
        let menu = UiReading { screen: UiScreen::ShrineMenu, title_hash: 0xABCD, ..Default::default() };
        let offer = UiReading { prompt: PromptKind::OfferIncense, prompt_score: 2400, ..Default::default() };
        let sc = SceneReading { shrine_visible: true, shrine_x: 0.5, shrine_conf: 90, ..Default::default() };
        assert_eq!(o.update(1000, 10, false, 0.0, menu, sc, None), OrbitCmd::PassThrough);
        assert_eq!(o.update(3600, 50, false, 0.0, menu, sc, None), OrbitCmd::ClosePauseMenu);
        // Right after exiting ShrineMenu, suppress both ForceInteract and shrine servo for 12s.
        assert_eq!(o.update(4000, 60, false, 0.2, offer, sc, None), OrbitCmd::PassThrough);
        // After 12s leave window, OfferIncense intercepts again.
        assert_eq!(o.update(16_000, 300, false, 0.2, offer, sc, None), OrbitCmd::ForceInteract);
    }

    #[test]
    fn high_confidence_wall_triggers_orbit_faster_than_low_confidence() {
        let ui = UiReading::default();
        let mut o_hi = OrbitController::new();
        o_hi.completed_any_orbit = true;
        o_hi.last_orbit_ms = 1000;
        let sc_hi = SceneReading { blocked_ahead: true, wall_conf: 210, open_depth: -100, ..Default::default() };
        assert_eq!(o_hi.update(2000, 100, false, 0.2, ui, sc_hi, None), OrbitCmd::PassThrough);
        assert_eq!(o_hi.update(2900, 150, false, 0.2, ui, sc_hi, None), OrbitCmd::StopAndWait);

        let mut o_lo = OrbitController::new();
        o_lo.completed_any_orbit = true;
        o_lo.last_orbit_ms = 1000;
        let sc_lo = SceneReading { blocked_ahead: true, wall_conf: 40, open_depth: 10, ..Default::default() };
        assert_eq!(o_lo.update(2000, 100, false, 0.2, ui, sc_lo, None), OrbitCmd::PassThrough);
        assert_eq!(o_lo.update(2900, 150, false, 0.2, ui, sc_lo, None), OrbitCmd::PassThrough);
    }

    #[test]
    fn low_road_confidence_suppresses_erratic_road_servo() {
        let ui = UiReading::default();
        let mut o = OrbitController::new();
        o.completed_any_orbit = true;
        o.last_orbit_ms = 1000;
        let sc_uncertain = SceneReading {
            sector_open: [120, 40, 20, 30, 10],
            open_depth: 20,
            best_path_x: -0.65,
            road_conf: 45,
            ..Default::default()
        };
        assert_eq!(o.update(2000, 100, false, 0.2, ui, sc_uncertain, None), OrbitCmd::PassThrough);
        let sc_confident = SceneReading { road_conf: 180, ..sc_uncertain };
        assert!(matches!(o.update(2100, 105, false, 0.2, ui, sc_confident, None), OrbitCmd::YawStep(_)));
    }

    #[test]
    fn cruise_sky_horizon_error_pitches_down_to_recover() {
        let ui = UiReading::default();
        let mut o = OrbitController::new();
        o.completed_any_orbit = true;
        o.last_orbit_ms = 1000;
        let sky = SceneReading { horizon_err: 1, open_depth: 90, ..Default::default() };
        assert_eq!(o.update(1000, 100, false, 0.2, ui, sky, None), OrbitCmd::PitchStep(180));
        assert_eq!(o.update(1200, 110, false, 0.2, ui, sky, None), OrbitCmd::PassThrough);
        assert_eq!(o.update(1550, 130, false, 0.2, ui, sky, None), OrbitCmd::PitchStep(180));
    }

    #[test]
    fn outer_sector_stair_counts_in_the_orbit_scan() {
        let ui = UiReading::default();
        // ep280 end frame: center blocked, near sides negative, far-right stair 84.
        let sc = SceneReading { open_depth: 26, sector_open: [4, -68, -143, -79, 84], ..Default::default() };
        let (s, _) = OrbitController::score_view(4, ui, sc, None, true);
        assert!(s > 0, "the far-right stair (sector 4 = 84) must count in the scan, got {s}");
    }

    #[test]
    fn gather_prompt_yields_to_the_policy_instead_of_the_road_servo() {
        let mut o = OrbitController::new();
        o.completed_any_orbit = true;
        o.last_orbit_ms = 1000;
        let sc = SceneReading {
            open_depth: 50,
            sector_open: [200; 5],
            road_conf: 180,
            best_path_x: 0.9,
            ..Default::default()
        };
        // The road servo condition is satisfied here and would emit a YawStep...
        let plain = UiReading::default();
        assert!(matches!(o.update(2000, 100, false, 0.2, plain, sc, None), OrbitCmd::YawStep(_)));
        // ...but a genuine Gather prompt must yield so the policy can press E.
        let gather = UiReading { prompt: PromptKind::Gather, prompt_score: 2000, ..Default::default() };
        assert_eq!(o.update(2600, 120, false, 0.2, gather, sc, None), OrbitCmd::PassThrough);
    }

    #[test]
    fn all_blocked_orbit_skips_arbitrary_turn_and_backs_off() {
        let mut o = OrbitController::new();
        let ui = UiReading::default();
        let blocked = SceneReading { open_depth: -100, sector_open: [-80; 5], ..Default::default() };
        let mut t = 600u64;
        assert_eq!(o.update(t, 30, false, 0.2, ui, blocked, None), OrbitCmd::StopAndWait);
        t += 200;
        assert_eq!(o.update(t, 35, false, 0.2, ui, blocked, None), OrbitCmd::OverrideIdle);
        for i in 0..12 {
            t += 200;
            let cmd = o.update(t, 40 + i, false, 0.2, ui, blocked, None);
            if i < 11 { assert_eq!(cmd, OrbitCmd::YawStep(YAW_30_DEG)); }
            else { assert_eq!(cmd, OrbitCmd::OverrideIdle); }
        }
        assert!(matches!(o.phase, OrbitPhase::Cruise), "no open sector must skip the arbitrary turn");
        assert_eq!(o.commit_until_ms, t + 12_000, "all-blocked survey must back off 12 s");
        assert_eq!(o.update(t + 5000, 300, false, 0.02, ui, blocked, None), OrbitCmd::PassThrough);
        assert_eq!(o.update(t + 11_900, 350, false, 0.02, ui, blocked, None), OrbitCmd::PassThrough);
        assert_eq!(o.update(t + 12_100, 360, false, 0.02, ui, blocked, None), OrbitCmd::StopAndWait);
    }

    #[test]
    fn orbit_360_picks_shrine_sector_over_open_path() {
        let mut o = OrbitController::new();
        let ui = UiReading::default();
        let level_sc = SceneReading { horizon_err: 0, open_depth: 50, sector_open: [50; 5], ..Default::default() };
        let mut t = 600u64;
        assert_eq!(o.update(t, 30, false, 0.2, ui, level_sc, None), OrbitCmd::StopAndWait);
        // Advance past Leveling
        t += 200;
        assert_eq!(o.update(t, 35, false, 0.2, ui, level_sc, None), OrbitCmd::OverrideIdle);
        // Scan 12 views; put a golden shrine at idx=3 (90 deg)
        for i in 0..12 {
            t += 200;
            let mut sc = level_sc;
            if i == 3 {
                sc.shrine_visible = true;
                sc.shrine_conf = 90;
            }
            let cmd = o.update(t, 40 + i, false, 0.2, ui, sc, None);
            if i < 11 {
                assert_eq!(cmd, OrbitCmd::YawStep(YAW_30_DEG));
            } else {
                assert_eq!(cmd, OrbitCmd::OverrideIdle);
            }
        }
        // Verify it now turns toward idx=3 (+90 deg => +4 views from idx=11 => +1280)
        assert!(matches!(o.phase, OrbitPhase::Turning { rem_dx: 1280, .. }));
    }
}
