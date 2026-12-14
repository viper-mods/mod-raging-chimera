//! Non-invasive **DualSense & DualSense Edge** haptics, adaptive triggers, and lightbar engine
//! for **Raging Chimera** (`v0.1.1`).
//!
//! Safety & compatibility invariants:
//! 1. **Zero inline hooks / zero detours** — never fights `dualsense-options`,
//!    `dualsense-edge-mapper`, or GTA VI's own HID stack.
//! 2. **Runtime output reports ONLY** (`USB 0x02` 48/64-byte or `BT 0x31` 78-byte with IEEE
//!    CRC-32 seed `0xA2`). NEVER sends DualSense Edge feature/NVRAM/profile reports (`0x60..0x8F`).
//! 3. **Immediate clean release** — writes ONLY while a Chimera is active (Wild Hunt within 65 m
//!    or Mounted Tamed Flight) and no menu is open; immediately sends a neutral `Off` release
//!    report (`R2=0x05`, `L2=0x05`, `motors=0`) when despawning, dismounting, opening a menu,
//!    disabling DualSense feedback, or unloading.
//! 4. **Cooperative `viper-dualsense-options` bus bridge** — when `dualsense-options v0.3.9+` is
//!    loaded, also streams compatible flight/boss telemetry into `aircraft_haptics`.

use libm::sinf;
use viper::{Args, Game};

use crate::ai::{BossPhase, Maneuver};
use crate::config::Config;

// ── Sony DualSense / DualSense Edge HID Constants ───────────────────────────────────────

pub const SONY_VID: u16 = 0x054C;
pub const PID_DUALSENSE: u16 = 0x0CE6;
pub const PID_DUALSENSE_EDGE: u16 = 0x0DF2;

pub const DS_USB_REPORT_ID: u8 = 0x02;
pub const DS_USB_REPORT_LEN: usize = 48;
pub const DS_USB_PAYLOAD_OFFSET: usize = 1;

pub const DS_BT_REPORT_ID: u8 = 0x31;
pub const DS_BT_REPORT_LEN: usize = 78;
pub const DS_BT_PAYLOAD_OFFSET: usize = 2;
pub const DS_BT_CRC_OFFSET: usize = 74;
pub const DS_BT_CRC_SEED: u8 = 0xA2;

pub const FLAG0_COMPATIBLE_VIBRATION: u8 = 0x01;
pub const FLAG0_HAPTICS_SELECT: u8 = 0x02;
pub const FLAG0_RIGHT_TRIGGER_ENABLE: u8 = 0x04;
pub const FLAG0_LEFT_TRIGGER_ENABLE: u8 = 0x08;
pub const FLAG1_LIGHTBAR_ENABLE: u8 = 0x04;

pub const PAYLOAD_VALID_FLAG0: usize = 0;
pub const PAYLOAD_VALID_FLAG1: usize = 1;
pub const PAYLOAD_MOTOR_RIGHT: usize = 2;
pub const PAYLOAD_MOTOR_LEFT: usize = 3;
pub const PAYLOAD_R2_EFFECT: usize = 10;
pub const PAYLOAD_L2_EFFECT: usize = 21;
pub const PAYLOAD_LIGHTBAR_R: usize = 44;
pub const PAYLOAD_LIGHTBAR_G: usize = 45;
pub const PAYLOAD_LIGHTBAR_B: usize = 46;

pub const TRIGGER_MODE_CONTINUOUS: u8 = 0x01;
pub const TRIGGER_MODE_OFF: u8 = 0x05;
pub const TRIGGER_MODE_FEEDBACK: u8 = 0x21;
pub const TRIGGER_MODE_VIBRATION: u8 = 0x26;

/// DualSense transport framing discovered from `HidP_GetCaps().OutputReportByteLength`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// USB `0x02` report (`48` or `64` bytes).
    Usb(usize),
    /// Bluetooth `0x31` report (`78` bytes with CRC-32 trailer).
    Bluetooth,
}

/// High-level adaptive trigger effect for R2 or L2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerEffect {
    Off,
    /// Smooth progressive resistance (`0x01`), great for L2 swoop/air-brake.
    Continuous { start: u8, force: u8 },
    /// 10-zone firm feedback (`0x21`), great for heavy climb / boost thrust.
    Feedback { start_zone: u8, strength: u8 },
    /// Rhythmic trigger vibration (`0x26`), great for wing-beats, roars & shockwaves.
    Vibration { start: u8, amplitude: u8, freq_hz: u8 },
}

