//! Intelligent 3-phase Chimera Boss AI:
//! - Lead-target intercept prediction (adapts cleanly to sprinting, cars, boats, and aircraft)
//! - Phase 1 (Apex Stalker, 100%–60% HP): aerial circling, flanking pounces & serpent tail-whips
//! - Phase 2 (Raging Tempest, 60%–20% HP): crimson rage aura, gunfire evasion jukes, telegraphed
//!   fiery dive-bombs with dodgeable 4.5 s Stagger Window (+50% bonus weakpoint damage!)
//! - Phase 3 (Broken / Tameable, <= 20% HP or 3 dive-staggers): crashes down in a 20 s Golden
//!   Tameable aura so the player can TAME it (E / Y / Triangle) or SLAY it — otherwise Second Wind!

use alloc::format;
use alloc::string::String;
use libm::{atan2f, cosf, sinf, sqrtf};
use viper::Vec3;

use crate::config::Difficulty;

/// Boss lifecycle phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BossPhase {
    /// 100%–60% HP: circling overhead, flanking pounces, rapid ground-to-air leaps.
    ApexStalker,
    /// 60%–20% HP: blazing rage aura, lateral gunfire evasion jukes, fiery dive-bombs.
    RagingTempest,
    /// <= 20% HP (or 3 dive-staggers): wounded & golden-tameable for 20 seconds.
    BrokenTameable,
    /// Permanently tamed & bonded to the player.
    Tamed,
    /// Defeated / slain.
    Slain,
}

impl BossPhase {
    pub const fn label(self) -> &'static str {
        match self {
            BossPhase::ApexStalker => "PHASE I · APEX STALKER",
            BossPhase::RagingTempest => "PHASE II · RAGING TEMPEST",
            BossPhase::BrokenTameable => "BROKEN · APPROACH TO TAME [E/Y]",
            BossPhase::Tamed => "BONDED CHIMERA MOUNT",
            BossPhase::Slain => "CHIMERA SLAIN",
        }
    }
}

/// Tactical maneuver currently being executed by the Wild Chimera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maneuver {
    CircleOverhead,
    FlankPounce,
    MeleeFrenzy,
    GunfireEvade,
    DiveTelegraph,
    FieryDiveBomb,
    Staggered,
    BrokenDown,
}

/// Discrete combat events emitted by `BossBrain::step` for the game world to enact (VFX, damage, sound, alerts).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BossAction {
    None,
    PhaseChanged(BossPhase),
    MeleeStrike { damage: i32, tail_whip: bool },
    DiveWarning { target: Vec3 },
    DiveImpact { at: Vec3, missed_stagger: bool, damage: i32 },
    SecondWind,
    Slain,
}

/// Snapshot of the player's current tactical situation passed into `BossBrain::step`.
#[derive(Clone, Copy, Debug)]
pub struct TargetContext {
    pub pos: Vec3,
    pub vel: Vec3,
    pub in_vehicle: bool,
    pub in_air: bool,
    pub ground_z_at_chimera: f32,
    pub ground_z_at_target: f32,
}

/// Pure-math smart boss state machine (100% host unit-testable!).
#[derive(Clone, Debug)]
pub struct BossBrain {
    pub difficulty: Difficulty,
    pub hp: f32,
    pub max_hp: f32,
    pub phase: BossPhase,
    pub maneuver: Maneuver,
    pub pos: Vec3,
    pub vel: Vec3,
    pub heading: f32,
    pub pitch_rad: f32,
    pub bank_deg: f32,
    pub wing_phase: f32,
    pub orbit_angle: f32,
    pub orbit_dir: f32,
    pub state_timer_s: f32,
    pub attack_cooldown_s: f32,
    pub stagger_count: u8,
    pub recent_damage: f32,
    pub dive_target: Vec3,
    pub evade_sign: f32,
}

