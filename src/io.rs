use crate::policy::Act;
use crate::vision::{H, W};

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctrl { Run, Toggle, Quit }

pub trait Backend {
    fn capture(&mut self, bgra: &mut [u8]);
    fn send(&mut self, act: Act);
    fn poll(&mut self) -> Ctrl;
    /// Full-zoom then center the Journeyer's Chart (only called when map is confirmed open).
    fn map_zoom_center(&mut self) {}
    /// Pitch camera vertically via REL_Y (only implemented on live backends).
    fn pitch_step(&mut self, _dy: i32) {}
    /// Yaw camera horizontally via REL_X without releasing sprint (live backends only).
    fn yaw_step(&mut self, _dx: i32) {}
    /// Stop all forward/sprint movement cleanly (live backends only).
    fn stop_moving(&mut self) {}
    /// Tap Escape to dismiss accidental Pause/Equipment menus (live backends only).
    fn tap_esc(&mut self) {}
}

/// Synthetic boss-fight renderer for --dry-run and non-Windows verification.
pub struct SimBackend {
    tick: u64,
    hp: f32,
    stamina: f32,
    boss_hp: f32,
    focus: f32,
    immob_until: u64,
    flash_ticks: u64,
}

impl SimBackend {
    pub fn new() -> Self {
        Self { tick: 0, hp: 1.0, stamina: 1.0, boss_hp: 1.0, focus: 0.0, immob_until: 0, flash_ticks: 0 }
    }
}

impl Backend for SimBackend {
    fn capture(&mut self, bgra: &mut [u8]) {
        bgra.fill(18);
        self.tick += 1;
        self.stamina = (self.stamina + 0.015).min(1.0);
        // Periodic boss attack telegraph every 45 ticks unless immobilized
        if self.tick % 45 == 0 && self.tick > self.immob_until && self.boss_hp > 0.0 {
            self.flash_ticks = 4;
        }
        if self.flash_ticks > 0 {
            fill_rect(bgra, 0.36, 0.64, 0.32, 0.62, (40, 40, 245)); // red/bright telegraph
            self.flash_ticks -= 1;
            if self.flash_ticks == 0 {
                self.hp = (self.hp - 0.22).max(0.0); // undodged hit
            }
        }
        draw_bar(bgra, 0.110, 0.279, 0.918, self.hp, (210, 211, 212));
        draw_bar(bgra, 0.110, 0.279, 0.947, self.stamina, (100, 153, 188));
        draw_bar(bgra, 0.25, 0.75, 0.865, self.boss_hp, (220, 220, 230));
        const PIPS: [(f32, f32); 3] = [(0.949, 0.927), (0.941, 0.952), (0.933, 0.968)];
        for (i, &(nx, ny)) in PIPS.iter().enumerate() {
            if self.focus as usize > i {
                set_px(bgra, (nx * (W - 1) as f32) as usize, (ny * (H - 1) as f32) as usize, (180, 235, 245));
            }
        }
    }

    fn send(&mut self, act: Act) {
        match act {
            Act::Idle => {}
            Act::Light => {
                self.stamina = (self.stamina - 0.09).max(0.0);
                self.boss_hp = (self.boss_hp - 0.025).max(0.0);
                self.focus = (self.focus + 0.35).min(3.0);
            }
            Act::Heavy => {
                self.stamina = (self.stamina - 0.18).max(0.0);
                self.boss_hp = (self.boss_hp - 0.09).max(0.0);
                self.focus = 0.0;
            }
            Act::Dodge => {
                self.stamina = (self.stamina - 0.14).max(0.0);
                self.flash_ticks = 0; // evaded incoming attack
                self.focus = (self.focus + 0.5).min(3.0);
            }
            Act::Heal => self.hp = (self.hp + 0.45).min(1.0),
            Act::Immob => self.immob_until = self.tick + 60,
            Act::Cloud => self.flash_ticks = 0,
            Act::Lock | Act::Sweep | Act::Fwd | Act::Interact | Act::AimL | Act::AimR | Act::Sprint | Act::Left | Act::Right | Act::Jump | Act::Map | Act::Back => {}
        }
    }

    fn poll(&mut self) -> Ctrl { Ctrl::Run }
}