impl TriggerEffect {
    pub fn encode(self) -> [u8; 11] {
        let mut out = [0u8; 11];
        match self {
            TriggerEffect::Off => {
                out[0] = TRIGGER_MODE_OFF;
            }
            TriggerEffect::Continuous { start, force } => {
                out[0] = TRIGGER_MODE_CONTINUOUS;
                out[1] = start;
                out[2] = force;
            }
            TriggerEffect::Feedback { start_zone, strength } => {
                out[0] = TRIGGER_MODE_FEEDBACK;
                let start = start_zone.min(9);
                let s = strength.clamp(1, 8).saturating_sub(1) as u32;
                let mut mask: u16 = 0;
                let mut packed: u32 = 0;
                for z in start..10 {
                    mask |= 1u16 << z;
                    packed |= (s & 0x7) << (3 * z);
                }
                out[1] = (mask & 0xFF) as u8;
                out[2] = ((mask >> 8) & 0xFF) as u8;
                out[3] = (packed & 0xFF) as u8;
                out[4] = ((packed >> 8) & 0xFF) as u8;
                out[5] = ((packed >> 16) & 0xFF) as u8;
                out[6] = ((packed >> 24) & 0xFF) as u8;
            }
            TriggerEffect::Vibration { start, amplitude, freq_hz } => {
                out[0] = TRIGGER_MODE_VIBRATION;
                let start_z = ((start as u16) * 9 / 255).min(8) as u8;
                let amp = ((amplitude as u16) * 7 / 255).clamp(1, 7) as u32;
                let mut mask: u16 = 0;
                let mut packed: u32 = 0;
                for z in start_z..10 {
                    mask |= 1u16 << z;
                    packed |= (amp & 0x7) << (3 * z);
                }
                out[1] = (mask & 0xFF) as u8;
                out[2] = ((mask >> 8) & 0xFF) as u8;
                out[3] = (packed & 0xFF) as u8;
                out[4] = ((packed >> 8) & 0xFF) as u8;
                out[5] = ((packed >> 16) & 0xFF) as u8;
                out[6] = ((packed >> 24) & 0xFF) as u8;
                out[9] = freq_hz.clamp(8, 120);
            }
        }
        out
    }
}

/// One-shot combat / event shockwave impulse kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HapticImpulse {
    FireStrike,
    DiveImpact,
    PhaseEnrage,
    StaggerCrash,
    TamedBond,
    MeleeHit,
    RoarTelegraph,
}

impl HapticImpulse {
    pub const fn duration_ms(self) -> u64 {
        match self {
            HapticImpulse::FireStrike => 420,
            HapticImpulse::DiveImpact => 520,
            HapticImpulse::PhaseEnrage => 650,
            HapticImpulse::StaggerCrash => 460,
            HapticImpulse::TamedBond => 700,
            HapticImpulse::MeleeHit => 280,
            HapticImpulse::RoarTelegraph => 500,
        }
    }
}

/// Complete desired DualSense output state for one tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HapticsFrame {
    pub motor_left: u8,
    pub motor_right: u8,
    pub r2: TriggerEffect,
    pub l2: TriggerEffect,
    pub lightbar: Option<[u8; 3]>,
    pub apply_triggers: bool,
    pub apply_haptics: bool,
}

impl HapticsFrame {
    /// Clean neutral release report: zeroes motors, resets R2/L2 to `Off (0x05)`, and leaves
    /// lightbar flag unset so GTA VI immediately resumes its own LED control.
    pub const fn neutral() -> Self {
        Self {
            motor_left: 0,
            motor_right: 0,
            r2: TriggerEffect::Off,
            l2: TriggerEffect::Off,
            lightbar: None,
            apply_triggers: true,
            apply_haptics: true,
        }
    }
}

/// Live Chimera snapshot passed into `synthesize_frame` (100% pure & host unit-tested).
#[derive(Clone, Copy, Debug)]
pub struct ChimeraFeedbackInput {
    pub active: bool,
    pub mounted: bool,
    pub phase: BossPhase,
    pub maneuver: Maneuver,
    pub wing_phase: f32,
    pub airborne: bool,
    pub speed: f32,
    pub boost: bool,
    pub ascend: bool,
    pub descend: bool,
    pub player_dist: f32,
    pub active_impulse: Option<(HapticImpulse, f32)>,
}

/// Computes the IEEE 802.3 CRC-32 over `[DS_BT_CRC_SEED, report_prefix]` for BT `0x31` reports.
pub fn dualsense_bt_crc32(report_prefix: &[u8]) -> u32 {
    fn step(mut crc: u32, byte: u8) -> u32 {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
        crc
    }
    let mut crc = step(0xFFFF_FFFF, DS_BT_CRC_SEED);
    for &b in report_prefix {
        crc = step(crc, b);
    }
    !crc
}