impl BossBrain {
    pub fn new(difficulty: Difficulty, spawn_pos: Vec3, tamed: bool) -> Self {
        let max_hp = difficulty.max_hp();
        Self {
            difficulty,
            hp: max_hp,
            max_hp,
            phase: if tamed { BossPhase::Tamed } else { BossPhase::ApexStalker },
            maneuver: Maneuver::CircleOverhead,
            pos: spawn_pos,
            vel: Vec3::ZERO,
            heading: 0.0,
            pitch_rad: 0.0,
            bank_deg: 0.0,
            wing_phase: 0.0,
            orbit_angle: 0.0,
            orbit_dir: 1.0,
            state_timer_s: 3.0,
            attack_cooldown_s: 1.5,
            stagger_count: 0,
            recent_damage: 0.0,
            dive_target: spawn_pos,
            evade_sign: 1.0,
        }
    }

    pub fn hp_ratio(&self) -> f32 {
        (self.hp / self.max_hp.max(1.0)).clamp(0.0, 1.0)
    }

    pub fn is_airborne(&self) -> bool {
        !matches!(
            self.maneuver,
            Maneuver::MeleeFrenzy | Maneuver::Staggered | Maneuver::BrokenDown
        )
    }

    pub fn is_raging(&self) -> bool {
        self.phase == BossPhase::RagingTempest
            || matches!(self.maneuver, Maneuver::DiveTelegraph | Maneuver::FieryDiveBomb)
    }

    pub fn is_staggered_or_broken(&self) -> bool {
        matches!(self.maneuver, Maneuver::Staggered | Maneuver::BrokenDown)
            || self.phase == BossPhase::BrokenTameable
    }

    pub fn dive_factor(&self) -> f32 {
        match self.maneuver {
            Maneuver::FieryDiveBomb => 1.0,
            Maneuver::FlankPounce => 0.65,
            Maneuver::GunfireEvade => 0.45,
            _ => 0.0,
        }
    }

    /// Applies incoming player damage, accounting for Stagger weakpoint multiplier (`1.5x`),
    /// phase transitions, gunfire evasion triggers, and Slay detection.
    pub fn apply_damage(&mut self, raw_amount: f32) -> BossAction {
        if raw_amount <= 0.0 || matches!(self.phase, BossPhase::Tamed | BossPhase::Slain) {
            return BossAction::None;
        }
        let mult = if self.maneuver == Maneuver::Staggered { 1.5 } else { 1.0 };
        let dmg = raw_amount * mult;
        self.hp = (self.hp - dmg).max(0.0);
        self.recent_damage += dmg;

        if self.hp <= 0.0 {
            self.phase = BossPhase::Slain;
            self.maneuver = Maneuver::BrokenDown;
            return BossAction::Slain;
        }

        // Phase 2 gunfire evasion juke when taking sustained hits mid-air!
        if self.phase == BossPhase::RagingTempest
            && self.recent_damage >= 130.0
            && matches!(self.maneuver, Maneuver::CircleOverhead | Maneuver::FlankPounce)
        {
            self.recent_damage = 0.0;
            self.evade_sign = -self.evade_sign;
            self.maneuver = Maneuver::GunfireEvade;
            self.state_timer_s = 1.35;
        }

        let ratio = self.hp_ratio();
        if self.phase == BossPhase::ApexStalker && ratio <= 0.60 {
            self.phase = BossPhase::RagingTempest;
            self.maneuver = Maneuver::CircleOverhead;
            self.state_timer_s = 2.0;
            return BossAction::PhaseChanged(BossPhase::RagingTempest);
        }
        if self.phase == BossPhase::RagingTempest && ratio <= 0.20 {
            self.enter_broken_tameable();
            return BossAction::PhaseChanged(BossPhase::BrokenTameable);
        }
        BossAction::None
    }

    /// Forces the Chimera into the 20-second Golden Tameable phase.
    pub fn enter_broken_tameable(&mut self) {
        self.phase = BossPhase::BrokenTameable;
        self.maneuver = Maneuver::BrokenDown;
        self.state_timer_s = 20.0;
        self.vel = Vec3::ZERO;
        self.bank_deg = 0.0;
    }

    /// Bonds the Chimera permanently to the player and restores full health.
    pub fn tame(&mut self) {
        self.phase = BossPhase::Tamed;
        self.maneuver = Maneuver::CircleOverhead;
        self.hp = self.max_hp;
        self.stagger_count = 0;
        self.recent_damage = 0.0;
    }

