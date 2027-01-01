mod corridor;
mod eval;
mod io;
mod map_nav;
mod micro_vis;
mod ocr;
mod orbit;
mod policy;
mod scene;
mod vision;

use io::{Backend, Ctrl, SimBackend};
use policy::{Act, Mem};
use std::{env, fs, io::Write, thread, time::{Duration, Instant}};
use vision::{Vision, H, W};

const POLICY_BYTES: usize = include_bytes!("policy.rs").len();

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--eval") {
        let verbose = args.iter().any(|a| a == "--eval-verbose");
        eval::run_eval(POLICY_BYTES, verbose);
        return;
    }
    if args.iter().any(|a| a == "--eval-splits") {
        let verbose = args.iter().any(|a| a == "--eval-verbose");
        eval::run_eval_splits(POLICY_BYTES, verbose);
        return;
    }
    if args.iter().any(|a| a == "--eval-adversarial") {
        eval::run_eval_adversarial(POLICY_BYTES);
        return;
    }
    if let Some(dir) = arg_val(&args, "--bench-vision") {
        bench_vision(&dir);
        return;
    }
    let use_stdin = args.iter().any(|a| a == "--stdin");
    let use_fhd = args.iter().any(|a| a == "--fhd");
    let use_hd = !use_fhd && args.iter().any(|a| a == "--hd");
    let observe = args.iter().any(|a| a == "--observe");
    let dry_run = !use_stdin && (args.iter().any(|a| a == "--dry-run") || !cfg!(windows));
    let trace_path = arg_val(&args, "--trace");
    let dump_path = arg_val(&args, "--dump-frame");
    let test_pitch: Option<i32> = arg_val(&args, "--test-pitch").and_then(|s| s.parse().ok());
    let delay_s: u64 = arg_val(&args, "--delay").and_then(|s| s.parse().ok()).unwrap_or(0);
    let hz: u64 = arg_val(&args, "--hz").and_then(|s| s.parse().ok()).unwrap_or(60).max(1);
    let max_ticks: u64 = arg_val(&args, "--ticks").and_then(|s| s.parse().ok()).unwrap_or(if dry_run { 600 } else { u64::MAX });

    let mut backend: Box<dyn Backend> = if dry_run {
        Box::new(SimBackend::new())
    } else if use_stdin {
        #[cfg(unix)] { Box::new(io::linux::LinuxBackend::new()) }
        #[cfg(not(unix))] { panic!("--stdin is only supported on Unix/Linux"); }
    } else {
        #[cfg(windows)] { Box::new(io::win::WinBackend::new()) }
        #[cfg(not(windows))] { Box::new(SimBackend::new()) }
    };

    let mut trace = trace_path.as_deref().map(|p| {
        let mut f = fs::File::create(p).expect("create trace file");
        writeln!(f, "t_ms,hp,stamina,focus,boss_hp,threat,flow,dot_x,prompt,map,mt,td,tl,act").ok();
        f
    });

    let mut frame = vec![0u8; W * H * 4];
    let mut frame_hd = vec![0u8; if use_hd { ocr::HD_W * ocr::HD_H * 4 } else { 0 }];
    let mut frame_fhd = vec![0u8; if use_fhd { ocr::FHD_W * ocr::FHD_H * 4 } else { 0 }];
    let (mut vis, mut mem, mut orb) = (Vision::new(), Mem::default(), orbit::OrbitController::new());
    let (mut paused, mut ticks, mut total_us, mut dmg_taken, mut dmg_dealt) = (false, 0u64, 0u128, 0.0f32, 0.0f32);
    let (mut prev_hp, mut prev_boss, mut acts) = (1.0f32, 1.0f32, [0u32; 19]);
    let (mut lat_ring, mut max_us, mut stale_frames) = ([0u32; 1024], 0u32, 0u32);
    let period = Duration::from_millis(1000 / hz);
    let mut t0 = Instant::now();
    let mut armed = dry_run || delay_s == 0;
    let mut arm_deadline: Option<Instant> = None;
    let (mut map_seen, mut map_dumps) = (false, 0u32);
    let (mut esc_dumps, mut last_esc_dump) = (0u32, 0u64);
    let mut last_corridor_log = 0u64;
    let mut map_zoomed_ms: Option<u64> = None;
    let mut last_ui = ocr::UiReading::default();
    let mut last_sc = scene::SceneReading::default();
    let mut last_shrine_menu_ms: Option<u64> = None;
    let (mut lowhp_dumps, mut last_lowhp_dump) = (0u32, 0u64);
    let (mut menu_dumps, mut last_menu_dump) = (0u32, 0u64);
    let (mut prompt_dumps, mut last_prompt_dump) = (0u32, 0u64);
    let (mut pause_dumps, mut last_pause_dump) = (0u32, 0u64);

    eprintln!("wukong-bot | mode={} | res={} | policy={} B | {} Hz | delay={}s | F8=pause END=quit",
        if observe { "observe-only (0 inputs)" } else if dry_run { "dry-run" } else if use_stdin { "live-linux-uinput" } else { "live-win32" },
        if use_fhd { "1920x1080-FHD" } else if use_hd { "1280x720-HD" } else { "640x360" }, POLICY_BYTES, hz, delay_s);

    while ticks < max_ticks {
        match backend.poll() {
            Ctrl::Quit => break,
            Ctrl::Toggle => { paused = !paused; eprintln!("paused={paused}"); }
            Ctrl::Run => {}
        }
        if paused { thread::sleep(Duration::from_millis(50)); continue; }

        let tick_start = Instant::now();
        let c0 = Instant::now();
        if use_fhd {
            backend.capture(&mut frame_fhd);
            downsample_3x3(&frame_fhd, &mut frame);
        } else if use_hd {
            backend.capture(&mut frame_hd);
            downsample_2x2(&frame_hd, &mut frame);
        } else {
            backend.capture(&mut frame);
        }
        let cap_ms = c0.elapsed().as_millis() as u64;
        if matches!(backend.poll(), Ctrl::Quit) { break; }
        if !armed {
            let deadline = *arm_deadline.get_or_insert_with(|| {
                eprintln!("stream live — switch to Wukong! arming inputs in {delay_s}s...");
                Instant::now() + Duration::from_secs(delay_s)
            });
            if Instant::now() < deadline { continue; }
            armed = true;
            t0 = Instant::now();
        }
        let t_ms = if dry_run { ticks * (1000 / hz) } else { t0.elapsed().as_millis() as u64 };
        if let Some(dy) = test_pitch {
            if ticks == 10 { dump_ppm("/tmp/pitch_before.ppm", &frame); }
            if ticks == 15 {
                backend.pitch_step(dy);
                eprintln!("[test_pitch] sent REL_Y dy={dy}");
            }
            if ticks == 45 {
                dump_ppm("/tmp/pitch_after.ppm", &frame);
                break;
            }
            ticks += 1;
            continue;
        }
        if ticks == 5 {
            if let Some(p) = &dump_path { dump_frame_active(p, &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
        }
        let p0 = Instant::now();
        let mut s = vis.extract(&frame);
        let mut map_plan: Option<map_nav::MapPlan> = None;
        if !dry_run && (ticks % 4 == 0 || orb.is_busy()) {
            last_ui = if use_fhd {
                ocr::read_screen_fhd(&frame_fhd)
            } else if use_hd {
                ocr::read_screen_hd(&frame_hd)
            } else {
                ocr::read_screen(&frame)
            };
            last_sc = if use_fhd {
                scene::analyze_fhd(&frame_fhd)
            } else if use_hd {
                scene::analyze_hd(&frame_hd)
            } else {
                scene::analyze(&frame)
            };
            if last_ui.screen == ocr::UiScreen::ShrineMenu {
                last_shrine_menu_ms = Some(t_ms);
            }
            // ep281: the BFS behind-heels shrine skip is valid only in the 12 s post-Rest
            // window; outside it the close shrine must stay a target (5 charts planned nothing).
            let skip_behind_shrine = last_shrine_menu_ms.is_some_and(|s| t_ms < s + 12_000);
            if last_ui.screen == ocr::UiScreen::MapChart {
                if map_zoomed_ms.is_some_and(|zm| t_ms >= zm + 350) {
                    map_plan = Some(if use_fhd {
                        map_nav::plan_fhd_with(&frame_fhd, skip_behind_shrine)
                    } else if use_hd {
                        map_nav::plan_hd_with(&frame_hd, skip_behind_shrine)
                    } else {
                        map_nav::plan_with(&frame, skip_behind_shrine)
                    });
                }
            }
        }
        if !dry_run {
            // Feed zero-NN OCR screen/prompt accuracy directly into policy state (0 B in policy.rs).
            s.menu = last_ui.screen == ocr::UiScreen::ShrineMenu;
            if last_ui.screen == ocr::UiScreen::MapChart {
                s.map_open = true;
            }
            match last_ui.prompt {
                ocr::PromptKind::OfferIncense => { s.prompt = true; s.pl = true; }
                ocr::PromptKind::Gather => { s.prompt = true; s.pl = false; }
                ocr::PromptKind::Other | ocr::PromptKind::None => { s.prompt = false; s.pl = false; }
            }
            let mut best_s = 2usize;
            for i in 0..5 {
                if last_sc.sector_open[i] > last_sc.sector_open[best_s] { best_s = i; }
            }
            s.trail_dir = if last_sc.sector_open[best_s] >= last_sc.sector_open[2] + 30 {
                if best_s < 2 { -1 } else if best_s > 2 { 1 } else { 0 }
            } else {
                0
            };
        }
        let mut zoom_map = false;
        if s.map_open && !map_seen {
            map_seen = true;
            map_dumps += 1;
            if let Some(p) = &dump_path { dump_frame_active(&format!("{p}.map{map_dumps}.ppm"), &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
            zoom_map = true;
        } else if !s.map_open {
            map_seen = false;
            map_zoomed_ms = None;
        }
        let in_combat = s.boss_hp > 0.05 || (s.threat > 0.25 && last_sc.horizon_err != 1);
        let orb_cmd = if !dry_run && !observe {
            orb.update(t_ms, ticks, in_combat, s.world_flow, last_ui, last_sc, map_plan)
        } else {
            orbit::OrbitCmd::PassThrough
        };
        let mut act = match orb_cmd {
            orbit::OrbitCmd::ForceInteract => Act::Interact,
            orbit::OrbitCmd::OverrideIdle
            | orbit::OrbitCmd::ClosePauseMenu
            | orbit::OrbitCmd::StopAndWait
            | orbit::OrbitCmd::YawStep(_)
            | orbit::OrbitCmd::PitchStep(_) => Act::Idle,
            orbit::OrbitCmd::PassThrough => policy::step(s, t_ms, &mut mem),
        };
        let vp_us = p0.elapsed().as_micros().min(u32::MAX as u128) as u32;
        total_us += vp_us as u128;
        lat_ring[(ticks as usize) & 1023] = vp_us;
        if vp_us > max_us { max_us = vp_us; }

        if !dry_run && ticks > 0 && cap_ms > 150 {
            stale_frames += 1;
            if matches!(act, Act::Light | Act::Heavy | Act::Heal | Act::Fwd | Act::AimL | Act::AimR | Act::Sprint | Act::Left | Act::Right | Act::Jump | Act::Map | Act::Back) {
                act = Act::Idle;
            }
        }
        if s.menu && ticks.saturating_sub(last_menu_dump) >= 120 {
            last_menu_dump = ticks;
            menu_dumps += 1;
            if let Some(p) = &dump_path { dump_frame_active(&format!("{p}.menu{menu_dumps}.ppm"), &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
        }
        if s.hp > 0.03 && s.hp < 0.25 && ticks.saturating_sub(last_lowhp_dump) >= 120 {
            last_lowhp_dump = ticks;
            lowhp_dumps += 1;
            if let Some(p) = &dump_path { dump_frame_active(&format!("{p}.lowhp{lowhp_dumps}.ppm"), &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
        }
        // ep279: capture the frame whenever the OCR reports PauseMenu (ep277 tick 5326 and
        // ep279 tick 3622 both sent Esc, the latter 0.6 s before a map plan — likely the dark
        // map-close transition). Needed to tell a real pause menu from a transition FP.
        if last_ui.screen == ocr::UiScreen::PauseMenu && ticks.saturating_sub(last_pause_dump) >= 60 {
            last_pause_dump = ticks;
            pause_dumps += 1;
            eprintln!("[pause_dump] tick={ticks} frame=pause{pause_dumps}");
            if let Some(p) = &dump_path { dump_frame_active(&format!("{p}.pause{pause_dumps}.ppm"), &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
        }
        if s.prompt && ticks.saturating_sub(last_prompt_dump) >= 60 {
            last_prompt_dump = ticks;
            prompt_dumps += 1;
            if let Some((kx, ky)) = micro_vis::find_prompt_keycap(&frame) {
                let (cls, sc) = micro_vis::score_prompt_64x24(&frame, kx, ky);
                eprintln!("[shadow_micro] tick={ticks} pred={} scores=[{:.1},{:.1},{:.1}] shrine={}", micro_vis::MICRO_CLASSES[cls], sc[0], sc[1], sc[2], s.pl as u8);
            }
            if let Some(p) = &dump_path { dump_frame_active(&format!("{p}.prompt{prompt_dumps}.ppm"), &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
        }
        if matches!(act, Act::Left | Act::Right | Act::Back | Act::Jump | Act::Map) && ticks.saturating_sub(last_esc_dump) >= 60 {
            last_esc_dump = ticks;
            esc_dumps += 1;
            if let Some(p) = &dump_path { dump_frame_active(&format!("{p}.esc{esc_dumps}.ppm"), &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
        }
        if observe {
            if ticks > 0 && ticks % 1800 == 0 {
                if let Some(p) = &dump_path { dump_ppm(&format!("{p}.t{ticks}.ppm"), &frame); }
            }
            if ticks % 180 == 0 {
                let cv = corridor::scan(&frame);
                eprintln!(
                    "[observe] tick={ticks} hp={:.2} bhp={:.2} flow={:.2} cx={:.2} os={} ph={} hz={:?} map={} pr={} menu={} bot_act={act:?}",
                    s.hp, s.boss_hp, s.world_flow, cv.center_x, corridor::open_score(cv), corridor::pitch_hint(&frame),
                    cv.hazard, s.map_open as u8, s.prompt as u8, s.menu as u8
                );
            }
        } else {
            match orb_cmd {
                orbit::OrbitCmd::StopAndWait => backend.stop_moving(),
                orbit::OrbitCmd::ClosePauseMenu => backend.tap_esc(),
                orbit::OrbitCmd::YawStep(dx) => backend.yaw_step(dx),
                orbit::OrbitCmd::PitchStep(dy) => backend.pitch_step(dy),
                orbit::OrbitCmd::OverrideIdle => {}
                orbit::OrbitCmd::ForceInteract => {
                    backend.stop_moving();
                    backend.send(Act::Interact);
                }
                orbit::OrbitCmd::PassThrough => backend.send(act),
            }
            if zoom_map {
                backend.map_zoom_center();
                map_zoomed_ms = Some(t_ms);
            }
        }
        if ticks % 4 == 0 && (ticks % 240 == 0 || (matches!(act, Act::Left | Act::Right | Act::Jump | Act::Back) && ticks.saturating_sub(last_corridor_log) >= 60)) {
            last_corridor_log = ticks;
            let cv = corridor::scan(&frame);
            eprintln!("[shadow_corridor] tick={ticks} v={} sw={} inl={} cx={:.2} slp={:.2} hz={:?}@{} sf={:?} os={} ph={} act={act:?}", cv.valid as u8, cv.single_wall as u8, cv.inliers, cv.center_x, cv.slope, cv.hazard, cv.hazard_row, cv.surface, corridor::open_score(cv), corridor::pitch_hint(&frame));
        }

        if ticks > 0 {
            if prev_hp > 0.05 && s.hp > 0.05 && s.hp < prev_hp { dmg_taken += prev_hp - s.hp; }
            if s.boss_hp < prev_boss { dmg_dealt += prev_boss - s.boss_hp; }
        }
        prev_hp = s.hp; prev_boss = s.boss_hp;
        acts[act as usize] += 1;
        if let Some(f) = &mut trace {
            let dot = if s.has_dot { s.dot_x } else { f32::NAN };
            writeln!(f, "{t_ms},{:.3},{:.3},{},{:.3},{:.3},{:.3},{:.2},{},{},{},{},{},{act:?}", s.hp, s.stamina, s.focus, s.boss_hp, s.threat, s.world_flow, dot, s.prompt as u8, s.map_open as u8, s.map_turn, s.trail_dir, s.top_lock as u8).ok();
        }
        ticks += 1;
        if dry_run && s.boss_hp <= 0.01 { break; }
        if !dry_run && !use_stdin {
            if let Some(rem) = period.checked_sub(tick_start.elapsed()) { thread::sleep(rem); }
        }
    }

    if ticks > 5 {
        if let Some(p) = &dump_path { dump_frame_active(&format!("{p}.end.ppm"), &frame, &frame_hd, &frame_fhd, use_hd, use_fhd); }
    }
    let avg_us = total_us.checked_div(ticks as u128).unwrap_or(0);
    let lat_n = (ticks as usize).min(lat_ring.len());
    let (p50_us, p99_us) = percentiles(&mut lat_ring[..lat_n]);
    println!("=== HL Scoreboard ===");
    println!("policy_bytes={POLICY_BYTES} ticks={ticks} avg_vision_policy_us={avg_us} p50_us={p50_us} p99_us={p99_us} max_us={max_us} stale_frames={stale_frames}");
    println!("boss_dmg_dealt={dmg_dealt:.2} player_dmg_taken={dmg_taken:.2} end_hp={prev_hp:.2} end_boss_hp={prev_boss:.2}");
    println!("odom: end_pos=({:.1}, {:.1}) yaw={}deg", mem.x, mem.y, mem.a);
    println!("acts: Idle={} Light={} Heavy={} Dodge={} Heal={} Immob={} Cloud={} Lock={} Sweep={} Fwd={} Grab={} AimL={} AimR={} Run={} L={} R={} Jmp={} Map={} Back={}",
        acts[0], acts[1], acts[2], acts[3], acts[4], acts[5], acts[6], acts[7], acts[8], acts[9], acts[10], acts[11], acts[12], acts[13], acts[14], acts[15], acts[16], acts[17], acts[18]);
}

fn arg_val(args: &[String], key: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == key).map(|w| w[1].clone())
}

fn percentiles(samples: &mut [u32]) -> (u32, u32) {
    if samples.is_empty() { return (0, 0); }
    samples.sort_unstable();
    let p50 = samples[samples.len() / 2];
    let p99 = samples[(samples.len() - 1) * 99 / 100];
    (p50, p99)
}

fn load_ppm_bgra(path: &std::path::Path) -> Option<Vec<u8>> {
    let data = fs::read(path).ok()?;
    if !data.starts_with(b"P6") { return None; }
    let mut i = 2usize;
    let mut toks = [0usize; 3];
    let mut tn = 0usize;
    while tn < 3 && i < data.len() {
        while i < data.len() && data[i].is_ascii_whitespace() { i += 1; }
        if i < data.len() && data[i] == b'#' {
            while i < data.len() && data[i] != b'\n' { i += 1; }
            continue;
        }
        let s = i;
        while i < data.len() && !data[i].is_ascii_whitespace() { i += 1; }
        toks[tn] = std::str::from_utf8(&data[s..i]).ok()?.parse().ok()?;
        tn += 1;
    }
    if tn < 3 || toks[0] != W || toks[1] != H || toks[2] != 255 { return None; }
    if i < data.len() && data[i].is_ascii_whitespace() { i += 1; }
    let rgb = &data[i..];
    if rgb.len() < W * H * 3 { return None; }
    let mut bgra = Vec::with_capacity(W * H * 4);
    for px in rgb[..W * H * 3].chunks_exact(3) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    Some(bgra)
}

fn bench_vision(dir: &str) {
    let mut paths: Vec<std::path::PathBuf> = fs::read_dir(dir)
        .expect("read bench dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("ppm"))
        .collect();
    paths.sort();
    let (mut n, mut ocr_us, mut scene_us, mut map_us, mut map_n) = (0u64, 0u128, 0u128, 0u128, 0u64);
    for p in paths {
        let Some(bgra) = load_ppm_bgra(&p) else { continue; };
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("?");
        let t0 = Instant::now();
        let ui = ocr::read_screen(&bgra);
        let d_ocr = t0.elapsed().as_micros();
        ocr_us += d_ocr;

        if ui.screen == ocr::UiScreen::MapChart {
            let t2 = Instant::now();
            let mp = map_nav::plan(&bgra);
            let d_map = t2.elapsed().as_micros();
            map_us += d_map;
            map_n += 1;
            println!(
                "{name:28} ui={:?} hash={:#018x} | MAP v={} pos=({},{}) hdg={}deg tgt={:?} turn={}deg dist={} shrines={} | ocr={}us map={}us",
                ui.screen, ui.title_hash, mp.valid as u8, mp.player_x, mp.player_y, mp.heading_deg,
                mp.target_kind, mp.target_turn_deg, mp.target_dist_px, mp.shrine_count, d_ocr, d_map
            );
        } else {
            let t1 = Instant::now();
            let sc = scene::analyze(&bgra);
            let (uig_c, _uig_s, uig_conf) = micro_vis::score_ui_gate(&bgra);
            let d_sc = t1.elapsed().as_micros();
            scene_us += d_sc;
            println!(
                "{name:28} ui={:?} prompt={:?}({},{},sc={}) hash={:#018x} | SCENE luma={} blk={} hor={} best_x={:.2} sec={:?} rc={} wc={} uig={}({}) shrine={}({:.2},c={}) exit={}({:.2}) | ocr={}us sc={}us",
                ui.screen, ui.prompt, ui.prompt_x, ui.prompt_y, ui.prompt_score, ui.title_hash,
                sc.avg_luma, sc.blocked_ahead as u8, sc.horizon_err, sc.best_path_x, sc.sector_open,
                sc.road_conf, sc.wall_conf, micro_vis::UIGATE_CLASSES[uig_c], uig_conf,
                sc.shrine_visible as u8, sc.shrine_x, sc.shrine_conf, sc.cave_exit_visible as u8, sc.cave_exit_x,
                d_ocr, d_sc
            );
        }
        n += 1;
    }
    println!(
        "=== BENCH SUMMARY: n={n} avg_ocr={}us avg_scene={}us avg_map={}us (maps={map_n}) ===",
        ocr_us.checked_div(n as u128).unwrap_or(0),
        scene_us.checked_div((n - map_n) as u128).unwrap_or(0),
        map_us.checked_div(map_n as u128).unwrap_or(0),
    );
}

fn downsample_2x2(hd: &[u8], lo: &mut [u8]) {
    for y in 0..H {
        let r0 = (y * 2) * ocr::HD_W * 4;
        let r1 = (y * 2 + 1) * ocr::HD_W * 4;
        let dst_row = y * W * 4;
        for x in 0..W {
            let s0 = r0 + x * 8;
            let s1 = r1 + x * 8;
            let d = dst_row + x * 4;
            for c in 0..4 {
                lo[d + c] = ((hd[s0 + c] as u16 + hd[s0 + 4 + c] as u16 + hd[s1 + c] as u16 + hd[s1 + 4 + c] as u16) >> 2) as u8;
            }
        }
    }
}

fn downsample_3x3(fhd: &[u8], lo: &mut [u8]) {
    for y in 0..H {
        let r0 = (y * 3) * ocr::FHD_W * 4;
        let r2 = (y * 3 + 2) * ocr::FHD_W * 4;
        let dst_row = y * W * 4;
        for x in 0..W {
            let s0 = r0 + x * 12;
            let s2 = r2 + x * 12;
            let d = dst_row + x * 4;
            for c in 0..4 {
                lo[d + c] = ((fhd[s0 + c] as u16 + fhd[s0 + 8 + c] as u16 + fhd[s2 + c] as u16 + fhd[s2 + 8 + c] as u16) >> 2) as u8;
            }
        }
    }
}

fn dump_frame_active(path: &str, lo: &[u8], hd: &[u8], fhd: &[u8], use_hd: bool, use_fhd: bool) {
    if use_fhd && fhd.len() >= ocr::FHD_W * ocr::FHD_H * 4 {
        dump_ppm_wh(path, fhd, ocr::FHD_W, ocr::FHD_H);
    } else if use_hd && hd.len() >= ocr::HD_W * ocr::HD_H * 4 {
        dump_ppm_wh(path, hd, ocr::HD_W, ocr::HD_H);
    } else {
        dump_ppm_wh(path, lo, W, H);
    }
}

fn dump_ppm(path: &str, bgra: &[u8]) {
    dump_ppm_wh(path, bgra, W, H);
}

fn dump_ppm_wh(path: &str, bgra: &[u8], w: usize, h: usize) {
    let mut f = fs::File::create(path).expect("create dump frame");
    write!(f, "P6\n{w} {h}\n255\n").ok();
    let (mut min_l, mut max_l, mut sum_l) = (255u32, 0u32, 0u64);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for px in bgra[..w * h * 4].chunks_exact(4) {
        let (b, g, r) = (px[0], px[1], px[2]);
        let l = (r as u32 + g as u32 + b as u32) / 3;
        min_l = min_l.min(l); max_l = max_l.max(l); sum_l += l as u64;
        rgb.extend_from_slice(&[r, g, b]);
    }
    f.write_all(&rgb).ok();
    let avg_l = sum_l / (w * h) as u64;
    eprintln!("dumped frame -> {path} ({w}x{h} luma min={min_l} avg={avg_l} max={max_l})");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dry_run_defeats_sim_boss_with_minimal_damage() {
        let (mut b, mut v, mut m, mut buf) = (SimBackend::new(), Vision::new(), Mem::default(), vec![0u8; W * H * 4]);
        let mut s = vision::State::default();
        for tick in 0..600u64 {
            b.capture(&mut buf);
            s = v.extract(&buf);
            b.send(policy::step(s, tick * 33, &mut m));
            if s.boss_hp <= 0.01 { break; }
        }
        assert!(s.boss_hp <= 0.01, "expected boss defeated, remaining hp={}", s.boss_hp);
        assert!(s.hp > 0.5, "expected player healthy, remaining hp={}", s.hp);
    }

    #[test]
    fn percentiles_handles_empty_and_sorted() {
        assert_eq!(percentiles(&mut []), (0, 0));
        let mut s = [100u32, 10, 50, 20, 90, 30, 80, 40, 70, 60];
        assert_eq!(percentiles(&mut s), (60, 90));
    }

    #[test]
    fn combat_heal_waits_for_the_attack_window_before_drinking() {
        // ep157: a Heal pressed 281 ms after a Light was swallowed while the
        // attack action window (m.q) was still open. In combat with a gourd the
        // bot must hold off attacking and wait for m.q to clear before drinking.
        let attack = vision::State {
            hp: 0.30, stamina: 1.0, boss_hp: 0.5, threat: 0.02,
            gourd: false, no_mana: true, ..Default::default()
        };
        let mut m = Mem::default();
        let mut t = 0u64;
        let mut light_t = None;
        for _ in 0..50 {
            if policy::step(attack, t, &mut m) == policy::Act::Light { light_t = Some(t); break; }
            t += 17;
        }
        let lt = light_t.expect("a low-HP combat state without a gourd should attack");
        let drinkable = vision::State {
            hp: 0.30, stamina: 1.0, boss_hp: 0.5, threat: 0.02,
            gourd: true, no_mana: true, ..Default::default()
        };
        assert_eq!(policy::step(drinkable, lt + 300, &mut m), policy::Act::Idle,
            "while the attack window is open the bot must wait, not re-attack or drink");
        assert_eq!(policy::step(drinkable, lt + 560, &mut m), policy::Act::Heal,
            "after the attack window closes the bot should start the drink");
    }

    #[test]
    fn heal_rejects_hud_fade_in_ramp_and_triggers_on_steady_or_dropping_low_hp() {
        let mut m = Mem::default();
        for (i, &hp) in [0.0f32, 0.055, 0.064, 0.092, 0.202, 0.972].iter().enumerate() {
            let s = vision::State { hp, stamina: 0.5, gourd: true, ..Default::default() };
            assert_ne!(policy::step(s, i as u64 * 400, &mut m), policy::Act::Heal, "fade-in step {i} hp={hp}");
        }

        let mut m = Mem::default();
        let low = vision::State { hp: 0.25, stamina: 0.5, gourd: true, ..Default::default() };
        assert_ne!(policy::step(low, 0, &mut m), policy::Act::Heal);
        assert_eq!(policy::step(low, 400, &mut m), policy::Act::Heal);

        let mut m = Mem::default();
        policy::step(vision::State { hp: 0.40, stamina: 0.5, gourd: true, ..Default::default() }, 0, &mut m);
        let drop = vision::State { hp: 0.38, stamina: 0.5, gourd: true, ..Default::default() };
        assert_eq!(policy::step(drop, 400, &mut m), policy::Act::Heal);
    }

    #[test]
    fn exhausted_low_hp_still_heals() {
        // ep179: after dodging hard the bot's stamina was 0.000 while HP was
        // 0.339; the heal gate `stamina > 0.05` delayed the drink 218 ms (120.636
        // -> 120.854), after which the boss hit interrupted it and the bot died
        // shortly after. Drinking does not require stamina, so an exhausted bot
        // at low HP with a gourd sip must still press Heal.
        let s = vision::State { hp: 0.30, stamina: 0.0, gourd: true, no_mana: true, ..Default::default() };
        let mut m = Mem::default();
        let _ = policy::step(s, 0, &mut m);
        assert_eq!(policy::step(s, 400, &mut m), policy::Act::Heal,
            "an exhausted low-HP gourd holder must still heal");
    }

    #[test]
    fn gourd_charge_is_conserved_above_forty_percent() {
        let mut m = Mem::default();
        let high = vision::State { hp: 0.43, stamina: 1.0, gourd: true, ..Default::default() };
        let _ = policy::step(high, 0, &mut m);
        assert_ne!(policy::step(high, 400, &mut m), policy::Act::Heal,
            "should not drink at 43% HP; that gourd charge is better saved");
        let mut m = Mem::default();
        let low = vision::State { hp: 0.35, stamina: 1.0, gourd: true, ..Default::default() };
        let _ = policy::step(low, 0, &mut m);
        assert_eq!(policy::step(low, 400, &mut m), policy::Act::Heal,
            "should still drink at 35% HP");
    }

    #[test]
    fn post_heal_guard_waits_for_the_slow_gourd_drink() {
        let mut m = Mem::default();
        let low = vision::State { hp: 0.30, stamina: 1.0, no_mana: true, gourd: true, ..Default::default() };
        let _ = policy::step(low, 0, &mut m);
        assert_eq!(policy::step(low, 400, &mut m), policy::Act::Heal);
        assert_eq!(policy::step(low, 1400, &mut m), policy::Act::Idle,
            "must keep drinking past the old 900 ms guard; live gourd heals rose 1.8-3.3 s after the press");
    }

    #[test]
    fn swallowed_heal_press_retries_quickly_when_gourd_level_unchanged() {
        let mut m = Mem::default();
        let s = vision::State { hp: 0.30, stamina: 1.0, no_mana: true, gourd: true, gourd_lvl: 50, ..Default::default() };
        let _ = policy::step(s, 0, &mut m);
        assert_eq!(policy::step(s, 400, &mut m), policy::Act::Heal);
        let mut retry = None;
        for k in 0..60u64 {
            let tt = 2900 + k * 17;
            if policy::step(s, tt, &mut m) == policy::Act::Heal { retry = Some(tt); break; }
        }
        assert!(matches!(retry, Some(tt) if tt <= 3600),
            "a swallowed press (gourd level unchanged) should retry quickly, got {retry:?}");
    }

    #[test]
    fn consumed_gourd_sip_delays_the_next_heal() {
        let mut m = Mem::default();
        let press = vision::State { hp: 0.30, stamina: 1.0, no_mana: true, gourd: true, gourd_lvl: 50, ..Default::default() };
        let _ = policy::step(press, 0, &mut m);
        assert_eq!(policy::step(press, 400, &mut m), policy::Act::Heal);
        let after = vision::State { hp: 0.30, stamina: 1.0, no_mana: true, gourd: true, gourd_lvl: 42, ..Default::default() };
        let mut heals = 0;
        for k in 0..160u64 {
            let tt = 2900 + k * 17;
            if policy::step(after, tt, &mut m) == policy::Act::Heal { heals += 1; }
        }
        assert_eq!(heals, 0, "a consumed sip should delay another Heal while the HP bar catches up");
    }

    #[test]
    fn immobilize_is_reserved_for_healing_while_the_gourd_has_a_sip() {
        // ep158: the bot spent Immobilize offensively at 52% HP (74.68 s), then
        // had no stun for the low-HP drinks and died. With a gourd sip available
        // keep Immobilize for the heal; only use it offensively when the gourd is
        // empty (the eval's gourd=false state stays unchanged).
        let with_sip = vision::State {
            hp: 1.0, stamina: 1.0, boss_hp: 0.5, threat: 0.02,
            gourd: true, no_mana: false, ..Default::default()
        };
        let mut m = Mem::default();
        let mut cast_with_sip = false;
        for tick in 0..300u64 {
            if policy::step(with_sip, tick * 16, &mut m) == policy::Act::Immob { cast_with_sip = true; break; }
        }
        assert!(!cast_with_sip, "with a gourd sip the offensive Immobilize must be reserved");
        let no_sip = vision::State {
            hp: 1.0, stamina: 1.0, boss_hp: 0.5, threat: 0.02,
            gourd: false, no_mana: false, ..Default::default()
        };
        let mut m2 = Mem::default();
        let mut cast_no_sip = false;
        for tick in 0..300u64 {
            if policy::step(no_sip, tick * 16, &mut m2) == policy::Act::Immob { cast_no_sip = true; break; }
        }
        assert!(cast_no_sip, "an empty gourd still uses the offensive Immobilize");
    }

    #[test]
    fn low_hp_casts_immobilize_before_drinking() {
        let mut m = Mem::default();
        let s = vision::State { hp: 0.30, stamina: 1.0, focus: 0, boss_hp: 0.5, threat: 0.02, world_flow: 0.0, gourd: true, ..Default::default() };
        let (mut io, mut ih) = (None, None);
        for tick in 0..200u64 {
            let a = policy::step(s, tick * 16, &mut m);
            if a == policy::Act::Immob && io.is_none() { io = Some(tick); }
            if a == policy::Act::Heal && ih.is_none() { ih = Some(tick); }
        }
        assert!(io.is_some() && ih.is_some() && io < ih, "expected Immob before Heal: immob={io:?} heal={ih:?}");
    }

    #[test]
    fn low_hp_casts_cloud_step_before_healing_when_immob_on_cooldown() {
        // ep220 #1760: Wukong died mid-sip at 0.248 HP while Immob was on its 35s CD
        // from #1435, with ~60% blue mana and Cloud Step ready. Fall back to Cloud Step
        // before drinking so the decoy absorbs the next swing.
        let mut m = Mem::default();
        let s = vision::State { hp: 0.30, stamina: 1.0, focus: 0, boss_hp: 0.5, threat: 0.02, world_flow: 0.0, gourd: true, ..Default::default() };
        // First low-HP encounter burns Immob and drinks immediately (must NOT waste Cloud!).
        let mut first_cloud = false;
        for tick in 0..120u64 {
            if policy::step(s, tick * 16, &mut m) == policy::Act::Cloud { first_cloud = true; }
        }
        assert!(!first_cloud, "must not waste Cloud Step immediately after Immobilize");
        let healed = vision::State { hp: 0.70, ..s };
        policy::step(healed, 10_500, &mut m);
        // Second encounter 11 s later (Immob still on CD, Cloud Step ready): Cloud -> Heal.
        let (mut ic, mut ih) = (None, None);
        for tick in 0..200u64 {
            let a = policy::step(s, 11_000 + tick * 16, &mut m);
            if a == policy::Act::Cloud && ic.is_none() { ic = Some(tick); }
            if a == policy::Act::Heal && ih.is_none() { ih = Some(tick); }
        }
        assert!(ic.is_some() && ih.is_some() && ic < ih, "expected Cloud before Heal when Immob on CD: cloud={ic:?} heal={ih:?}");
    }

    #[test]
    fn empty_gourd_suppresses_repeated_heal_presses() {
        let mut m = Mem::default();
        let s = vision::State { hp: 0.30, stamina: 1.0, focus: 0, boss_hp: 0.25, threat: 0.02, world_flow: 0.0, ..Default::default() };
        let mut heals = 0;
        for tick in 0..312u64 {
            if policy::step(s, tick * 16, &mut m) == policy::Act::Heal { heals += 1; }
        }
        assert_eq!(heals, 0, "an empty gourd must not press Heal at all, got {heals} in 5s");
    }

    #[test]
    fn wall_occluded_enemy_disengages_and_escapes_instead_of_swinging_forever() {
        let mut m = Mem::default();
        let (mut lights, mut disarmed, mut escaped) = (0u32, false, false);
        for tick in 0..900u64 {
            // Flickering enemy HP bar (visible 40 ticks, occluded 24) must not reset the no-progress counter.
            let boss_hp = if tick % 64 < 40 { 0.25 } else { 0.0 };
            let s = vision::State { hp: 0.95, stamina: 1.0, focus: 0, boss_hp, threat: 0.02, world_flow: 0.0, ..Default::default() };
            let act = policy::step(s, tick * 17, &mut m);
            if disarmed && matches!(act, policy::Act::Back | policy::Act::Jump | policy::Act::Left | policy::Act::Right | policy::Act::Map | policy::Act::Sweep) { escaped = true; }
            if act == policy::Act::Light { lights += 1; }
            if act == policy::Act::Lock && lights >= 12 { disarmed = true; }
        }
        assert!(disarmed, "expected disengage Lock after <=12 no-progress swings (swung {lights})");
        assert!(escaped, "expected an escape action after disengage");
    }

    #[test]
    fn dodge_cooldown_allows_a_hit_reaction_320ms_later() {
        // ep204: the hit at 118.544 s (0.550->0.275) came 344 ms after the 118.200 s Dodge;
        // the old d[1]=t+400 cooldown blocked the hit-reaction dodge (the bot then idled and
        // its 119.047 s heal produced no gain). A 320 ms cooldown permits the follow-up dodge.
        let mut m = Mem::default();
        let threat = vision::State {
            hp: 1.0, stamina: 1.0, threat: 0.30, boss_hp: 0.5, no_mana: true,
            ..Default::default()
        };
        assert_eq!(policy::step(threat, 0, &mut m), policy::Act::Dodge);
        let hit = vision::State {
            hp: 0.70, stamina: 1.0, threat: 0.05, boss_hp: 0.5, no_mana: true,
            ..Default::default()
        };
        assert_eq!(policy::step(hit, 330, &mut m), policy::Act::Dodge,
            "a hit 330 ms after a dodge must still trigger a Dodge");
    }

    #[test]
    fn failed_heal_retries_within_two_seconds() {
        // ep204: the Heal at 119.047 s produced no HP gain and no hit (the R press appears to
        // have been swallowed during hit-stun); the d[0]=t+2500 settle blocked any retry until
        // 121.547 s, and the hit at 121.477 s pushed the next heal to 124.198 s. With
        // d[0]=1500 a no-effect heal is retried ~1.9 s after the attempt instead of 2.5+ s.
        let hurt = vision::State {
            hp: 0.30, stamina: 1.0, gourd: true, gourd_lvl: 50, threat: 0.05,
            no_mana: true, ..Default::default()
        };
        let mut m = Mem::default();
        let mut heals = Vec::new();
        for t in (0..4000u64).step_by(17) {
            if policy::step(hurt, t, &mut m) == policy::Act::Heal {
                heals.push(t);
                if heals.len() == 2 { break; }
            }
        }
        assert!(heals.len() == 2, "a no-effect heal must be retried, heals={heals:?}");
        assert!(heals[1] - heals[0] <= 2100, "the retry must come within ~2 s, got {heals:?}");
    }

    #[test]
    fn heal_does_not_suppress_the_dodge_for_the_whole_settle() {
        // ep204: the Heal action set m.q=t+2500, which blocked the threat engagement and
        // raised the dodge threshold to 0.32 for the whole 2.5 s settle. After the 93.163 s
        // heal the bot's en expired and it did a non-combat Lock at 94.298 s while the enemy
        // attacked; the hit landed at 94.543 s. m.q now only covers the ~0.9 s drink, while
        // d[0]=t+2500 still keeps the bot from attacking during the settle.
        let hurt = vision::State {
            hp: 0.30, stamina: 1.0, gourd: true, gourd_lvl: 50, threat: 0.10,
            no_mana: true, ..Default::default()
        };
        let mut m = Mem::default();
        let _ = policy::step(hurt, 0, &mut m); // primes p = hp (returns Sprint)
        assert_eq!(policy::step(hurt, 400, &mut m), policy::Act::Heal);
        let windup = vision::State {
            hp: 0.30, stamina: 1.0, gourd: true, gourd_lvl: 50, threat: 0.28,
            no_mana: true, ..Default::default()
        };
        // 1 s after the 400 ms heal: inside d[0]=t+2500 (no attack) but past q=t+900.
        assert_eq!(policy::step(windup, 1400, &mut m), policy::Act::Dodge,
            "an enemy windup 1 s after the heal must still trigger a dodge");
    }

    #[test]
    fn short_prompt_resumes_before_the_shrine_settle() {
        // ep202: the gather prompt at 104.745 s cleared in ~0.15 s but the bot waited the
        // 4 s shrine settle (next action 108.745 s). A short label ("Gather") now settles
        // 1.5 s; the long Keeper's Shrine label ("Offer Incense") keeps the 4 s settle.
        let prompt = vision::State {
            hp: 1.0, stamina: 1.0, threat: 0.05, prompt: true, pl: false,
            no_mana: true, ..Default::default()
        };
        let after = vision::State {
            hp: 1.0, stamina: 1.0, threat: 0.05, prompt: false, pl: false,
            no_mana: true, ..Default::default()
        };
        let mut m = Mem::default();
        assert_eq!(policy::step(prompt, 0, &mut m), policy::Act::Interact);
        assert_eq!(policy::step(after, 600, &mut m), policy::Act::Idle, "still settling at 0.6 s");
        assert_ne!(policy::step(after, 1600, &mut m), policy::Act::Idle, "gather settled by 1.6 s");
        // Long shrine label keeps the 4 s settle.
        let shrine = vision::State {
            hp: 1.0, stamina: 1.0, threat: 0.05, prompt: true, pl: true,
            no_mana: true, ..Default::default()
        };
        let mut m2 = Mem::default();
        assert_eq!(policy::step(shrine, 0, &mut m2), policy::Act::Interact);
        assert_eq!(policy::step(after, 1600, &mut m2), policy::Act::Idle, "shrine still settling at 1.6 s");
        assert_ne!(policy::step(after, 4100, &mut m2), policy::Act::Idle, "shrine settle ended by 4.1 s");
    }

    #[test]
    fn loot_dot_is_approached_during_mild_ambient_threat() {
        // ep184: a loot dot stayed visible for seconds while the bot idled. The
        // ambient threat (0.22-0.26) engaged the bot (en) and the post-engagement
        // wind-down skipped the dot branch (!en). With no enemy bar
        // (boss_hp<=0.05) and mild threat (<0.30), the dot must still be approached;
        // the 0.38 ambush used by the eval's Loot Hunter still goes through the dodge.
        let s = vision::State {
            hp: 0.9, stamina: 1.0, threat: 0.24, has_dot: true, dot_x: 0.10,
            world_flow: 0.18, ..Default::default()
        };
        let mut m = Mem::default();
        assert_eq!(policy::step(s, 0, &mut m), policy::Act::Fwd,
            "first sight of a centered dot should be approached");
        assert_eq!(policy::step(s, 400, &mut m), policy::Act::Fwd,
            "the dot must still be approached while en from mild ambient threat");
        let ambush = vision::State { threat: 0.38, ..s };
        assert_eq!(policy::step(ambush, 800, &mut m), policy::Act::Dodge,
            "a 0.38 ambush must still trigger the dodge, not loot");
    }

    #[test]
    fn slow_camera_dot_aim_gets_a_fourth_step_before_the_forced_forward() {
        // ep210: dot_x -0.66 with a 0.14/step camera; 3 AimLs only reached -0.24 and the
        // old m.an>=3 cap forced an off-center Fwd. A 4th aim centers it (-0.10) before
        // the Fwd; the eval Loot Hunter loot score improved 0.943 -> 0.945.
        let mut m = Mem::default();
        let mut dot = -0.66f32;
        let mut aims = 0u32;
        let mut fwd_dot = None;
        for t in (0..2400u64).step_by(17) {
            let s = vision::State {
                hp: 1.0, stamina: 1.0, threat: 0.05, has_dot: true, dot_x: dot,
                world_flow: 0.1, no_mana: true, ..Default::default()
            };
            match policy::step(s, t, &mut m) {
                policy::Act::AimL => { dot += 0.14; aims += 1; }
                policy::Act::AimR => { dot -= 0.14; aims += 1; }
                policy::Act::Fwd => { fwd_dot = Some(dot); break; }
                _ => {}
            }
        }
        assert_eq!(aims, 4, "a 0.14/step aim must get 4 steps before the forced Fwd");
        let d = fwd_dot.expect("the dot must be approached");
        assert!(d.abs() <= 0.18, "the Fwd must be centered, got dot_x {d}");
    }

    #[test]
    fn non_progressing_loot_dot_is_given_up() {
        // ep193 (29.4-30.5 s) and ep190 (89.5-91.5 s): dot_x stayed at 0.04 with
        // flow 0.000 on every Fwd and no gather. The reachable ep190 dot changed
        // dot_x (0.01 -> 0.09 -> 0.12) before gathering. A dot still within 0.02
        // of its first-Fwd offset after 3 Fwds while the flow is low is given up.
        let dot = vision::State {
            hp: 1.0, stamina: 1.0, has_dot: true, dot_x: 0.04, threat: 0.05,
            ..Default::default()
        };
        let mut m = Mem::default();
        let mut t = 0u64;
        let mut fwds = 0;
        for _ in 0..250 {
            let a = policy::step(dot, t, &mut m);
            t += 17;
            if a == policy::Act::Fwd { fwds += 1; }
        }
        assert_eq!(fwds, 3, "constant-offset dot must be given up after 3 Fwds, got {fwds}");
        // A progressing dot (offset changes with each Fwd) is not given up early.
        let mut m = Mem::default();
        let mut t = 0u64;
        let mut fwds = 0;
        let mut dx = 0.01f32;
        for _ in 0..400 {
            let s = vision::State {
                hp: 1.0, stamina: 1.0, has_dot: true, dot_x: dx, threat: 0.05,
                ..Default::default()
            };
            let a = policy::step(s, t, &mut m);
            t += 17;
            if a == policy::Act::Fwd { fwds += 1; dx += 0.06; }
        }
        assert!(fwds >= 4, "a progressing dot must not be given up, got {fwds} Fwds");
    }

    #[test]
    fn loot_dot_is_not_chased_under_heavy_threat() {
        // ep199: the bot aimed twice at a white glint on its own model (dot_x -0.31)
        // while an enemy was winding up (raw threat 0.61-0.70). The dot branch used the
        // action-gated th, which is suppressed to 0 right after AimL, so th<0.30 let
        // the approach continue. The branch now requires the raw threat < 0.30.
        let heavy = vision::State {
            hp: 1.0, stamina: 1.0, threat: 0.60, has_dot: true, dot_x: -0.31,
            no_mana: true, ..Default::default()
        };
        let mut m = Mem::default();
        let mut t = 0u64;
        let mut chased = false;
        let mut dodged = false;
        for _ in 0..40 {
            let a = policy::step(heavy, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::AimL | policy::Act::AimR) { chased = true; break; }
            if a == policy::Act::Dodge { dodged = true; }
        }
        assert!(!chased, "must not aim at a loot dot while raw threat is high");
        assert!(dodged, "high threat must be answered with a Dodge, not a loot approach");
        // Mild ambient threat (ep184: 0.22-0.26) must still allow the approach.
        let mild = vision::State {
            hp: 1.0, stamina: 1.0, threat: 0.24, has_dot: true, dot_x: 0.10,
            no_mana: true, ..Default::default()
        };
        let mut m2 = Mem::default();
        let mut t2 = 0u64;
        let mut saw = false;
        for _ in 0..40 {
            let a = policy::step(mild, t2, &mut m2);
            t2 += 17;
            if matches!(a, policy::Act::AimL | policy::Act::AimR | policy::Act::Fwd) { saw = true; break; }
        }
        assert!(saw, "mild ambient threat must still allow the loot approach");
    }

    #[test]
    fn loot_dot_is_not_approached_during_the_post_combat_disengage() {
        // ep191: after 12 attacks the bot disengages (z>=12 sets wd=t+6000, e=0);
        // during that 6 s en is false, so the dot branch ran while an enemy was
        // still there (dot AimR x2, camera lock-on kept dot_x at 0.26). Gate the
        // dot branch on t>=m.wd; the normal loot path (ep184/190, wd=0) is untouched.
        let mut m = Mem::default();
        let attack = vision::State {
            hp: 0.8, stamina: 1.0, threat: 0.23, no_mana: true, ..Default::default()
        };
        let mut t = 0u64;
        let mut attacks = 0u32;
        let mut disengaged = false;
        for _ in 0..2000 {
            let a = policy::step(attack, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::Light | policy::Act::Heavy) { attacks += 1; }
            if a == policy::Act::Lock && attacks >= 12 { disengaged = true; break; }
        }
        assert!(disengaged, "expected the 12-attack disengage Lock (attacks={attacks})");
        let dot = vision::State {
            hp: 0.8, stamina: 1.0, threat: 0.10, has_dot: true, dot_x: 0.0,
            world_flow: 0.1, no_mana: true, ..Default::default()
        };
        let mut saw_dot = false;
        for _ in 0..30 {
            let a = policy::step(dot, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::Fwd | policy::Act::AimL | policy::Act::AimR) { saw_dot = true; }
        }
        assert!(!saw_dot, "must not chase a loot dot during the post-combat disengage");
        t += 6100;
        let mut saw_after = false;
        for _ in 0..60 {
            let a = policy::step(dot, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::Fwd | policy::Act::AimL | policy::Act::AimR) { saw_after = true; break; }
        }
        assert!(saw_after, "after the disengage window the dot should be approached");
    }

    #[test]
    fn healthy_forward_run_micro_steers_without_turning_ninety_degrees() {
        let mut m = Mem::default();
        let s = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.30, ..Default::default() };
        let (mut steered, mut rotated) = (0u32, false);
        for tick in 0..2000u64 {
            let act = policy::step(s, tick * 17, &mut m);
            if act == policy::Act::AimR { steered += 1; }
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Jump | policy::Act::Map | policy::Act::Sweep) {
                rotated = true;
            }
        }
        assert!(steered >= 2, "healthy off-center straight run must keep making small steering corrections, got {steered}");
        assert!(!rotated, "healthy forward motion must not trigger a 45/90/120-degree escape turn");
    }

    #[test]
    fn intermittent_forward_flow_does_not_trigger_rotation() {
        let mut m = Mem::default();
        let (mut rotated, mut sprinted) = (false, 0u32);
        for tick in 0..2000u64 {
            let s = vision::State {
                hp: 1.0, stamina: 1.0, world_flow: if tick % 8 < 4 { 0.32 } else { 0.0 },
                ..Default::default()
            };
            let act = policy::step(s, tick * 17, &mut m);
            if act == policy::Act::Sprint { sprinted += 1; }
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Jump | policy::Act::Map | policy::Act::Sweep) {
                rotated = true;
            }
        }
        assert!(sprinted >= 2, "expected continued forward runs, got {sprinted}");
        assert!(!rotated, "intermittent forward-flow peaks must not be treated as a blocked path");
    }

    #[test]
    fn flickering_unclosable_menu_is_ignored_instead_of_heavy_spam() {
        let mut m = Mem::default();
        let (mut heavies, mut sprinted) = (0u32, false);
        for tick in 0..300u64 {
            let s = vision::State { hp: 1.0, stamina: 1.0, menu: tick % 10 != 0, ..Default::default() };
            let act = policy::step(s, tick * 17, &mut m);
            if act == policy::Act::Heavy { heavies += 1; }
            if act == policy::Act::Sprint { sprinted = true; }
        }
        assert!(heavies <= 1, "unclosable menu must not keep right-clicking forever, got {heavies}");
        assert!(sprinted, "navigation must resume after the menu close attempts time out");
    }

    #[test]
    fn side_open_blocked_lane_reacts_after_one_sprint_window() {
        let mut m = Mem::default();
        let s = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut first_jump = None;
        for tick in 0..200u64 {
            if policy::step(s, tick * 17, &mut m) == policy::Act::Jump {
                first_jump = Some(tick * 17);
                break;
            }
        }
        assert!(matches!(first_jump, Some(t) if t <= 500),
            "a blocked side-open lane should try a jump after one Sprint window, got {first_jump:?}");
    }

    #[test]
    fn engagement_clears_stale_pan_guard_for_prompt_dodge() {
        let mut m = Mem::default();
        let nav = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut jump_at = None;
        for tick in 0..200u64 {
            if policy::step(nav, tick * 17, &mut m) == policy::Act::Jump {
                jump_at = Some(tick * 17);
                break;
            }
        }
        let jt = jump_at.expect("stall should arm the pan guard");
        let threat = vision::State { hp: 1.0, stamina: 1.0, threat: 0.45, boss_hp: 0.6, ..Default::default() };
        let first = policy::step(threat, jt + 17, &mut m);
        assert_ne!(first, policy::Act::Dodge, "threat is still suppressed on the tick the guard is cleared");
        assert_eq!(policy::step(threat, jt + 34, &mut m), policy::Act::Dodge,
            "new engagement must clear the stale pan guard and dodge promptly");
    }

    #[test]
    fn low_hp_dodge_waits_for_roll_before_healing_when_gourd_has_a_sip() {
        let mut m = Mem::default();
        let threat = vision::State { hp: 0.30, stamina: 1.0, threat: 0.45, no_mana: true, gourd: true, ..Default::default() };
        assert_eq!(policy::step(threat, 0, &mut m), policy::Act::Dodge);
        let calm = vision::State { hp: 0.30, stamina: 1.0, no_mana: true, gourd: true, ..Default::default() };
        assert_ne!(policy::step(calm, 300, &mut m), policy::Act::Heal,
            "must wait for the dodge roll before pressing Heal");
        assert_ne!(policy::step(calm, 600, &mut m), policy::Act::Heal,
            "ep278: the 600 ms press right after a roll was swallowed; wait past it");
        assert_eq!(policy::step(calm, 900, &mut m), policy::Act::Heal,
            "should press Heal once the roll is over");
        let mut m = Mem::default();
        let empty = vision::State { hp: 0.30, stamina: 1.0, threat: 0.45, no_mana: true, gourd: false, ..Default::default() };
        assert_eq!(policy::step(empty, 0, &mut m), policy::Act::Dodge);
        let calm = vision::State { hp: 0.30, stamina: 1.0, no_mana: true, gourd: false, ..Default::default() };
        assert_ne!(policy::step(calm, 300, &mut m), policy::Act::Idle,
            "without a gourd sip the roll delay is not applied");
    }

    #[test]
    fn center_open_delays_escape_rotation_while_flow_is_low() {
        let mut m = Mem::default();
        let s = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 0, world_flow: 0.0, ..Default::default() };
        let (mut first_jump, mut first_turn) = (None, None);
        for tick in 0..1200u64 {
            let act = policy::step(s, tick * 17, &mut m);
            if act == policy::Act::Jump && first_jump.is_none() { first_jump = Some(tick * 17); }
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Map) {
                first_turn = Some(tick * 17);
                break;
            }
        }
        assert!(first_jump.is_some(), "center-open low flow should try a forward Jump");
        let turn = first_turn.expect("blocked path must eventually escape");
        assert!(turn > first_jump.unwrap(), "forward jumps must be tried before rotating");
        assert!(turn >= 8000, "center-open lane must be given time before rotating, turned at {turn} ms");
    }

    #[test]
    fn interrupted_heal_retries_before_eight_second_lockout() {
        let mut m = Mem::default();
        let s = vision::State { hp: 0.30, stamina: 1.0, gourd: true, ..Default::default() };
        let mut heals = Vec::new();
        for tick in 0..600u64 {
            if policy::step(s, tick * 17, &mut m) == policy::Act::Heal { heals.push(tick * 17); }
        }
        assert!(heals.len() >= 2, "expected a heal retry, got {heals:?}");
        let gap = heals[1] - heals[0];
        assert!(gap <= 7000, "failed heal retry gap too long: {gap} ms");
    }

    #[test]
    fn intermittent_healthy_windows_do_not_reset_wall_escape_forever() {
        let mut m = Mem::default();
        let (mut jumped, mut escaped) = (false, false);
        for tick in 0..2000u64 {
            let flow = if tick % 160 < 8 { 0.5 } else { 0.0 };
            let s = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 0, world_flow: flow, ..Default::default() };
            let act = policy::step(s, tick * 17, &mut m);
            if act == policy::Act::Jump { jumped = true; }
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Map) {
                escaped = true;
                break;
            }
        }
        assert!(jumped, "centered-open stalled wall should try forward jumps");
        assert!(escaped, "intermittent healthy checks must not reset escape attempts forever");
    }

    #[test]
    fn critical_hp_after_normal_hp_still_heals() {
        let mut m = Mem::default();
        let normal = vision::State { hp: 0.50, stamina: 1.0, gourd: true, ..Default::default() };
        let critical = vision::State { hp: 0.04, stamina: 1.0, gourd: true, ..Default::default() };
        let _ = policy::step(normal, 0, &mut m);
        assert_eq!(policy::step(critical, 400, &mut m), policy::Act::Heal);
    }

    #[test]
    fn menu_rest_uses_pre_menu_hp_when_hud_reads_zero() {
        let mut m = Mem::default();
        let pre = vision::State { hp: 0.40, stamina: 1.0, ..Default::default() };
        let menu = vision::State { hp: 0.0, stamina: 0.0, menu: true, ..Default::default() };
        let _ = policy::step(pre, 0, &mut m);
        assert_eq!(policy::step(menu, 400, &mut m), policy::Act::Interact);
    }

    #[test]
    fn shrine_prompt_waits_and_retries_interact_for_the_second_offer() {
        // ep168/ep173: at a new Keeper's Shrine the single [E] Offer Incense did
        // not open the Rest menu; the bot pressed once and walked away. A guide
        // describes the flow as: interact to Offer Incense, then interact again to
        // rest/open the Shrine menu (ep155's Windrest Bridge was already activated,
        // so its one press opened the menu directly). Keep the bot in place and
        // allow the prompt branch to press E again ~1 s later while the prompt is
        // visible; with no menu, wait ~4 s before resuming exploration.
        let prompt = vision::State { hp: 1.0, stamina: 1.0, prompt: true, ..Default::default() };
        let mut m = Mem::default();
        assert_eq!(policy::step(prompt, 0, &mut m), policy::Act::Interact);
        assert_eq!(policy::step(prompt, 500, &mut m), policy::Act::Idle,
            "before the 1 s prompt retry cooldown the bot must wait at the shrine");
        assert_eq!(policy::step(prompt, 1100, &mut m), policy::Act::Interact,
            "the prompt branch should press Interact again for the second offering");
        let calm = vision::State { hp: 1.0, stamina: 1.0, ..Default::default() };
        assert_eq!(policy::step(calm, 2000, &mut m), policy::Act::Idle,
            "the bot must stay near the shrine for the offering/menu");
        let mut moved = false;
        for t in (3100..5200).step_by(17) {
            if policy::step(calm, t, &mut m) != policy::Act::Idle { moved = true; break; }
        }
        assert!(moved, "after the ~4 s settle the bot must resume moving");
    }

    #[test]
    fn shrine_prompt_settle_ignores_threat_until_the_offering_finishes() {
        // ep273: after pressing E on a long "Offer Incense" prompt, a threat blip at
        // +0.55 s re-engaged combat and Cloud cancelled the ~3.5 s offering. The
        // threat must stay blind for the whole 4 s shrine settle so the menu can open.
        let mut m = Mem::default();
        let prompt = vision::State { hp: 1.0, stamina: 1.0, prompt: true, pl: true, threat: 0.05, ..Default::default() };
        assert_eq!(policy::step(prompt, 0, &mut m), policy::Act::Interact);
        let pressure = vision::State { hp: 1.0, stamina: 1.0, prompt: false, pl: true, threat: 0.60, ..Default::default() };
        assert_eq!(policy::step(pressure, 600, &mut m), policy::Act::Idle,
            "the bot must not Cloud/Dodge away and cancel the shrine offering");
        assert_eq!(policy::step(pressure, 3400, &mut m), policy::Act::Idle);
        assert_eq!(policy::step(pressure, 4100, &mut m), policy::Act::Dodge,
            "after the settle the threat must be answered again");
    }

    #[test]
    fn shrine_menu_rests_promptly_even_when_hp_reads_zero() {
        let mut m = Mem::default();
        // Bot presses E on a real "Offer Incense" prompt while the HUD is still fading in.
        let prompt = vision::State { hp: 0.0, prompt: true, ..Default::default() };
        assert_eq!(policy::step(prompt, 0, &mut m), policy::Act::Interact);
        // The Rest menu appears while the post-action guard is armed and HP still reads 0.
        let menu = vision::State { hp: 0.0, menu: true, ..Default::default() };
        assert_eq!(policy::step(menu, 200, &mut m), policy::Act::Interact,
            "a genuine shrine menu must Rest immediately, not be skipped by the action guard");
    }

    #[test]
    fn full_hp_shrine_menu_still_rests() {
        let mut m = Mem::default();
        let pre = vision::State { hp: 1.0, stamina: 1.0, ..Default::default() };
        let _ = policy::step(pre, 0, &mut m);
        let menu = vision::State { hp: 1.0, stamina: 1.0, menu: true, ..Default::default() };
        assert_eq!(policy::step(menu, 400, &mut m), policy::Act::Interact,
            "a genuine Rest menu must be confirmed even at full HP");
    }

    #[test]
    fn persistent_shrine_menu_rests_then_returns_to_gameplay() {
        let mut m = Mem::default();
        let menu = vision::State { hp: 1.0, stamina: 1.0, menu: true, ..Default::default() };
        let mut acts = Vec::new();
        for tick in 0..400u64 {
            let a = policy::step(menu, tick * 17, &mut m);
            if a != policy::Act::Idle { acts.push(a); }
        }
        assert_eq!(acts.first(), Some(&policy::Act::Interact), "menu should first confirm Rest");
        assert_eq!(acts.get(1), Some(&policy::Act::Heavy), "a lingering shrine menu must then be closed with Return: {acts:?}");
        assert_eq!(acts.iter().filter(|a| **a == policy::Act::Interact).count(), 1, "must not keep re-Resting every minute: {acts:?}");
    }

    #[test]
    fn flickering_shrine_menu_rests_once_then_returns() {
        let mut m = Mem::default();
        let menu = vision::State { hp: 0.0, stamina: 0.0, menu: true, ..Default::default() };
        let calm = vision::State { hp: 1.0, stamina: 1.0, ..Default::default() };
        assert_eq!(policy::step(menu, 0, &mut m), policy::Act::Interact);
        let _ = policy::step(calm, 100, &mut m); // brief menu flicker
        assert_eq!(policy::step(menu, 6200, &mut m), policy::Act::Heavy,
            "a menu that flickers off after Rest must be Returned, not re-Rested");
        let prompt = vision::State { hp: 1.0, stamina: 1.0, prompt: true, ..Default::default() };
        assert_eq!(policy::step(prompt, 70000, &mut m), policy::Act::Interact);
        let menu2 = vision::State { hp: 1.0, stamina: 1.0, menu: true, ..Default::default() };
        assert_eq!(policy::step(menu2, 70500, &mut m), policy::Act::Interact,
            "a new prompt interaction must allow Rest again");
    }

    #[test]
    fn periodic_map_only_aims_at_the_shrine_and_never_forces_a_back() {
        // Periodic map with a straight-ahead shrine: close the map and keep running,
        // with no 90-degree Sweep and no Back fallback (unlike the stuck-escape map).
        let mut m = Mem::default();
        let moving = vision::State {
            hp: 1.0, stamina: 1.0, world_flow: 0.6,
            gourd: false, gourd_lvl: 7, ..Default::default()
        };
        let mut t = 0u64;
        let mut pressed = None;
        for _ in 0..600 {
            if policy::step(moving, t, &mut m) == policy::Act::Map { pressed = Some(t); break; }
            t += 17;
        }
        let t0 = pressed.expect("periodic Map press");
        t = t0 + 1900;
        let map_open = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 0, map_sure: true,
            map_shrine: 0, map_shrine_ok: true, ..Default::default()
        };
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Lock);
        t += 500;
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Heavy, "map should close");
        for _ in 0..200 {
            let a = policy::step(moving, t, &mut m);
            t += 17;
            assert_ne!(a, policy::Act::Sweep, "a straight-ahead shrine must not cause a 90-degree turn");
            assert_ne!(a, policy::Act::Back, "a periodic map must not arm the Back escape");
            if a == policy::Act::Sprint { break; }
        }
        // A nonzero shrine turn sweeps only when the open-road scan agrees with it.
        let mut m2 = Mem::default();
        let mut t2 = 0u64;
        let mut pressed2 = None;
        for _ in 0..600 {
            if policy::step(moving, t2, &mut m2) == policy::Act::Map { pressed2 = Some(t2); break; }
            t2 += 17;
        }
        t2 = pressed2.unwrap() + 1900;
        let map_open2 = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 1, map_sure: false,
            map_shrine: 1, map_shrine_ok: true,
            map_shrine_road: 1, map_shrine_road_ok: true, ..Default::default()
        };
        assert_eq!(policy::step(map_open2, t2, &mut m2), policy::Act::Lock);
        t2 += 500;
        assert_eq!(policy::step(map_open2, t2, &mut m2), policy::Act::Heavy);
        let mut saw_sweep = false;
        for _ in 0..200 {
            let a = policy::step(moving, t2, &mut m2);
            t2 += 17;
            if a == policy::Act::Sweep { saw_sweep = true; break; }
        }
        assert!(saw_sweep, "a shrine turn that matches the open road must sweep toward it");
        // A shrine turn that disagrees with the clearest open road must be ignored:
        // this is the cliff case, where the icon is above the player but the road goes straight.
        let mut m3 = Mem::default();
        let mut t3 = 0u64;
        let mut pressed3 = None;
        for _ in 0..600 {
            if policy::step(moving, t3, &mut m3) == policy::Act::Map { pressed3 = Some(t3); break; }
            t3 += 17;
        }
        t3 = pressed3.unwrap() + 1900;
        let map_open3 = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 0, map_sure: true,
            map_shrine: 2, map_shrine_ok: true,
            map_shrine_road: 0, map_shrine_road_ok: false, ..Default::default()
        };
        assert_eq!(policy::step(map_open3, t3, &mut m3), policy::Act::Lock);
        t3 += 500;
        assert_eq!(policy::step(map_open3, t3, &mut m3), policy::Act::Heavy);
        for _ in 0..200 {
            let a = policy::step(moving, t3, &mut m3);
            t3 += 17;
            assert_ne!(a, policy::Act::Sweep,
                "a periodic map must not leave an open road to beeline at the shrine icon");
            if a == policy::Act::Sprint { break; }
        }
    }

    #[test]
    fn empty_gourd_periodically_opens_the_map_to_seek_a_shrine() {
        // A moving, non-stuck state with a visible empty gourd: the periodic map should
        // fire just after the 3 s startup grace, and not earlier.
        let mut m = Mem::default();
        let moving = vision::State {
            hp: 1.0, stamina: 1.0, world_flow: 0.6,
            gourd: false, gourd_lvl: 7, ..Default::default()
        };
        let mut t = 0u64;
        let mut first = None;
        for _ in 0..600 {
            if policy::step(moving, t, &mut m) == policy::Act::Map { first = Some(t); break; }
            t += 17;
        }
        assert!(matches!(first, Some(x) if x >= 3000 && x < 4000),
            "empty gourd should open the map once the startup grace passes, got {first:?}");
        // After the map is closed, the next periodic check should wait about 60 s.
        let f = first.unwrap();
        t = f + 1900;
        let open = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 0, map_sure: true,
            map_shrine: 0, map_shrine_ok: true, ..Default::default()
        };
        assert_eq!(policy::step(open, t, &mut m), policy::Act::Lock);
        t += 500;
        assert_eq!(policy::step(open, t, &mut m), policy::Act::Heavy);
        let mut next = None;
        for _ in 0..4100 {
            if policy::step(moving, t, &mut m) == policy::Act::Map { next = Some(t); break; }
            t += 17;
        }
        assert!(matches!(next, Some(x) if x >= f + 59000 && x < f + 62000),
            "the next periodic map should wait about 60 s, got {next:?}");
        // Eval-like states carry no gourd HUD level, so the live-only trigger must be inert.
        let plain = vision::State { hp: 1.0, stamina: 1.0, world_flow: 0.6, ..Default::default() };
        let full = vision::State { hp: 1.0, stamina: 1.0, world_flow: 0.6, gourd: true, gourd_lvl: 30, ..Default::default() };
        for s in [plain, full] {
            let mut m2 = Mem::default();
            let mut t2 = 0u64;
            for _ in 0..600 {
                assert_ne!(policy::step(s, t2, &mut m2), policy::Act::Map,
                    "no empty-gourd HUD level must not trigger periodic maps");
                t2 += 17;
            }
        }
    }

    #[test]
    fn ladder_map_resets_the_periodic_shrine_map_timer() {
        // A stuck-escape ladder Map can happen just before the periodic 60 s timer
        // matures. It must reset that timer, or the bot opens the map again seconds
        // after the ladder map closes.
        let mut m = Mem::default();
        let block = vision::State {
            hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0,
            gourd: false, gourd_lvl: 7, ..Default::default()
        };
        let mut t = 0u64;
        let mut map_t = None;
        for _ in 0..300 {
            if policy::step(block, t, &mut m) == policy::Act::Map { map_t = Some(t); break; }
            t += 17;
        }
        let mt = map_t.expect("stuck ladder should open the map");
        assert!(mt < 3000, "expected an early ladder Map before the periodic grace, got {mt}");
        t = mt + 1900;
        let map_open = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 0, map_sure: true,
            ..Default::default()
        };
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Lock);
        t += 500;
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Heavy);
        let moving = vision::State {
            hp: 1.0, stamina: 1.0, world_flow: 0.6,
            gourd: false, gourd_lvl: 7, ..Default::default()
        };
        for _ in 0..1200 {
            assert_ne!(policy::step(moving, t, &mut m), policy::Act::Map,
                "a ladder map must reset the periodic timer, not re-open the map seconds later");
            t += 17;
        }
    }

    #[test]
    fn undetected_map_discards_the_stale_turn_and_arms_back() {
        // ep156: the HUD hid for the chart (hp=0) but vision never detected the
        // chart; the old code still executed the stale/prior map_turn (a sweep).
        // Without map_open the turn must be dropped and the ladder should Back next.
        let mut m = Mem::default();
        let block = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut t = 0u64;
        let mut reached = false;
        for _ in 0..600 {
            if policy::step(block, t, &mut m) == policy::Act::Map { reached = true; break; }
            t += 17;
        }
        assert!(reached, "expected the ladder to reach the Map stage");
        t += 1900;
        let fade = vision::State {
            hp: 0.0, stamina: 0.0, map_open: false, map_turn: 3, map_sure: true,
            ..Default::default()
        };
        assert_eq!(policy::step(fade, t, &mut m), policy::Act::Lock);
        t += 500;
        assert_eq!(policy::step(fade, t, &mut m), policy::Act::Heavy, "undetected map should close");
        let mut saw_sweep = false;
        let mut next = None;
        for _ in 0..1200 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if a == policy::Act::Sweep { saw_sweep = true; }
            if matches!(a, policy::Act::Jump | policy::Act::Left | policy::Act::Right | policy::Act::Map | policy::Act::Back) {
                next = Some(a);
                break;
            }
        }
        assert!(!saw_sweep, "stale map_turn must not be swept without a detected chart");
        assert_eq!(next, Some(policy::Act::Back),
            "after an undetected map the next escape should be Back, got {next:?}");
    }

    #[test]
    fn failed_map_press_retries_the_map_once_then_arms_back() {
        // ep155: the game ignored a Map press during combat (no HUD hide).
        // ep176: three more swallowed presses happened while the character was
        // airborne/falling after ladder Jumps (esc35 is mid-jump); the chart is
        // unavailable then, so the press is transient. Retry the Map stage once
        // on the next stuck cycle; a second swallowed press arms the Back stage.
        let mut m = Mem::default();
        let block = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut t = 0u64;
        let mut reached = false;
        for _ in 0..600 {
            if policy::step(block, t, &mut m) == policy::Act::Map { reached = true; break; }
            t += 17;
        }
        assert!(reached, "expected the ladder to reach the Map stage");
        // The first map never opens: HUD stays visible (hp 1.0), map_open false.
        t += 1900;
        let _ = policy::step(block, t, &mut m);
        let mut next = None;
        for _ in 0..1200 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::Jump | policy::Act::Left | policy::Act::Right | policy::Act::Map | policy::Act::Back) {
                next = Some(a);
                break;
            }
        }
        assert_eq!(next, Some(policy::Act::Map),
            "after one swallowed Map press the next escape should retry the Map, got {next:?}");
        // The retry is swallowed too: now arm the Back stage.
        t += 1900;
        let _ = policy::step(block, t, &mut m);
        let mut next = None;
        for _ in 0..1200 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::Jump | policy::Act::Left | policy::Act::Right | policy::Act::Map | policy::Act::Back) {
                next = Some(a);
                break;
            }
        }
        assert_eq!(next, Some(policy::Act::Back),
            "after a second swallowed Map press the next escape should be Back, got {next:?}");
    }

    #[test]
    fn ladder_map_prefers_a_shrine_direction_over_a_uturn() {
        // ep151: while the gourd was full, the ladder's map road turn was 2 (180
        // degrees, back into the arena) and the bot circled; a shrine icon lay in
        // another direction. Prefer that direction instead of the U-turn.
        let mut m = Mem::default();
        let block = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut t = 0u64;
        let mut reached_map = false;
        for _ in 0..600 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if a == policy::Act::Map { reached_map = true; break; }
        }
        assert!(reached_map, "expected the ladder to reach the Map stage");
        t += 1900;
        let map_open = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 2, map_sure: false,
            map_shrine: 3, map_shrine_ok: true, ..Default::default()
        };
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Lock);
        t += 500;
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Heavy, "map should close");
        let mut sweeps = 0;
        for _ in 0..300 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if a == policy::Act::Idle { continue; }
            if a == policy::Act::Sweep { sweeps += 1; }
            else if sweeps > 0 { break; }
        }
        assert_eq!(sweeps, 3, "a 180-degree road turn with a shrine to the left should turn toward the shrine (3 sweeps), not U-turn (2)");
    }

    #[test]
    fn empty_gourd_map_aims_at_road_aligned_shrine_icon() {
        let mut m = Mem::default();
        let block = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut t = 0u64;
        let mut reached_map = false;
        for _ in 0..600 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if a == policy::Act::Map { reached_map = true; break; }
        }
        assert!(reached_map, "expected the ladder to reach the Map stage");
        t += 1900;
        let map_open = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 0, map_sure: true,
            map_shrine_road: 1, map_shrine_road_ok: true, ..Default::default()
        };
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Lock);
        t += 500;
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Heavy, "map should close");
        t += 1300;
        let mut next = None;
        for _ in 0..300 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if a != policy::Act::Idle && a != policy::Act::Sprint { next = Some(a); break; }
        }
        assert_eq!(next, Some(policy::Act::Sweep),
            "an empty gourd with a road-aligned shrine icon should sweep toward it");
    }

    #[test]
    fn escape_ladder_stage_survives_engagement_interrupt() {
        let mut m = Mem::default();
        let nav = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut t = 0u64;
        let mut jumped = false;
        for _ in 0..200 {
            if policy::step(nav, t, &mut m) == policy::Act::Jump { jumped = true; break; }
            t += 17;
        }
        assert!(jumped, "ladder should begin with a Jump");
        t += 17;
        // An enemy engages while the escape ladder is in progress.
        let fight = vision::State { hp: 1.0, stamina: 1.0, threat: 0.45, boss_hp: 0.6, ..Default::default() };
        for _ in 0..4 { let _ = policy::step(fight, t, &mut m); t += 17; }
        // Return to the blocked lane; the next ladder action must be the side-turn stage.
        let mut next = None;
        for _ in 0..400 {
            let a = policy::step(nav, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::Jump | policy::Act::Left | policy::Act::Right | policy::Act::Map) {
                next = Some(a);
                break;
            }
        }
        assert!(matches!(next, Some(policy::Act::Left) | Some(policy::Act::Right)),
            "escape progress must survive the engagement reset, got {next:?}");
    }

    #[test]
    fn confident_zero_turn_map_falls_back_to_back_when_still_stuck() {
        let mut m = Mem::default();
        let block = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut t = 0u64;
        let mut reached_map = false;
        for _ in 0..600 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if a == policy::Act::Map { reached_map = true; break; }
        }
        assert!(reached_map, "expected the ladder to reach the Map stage");
        t += 1900; // chart fade-in guard
        let map_open = vision::State {
            hp: 0.0, stamina: 0.0, map_open: true, map_turn: 0, map_sure: true,
            map_shrine: 0, map_shrine_ok: true, ..Default::default()
        };
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Lock);
        t += 500;
        assert_eq!(policy::step(map_open, t, &mut m), policy::Act::Heavy, "confident 0-turn map should close");
        t += 1300;
        let mut next = None;
        for _ in 0..300 {
            let a = policy::step(block, t, &mut m);
            t += 17;
            if matches!(a, policy::Act::Jump | policy::Act::Left | policy::Act::Right | policy::Act::Map | policy::Act::Back) {
                next = Some(a);
                break;
            }
        }
        assert_eq!(next, Some(policy::Act::Back),
            "a confident 0-turn map must trigger a Back fallback while still wedged");
    }

    #[test]
    fn warm_healthy_history_does_not_mask_centered_wall_livelock() {
        let mut m = Mem::default();
        let (mut jumped, mut escaped) = (false, false);
        for tick in 0..4000u64 {
            let t = tick * 17;
            let flow = if t < 3000 { 0.5 } else if tick % 140 < 4 { 0.4 } else { 0.0 };
            let s = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 0, world_flow: flow, ..Default::default() };
            let act = policy::step(s, t, &mut m);
            if act == policy::Act::Jump { jumped = true; }
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Map) {
                escaped = true;
                break;
            }
        }
        assert!(jumped, "a stalled centered path should try forward jumps");
        assert!(escaped, "pre-existing healthy history must not mask a durable wall stall");
    }

    #[test]
    fn sustained_low_flow_breaks_wall_even_with_peak_spikes() {
        let mut m = Mem::default();
        let (mut jumped, mut escaped) = (false, false);
        for tick in 0..3000u64 {
            let flow = if tick % 20 == 0 { 0.5 } else { 0.0 };
            let s = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 0, world_flow: flow, ..Default::default() };
            let act = policy::step(s, tick * 17, &mut m);
            if act == policy::Act::Jump { jumped = true; }
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Map) {
                escaped = true;
                break;
            }
        }
        assert!(jumped, "stalled path with only sparse spikes should try forward jumps");
        assert!(escaped, "sparse peaks must not hide a wall livelock forever");
    }

    #[test]
    fn engaged_critical_hp_retries_heal() {
        let mut m = Mem::default();
        let s = vision::State {
            hp: 0.04, stamina: 1.0, boss_hp: 0.5, threat: 0.02, no_mana: true, gourd: true,
            ..Default::default()
        };
        let mut heals = 0u32;
        for tick in 0..1200u64 {
            if policy::step(s, tick * 17, &mut m) == policy::Act::Heal { heals += 1; }
        }
        assert!(heals >= 2, "critical-HP engaged heal must retry, got {heals} attempts");
    }

    #[test]
    fn low_flow_accumulator_also_breaks_side_open_wall_livelock() {
        let mut m = Mem::default();
        let mut escaped = false;
        for tick in 0..3000u64 {
            let flow = if tick % 20 == 0 { 0.5 } else { 0.0 };
            let s = vision::State {
                hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: flow,
                ..Default::default()
            };
            let act = policy::step(s, tick * 17, &mut m);
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Map | policy::Act::Jump) {
                escaped = true;
                break;
            }
        }
        assert!(escaped, "sustained low flow must eventually escape even with a side-open lane");
    }    #[test]
    fn stuck_side_lane_tries_jump_then_side_then_map() {
        let mut m = Mem::default();
        let s = vision::State { hp: 1.0, stamina: 1.0, trail_dir: 1, world_flow: 0.0, ..Default::default() };
        let mut rotations = Vec::new();
        for tick in 0..900u64 {
            let act = policy::step(s, tick * 17, &mut m);
            if matches!(act, policy::Act::Left | policy::Act::Right | policy::Act::Back | policy::Act::Jump | policy::Act::Map) {
                rotations.push(act);
                if rotations.len() == 3 { break; }
            }
        }
        assert_eq!(rotations.len(), 3, "expected three escape rotations, got {rotations:?}");
        assert_eq!(rotations[0], policy::Act::Jump, "first escape should try the forward jump");
        assert!(matches!(rotations[1], policy::Act::Left | policy::Act::Right), "second escape should be a side turn");
        assert_eq!(rotations[2], policy::Act::Map, "third escape should open the map");
        assert!(!rotations.contains(&policy::Act::Back), "the ladder should not waste a Back stage");
    }
}