/// Encodes a [`HapticsFrame`] into a valid DualSense / DualSense Edge USB (`0x02`) or Bluetooth
/// (`0x31` + CRC-32) runtime output report buffer.
pub fn encode_output_report(frame: HapticsFrame, transport: Transport, bt_seq: u8) -> ([u8; DS_BT_REPORT_LEN], usize) {
    let mut buf = [0u8; DS_BT_REPORT_LEN];
    let (payload_off, total_len) = match transport {
        Transport::Usb(len) => {
            buf[0] = DS_USB_REPORT_ID;
            (DS_USB_PAYLOAD_OFFSET, len.clamp(DS_USB_REPORT_LEN, 64))
        }
        Transport::Bluetooth => {
            buf[0] = DS_BT_REPORT_ID;
            buf[1] = ((bt_seq & 0x0F) << 4) | 0x02;
            (DS_BT_PAYLOAD_OFFSET, DS_BT_REPORT_LEN)
        }
    };

    let p = &mut buf[payload_off..payload_off + 47];
    let mut flag0 = 0u8;
    let mut flag1 = 0u8;

    if frame.apply_haptics {
        flag0 |= FLAG0_COMPATIBLE_VIBRATION | FLAG0_HAPTICS_SELECT;
        p[PAYLOAD_MOTOR_RIGHT] = frame.motor_right;
        p[PAYLOAD_MOTOR_LEFT] = frame.motor_left;
    }
    if frame.apply_triggers {
        flag0 |= FLAG0_RIGHT_TRIGGER_ENABLE | FLAG0_LEFT_TRIGGER_ENABLE;
        p[PAYLOAD_R2_EFFECT..PAYLOAD_R2_EFFECT + 11].copy_from_slice(&frame.r2.encode());
        p[PAYLOAD_L2_EFFECT..PAYLOAD_L2_EFFECT + 11].copy_from_slice(&frame.l2.encode());
    }
    if let Some([r, g, b]) = frame.lightbar {
        flag1 |= FLAG1_LIGHTBAR_ENABLE;
        p[PAYLOAD_LIGHTBAR_R] = r;
        p[PAYLOAD_LIGHTBAR_G] = g;
        p[PAYLOAD_LIGHTBAR_B] = b;
    }

    p[PAYLOAD_VALID_FLAG0] = flag0;
    p[PAYLOAD_VALID_FLAG1] = flag1;

    if matches!(transport, Transport::Bluetooth) {
        let crc = dualsense_bt_crc32(&buf[..DS_BT_CRC_OFFSET]);
        buf[DS_BT_CRC_OFFSET..DS_BT_CRC_OFFSET + 4].copy_from_slice(&crc.to_le_bytes());
    }

    (buf, total_len)
}

fn scale_u8(val: f32, strength_pct: u8) -> u8 {
    let s = (strength_pct.min(100) as f32) / 100.0;
    (val * s).clamp(0.0, 255.0) as u8
}