    /// Computes lead-target intercept point so cars/helicopters cannot trivially outrun the hunt.
    pub fn predict_intercept(&self, target: &TargetContext) -> Vec3 {
        let dist = self.pos.distance(target.pos);
        let speed = 28.0 * self.difficulty.speed_mult();
        let lead_t = (dist / speed.max(8.0)).clamp(0.15, 1.35);
        Vec3::new(
            target.pos.x + target.vel.x * lead_t,
            target.pos.y + target.vel.y * lead_t,
            target.pos.z + target.vel.z * (lead_t * 0.6),
        )
    }

    /// Advances the smart Wild Hunter AI by `dt` seconds.
    pub fn step(&mut self, dt: f32, target: &TargetContext) -> BossAction {
        let dt = dt.clamp(0.005, 0.12);
        if matches!(self.phase, BossPhase::Tamed | BossPhase::Slain) {
            return BossAction::None;
        }

        // Decay recent gunfire pressure tracker.
        self.recent_damage = (self.recent_damage - 40.0 * dt).max(0.0);
        self.attack_cooldown_s = (self.attack_cooldown_s - dt).max(0.0);
        self.state_timer_s -= dt;

        // Wing beat phase advances faster while raging or climbing.
        let flap_rate = match self.maneuver {
            Maneuver::BrokenDown | Maneuver::Staggered => 1.8,
            Maneuver::FieryDiveBomb => 4.0,
            Maneuver::GunfireEvade => 11.5,
            _ if self.is_raging() => 9.5,
            _ => 6.8,
        };
        let wrap_lim = core::f32::consts::TAU * 16.0;
        self.wing_phase += dt * flap_rate;
        if self.wing_phase >= wrap_lim {
            self.wing_phase -= wrap_lim;
        }

        let spd_m = self.difficulty.speed_mult();
        let to_target = target.pos - self.pos;
        let flat_dist = sqrtf(to_target.x * to_target.x + to_target.y * to_target.y);

        match self.maneuver {
            Maneuver::BrokenDown => {
                // Grounded & panting in Golden Tameable aura for 20 seconds (all 4 paws on ground).
                let gz = target.ground_z_at_chimera + 0.05;
                self.pos.z += (gz - self.pos.z) * (dt * 6.0).min(1.0);
                self.vel = Vec3::ZERO;
                self.bank_deg *= 0.85;
                self.pitch_rad *= 0.85;
                if self.state_timer_s <= 0.0 {
                    // Second Wind if player hesitated too long!
                    self.hp = (self.max_hp * 0.28).max(self.hp + self.max_hp * 0.20);
                    self.phase = BossPhase::RagingTempest;
                    self.maneuver = Maneuver::CircleOverhead;
                    self.state_timer_s = 3.0;
                    return BossAction::SecondWind;
                }
                BossAction::None
            }
            Maneuver::Staggered => {
                // Crashed after a dodged dive-bomb: 4.5 s weakpoint window (+50% dmg).
                let gz = target.ground_z_at_chimera + 0.05;
                self.pos.z += (gz - self.pos.z) * (dt * 8.0).min(1.0);
                self.vel = Vec3::ZERO;
                self.bank_deg *= 0.85;
                self.pitch_rad *= 0.85;
                if self.state_timer_s <= 0.0 {
                    if self.stagger_count >= 3 {
                        self.enter_broken_tameable();
                        return BossAction::PhaseChanged(BossPhase::BrokenTameable);
                    }
                    // Vault smoothly back into a low predatory orbit!
                    self.maneuver = Maneuver::CircleOverhead;
                    self.state_timer_s = 3.2;
                    self.vel = Vec3::new(0.0, 0.0, 9.0);
                }
                BossAction::None
            }
            Maneuver::CircleOverhead => {
                // Keep the Chimera low, cinematic, and continuously visible in the player's FOV.
                let orbit_r = if target.in_vehicle || target.in_air { 19.0 } else { 12.5 };
                let desired_alt = if target.in_air {
                    (target.pos.z + 6.5).max(target.ground_z_at_chimera + 7.5)
                } else {
                    (target.pos.z + if self.is_raging() { 10.5 } else { 7.5 })
                        .max(target.ground_z_at_chimera + 6.0)
                };
                self.orbit_angle += self.orbit_dir * dt * (0.95 * spd_m);
                let pred = self.predict_intercept(target);
                let goal = Vec3::new(
                    pred.x + cosf(self.orbit_angle) * orbit_r,
                    pred.y + sinf(self.orbit_angle) * orbit_r,
                    desired_alt,
                );
                self.steer_toward(goal, 19.0 * spd_m, dt, target.ground_z_at_chimera + 3.0);
                self.bank_deg += (self.orbit_dir * 24.0 - self.bank_deg) * (dt * 5.0).min(1.0);

                if self.state_timer_s <= 0.0 && flat_dist < 95.0 {
                    // Decide smartest next attack based on Phase & whether player is in a vehicle!
                    if self.phase == BossPhase::RagingTempest || target.in_vehicle || target.in_air {
                        self.dive_target = self.predict_intercept(target);
                        self.dive_target.z = target.ground_z_at_target + 0.15;
                        self.maneuver = Maneuver::DiveTelegraph;
                        self.state_timer_s = 1.60;
                        return BossAction::DiveWarning { target: self.dive_target };
                    } else {
                        self.maneuver = Maneuver::FlankPounce;
                        self.state_timer_s = 3.5;
                    }
                }
                BossAction::None
            }
            Maneuver::GunfireEvade => {
                // Sharp lateral corkscrew juke to dodge bullets while staying in-frame.
                let base_yaw = atan2f(-to_target.x, to_target.y);
                let side_yaw = base_yaw + self.evade_sign * 1.15;
                let goal = Vec3::new(
                    self.pos.x - sinf(side_yaw) * 16.0,
                    self.pos.y + cosf(side_yaw) * 16.0,
                    (target.pos.z + 9.5).max(target.ground_z_at_chimera + 6.5),
                );
                self.steer_toward(goal, 26.0 * spd_m, dt, target.ground_z_at_chimera + 3.5);
                self.bank_deg += (self.evade_sign * 38.0 - self.bank_deg) * (dt * 6.0).min(1.0);

                if self.state_timer_s <= 0.0 {
                    self.dive_target = self.predict_intercept(target);
                    self.dive_target.z = target.ground_z_at_target + 0.15;
                    self.maneuver = Maneuver::DiveTelegraph;
                    self.state_timer_s = 1.45;
                    return BossAction::DiveWarning { target: self.dive_target };
                }
                BossAction::None
            }
            Maneuver::FlankPounce => {
                // Swoops smoothly onto a flanking angle right beside the player.
                let pred = self.predict_intercept(target);
                let goal = Vec3::new(pred.x, pred.y, target.ground_z_at_target + 0.25);
                self.steer_toward(goal, 23.0 * spd_m, dt, target.ground_z_at_chimera + 0.15);
                self.bank_deg *= 0.9;

                if self.pos.distance(target.pos) < 5.5 || self.state_timer_s <= 0.0 {
                    self.maneuver = Maneuver::MeleeFrenzy;
                    self.state_timer_s = 4.6;
                }
                BossAction::None
            }
            Maneuver::MeleeFrenzy => {
                // Aggressive Tiger claw + Serpent tail-whip pursuit on the ground, then vaults airborne.
                let goal = Vec3::new(target.pos.x, target.pos.y, target.ground_z_at_target + 0.05);
                self.steer_toward(goal, 11.5 * spd_m, dt, target.ground_z_at_chimera + 0.0);
                self.bank_deg *= 0.85;
                self.pitch_rad *= 0.85;

                if self.state_timer_s <= 0.0 || flat_dist > 20.0 || target.in_air {
                    self.orbit_dir = -self.orbit_dir;
                    self.maneuver = Maneuver::CircleOverhead;
                    self.state_timer_s = if self.is_raging() { 2.8 } else { 3.8 };
                    return BossAction::None;
                }

                if self.pos.distance(target.pos) <= 3.8 && self.attack_cooldown_s <= 0.0 {
                    self.attack_cooldown_s = if self.is_raging() { 1.05 } else { 1.35 };
                    let tail_whip = (self.wing_phase as i32) % 2 == 0;
                    return BossAction::MeleeStrike {
                        damage: self.difficulty.strike_damage(),
                        tail_whip,
                    };
                }
                BossAction::None
            }
            Maneuver::DiveTelegraph => {
                // Hovers visibly above dive target, roaring and charging crimson flames (1.6 s dodge window!).
                let perch = Vec3::new(
                    self.dive_target.x,
                    self.dive_target.y,
                    (self.dive_target.z + 11.5).max(target.ground_z_at_chimera + 8.5),
                );
                self.steer_toward(perch, 13.0 * spd_m, dt, target.ground_z_at_chimera + 6.5);
                // Smoothly turn to face player during telegraph.
                if flat_dist > 0.5 {
                    let target_h = atan2f(-to_target.x, to_target.y);
                    self.heading = lerp_angle(self.heading, target_h, (dt * 7.0).min(1.0));
                }
                self.bank_deg *= 0.85;

                if self.state_timer_s <= 0.0 {
                    self.maneuver = Maneuver::FieryDiveBomb;
                    self.state_timer_s = 2.6;
                }
                BossAction::None
            }
            Maneuver::FieryDiveBomb => {
                // Smooth, readable locked-on fiery swoop straight into `dive_target`!
                self.steer_toward(self.dive_target, 32.0 * spd_m, dt, target.ground_z_at_chimera + 0.15);
                let dist_to_impact = self.pos.distance(self.dive_target);
                if dist_to_impact <= 3.2 || self.pos.z <= target.ground_z_at_chimera + 0.8 || self.state_timer_s <= 0.0 {
                    let impact_at = Vec3::new(self.pos.x, self.pos.y, target.ground_z_at_chimera + 0.2);
                    let player_dist = target.pos.distance(impact_at);
                    let missed = player_dist > 4.8;
                    if missed {
                        // Player dodged the fiery dive -> STAGGER WINDOW!
                        self.stagger_count = self.stagger_count.saturating_add(1);
                        self.maneuver = Maneuver::Staggered;
                        self.state_timer_s = 4.5;
                    } else {
                        self.maneuver = Maneuver::CircleOverhead;
                        self.state_timer_s = 3.2;
                    }
                    return BossAction::DiveImpact {
                        at: impact_at,
                        missed_stagger: missed,
                        damage: if missed { 0 } else { self.difficulty.strike_damage() + 14 },
                    };
                }
                BossAction::None
            }
        }
    }

