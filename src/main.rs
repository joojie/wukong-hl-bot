mod eval;
mod io;
mod policy;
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
    let use_stdin = args.iter().any(|a| a == "--stdin");
    let dry_run = !use_stdin && (args.iter().any(|a| a == "--dry-run") || !cfg!(windows));
    let trace_path = arg_val(&args, "--trace");
    let dump_path = arg_val(&args, "--dump-frame");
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
        writeln!(f, "t_ms,hp,stamina,focus,boss_hp,threat,flow,dot_x,prompt,map,act").ok();
        f
    });

    let mut frame = vec![0u8; W * H * 4];
    let (mut vis, mut mem) = (Vision::new(), Mem::default());
    let (mut paused, mut ticks, mut total_us, mut dmg_taken, mut dmg_dealt) = (false, 0u64, 0u128, 0.0f32, 0.0f32);
    let (mut prev_hp, mut prev_boss, mut acts) = (1.0f32, 1.0f32, [0u32; 19]);
    let (mut lat_ring, mut max_us, mut stale_frames) = ([0u32; 1024], 0u32, 0u32);
    let period = Duration::from_millis(1000 / hz);
    let mut t0 = Instant::now();
    let mut armed = dry_run || delay_s == 0;
    let mut arm_deadline: Option<Instant> = None;

    eprintln!("wukong-bot | mode={} | policy={} B | {} Hz | delay={}s | F8=pause END=quit",
        if dry_run { "dry-run" } else if use_stdin { "live-linux-uinput" } else { "live-win32" }, POLICY_BYTES, hz, delay_s);

    while ticks < max_ticks {
        match backend.poll() {
            Ctrl::Quit => break,
            Ctrl::Toggle => { paused = !paused; eprintln!("paused={paused}"); }
            Ctrl::Run => {}
        }
        if paused { thread::sleep(Duration::from_millis(50)); continue; }

        let tick_start = Instant::now();
        let c0 = Instant::now();
        backend.capture(&mut frame);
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
        if ticks == 5 {
            if let Some(p) = &dump_path { dump_ppm(p, &frame); }
        }
        let p0 = Instant::now();
        let s = vis.extract(&frame);
        let mut act = policy::step(s, t_ms, &mut mem);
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
        backend.send(act);

        if ticks > 0 {
            if prev_hp > 0.05 && s.hp > 0.05 && s.hp < prev_hp { dmg_taken += prev_hp - s.hp; }
            if s.boss_hp < prev_boss { dmg_dealt += prev_boss - s.boss_hp; }
        }
        prev_hp = s.hp; prev_boss = s.boss_hp;
        acts[act as usize] += 1;
        if let Some(f) = &mut trace {
            let dot = if s.has_dot { s.dot_x } else { f32::NAN };
            writeln!(f, "{t_ms},{:.3},{:.3},{},{:.3},{:.3},{:.3},{:.2},{},{},{act:?}", s.hp, s.stamina, s.focus, s.boss_hp, s.threat, s.world_flow, dot, s.prompt as u8, s.map_open as u8).ok();
        }
        ticks += 1;
        if dry_run && s.boss_hp <= 0.01 { break; }
        if !dry_run && !use_stdin {
            if let Some(rem) = period.checked_sub(tick_start.elapsed()) { thread::sleep(rem); }
        }
    }

    if ticks > 5 {
        if let Some(p) = &dump_path { dump_ppm(&format!("{p}.end.ppm"), &frame); }
    }
    let avg_us = total_us.checked_div(ticks as u128).unwrap_or(0);
    let lat_n = (ticks as usize).min(lat_ring.len());
    let (p50_us, p99_us) = percentiles(&mut lat_ring[..lat_n]);
    println!("=== HL Scoreboard ===");
    println!("policy_bytes={POLICY_BYTES} ticks={ticks} avg_vision_policy_us={avg_us} p50_us={p50_us} p99_us={p99_us} max_us={max_us} stale_frames={stale_frames}");
    println!("boss_dmg_dealt={dmg_dealt:.2} player_dmg_taken={dmg_taken:.2} end_hp={prev_hp:.2} end_boss_hp={prev_boss:.2}");
    println!("odom: end_pos=({:.1}, {:.1}) yaw={}deg", mem.pos_x, mem.pos_y, mem.yaw_deg);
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

fn dump_ppm(path: &str, bgra: &[u8]) {
    let mut f = fs::File::create(path).expect("create dump frame");
    write!(f, "P6\n{W} {H}\n255\n").ok();
    let (mut min_l, mut max_l, mut sum_l) = (255u32, 0u32, 0u64);
    let mut rgb = Vec::with_capacity(W * H * 3);
    for px in bgra.chunks_exact(4) {
        let (b, g, r) = (px[0], px[1], px[2]);
        let l = (r as u32 + g as u32 + b as u32) / 3;
        min_l = min_l.min(l); max_l = max_l.max(l); sum_l += l as u64;
        rgb.extend_from_slice(&[r, g, b]);
    }
    f.write_all(&rgb).ok();
    let avg_l = sum_l / (W * H) as u64;
    eprintln!("dumped frame -> {path} (luma min={min_l} avg={avg_l} max={max_l})");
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
}