/// Synthesizes the live Chimera DualSense haptics, adaptive triggers, and lightbar color.
pub fn synthesize_frame(cfg: &Config, inp: &ChimeraFeedbackInput) -> Option<HapticsFrame> {
    if !cfg.dualsense_enabled || !inp.active {
        return None;
    }
    // Only assert DualSense feedback while Mounted/Flying OR while a Wild Chimera is within 65 m.
    if !inp.mounted && (inp.phase == BossPhase::Tamed || inp.player_dist > 65.0) {
        return None;
    }

    let str_pct = cfg.dualsense_strength;
    let mut left_f = 0.0f32;
    let mut right_f = 0.0f32;
    let mut r2 = TriggerEffect::Off;
    let mut l2 = TriggerEffect::Off;
    let mut rgb: Option<[u8; 3]> = None;

    let beat = sinf(inp.wing_phase);
    let downstroke = ((beat - 0.15) / 0.85).clamp(0.0, 1.0);

    if inp.mounted {
        // ── Mounted 3D Flight & Ground Riding ───────────────────────────────────────────
        let spd_norm = (inp.speed / 66.0).clamp(0.0, 1.0);

        if inp.airborne {
            // Rhythmic low-freq wing-beat thump on downstroke + airspeed wind flutter on right motor.
            left_f = downstroke * if inp.boost { 165.0 } else if inp.ascend { 125.0 } else { 80.0 };
            right_f = spd_norm * if inp.boost { 150.0 } else { 75.0 };

            // R2 (Ascend / Wing Thrust): rhythmic wing-beat vibration, firmer during boost/climb.
            if inp.boost {
                r2 = TriggerEffect::Vibration {
                    start: 28,
                    amplitude: scale_u8(220.0, str_pct).max(32),
                    freq_hz: 38,
                };
            } else if inp.ascend {
                r2 = TriggerEffect::Feedback {
                    start_zone: 2,
                    strength: ((3.0 + downstroke * 4.0) * (str_pct as f32 / 100.0)).clamp(1.0, 8.0) as u8,
                };
            } else {
                r2 = TriggerEffect::Vibration {
                    start: 56,
                    amplitude: scale_u8(70.0 + downstroke * 95.0, str_pct).max(20),
                    freq_hz: 18,
                };
            }

            // L2 (Swoop / Air-Brake): progressive resistance scaling cleanly with airspeed!
            let brake_force = scale_u8(45.0 + spd_norm * 185.0 + if inp.descend { 35.0 } else { 0.0 }, str_pct);
            l2 = TriggerEffect::Continuous {
                start: 24,
                force: brake_force.max(18),
            };
        } else {
            // Ground tiger sprint stride rumble.
            left_f = (inp.speed / 22.0).clamp(0.0, 1.0) * 65.0 * downstroke;
            right_f = (inp.speed / 22.0).clamp(0.0, 1.0) * 35.0;
            r2 = TriggerEffect::Continuous {
                start: 64,
                force: scale_u8(55.0, str_pct),
            };
        }

        // Royal Teal / Emerald in flight (overridden to Flame Orange during Fire-Strike impulse!).
        rgb = Some([16, 215, 180]);
    } else {
        // ── Wild Boss Hunt Feedback (within 65 m) ───────────────────────────────────────
        let prox = (1.0 - (inp.player_dist / 38.0)).clamp(0.0, 1.0);
        let pulse = (0.5 + 0.5 * beat).clamp(0.0, 1.0);

        match inp.phase {
            BossPhase::ApexStalker => {
                left_f = prox * (55.0 + 45.0 * downstroke);
                right_f = prox * 30.0;
                rgb = Some([255, 140, 16]); // Amber
            }
            BossPhase::RagingTempest => {
                left_f = prox * (95.0 + 65.0 * downstroke);
                right_f = prox * (55.0 + 40.0 * pulse);
                // Pulsing Crimson lightbar
                let r_val = (175.0 + 80.0 * pulse) as u8;
                rgb = Some([r_val, 20, 12]);
                if matches!(inp.maneuver, Maneuver::DiveTelegraph | Maneuver::FieryDiveBomb) {
                    // Brief tactile trigger warning pulse during incoming dive-bomb!
                    let amp = scale_u8(175.0, str_pct).max(28);
                    r2 = TriggerEffect::Vibration { start: 32, amplitude: amp, freq_hz: 32 };
                    l2 = TriggerEffect::Vibration { start: 32, amplitude: amp, freq_hz: 32 };
                    left_f = left_f.max(180.0);
                    right_f = right_f.max(145.0);
                }
            }
            BossPhase::BrokenTameable => {
                // Warm golden heartbeat pulse as player approaches to tame!
                let tame_prox = (1.0 - (inp.player_dist / 16.0)).clamp(0.0, 1.0);
                left_f = tame_prox * 70.0 * pulse;
                right_f = tame_prox * 45.0 * pulse;
                rgb = Some([255, 215, 35]); // Shimmering Gold
            }
            BossPhase::Tamed | BossPhase::Slain => {}
        }
    }

    // Layer one-shot shockwave impulses (Fire-Strike, Dive Impact, Enrage Roar, Stagger Crash, Tamed!).
    if let Some((imp, decay)) = inp.active_impulse {
        let d = decay.clamp(0.0, 1.0);
        match imp {
            HapticImpulse::FireStrike => {
                left_f = left_f.max(235.0 * d);
                right_f = right_f.max(210.0 * d);
                r2 = TriggerEffect::Vibration {
                    start: 16,
                    amplitude: scale_u8(230.0 * d, str_pct).max(32),
                    freq_hz: 48,
                };
                rgb = Some([255, 95, 10]); // Flame Orange flash!
            }
            HapticImpulse::DiveImpact | HapticImpulse::StaggerCrash => {
                left_f = left_f.max(255.0 * d);
                right_f = right_f.max(195.0 * d);
            }
            HapticImpulse::PhaseEnrage | HapticImpulse::RoarTelegraph => {
                left_f = left_f.max(220.0 * d);
                right_f = right_f.max(170.0 * d);
                let amp = scale_u8(190.0 * d, str_pct).max(28);
                r2 = TriggerEffect::Vibration { start: 24, amplitude: amp, freq_hz: 30 };
            }
            HapticImpulse::MeleeHit => {
                left_f = left_f.max(190.0 * d);
                right_f = right_f.max(130.0 * d);
            }
            HapticImpulse::TamedBond => {
                left_f = left_f.max(120.0 * d);
                right_f = right_f.max(160.0 * d);
                rgb = Some([255, 220, 60]);
            }
        }
    }

    Some(HapticsFrame {
        motor_left: if cfg.dualsense_haptics { scale_u8(left_f, str_pct) } else { 0 },
        motor_right: if cfg.dualsense_haptics { scale_u8(right_f, str_pct) } else { 0 },
        r2: if cfg.dualsense_triggers { r2 } else { TriggerEffect::Off },
        l2: if cfg.dualsense_triggers { l2 } else { TriggerEffect::Off },
        lightbar: if cfg.dualsense_lightbar { rgb } else { None },
        apply_triggers: cfg.dualsense_triggers,
        apply_haptics: cfg.dualsense_haptics,
    })
}

// ── Runtime DualSense Manager (Direct Non-Invasive HID + Cooperative Bus Bridge) ────────

pub struct DualSenseDriver {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    hid: win_hid::HidDevice,
    bt_seq: u8,
    was_active: bool,
    last_sent_ms: u64,
    last_bus_retry_ms: u64,
    impulse: Option<(HapticImpulse, u64, u64)>, // (kind, start_ms, end_ms)
}

impl Default for DualSenseDriver {
    fn default() -> Self {
        Self {
            #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
            hid: win_hid::HidDevice::new(),
            bt_seq: 0,
            was_active: false,
            last_sent_ms: 0,
            last_bus_retry_ms: 0,
            impulse: None,
        }
    }
}

impl DualSenseDriver {
    /// Queues a short combat/roar/fire-strike shockwave impulse.
    pub fn trigger_impulse(&mut self, kind: HapticImpulse, now_ms: u64) {
        self.impulse = Some((kind, now_ms, now_ms.saturating_add(kind.duration_ms())));
    }