fn set_px(bgra: &mut [u8], x: usize, y: usize, (b, g, r): (u8, u8, u8)) {
    let i = (y * W + x) * 4;
    bgra[i] = b; bgra[i + 1] = g; bgra[i + 2] = r; bgra[i + 3] = 255;
}

fn draw_bar(bgra: &mut [u8], x0: f32, x1: f32, ny: f32, ratio: f32, c: (u8, u8, u8)) {
    let y = (ny * (H - 1) as f32) as usize;
    let sx = (x0 * (W - 1) as f32) as usize;
    let ex = (x1 * (W - 1) as f32) as usize;
    let fill = sx + ((ex - sx) as f32 * ratio.clamp(0.0, 1.0)) as usize;
    for x in sx..=fill { set_px(bgra, x, y, c); }
}

fn fill_rect(bgra: &mut [u8], x0: f32, x1: f32, y0: f32, y1: f32, c: (u8, u8, u8)) {
    let (sx, ex) = ((x0 * (W - 1) as f32) as usize, (x1 * (W - 1) as f32) as usize);
    let (sy, ey) = ((y0 * (H - 1) as f32) as usize, (y1 * (H - 1) as f32) as usize);
    for y in sy..=ey { for x in sx..=ex { set_px(bgra, x, y, c); } }
}

#[cfg(windows)]
pub mod win {
    use super::{Act, Backend, Ctrl};
    use crate::vision::{H, W};
    use std::ffi::c_void;
    use std::ptr::null_mut;