    fn steer_toward(&mut self, goal: Vec3, speed: f32, dt: f32, min_z: f32) {
        let delta = goal - self.pos;
        let len = delta.length();
        if len > 0.05 {
            let desired_vel = Vec3::new(
                delta.x / len * speed,
                delta.y / len * speed,
                delta.z / len * speed,
            );
            let blend = (dt * 4.5).min(1.0);
            self.vel = Vec3::new(
                self.vel.x + (desired_vel.x - self.vel.x) * blend,
                self.vel.y + (desired_vel.y - self.vel.y) * blend,
                self.vel.z + (desired_vel.z - self.vel.z) * blend,
            );
            let flat = sqrtf(self.vel.x * self.vel.x + self.vel.y * self.vel.y);
            if flat > 0.5 {
                let target_h = atan2f(-self.vel.x, self.vel.y);
                self.heading = lerp_angle(self.heading, target_h, (dt * 6.5).min(1.0));
            }
            let target_pitch = atan2f(self.vel.z, flat.max(2.0)).clamp(-0.65, 0.55);
            self.pitch_rad += (target_pitch - self.pitch_rad) * (dt * 6.0).min(1.0);
        }
        self.pos = Vec3::new(
            self.pos.x + self.vel.x * dt,
            self.pos.y + self.vel.y * dt,
            (self.pos.z + self.vel.z * dt).max(min_z),
        );
    }