    /// Immediately sends a neutral `Off` release report if we previously wrote to the controller
    /// so GTA VI and `dualsense-options` cleanly resume control with zero lingering resistance.
    pub fn release(&mut self) {
        if !self.was_active {
            return;
        }
        self.was_active = false;
        self.impulse = None;
        self.write_frame(HapticsFrame::neutral());
    }

    /// Closes any open shared HID handle cleanly on mod unload (after releasing neutral state).
    pub fn shutdown(&mut self) {
        self.release();
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        self.hid.close();
    }

    /// Periodic update (~50 ms): synthesizes & dispatches DualSense feedback, or releases cleanly.
    pub fn update(&mut self, g: &Game<'_>, cfg: &Config, now_ms: u64, menu_open: bool, mut inp: ChimeraFeedbackInput) {
        if menu_open || !cfg.dualsense_enabled || !inp.active {
            self.release();
            return;
        }

        // Compute active impulse decay (1.0 -> 0.0).
        inp.active_impulse = match self.impulse {
            Some((kind, start, end)) if now_ms < end && end > start => {
                let frac = (end - now_ms) as f32 / (end - start) as f32;
                Some((kind, frac.clamp(0.0, 1.0)))
            }
            _ => {
                self.impulse = None;
                None
            }
        };

        let Some(frame) = synthesize_frame(cfg, &inp) else {
            self.release();
            return;
        };

        if now_ms.saturating_sub(self.last_sent_ms) < 40 {
            return;
        }
        self.last_sent_ms = now_ms;
        self.was_active = true;

        // 1. Direct non-invasive HID runtime output report (USB 0x02 or BT 0x31 + CRC-32).
        self.write_frame(frame);

        // 2. Cooperative bridge to `viper-dualsense-options::aircraft_haptics` (if installed).
        if now_ms >= self.last_bus_retry_ms {
            let turb_milli = ((frame.motor_right as u32) * 1000 / 255).min(1000);
            let g_centi = 100i32 + ((frame.motor_left as i32) * 650 / 255);
            let ab_u32 = if inp.boost || matches!(inp.active_impulse, Some((HapticImpulse::FireStrike, _))) { 1u32 } else { 0u32 };
            let shock_milli = inp.active_impulse.map(|(_, d)| (d * 1000.0) as u32).unwrap_or(0);
            let args = Args::new()
                .with(turb_milli)
                .with(g_centi)
                .with(ab_u32)
                .with(shock_milli);
            if g.call_export("viper-dualsense-options", "aircraft_haptics", &args).is_err() {
                self.last_bus_retry_ms = now_ms.saturating_add(5_000);
            }
        }
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    fn write_frame(&mut self, frame: HapticsFrame) {
        let now = viper_rt::sys::now_ms();
        let Some(transport) = self.hid.ensure_open(now) else {
            return;
        };
        self.bt_seq = self.bt_seq.wrapping_add(1);
        let (buf, len) = encode_output_report(frame, transport, self.bt_seq);
        self.hid.write_report(&buf[..len]);
    }

    #[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
    fn write_frame(&mut self, _frame: HapticsFrame) {
        self.bt_seq = self.bt_seq.wrapping_add(1);
    }

    /// Returns a human-readable connection status for the F8 DualSense submenu.
    pub fn status_label(&self) -> &'static str {
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            self.hid.status_label()
        }
        #[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
        {
            "Standby"
        }
    }
}

