//! Full 3D Chimera Riding, Flight Kinematics & Faithful Tamed Companion AI.

use libm::{atan2f, cosf, sinf, sqrtf};
use viper::Vec3;

/// Normalized rider control input sampled from keyboard + controller.
#[derive(Clone, Copy, Debug, Default)]
pub struct FlightInput {
    /// `-1.0..=1.0` (`W` / Left Stick Up = `+1.0`, `S` / Down = `-1.0`).
    pub throttle: f32,
    /// `-1.0..=1.0` (`D` / Right = `+1.0`, `A` / Left = `-1.0`).
    pub steer: f32,
    /// Ascend / Leap into flight (`Space` / `R2` / `RT`).
    pub ascend: bool,
    /// Descend / Swoop (`Ctrl` / `L2` / `LT`).
    pub descend: bool,
    /// Turbo Dive / Wing Boost (`Shift` / `Cross` / `A`).
    pub boost: bool,
    /// Chimera Fire-Strike / Roar blast (`LMB` / `R1` / `RB`).
    pub fire_strike: bool,
    /// Optional camera yaw (radians, GTA heading convention) for gentle mouse-look steering.
    pub cam_heading: Option<f32>,
}

/// Live flight/mount kinematic state.
#[derive(Clone, Copy, Debug)]
pub struct FlightState {
    pub pos: Vec3,
    pub vel: Vec3,
    pub heading: f32,
    pub pitch_rad: f32,
    pub bank_deg: f32,
    pub airborne: bool,
    pub wing_phase: f32,
    pub fire_cooldown_s: f32,
}

impl FlightState {
    pub fn from_pose(pos: Vec3, heading: f32) -> Self {
        Self {
            pos,
            vel: Vec3::ZERO,
            heading,
            pitch_rad: 0.0,
            bank_deg: 0.0,
            airborne: false,
            wing_phase: 0.0,
            fire_cooldown_s: 0.0,
        }
    }

    pub fn forward_vec(&self) -> Vec3 {
        Vec3::new(-sinf(self.heading), cosf(self.heading), sinf(self.pitch_rad))
    }

    pub fn speed(&self) -> f32 {
        self.vel.length()
    }

    /// Integrates 1 tick of smooth 3D flight + ground-to-air takeoff & touchdown physics.
    /// Returns `true` if a Chimera Fire-Strike blast should fire on this tick.
    pub fn step_mounted(&mut self, dt: f32, input: FlightInput, ground_z: f32) -> bool {
        let dt = dt.clamp(0.005, 0.12);
        self.fire_cooldown_s = (self.fire_cooldown_s - dt).max(0.0);

        // Steering yaw + responsive wing bank.
        let turn_rate = if self.airborne { 1.95 } else { 2.45 };
        self.heading = wrap_rad(self.heading - input.steer * turn_rate * dt);

        // Subtle camera-follow steer while moving forward with no manual left/right input.
        if input.steer.abs() < 0.08 && input.throttle > 0.15 {
            if let Some(cam_h) = input.cam_heading {
                let diff = wrap_rad(cam_h - self.heading);
                self.heading = wrap_rad(self.heading + diff * (dt * 2.6).min(1.0));
            }
        }

        // Ground-to-air leap transition on Ascend press (evaluated before banking so takeoff banks immediately).
        let min_ground_z = ground_z + 0.65;
        if !self.airborne && input.ascend {
            self.airborne = true;
            self.vel.z = 14.0;
            self.pos.z = self.pos.z.max(min_ground_z + 0.6);
        }

        let target_bank = if self.airborne {
            (input.steer * 34.0).clamp(-38.0, 38.0)
        } else {
            0.0
        };
        self.bank_deg += (target_bank - self.bank_deg) * (dt * 7.0).min(1.0);

        let fwd_x = -sinf(self.heading);
        let fwd_y = cosf(self.heading);

        if self.airborne {
            let max_speed = if input.boost { 66.0 } else { 40.0 };
            let desired_horiz = if input.throttle.abs() > 0.05 {
                input.throttle * max_speed
            } else {
                // Gentle soaring hover when throttle released.
                self.vel.x * fwd_x + self.vel.y * fwd_y
            };
            let desired_vx = fwd_x * desired_horiz * if input.throttle.abs() > 0.05 { 1.0 } else { 0.92 };
            let desired_vy = fwd_y * desired_horiz * if input.throttle.abs() > 0.05 { 1.0 } else { 0.92 };

            let climb_speed = if input.boost { 24.0 } else { 17.0 };
            let desired_vz = if input.ascend {
                climb_speed
            } else if input.descend {
                -climb_speed * 1.25
            } else {
                // Subtle wing lift hover.
                0.0
            };

            let accel = (dt * 4.2).min(1.0);
            self.vel.x += (desired_vx - self.vel.x) * accel;
            self.vel.y += (desired_vy - self.vel.y) * accel;
            self.vel.z += (desired_vz - self.vel.z) * (dt * 5.2).min(1.0);

            self.pos = Vec3::new(
                self.pos.x + self.vel.x * dt,
                self.pos.y + self.vel.y * dt,
                (self.pos.z + self.vel.z * dt).min(1400.0),
            );

            // Smooth touchdown when descending onto the ground!
            if self.pos.z <= min_ground_z {
                self.pos.z = min_ground_z;
                if input.descend || self.vel.z <= -2.0 {
                    self.airborne = false;
                    self.vel.z = 0.0;
                    self.pitch_rad = 0.0;
                } else {
                    self.vel.z = 0.0;
                }
            } else {
                let horiz = sqrtf(self.vel.x * self.vel.x + self.vel.y * self.vel.y).max(1.0);
                self.pitch_rad = atan2f(self.vel.z, horiz).clamp(-0.65, 0.65);
            }
        } else {
            // Ground tiger sprint!
            let max_ground = if input.boost { 22.0 } else { 13.5 };
            let target_vx = fwd_x * input.throttle * max_ground;
            let target_vy = fwd_y * input.throttle * max_ground;
            let accel = (dt * 7.5).min(1.0);
            self.vel.x += (target_vx - self.vel.x) * accel;
            self.vel.y += (target_vy - self.vel.y) * accel;
            self.vel.z = 0.0;

            self.pos = Vec3::new(
                self.pos.x + self.vel.x * dt,
                self.pos.y + self.vel.y * dt,
                self.pos.z + (min_ground_z - self.pos.z) * (dt * 12.0).min(1.0),
            );
            self.pitch_rad = 0.0;
        }

        // Advance wing-beat cycle faster when climbing or boosting.
        let flap_rate = if !self.airborne {
            3.0 + self.speed() * 0.15
        } else if input.ascend || input.boost {
            10.5
        } else {
            6.5
        };
        let wrap_lim = core::f32::consts::TAU * 16.0;
        self.wing_phase += dt * flap_rate;
        if self.wing_phase >= wrap_lim {
            self.wing_phase -= wrap_lim;
        }

        if input.fire_strike && self.fire_cooldown_s <= 0.0 {
            self.fire_cooldown_s = 1.15;
            return true;
        }
        false
    }

