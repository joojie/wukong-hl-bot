use crate::vision::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act { Idle, Light, Heavy, Dodge, Heal, Immob, Cloud, Lock, Sweep, Fwd, Interact, AimL, AimR, Sprint, Left, Right, Jump, Map, Back }

#[derive(Default)]
pub struct Mem {
    cd: [u64; 7],
    eng_t: u64,
    pan_t: u64,
    slf_t: u64,
    php: f32,
    nlk: bool,
    nst: bool,
    swings: u8,
    pub yaw_deg: i32,
    pub pos_x: f32,
    pub pos_y: f32,
    aim_n: u8,
    dot_n: u8,
    fwd_sum: f32,
    fwd_n: u16,
    esc_t: u64,
    est: u8,
    edir: bool,
    frn: u8,
    spn: u8,
    mst: u8,
    mtn: u8,
}

fn rst(m: &mut Mem) { m.spn = 0; m.fwd_sum = 0.0; m.fwd_n = 0; m.est = 0; m.frn = 0; }
fn gd(m: &mut Mem, t: u64, d: u64, c: u64) { m.pan_t = t + d; m.esc_t = t + d; m.cd[0] = t + c; }
fn mv(m: &mut Mem, d: f32) { let r = (m.yaw_deg as f32).to_radians(); m.pos_x += r.sin() * d; m.pos_y += r.cos() * d; }

pub fn step(s: State, t: u64, m: &mut Mem) -> Act {
    let threat = if t < m.pan_t { 0.0 } else { s.threat };
    let engaged = t < m.eng_t;
    let hp_drop = s.hp > 0.06 && m.php > s.hp + 0.03;
    m.php = s.hp;

    if m.spn > 0 && t >= m.esc_t { m.fwd_sum += s.world_flow; m.fwd_n += 1; }
    if !s.map_open && (s.boss_hp > 0.05 || hp_drop || (t >= m.slf_t && threat > 0.22)) {
        if !engaged { m.nlk = true; m.nst = true; }
        m.eng_t = t + 2400; m.mst = 0; m.mtn = 0; rst(m);
    }

    let d_trig = if t < m.slf_t { 0.34 } else { 0.26 };
    if !s.map_open && t < m.eng_t && (threat > d_trig || hp_drop) && t >= m.cd[1] {
        if s.stamina > 0.15 { m.cd[1] = t + 400; m.cd[0] = t + 240; m.slf_t = t + 500; return Act::Dodge; }
        if !s.no_mana && threat > 0.34 && t >= m.cd[4] { m.cd[4] = t + 35_000; m.cd[0] = t + 450; m.slf_t = t + 550; return Act::Cloud; }
    }
    if !engaged && !s.map_open && s.prompt && threat < 0.20 && t >= m.cd[5] {
        m.dot_n = 0; m.cd[5] = t + 2500; m.cd[0] = t + 450; m.pan_t = t + 500; return Act::Interact;
    }
    if t < m.cd[0] { return Act::Idle; }
    if s.hp > 0.06 && s.hp < 0.45 && s.stamina > 0.05 && t >= m.cd[2] { m.cd[2]=t+3000; m.cd[0]=t+900; m.slf_t=t+900; return Act::Heal; }

    if s.map_open || (m.mst > 0 && s.hp == 0.0) {
        if m.mst == 1 { m.mst = 2; gd(m, t, 600, 450); return Act::Lock; }
        if m.mst == 2 { m.mtn = s.map_turn.max(1); m.mst = 0; }
        gd(m, t, 1800, 1550); return Act::Heavy;
    }
    if m.mst > 0 { m.mst = 0; }
    if !engaged && m.mtn > 0 {
        m.mtn -= 1; m.yaw_deg = (m.yaw_deg + 90) % 360; gd(m, t, 900, 750); return Act::Sweep;
    }

    if !engaged && s.has_dot && t >= m.cd[6] {
        rst(m);
        if m.aim_n >= 2 || (-0.14..=0.14).contains(&s.dot_x) {
            m.aim_n = 0; m.dot_n += 1;
            if m.dot_n >= 8 { m.cd[6] = t + 5000; m.dot_n = 0; }
            m.pan_t = t + 360; m.cd[0] = t + 260; return Act::Fwd;
        }
        m.aim_n += 1; m.pan_t = t + 320; m.cd[0] = t + 280;
        if s.dot_x < -0.14 { m.yaw_deg = (m.yaw_deg + 350) % 360; return Act::AimL; }
        m.yaw_deg = (m.yaw_deg + 10) % 360; return Act::AimR;
    }
    m.aim_n = 0; m.dot_n = 0;

    if !engaged {
        if s.top_lock && t >= m.cd[6] { m.cd[6] = t + 2000; gd(m, t, 600, 450); return Act::Lock; }
        if m.spn >= 3 && t >= m.esc_t {
            let stuck = m.fwd_n == 0 || (m.fwd_sum / m.fwd_n as f32) < 0.14;
            m.spn = 0; m.fwd_sum = 0.0; m.fwd_n = 0;
            if !stuck {
                m.frn += 1;
                if m.frn >= 3 { m.est = 0; }
            } else {
                m.frn = 0;
                let st = m.est; m.est = if st >= 3 { 0 } else { st + 1 };
                return match st {
                    0 => { m.edir = !m.edir; gd(m, t, 850, 480); if s.trail_dir < 0 || (s.trail_dir == 0 && m.edir) { Act::Left } else { Act::Right } }
                    1 => { m.yaw_deg = (m.yaw_deg + 120) % 360; gd(m, t, 1400, 1050); Act::Back }
                    2 => { gd(m, t, 850, 480); Act::Jump }
                    _ => { m.mst = 1; gd(m, t, 2100, 1900); Act::Map }
                };
            }
        }
        mv(m, 1.5); m.spn += 1; m.slf_t = t + 460; m.cd[0] = t + 360; return Act::Sprint;
    }

    if m.nlk && threat < 0.20 { m.nlk = false; m.pan_t = t + 700; m.cd[0] = t + 180; return Act::Lock; }
    if m.nst && (m.yaw_deg <= 60 || m.yaw_deg >= 300) {
        m.nst = false; mv(m, 1.0); m.pan_t = t + 380; m.cd[0] = t + 240; return Act::Fwd;
    }
    if !s.no_mana && s.boss_hp > 0.05 && t >= m.cd[3] { m.cd[3]=t+35_000; m.cd[0]=t+700; m.slf_t=t+700; return Act::Immob; }
    if s.boss_hp <= 0.05 && m.eng_t < t + 1200 { return Act::Idle; }
    if s.focus >= 2 && s.stamina > 0.25 { m.cd[0]=t+650; m.slf_t=t+750; return Act::Heavy; }
    if s.stamina > 0.22 { m.swings=m.swings.wrapping_add(1); if m.swings.is_multiple_of(3) { m.nst=true; } m.cd[0]=t+280; m.slf_t=t+550; return Act::Light; }
    Act::Idle
}