    type Handle = *mut c_void;
    const SRCCOPY: u32 = 0x00CC_0020;
    const COLORONCOLOR: i32 = 3;
    const INPUT_MOUSE: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const MOUSEEVENTF_MOVE: u32 = 0x0001;
    const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
    const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
    const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    const VK_F8: i32 = 0x77;
    const VK_END: i32 = 0x23;

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32, width: i32, height: i32, planes: u16, bit_count: u16,
        compression: u32, size_image: u32, xpels: i32, ypels: i32, clr_used: u32, clr_imp: u32,
    }
    #[repr(C)]
    struct Input { kind: u32, pad: u32, data: [u64; 4] } // 40 bytes on x86_64 Windows

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: Handle) -> Handle;
        fn ReleaseDC(hwnd: Handle, hdc: Handle) -> i32;
        fn GetSystemMetrics(idx: i32) -> i32;
        fn GetAsyncKeyState(vkey: i32) -> i16;
        fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
        fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: Handle) -> Handle;
        fn DeleteDC(hdc: Handle) -> i32;
        fn CreateDIBSection(hdc: Handle, bmi: *const BitmapInfoHeader, usage: u32, bits: *mut *mut u8, sec: Handle, off: u32) -> Handle;
        fn SelectObject(hdc: Handle, obj: Handle) -> Handle;
        fn DeleteObject(obj: Handle) -> i32;
        fn SetStretchBltMode(hdc: Handle, mode: i32) -> i32;
        fn StretchBlt(dst: Handle, dx: i32, dy: i32, dw: i32, dh: i32, src: Handle, sx: i32, sy: i32, sw: i32, sh: i32, rop: u32) -> i32;
    }

    pub struct WinBackend {
        screen_dc: Handle,
        mem_dc: Handle,
        bmp: Handle,
        bits: *const u8,
        sw: i32,
        sh: i32,
        f8_down: bool,
    }

    impl WinBackend {
        pub fn new() -> Self {
            unsafe {
                let sw = GetSystemMetrics(0);
                let sh = GetSystemMetrics(1);
                let screen_dc = GetDC(null_mut());
                let mem_dc = CreateCompatibleDC(screen_dc);
                SetStretchBltMode(mem_dc, COLORONCOLOR);
                let bmi = BitmapInfoHeader {
                    size: size_of::<BitmapInfoHeader>() as u32,
                    width: W as i32, height: -(H as i32), // top-down BGRA
                    planes: 1, bit_count: 32, compression: 0,
                    size_image: 0, xpels: 0, ypels: 0, clr_used: 0, clr_imp: 0,
                };
                let mut bits = null_mut();
                let bmp = CreateDIBSection(mem_dc, &bmi, 0, &mut bits, null_mut(), 0);
                SelectObject(mem_dc, bmp);
                Self { screen_dc, mem_dc, bmp, bits, sw, sh, f8_down: false }
            }
        }
    }

    impl Drop for WinBackend {
        fn drop(&mut self) {
            unsafe { DeleteObject(self.bmp); DeleteDC(self.mem_dc); ReleaseDC(null_mut(), self.screen_dc); }
        }
    }

    impl Backend for WinBackend {
        fn capture(&mut self, bgra: &mut [u8]) {
            unsafe {
                StretchBlt(self.mem_dc, 0, 0, W as i32, H as i32, self.screen_dc, 0, 0, self.sw, self.sh, SRCCOPY);
                std::ptr::copy_nonoverlapping(self.bits, bgra.as_mut_ptr(), W * H * 4);
            }
        }

        fn send(&mut self, act: Act) {
            match act {
                Act::Idle => {}
                Act::Light => click(MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                Act::Heavy => click(MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                Act::Dodge => tap_key(0x20), // Space
                Act::Heal => tap_key(0x52),  // R
                Act::Immob => tap_key(0x31), // 1
                Act::Cloud => tap_key(0x32), // 2
                Act::Lock => click(0x0020, 0x0040), // middle click
                Act::Sweep => pan_x(960),
                Act::Fwd => hold_key(0x57, 220), // W
                Act::Interact => { hold_key(0x53, 80); hold_key(0x45, 50); } // brake S, then E
                Act::AimL => pan_x(-180),
                Act::AimR => pan_x(180),
                Act::Sprint => hold_chord(0xA0, 0x57, 320), // LShift + W
                Act::Left => { hold_key(0x41, 480); pan_x(-480); }  // A + -45deg
                Act::Right => { hold_key(0x44, 480); pan_x(480); }  // D + +45deg
                Act::Jump => hold_chord(0x57, 0x4D, 360),   // W + M
                Act::Map => { thread::sleep(Duration::from_millis(140)); hold_key(0x09, 80); } // Tab
                Act::Back => { hold_key(0x53, 750); pan_x(1280); } // S + 120deg
            }
        }

        fn poll(&mut self) -> Ctrl {
            unsafe {
                if (GetAsyncKeyState(VK_END) as u16) & 0x8000 != 0 { return Ctrl::Quit; }
                let down = (GetAsyncKeyState(VK_F8) as u16) & 0x8000 != 0;
                let toggled = down && !self.f8_down;
                self.f8_down = down;
                if toggled { Ctrl::Toggle } else { Ctrl::Run }
            }
        }
    }

    fn click(down: u32, up: u32) {
        let mut inp = Input { kind: INPUT_MOUSE, pad: 0, data: [0; 4] };
        inp.data[1] = (down as u64) << 32;
        unsafe { SendInput(1, &inp, size_of::<Input>() as i32); }
        std::thread::sleep(std::time::Duration::from_millis(50));
        inp.data[1] = (up as u64) << 32;
        unsafe { SendInput(1, &inp, size_of::<Input>() as i32); }
    }

    fn pan_x(dx: i32) {
        // Keep each relative-mouse event >= 30 counts: the 180-count AimL/AimR was
        // split into 16 steps of 11, which the game largely ignored (live ep185
        // dot_x moved only 0.04 per AimL while the 30-count side turns work).
        let n = (dx.unsigned_abs() / 30).clamp(1, 16);
        let step = dx / n as i32;
        let mut inp = Input { kind: INPUT_MOUSE, pad: 0, data: [0; 4] };
        inp.data[0] = (step as u32) as u64;
        inp.data[1] = (MOUSEEVENTF_MOVE as u64) << 32;
        for _ in 0..n {
            unsafe { SendInput(1, &inp, size_of::<Input>() as i32); }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn tap_key(vk: u16) {
        hold_key(vk, 50);
    }

    fn hold_key(vk: u16, ms: u64) {
        let scan = unsafe { MapVirtualKeyW(vk as u32, 0) as u16 };
        let mut inp = Input { kind: INPUT_KEYBOARD, pad: 0, data: [0; 4] };
        inp.data[0] = (vk as u64) | ((scan as u64) << 16);
        unsafe { SendInput(1, &inp, size_of::<Input>() as i32); }
        std::thread::sleep(std::time::Duration::from_millis(ms));
        inp.data[0] |= (KEYEVENTF_KEYUP as u64) << 32;
        unsafe { SendInput(1, &inp, size_of::<Input>() as i32); }
    }

    fn hold_chord(vk1: u16, vk2: u16, ms: u64) {
        let mk = |vk: u16, up: bool| {
            let scan = unsafe { MapVirtualKeyW(vk as u32, 0) as u16 };
            let mut inp = Input { kind: INPUT_KEYBOARD, pad: 0, data: [0; 4] };
            inp.data[0] = (vk as u64) | ((scan as u64) << 16) | if up { (KEYEVENTF_KEYUP as u64) << 32 } else { 0 };
            inp
        };
        let down = [mk(vk1, false), mk(vk2, false)];
        let up = [mk(vk2, true), mk(vk1, true)];
        unsafe { SendInput(2, down.as_ptr(), size_of::<Input>() as i32); }
        std::thread::sleep(std::time::Duration::from_millis(ms));
        unsafe { SendInput(2, up.as_ptr(), size_of::<Input>() as i32); }
    }
}

#[cfg(unix)]
pub mod linux {
    use super::{Act, Backend, Ctrl};
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::unix::io::AsRawFd;
    use std::thread;
    use std::time::Duration;

    // Linux input/uinput constants (x86_64)
    const EV_SYN: u16 = 0x00;
    const EV_KEY: u16 = 0x01;
    const EV_REL: u16 = 0x02;
    const SYN_REPORT: u16 = 0x00;
    const REL_X: u16 = 0x00;
    const REL_Y: u16 = 0x01;
    const REL_WHEEL: u16 = 0x08;

    const KEY_ESC: u16 = 1;
    const KEY_1: u16 = 2;
    const KEY_2: u16 = 3;
    const KEY_TAB: u16 = 15;
    const KEY_W: u16 = 17;
    const KEY_E: u16 = 18;
    const KEY_R: u16 = 19;
    const KEY_A: u16 = 30;
    const KEY_S: u16 = 31;
    const KEY_D: u16 = 32;
    const KEY_LEFTSHIFT: u16 = 42;
    const KEY_M: u16 = 50;
    const KEY_SPACE: u16 = 57;
    const BTN_LEFT: u16 = 0x110;
    const BTN_RIGHT: u16 = 0x111;
    const BTN_MIDDLE: u16 = 0x112;

    // _IO('U', 1/2), _IOW('U', 100/101, int), _IOW('U', 3, struct uinput_setup [92B])
    const UI_DEV_CREATE: u64 = 0x5501;
    const UI_DEV_DESTROY: u64 = 0x5502;
    const UI_DEV_SETUP: u64 = 0x405c_5503;
    const UI_SET_EVBIT: u64 = 0x4004_5564;
    const UI_SET_KEYBIT: u64 = 0x4004_5565;
    const UI_SET_RELBIT: u64 = 0x4004_5566;

    #[repr(C)]
    struct InputEvent {
        tv_sec: i64,
        tv_usec: i64,
        type_: u16,
        code: u16,
        value: i32,
    }

    #[repr(C)]
    struct InputId {
        bustype: u16,
        vendor: u16,
        product: u16,
        version: u16,
    }

    #[repr(C)]
    struct UinputSetup {
        id: InputId,
        name: [u8; 80],
        ff_effects_max: u32,
    }

    unsafe extern "C" {
        fn ioctl(fd: i32, request: u64, ...) -> i32;
    }

    pub struct LinuxBackend {
        uinput: File,
        stdin: io::Stdin,
        eof: bool,
        sprinting: bool,
        heal_side: bool,
    }

    impl LinuxBackend {
        pub fn new() -> Self {
            let uinput = OpenOptions::new()
                .write(true)
                .open("/dev/uinput")
                .expect("failed to open /dev/uinput (check permissions)");
            let fd = uinput.as_raw_fd();
            unsafe {
                ioctl(fd, UI_SET_EVBIT, EV_KEY as i32);
                ioctl(fd, UI_SET_EVBIT, EV_REL as i32);
                for code in [KEY_ESC, KEY_1, KEY_2, KEY_TAB, KEY_W, KEY_A, KEY_S, KEY_D, KEY_E, KEY_R, KEY_LEFTSHIFT, KEY_M, KEY_SPACE, BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
                    ioctl(fd, UI_SET_KEYBIT, code as i32);
                }
                for axis in [REL_X, REL_Y, REL_WHEEL] {
                    ioctl(fd, UI_SET_RELBIT, axis as i32);
                }
                let mut name = [0u8; 80];
                let label = b"wukong-bot virtual pad";
                name[..label.len()].copy_from_slice(label);
                let setup = UinputSetup {
                    id: InputId { bustype: 0x03, vendor: 0x1234, product: 0x5678, version: 1 },
                    name,
                    ff_effects_max: 0,
                };
                if ioctl(fd, UI_DEV_SETUP, &setup) < 0 {
                    panic!("UI_DEV_SETUP failed: {}", io::Error::last_os_error());
                }
                if ioctl(fd, UI_DEV_CREATE) < 0 {
                    panic!("UI_DEV_CREATE failed: {}", io::Error::last_os_error());
                }
            }
            thread::sleep(Duration::from_millis(120));
            Self { uinput, stdin: io::stdin(), eof: false, sprinting: false, heal_side: false }
        }

        fn emit(&mut self, type_: u16, code: u16, value: i32) {
            let ev = InputEvent { tv_sec: 0, tv_usec: 0, type_, code, value };
            let bytes = unsafe {
                std::slice::from_raw_parts(&ev as *const InputEvent as *const u8, size_of::<InputEvent>())
            };
            let _ = self.uinput.write_all(bytes);
        }

        fn tap(&mut self, code: u16) {
            // Quick actions used to be pressed for only 15 ms, shorter than one
            // 60 Hz input poll: the game could miss the whole press. ep168 pressed
            // Interact at a genuine [E] Offer Incense prompt and the menu never
            // opened; ep158's failed heals left HP and the gourd unchanged (no hit,
            // no sip), matching dropped presses. The reliably working Map holds Tab
            // for 80 ms. 50 ms (3 frames) makes E/R/1/2/button taps reliably sampled
            // while staying a normal tap (no hold behavior).
            self.hold(code, 50);
        }

        fn hold(&mut self, code: u16, ms: u64) {
            self.emit(EV_KEY, code, 1);
            self.emit(EV_SYN, SYN_REPORT, 0);
            thread::sleep(Duration::from_millis(ms));
            self.emit(EV_KEY, code, 0);
            self.emit(EV_SYN, SYN_REPORT, 0);
        }

        fn hold_chord(&mut self, a: u16, b: u16, ms: u64) {
            self.emit(EV_KEY, a, 1);
            self.emit(EV_KEY, b, 1);
            self.emit(EV_SYN, SYN_REPORT, 0);
            thread::sleep(Duration::from_millis(ms));
            self.emit(EV_KEY, b, 0);
            self.emit(EV_KEY, a, 0);
            self.emit(EV_SYN, SYN_REPORT, 0);
        }

        fn set_sprint(&mut self, on: bool) {
            if self.sprinting == on { return; }
            self.sprinting = on;
            if on {
                self.emit(EV_KEY, KEY_LEFTSHIFT, 1);
                self.emit(EV_KEY, KEY_W, 1);
            } else {
                self.emit(EV_KEY, KEY_W, 0);
                self.emit(EV_KEY, KEY_LEFTSHIFT, 0);
            }
            self.emit(EV_SYN, SYN_REPORT, 0);
        }

        fn pan_x(&mut self, dx: i32) {
            // ep185: a 180-count AimL split into 16 steps of 11 barely moved the
            // camera (dot_x 0.04 per AimL) while the 30-count side turns worked;
            // keep each event >= 30 counts, keeping the total dx the same.
            let n = (dx.unsigned_abs() / 30).clamp(1, 16);
            let step = dx / n as i32;
            for _ in 0..n {
                self.emit(EV_REL, REL_X, step);
                self.emit(EV_SYN, SYN_REPORT, 0);
                thread::sleep(Duration::from_millis(2));
            }
        }

        fn pan_y(&mut self, dy: i32) {
            let n = (dy.unsigned_abs() / 30).clamp(1, 16);
            let step = dy / n as i32;
            for _ in 0..n {
                self.emit(EV_REL, REL_Y, step);
                self.emit(EV_SYN, SYN_REPORT, 0);
                thread::sleep(Duration::from_millis(2));
            }
        }
    }

    impl Drop for LinuxBackend {
        fn drop(&mut self) {
            self.set_sprint(false);
            unsafe { ioctl(self.uinput.as_raw_fd(), UI_DEV_DESTROY); }
        }
    }

    impl Backend for LinuxBackend {
        fn capture(&mut self, bgra: &mut [u8]) {
            if self.stdin.read_exact(bgra).is_err() {
                self.eof = true;
            }
        }

        fn send(&mut self, act: Act) {
            if !matches!(act, Act::Idle | Act::Sprint | Act::Jump | Act::AimL | Act::AimR) {
                self.set_sprint(false);
            }
            match act {
                Act::Idle => {}
                Act::Light => self.tap(BTN_LEFT),
                Act::Heavy => self.tap(BTN_RIGHT),
                Act::Dodge => self.tap(KEY_SPACE),
                Act::Heal => {
                    // Strafe/kite sideways while drinking the gourd so Wukong
                    // does not stand still while recovering health.
                    self.heal_side = !self.heal_side;
                    let strafe = if self.heal_side { KEY_A } else { KEY_D };
                    self.emit(EV_KEY, strafe, 1);
                    self.emit(EV_SYN, SYN_REPORT, 0);
                    thread::sleep(Duration::from_millis(20));
                    self.tap(KEY_R);
                    thread::sleep(Duration::from_millis(180));
                    self.emit(EV_KEY, strafe, 0);
                    self.emit(EV_SYN, SYN_REPORT, 0);
                }
                Act::Immob => self.tap(KEY_1),
                Act::Cloud => self.tap(KEY_2),
                Act::Lock => self.tap(BTN_MIDDLE),
                Act::Sweep => self.pan_x(960),
                Act::Fwd => self.hold(KEY_W, 220),
                Act::Interact => {
                    // ep168/ep173: the bot pressed E at a genuine [E] Offer Incense
                    // Keeper's Shrine prompt while sprinting past; the prompt vanished
                    // 70-135 ms later and the Rest menu never opened. The top of send()
                    // already released W+Shift; tap S briefly to kill the forward
                    // momentum so the character stays in the prompt range, then press E.
                    self.hold(KEY_S, 80);
                    self.hold(KEY_E, 50);
                }
                Act::AimL => self.pan_x(-180),
                Act::AimR => self.pan_x(180),
                Act::Sprint => self.set_sprint(true),
                Act::Left => { self.hold(KEY_A, 480); self.pan_x(-480); }
                Act::Right => { self.hold(KEY_D, 480); self.pan_x(480); }
                Act::Jump => if self.sprinting { self.tap(KEY_M); } else { self.hold_chord(KEY_W, KEY_M, 360); }
                Act::Map => { thread::sleep(Duration::from_millis(140)); self.hold(KEY_TAB, 80); }
                Act::Back => { self.hold(KEY_S, 750); self.pan_x(1280); }
            }
        }

        fn poll(&mut self) -> Ctrl {
            if self.eof { Ctrl::Quit } else { Ctrl::Run }
        }

        fn map_zoom_center(&mut self) {
            for _ in 0..8 {
                self.emit(EV_REL, REL_WHEEL, 1);
                self.emit(EV_SYN, SYN_REPORT, 0);
                thread::sleep(Duration::from_millis(30));
            }
            thread::sleep(Duration::from_millis(120));
            self.tap(BTN_MIDDLE);
            thread::sleep(Duration::from_millis(120));
        }

        fn pitch_step(&mut self, dy: i32) {
            self.pan_y(dy);
        }

        fn yaw_step(&mut self, dx: i32) {
            self.pan_x(dx);
        }

        fn stop_moving(&mut self) {
            self.set_sprint(false);
        }

        fn tap_esc(&mut self) {
            self.set_sprint(false);
            self.tap(KEY_ESC);
        }
    }
}