    /// Faithful tamed companion autopilot when the player is NOT mounted:
    /// perches politely near the player when standing still, or soars overhead following them!
    pub fn step_companion(&mut self, dt: f32, owner_pos: Vec3, owner_speed: f32, ground_z: f32) {
        let dt = dt.clamp(0.005, 0.12);
        let delta = owner_pos - self.pos;
        let flat_dist = sqrtf(delta.x * delta.x + delta.y * delta.y);

        if flat_dist > 14.0 || owner_speed > 5.0 {
            // Soar smoothly alongside/above owner!
            self.airborne = true;
            let goal = Vec3::new(
                owner_pos.x - 4.5,
                owner_pos.y - 4.5,
                (owner_pos.z + 11.0).max(ground_z + 8.0),
            );
            let d = goal - self.pos;
            let len = d.length().max(0.01);
            let spd = (owner_speed + 18.0).clamp(16.0, 56.0);
            let target_v = Vec3::new(d.x / len * spd, d.y / len * spd, d.z / len * spd);
            let blend = (dt * 4.0).min(1.0);
            self.vel.x += (target_v.x - self.vel.x) * blend;
            self.vel.y += (target_v.y - self.vel.y) * blend;
            self.vel.z += (target_v.z - self.vel.z) * blend;
            self.pos = Vec3::new(
                self.pos.x + self.vel.x * dt,
                self.pos.y + self.vel.y * dt,
                (self.pos.z + self.vel.z * dt).max(ground_z + 1.0),
            );
            let flat_v = sqrtf(self.vel.x * self.vel.x + self.vel.y * self.vel.y);
            if flat_v > 0.5 {
                self.heading = atan2f(-self.vel.x, self.vel.y);
            }
            let wrap_lim = core::f32::consts::TAU * 16.0;
            self.wing_phase += dt * 7.2;
            if self.wing_phase >= wrap_lim {
                self.wing_phase -= wrap_lim;
            }
        } else {
            // Gently touch down and perch 4.5 m from owner ready to mount!
            let perch_z = ground_z + 0.65;
            self.pos.z += (perch_z - self.pos.z) * (dt * 3.5).min(1.0);
            if (self.pos.z - perch_z).abs() < 0.8 {
                self.airborne = false;
            }
            self.vel = Vec3::new(self.vel.x * 0.85, self.vel.y * 0.85, 0.0);
            if flat_dist > 0.5 {
                self.heading = atan2f(-delta.x, delta.y);
            }
            self.bank_deg *= 0.85;
            let wrap_lim = core::f32::consts::TAU * 16.0;
            self.wing_phase += dt * 2.2;
            if self.wing_phase >= wrap_lim {
                self.wing_phase -= wrap_lim;
            }
        }
    }
}

fn wrap_rad(mut a: f32) -> f32 {
    while a > core::f32::consts::PI {
        a -= core::f32::consts::TAU;
    }
    while a < -core::f32::consts::PI {
        a += core::f32::consts::TAU;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_takeoff_boost_touchdown_and_fire_strike() {
        let mut fl = FlightState::from_pose(Vec3::new(0.0, 0.0, 10.65), 0.0);
        assert!(!fl.airborne);

        // Press Ascend + Boost + Fire Strike -> launches airborne & fires blast!
        let fired = fl.step_mounted(
            0.05,
            FlightInput {
                throttle: 1.0,
                steer: 0.5,
                ascend: true,
                descend: false,
                boost: true,
                fire_strike: true,
                cam_heading: None,
            },
            10.0,
        );
        assert!(fl.airborne);
        assert!(fired);
        assert!(fl.pos.z > 11.0);
        assert!(fl.bank_deg > 1.0);

        // Cooldown prevents spamming fire_strike on immediately next tick
        let fired2 = fl.step_mounted(
            0.05,
            FlightInput { fire_strike: true, ..Default::default() },
            10.0,
        );
        assert!(!fired2);

        // Descend back to ground -> clean touchdown
        for _ in 0..80 {
            fl.step_mounted(
                0.05,
                FlightInput { descend: true, ..Default::default() },
                10.0,
            );
        }
        assert!(!fl.airborne);
        assert!((fl.pos.z - 10.65).abs() < 0.25);
    }
}