    /// Formats a clean boss health bar string for the GTA VI HUD subtitle/hint.
    pub fn format_boss_bar(&self) -> String {
        let filled = ((self.hp_ratio() * 14.0) + 0.5) as usize;
        let filled = filled.min(14);
        let mut bar = String::with_capacity(16);
        for i in 0..14 {
            bar.push(if i < filled { '#' } else { '-' });
        }
        let extra = match self.maneuver {
            Maneuver::Staggered => " [STAGGERED +50% DMG!]",
            Maneuver::DiveTelegraph | Maneuver::FieryDiveBomb => " [INCOMING DIVE - DODGE!]",
            Maneuver::BrokenDown => " [TAME NOW!]",
            _ => "",
        };
        format!(
            "RAGING CHIMERA [{}] {:.0}/{:.0} · {}{}",
            bar,
            self.hp,
            self.max_hp,
            self.phase.label(),
            extra
        )
    }
}

fn lerp_angle(cur: f32, target: f32, t: f32) -> f32 {
    let mut diff = target - cur;
    while diff > core::f32::consts::PI {
        diff -= core::f32::consts::TAU;
    }
    while diff < -core::f32::consts::PI {
        diff += core::f32::consts::TAU;
    }
    cur + diff * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_target(pos: Vec3, vel: Vec3, in_vehicle: bool) -> TargetContext {
        TargetContext {
            pos,
            vel,
            in_vehicle,
            in_air: false,
            ground_z_at_chimera: 10.0,
            ground_z_at_target: 10.0,
        }
    }

    #[test]
    fn phase_transitions_stagger_bonus_and_tame_lifecycle() {
        let mut brain = BossBrain::new(Difficulty::Normal, Vec3::new(0.0, 20.0, 30.0), false);
        assert_eq!(brain.phase, BossPhase::ApexStalker);
        assert_eq!(brain.hp, 1200.0);

        // Drop below 60% -> Phase II Raging Tempest
        let ev = brain.apply_damage(500.0);
        assert_eq!(ev, BossAction::PhaseChanged(BossPhase::RagingTempest));
        assert_eq!(brain.phase, BossPhase::RagingTempest);

        // Stagger weakpoint applies 1.5x damage
        brain.maneuver = Maneuver::Staggered;
        let before = brain.hp;
        let _ = brain.apply_damage(100.0);
        assert!((before - brain.hp - 150.0).abs() < 1e-3);

        // Drop below 20% -> Phase III Broken / Tameable
        let ev2 = brain.apply_damage(250.0);
        assert_eq!(ev2, BossAction::PhaseChanged(BossPhase::BrokenTameable));
        assert_eq!(brain.phase, BossPhase::BrokenTameable);
        assert_eq!(brain.maneuver, Maneuver::BrokenDown);

        // Tame bonds & heals to full
        brain.tame();
        assert_eq!(brain.phase, BossPhase::Tamed);
        assert_eq!(brain.hp, brain.max_hp);
    }

    #[test]
    fn lead_intercept_and_dodged_dive_triggers_stagger() {
        let mut brain = BossBrain::new(Difficulty::Apex, Vec3::new(0.0, 30.0, 35.0), false);
        let t = flat_target(Vec3::new(0.0, 0.0, 10.0), Vec3::new(20.0, 0.0, 0.0), true);
        let pred = brain.predict_intercept(&t);
        assert!(pred.x > 10.0, "should lead fast-moving vehicle target");

        // Dive onto (0,0,10.6) while player dodges to (15,0,10) -> missed_stagger = true!
        brain.phase = BossPhase::RagingTempest;
        brain.maneuver = Maneuver::FieryDiveBomb;
        brain.dive_target = Vec3::new(0.0, 0.0, 10.6);
        brain.pos = Vec3::new(0.0, 0.0, 12.0);
        brain.state_timer_s = 2.0;

        let dodged_t = flat_target(Vec3::new(15.0, 0.0, 10.0), Vec3::ZERO, false);
        let act = brain.step(0.05, &dodged_t);
        assert!(matches!(act, BossAction::DiveImpact { missed_stagger: true, damage: 0, .. }));
        assert_eq!(brain.maneuver, Maneuver::Staggered);
        assert_eq!(brain.stagger_count, 1);
    }

    #[test]
    fn broken_second_wind_recovers_if_not_tamed_in_time() {
        let mut brain = BossBrain::new(Difficulty::Normal, Vec3::new(0.0, 0.0, 10.6), false);
        brain.hp = 120.0;
        brain.enter_broken_tameable();
        brain.state_timer_s = 0.01;
        let t = flat_target(Vec3::new(12.0, 0.0, 10.0), Vec3::ZERO, false);
        let act = brain.step(0.05, &t);
        assert_eq!(act, BossAction::SecondWind);
        assert_eq!(brain.phase, BossPhase::RagingTempest);
        assert!(brain.hp >= brain.max_hp * 0.25);
    }
}