// ── Zero-Import Windows x64 Shared-Access DualSense HID Writer ──────────────────────────

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod win_hid {
    use alloc::vec;
    use alloc::vec::Vec;
    use core::ffi::c_void;
    use viper_rt::win32;

    use super::{
        Transport, DS_BT_REPORT_LEN, DS_USB_REPORT_LEN, PID_DUALSENSE, PID_DUALSENSE_EDGE,
        SONY_VID,
    };

    type Handle = *mut c_void;
    const INVALID_HANDLE: isize = -1;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_RW: u32 = 0x0000_0001 | 0x0000_0002;
    const OPEN_EXISTING: u32 = 3;
    const DIGCF_PRESENT: u32 = 0x0000_0002;
    const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SpDeviceInterfaceData {
        cb_size: u32,
        interface_class_guid: Guid,
        flags: u32,
        reserved: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct HiddAttributes {
        size: u32,
        vendor_id: u16,
        product_id: u16,
        version_number: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct HidpCaps {
        usage: u16,
        usage_page: u16,
        input_report_byte_length: u16,
        output_report_byte_length: u16,
        feature_report_byte_length: u16,
        reserved: [u16; 17],
        rest: [u16; 10],
    }

    type LoadLibraryWFn = unsafe extern "system" fn(*const u16) -> *const u8;
    type CreateFileWFn = unsafe extern "system" fn(*const u16, u32, u32, *const c_void, u32, u32, Handle) -> Handle;
    type WriteFileFn = unsafe extern "system" fn(Handle, *const u8, u32, *mut u32, *mut c_void) -> i32;
    type CloseHandleFn = unsafe extern "system" fn(Handle) -> i32;
    type HidDGetHidGuidFn = unsafe extern "system" fn(*mut Guid);
    type HidDGetAttributesFn = unsafe extern "system" fn(Handle, *mut HiddAttributes) -> u8;
    type HidDGetPreparsedDataFn = unsafe extern "system" fn(Handle, *mut *mut c_void) -> u8;
    type HidDFreePreparsedDataFn = unsafe extern "system" fn(*mut c_void) -> u8;
    type HidPGetCapsFn = unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> i32;
    type SetupDiGetClassDevsWFn = unsafe extern "system" fn(*const Guid, *const u16, Handle, u32) -> Handle;
    type SetupDiEnumDeviceInterfacesFn = unsafe extern "system" fn(Handle, *const c_void, *const Guid, u32, *mut SpDeviceInterfaceData) -> i32;
    type SetupDiGetDeviceInterfaceDetailWFn = unsafe extern "system" fn(Handle, *mut SpDeviceInterfaceData, *mut u8, u32, *mut u32, *mut c_void) -> i32;
    type SetupDiDestroyDeviceInfoListFn = unsafe extern "system" fn(Handle) -> i32;

    struct WinHidApi {
        create_file: CreateFileWFn,
        write_file: WriteFileFn,
        close_handle: CloseHandleFn,
        get_hid_guid: HidDGetHidGuidFn,
        get_attrs: HidDGetAttributesFn,
        get_ppd: HidDGetPreparsedDataFn,
        free_ppd: HidDFreePreparsedDataFn,
        get_caps: HidPGetCapsFn,
        get_class_devs: SetupDiGetClassDevsWFn,
        enum_ifaces: SetupDiEnumDeviceInterfacesFn,
        get_detail: SetupDiGetDeviceInterfaceDetailWFn,
        destroy_list: SetupDiDestroyDeviceInfoListFn,
    }

    fn resolve_with_load(dll: &str, name: &str) -> Option<*const c_void> {
        // SAFETY: reads host PEB loader table for already-loaded DLLs.
        if let Some(p) = unsafe { win32::resolve_proc(dll, name) } {
            return Some(p);
        }
        // SAFETY: resolves host LoadLibraryW from kernelbase/kernel32 via PEB.
        let load_ptr = unsafe {
            win32::resolve_proc("kernelbase.dll", "LoadLibraryW")
                .or_else(|| win32::resolve_proc("kernel32.dll", "LoadLibraryW"))
        }?;
        let mut wide: Vec<u16> = dll.encode_utf16().collect();
        wide.push(0);
        // SAFETY: resolved host LoadLibraryW with NUL-terminated UTF-16 DLL name.
        unsafe {
            let load_lib: LoadLibraryWFn = core::mem::transmute(load_ptr);
            let _ = load_lib(wide.as_ptr());
            win32::resolve_proc(dll, name)
        }
    }

    impl WinHidApi {
        fn resolve() -> Option<Self> {
            let k = |name: &str| unsafe {
                win32::resolve_proc("kernelbase.dll", name)
                    .or_else(|| win32::resolve_proc("kernel32.dll", name))
            };
            unsafe {
                Some(Self {
                    create_file: core::mem::transmute(k("CreateFileW")?),
                    write_file: core::mem::transmute(k("WriteFile")?),
                    close_handle: core::mem::transmute(k("CloseHandle")?),
                    get_hid_guid: core::mem::transmute(resolve_with_load("hid.dll", "HidD_GetHidGuid")?),
                    get_attrs: core::mem::transmute(resolve_with_load("hid.dll", "HidD_GetAttributes")?),
                    get_ppd: core::mem::transmute(resolve_with_load("hid.dll", "HidD_GetPreparsedData")?),
                    free_ppd: core::mem::transmute(resolve_with_load("hid.dll", "HidD_FreePreparsedData")?),
                    get_caps: core::mem::transmute(resolve_with_load("hid.dll", "HidP_GetCaps")?),
                    get_class_devs: core::mem::transmute(resolve_with_load("setupapi.dll", "SetupDiGetClassDevsW")?),
                    enum_ifaces: core::mem::transmute(resolve_with_load("setupapi.dll", "SetupDiEnumDeviceInterfaces")?),
                    get_detail: core::mem::transmute(resolve_with_load("setupapi.dll", "SetupDiGetDeviceInterfaceDetailW")?),
                    destroy_list: core::mem::transmute(resolve_with_load("setupapi.dll", "SetupDiDestroyDeviceInfoList")?),
                })
            }
        }
    }

    pub struct HidDevice {
        api: Option<WinHidApi>,
        api_tried: bool,
        handle: Handle,
        transport: Option<Transport>,
        is_edge: bool,
        next_probe_ms: u64,
    }

    impl HidDevice {
        pub const fn new() -> Self {
            Self {
                api: None,
                api_tried: false,
                handle: core::ptr::null_mut(),
                transport: None,
                is_edge: false,
                next_probe_ms: 0,
            }
        }

        pub fn status_label(&self) -> &'static str {
            match (self.transport, self.is_edge) {
                (Some(Transport::Usb(_)), true) => "DualSense Edge (USB)",
                (Some(Transport::Bluetooth), true) => "DualSense Edge (BT)",
                (Some(Transport::Usb(_)), false) => "DualSense (USB)",
                (Some(Transport::Bluetooth), false) => "DualSense (BT)",
                (None, _) => "No DualSense detected (Bus bridge active)",
            }
        }

        pub fn close(&mut self) {
            if !self.handle.is_null() {
                if let Some(api) = &self.api {
                    // SAFETY: valid opened HID handle.
                    unsafe { (api.close_handle)(self.handle) };
                }
                self.handle = core::ptr::null_mut();
            }
            self.transport = None;
        }

        pub fn ensure_open(&mut self, now_ms: u64) -> Option<Transport> {
            if !self.handle.is_null() {
                return self.transport;
            }
            if now_ms < self.next_probe_ms {
                return None;
            }
            self.next_probe_ms = now_ms.saturating_add(4_000);

            if !self.api_tried {
                self.api_tried = true;
                self.api = WinHidApi::resolve();
            }
            let api = self.api.as_ref()?;

            let mut guid = Guid::default();
            // SAFETY: valid stack GUID pointer.
            unsafe { (api.get_hid_guid)(&mut guid) };
            let dev_info = unsafe {
                (api.get_class_devs)(
                    &guid,
                    core::ptr::null(),
                    core::ptr::null_mut(),
                    DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
                )
            };
            if dev_info.is_null() || dev_info as isize == INVALID_HANDLE {
                return None;
            }

            let mut found: Option<(Handle, Transport, bool)> = None;
            for idx in 0..64u32 {
                let mut if_data = SpDeviceInterfaceData {
                    cb_size: core::mem::size_of::<SpDeviceInterfaceData>() as u32,
                    ..Default::default()
                };
                let ok = unsafe {
                    (api.enum_ifaces)(dev_info, core::ptr::null(), &guid, idx, &mut if_data)
                };
                if ok == 0 {
                    break;
                }
                let mut req_bytes = 0u32;
                unsafe {
                    (api.get_detail)(
                        dev_info,
                        &mut if_data,
                        core::ptr::null_mut(),
                        0,
                        &mut req_bytes,
                        core::ptr::null_mut(),
                    );
                }
                if req_bytes < 8 || req_bytes > 2048 {
                    continue;
                }
                let mut detail_buf = vec![0u8; req_bytes as usize];
                // On x64 Windows, SP_DEVICE_INTERFACE_DETAIL_DATA_W.cbSize is 8 bytes!
                detail_buf[0..4].copy_from_slice(&8u32.to_le_bytes());
                let ok2 = unsafe {
                    (api.get_detail)(
                        dev_info,
                        &mut if_data,
                        detail_buf.as_mut_ptr(),
                        req_bytes,
                        &mut req_bytes,
                        core::ptr::null_mut(),
                    )
                };
                if ok2 == 0 {
                    continue;
                }
                let path_ptr = unsafe { detail_buf.as_ptr().add(4) as *const u16 };
                let h = unsafe {
                    (api.create_file)(
                        path_ptr,
                        GENERIC_WRITE,
                        FILE_SHARE_RW,
                        core::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        core::ptr::null_mut(),
                    )
                };
                if h.is_null() || h as isize == INVALID_HANDLE {
                    continue;
                }

                let mut attrs = HiddAttributes {
                    size: core::mem::size_of::<HiddAttributes>() as u32,
                    ..Default::default()
                };
                let attrs_ok = unsafe { (api.get_attrs)(h, &mut attrs) } != 0;
                if !attrs_ok
                    || attrs.vendor_id != SONY_VID
                    || (attrs.product_id != PID_DUALSENSE && attrs.product_id != PID_DUALSENSE_EDGE)
                {
                    unsafe { (api.close_handle)(h) };
                    continue;
                }

                let mut ppd: *mut c_void = core::ptr::null_mut();
                let mut transport = None;
                if unsafe { (api.get_ppd)(h, &mut ppd) } != 0 && !ppd.is_null() {
                    let mut caps = HidpCaps::default();
                    if unsafe { (api.get_caps)(ppd, &mut caps) } >= 0 {
                        let out_len = caps.output_report_byte_length as usize;
                        if out_len == DS_BT_REPORT_LEN {
                            transport = Some(Transport::Bluetooth);
                        } else if out_len == DS_USB_REPORT_LEN || out_len == 64 {
                            transport = Some(Transport::Usb(out_len));
                        }
                    }
                    unsafe { (api.free_ppd)(ppd) };
                }

                if let Some(tr) = transport {
                    found = Some((h, tr, attrs.product_id == PID_DUALSENSE_EDGE));
                    break;
                } else {
                    unsafe { (api.close_handle)(h) };
                }
            }

            unsafe { (api.destroy_list)(dev_info) };

            if let Some((h, tr, is_edge)) = found {
                self.handle = h;
                self.transport = Some(tr);
                self.is_edge = is_edge;
                viper::log!("raging-chimera: connected {}", self.status_label());
                Some(tr)
            } else {
                None
            }
        }

        pub fn write_report(&mut self, report: &[u8]) {
            if self.handle.is_null() {
                return;
            }
            let Some(api) = &self.api else { return };
            let mut written = 0u32;
            // SAFETY: valid opened HID handle & exact report length buffer.
            let ok = unsafe {
                (api.write_file)(
                    self.handle,
                    report.as_ptr(),
                    report.len() as u32,
                    &mut written,
                    core::ptr::null_mut(),
                )
            };
            if ok == 0 {
                // Controller unplugged or sleep — close cleanly and re-probe later.
                self.close();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_and_bt_reports_encode_triggers_motors_lightbar_and_valid_crc32() {
        let frame = HapticsFrame {
            motor_left: 180,
            motor_right: 95,
            r2: TriggerEffect::Vibration { start: 32, amplitude: 200, freq_hz: 36 },
            l2: TriggerEffect::Continuous { start: 24, force: 160 },
            lightbar: Some([16, 215, 180]),
            apply_triggers: true,
            apply_haptics: true,
        };

        let (usb, usb_len) = encode_output_report(frame, Transport::Usb(48), 0);
        assert_eq!(usb_len, 48);
        assert_eq!(usb[0], DS_USB_REPORT_ID);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_MOTOR_RIGHT], 95);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_MOTOR_LEFT], 180);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_R2_EFFECT], TRIGGER_MODE_VIBRATION);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_L2_EFFECT], TRIGGER_MODE_CONTINUOUS);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_LIGHTBAR_R], 16);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_LIGHTBAR_G], 215);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_LIGHTBAR_B], 180);
        assert_ne!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_VALID_FLAG1] & FLAG1_LIGHTBAR_ENABLE, 0);

        let (bt, bt_len) = encode_output_report(frame, Transport::Bluetooth, 3);
        assert_eq!(bt_len, DS_BT_REPORT_LEN);
        assert_eq!(bt[0], DS_BT_REPORT_ID);
        assert_eq!(bt[1], 0x32);
        let expected_crc = dualsense_bt_crc32(&bt[..DS_BT_CRC_OFFSET]);
        let stored_crc = u32::from_le_bytes([
            bt[DS_BT_CRC_OFFSET],
            bt[DS_BT_CRC_OFFSET + 1],
            bt[DS_BT_CRC_OFFSET + 2],
            bt[DS_BT_CRC_OFFSET + 3],
        ]);
        assert_eq!(stored_crc, expected_crc);
    }

    #[test]
    fn neutral_release_resets_both_triggers_to_off_and_zeroes_motors() {
        let (usb, _) = encode_output_report(HapticsFrame::neutral(), Transport::Usb(48), 0);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_MOTOR_LEFT], 0);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_MOTOR_RIGHT], 0);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_R2_EFFECT], TRIGGER_MODE_OFF);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_L2_EFFECT], TRIGGER_MODE_OFF);
        assert_eq!(usb[DS_USB_PAYLOAD_OFFSET + PAYLOAD_VALID_FLAG1] & FLAG1_LIGHTBAR_ENABLE, 0);
    }

    #[test]
    fn synthesize_frame_covers_mounted_flight_wild_phases_and_respects_toggles() {
        let mut cfg = Config::default();
        cfg.dualsense_strength = 100;

        // Mounted flying + boost + Fire-Strike impulse -> Flame Orange lightbar + strong R2/L2 + rumble
        let fly = ChimeraFeedbackInput {
            active: true,
            mounted: true,
            phase: BossPhase::Tamed,
            maneuver: Maneuver::CircleOverhead,
            wing_phase: 1.4,
            airborne: true,
            speed: 55.0,
            boost: true,
            ascend: true,
            descend: false,
            player_dist: 0.0,
            active_impulse: Some((HapticImpulse::FireStrike, 1.0)),
        };
        let f1 = synthesize_frame(&cfg, &fly).expect("mounted flight produces frame");
        assert!(f1.motor_left >= 200);
        assert!(matches!(f1.r2, TriggerEffect::Vibration { .. }));
        assert!(matches!(f1.l2, TriggerEffect::Continuous { .. }));
        assert_eq!(f1.lightbar, Some([255, 95, 10]));

        // Wild Phase 3 Broken / Tameable nearby -> Gold lightbar + warm pulse
        let broken = ChimeraFeedbackInput {
            active: true,
            mounted: false,
            phase: BossPhase::BrokenTameable,
            maneuver: Maneuver::BrokenDown,
            wing_phase: 1.5,
            airborne: false,
            speed: 0.0,
            boost: false,
            ascend: false,
            descend: false,
            player_dist: 4.0,
            active_impulse: None,
        };
        let f2 = synthesize_frame(&cfg, &broken).expect("broken phase nearby produces frame");
        assert_eq!(f2.lightbar, Some([255, 215, 35]));
        assert!(f2.motor_left > 0);

        // Disabled toggle yields None (cleanly silent!)
        cfg.dualsense_enabled = false;
        assert!(synthesize_frame(&cfg, &fly).is_none());
    }
}
