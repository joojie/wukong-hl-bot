use crate::vision::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act { Idle, Light, Heavy, Dodge, Heal, Immob, Cloud, Lock, Sweep, Fwd, Interact, AimL, AimR, Sprint, Left, Right, Jump, Map }

#[derive(Default)]
pub struct Mem {
    cd: [u64; 6],
    engaged_until: u64,
    pan_guard: u64,
    self_guard: u64,
    prev_hp: f32,
    need_lock: bool,
    need_step: bool,
    swings: u8,
    pub yaw_deg: i32,
    pub pos_x: f32,
    pub pos_y: f32,
    aim_streak: u8,
    fwd_max: f32,
    esc_guard: u64,
    esc_stage: u8,
    free_streak: u8,
    sprint_n: u8,
    map_step: u8,
    map_turns: u8,
    map_cd: u64,
}

fn rst(m: &mut Mem) { m.sprint_n = 0; m.fwd_max = 0.0; m.esc_stage = 0; m.free_streak = 0; }
fn gd(m: &mut Mem, t: u64, d: u64, c: u64) { m.pan_guard = t + d; m.esc_guard = t + d; m.cd[0] = t + c; }

pub fn step(s: State, t: u64, m: &mut Mem) -> Act {
    let threat = if t < m.pan_guard { 0.0 } else { s.threat };
    let engaged = t < m.engaged_until;
    let hp_drop = s.hp > 0.06 && m.prev_hp > s.hp + 0.03;
    m.prev_hp = s.hp;

    if m.sprint_n > 0 && t >= m.esc_guard && s.world_flow > m.fwd_max { m.fwd_max = s.world_flow; }
    if s.boss_hp > 0.05 || hp_drop || (t >= m.self_guard && threat > 0.085) {
        if !engaged { m.need_lock = true; m.need_step = true; }
        m.engaged_until = t + 2400; m.map_step = 0; m.map_turns = 0; rst(m);
    }

    let d_trig = if t < m.self_guard { 0.34 } else { 0.26 };
    if threat > d_trig && t >= m.cd[1] {
        if s.stamina > 0.15 { m.cd[1] = t + 400; m.cd[0] = t + 240; m.self_guard = t + 500; return Act::Dodge; }
        if threat > 0.34 && t >= m.cd[4] { m.cd[4] = t + 35_000; m.cd[0] = t + 450; m.self_guard = t + 550; return Act::Cloud; }
    }
    if s.hp > 0.06 && s.hp < 0.45 && t >= m.cd[2] { m.cd[2]=t+3000; m.cd[0]=t+900; m.self_guard=t+900; return Act::Heal; }
    if t < m.cd[0] { return Act::Idle; }

    if s.map_open {
        return if m.map_step == 1 { m.map_step = 2; gd(m, t, 600, 450); Act::Lock }
        else if m.map_step == 2 { m.map_turns = s.map_turn; m.map_cd = t + 8000; m.map_step = 0; gd(m, t, 1400, 1100); Act::Heavy }
        else { gd(m, t, 1400, 1100); Act::Heavy };
    }
    if m.map_step > 0 { m.map_step = 0; }
    if !engaged && m.map_turns > 0 {
        m.map_turns -= 1; m.yaw_deg = (m.yaw_deg + 90) % 360; gd(m, t, 900, 750); return Act::Sweep;
    }

    if s.prompt && threat < 0.20 && t >= m.cd[5] {
        rst(m); m.cd[5] = t + 1500; m.cd[0] = t + 450; m.pan_guard = t + 500; return Act::Interact;
    }
    if !engaged && s.has_dot {
        rst(m);
        if m.aim_streak >= 2 || (-0.14..=0.14).contains(&s.dot_x) {
            m.aim_streak = 0; m.pan_guard = t + 360; m.cd[0] = t + 260; return Act::Fwd;
        }
        m.aim_streak += 1; m.pan_guard = t + 320; m.cd[0] = t + 280;
        if s.dot_x < -0.14 { m.yaw_deg = (m.yaw_deg + 350) % 360; return Act::AimL; }
        m.yaw_deg = (m.yaw_deg + 10) % 360; return Act::AimR;
    }
    m.aim_streak = 0;

    if !engaged {
        if m.map_cd == 0 { m.map_cd = t + 4000; }
        if t >= m.map_cd { m.map_cd = t + 9000; m.map_step = 1; rst(m); gd(m, t, 2100, 1900); return Act::Map; }
        if m.sprint_n >= 2 {
            let stuck = m.fwd_max < 0.16;
            m.sprint_n = 0; m.fwd_max = 0.0;
            if !stuck {
                m.free_streak += 1;
                if m.free_streak >= 2 { m.esc_stage = 0; }
            } else {
                m.free_streak = 0;
                let st = m.esc_stage; m.esc_stage = if st >= 3 { 0 } else { st + 1 };
                return match st {
                    0 => { gd(m, t, 900, 450); Act::Right }
                    1 => { gd(m, t, 950, 550); Act::Left }
                    2 => { gd(m, t, 850, 420); Act::Jump }
                    _ => { m.map_step = 1; gd(m, t, 2100, 1900); Act::Map }
                };
            }
        }
        let r = (m.yaw_deg as f32).to_radians();
        m.pos_x += r.sin() * 1.5; m.pos_y += r.cos() * 1.5;
        m.sprint_n += 1; m.pan_guard = t + 460; m.cd[0] = t + 360; return Act::Sprint;
    }

    if m.need_lock && threat < 0.20 { m.need_lock = false; m.pan_guard = t + 700; m.cd[0] = t + 180; return Act::Lock; }
    if m.need_step && (m.yaw_deg <= 60 || m.yaw_deg >= 300) {
        m.need_step = false; let r = (m.yaw_deg as f32).to_radians();
        m.pos_x += r.sin(); m.pos_y += r.cos(); m.pan_guard = t + 380; m.cd[0] = t + 240; return Act::Fwd;
    }
    if s.boss_hp > 0.05 && t >= m.cd[3] { m.cd[3]=t+35_000; m.cd[0]=t+700; m.self_guard=t+700; return Act::Immob; }
    if s.boss_hp <= 0.05 && m.engaged_until < t + 550 { return Act::Idle; }
    if s.focus >= 2 && s.stamina > 0.25 { m.cd[0]=t+650; m.self_guard=t+750; return Act::Heavy; }
    if s.stamina > 0.22 { m.swings=m.swings.wrapping_add(1); if m.swings.is_multiple_of(3) { m.need_step=true; } m.cd[0]=t+280; m.self_guard=t+550; return Act::Light; }
    Act::Idle
}
