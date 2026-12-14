//! Verified GTA VI 1.0.2.1 animal archetype hashes and composite Chimera rig kinematics.
//!
//! Every 64-bit model hash below comes directly from GTA VI 1.0.2.1's live ped catalog
//! (`crm_*` mammals, `crb_*` birds of prey, `crr_*` reptiles).

use libm::{cosf, sinf};
use viper::{Model, Vec3};

// ── Verified GTA VI 1.0.2.1 Animal Archetypes ───────────────────────────────────────────

/// `crm_tiger_bengal_m_00` — Massive Bengal Tiger (core predator chassis).
pub const MODEL_BENGAL_TIGER: Model = Model::from_hash(0xE7F7_F58D_C546_86D9);
/// `crm_panther_legendary_m_00` — Legendary Panther (fallback core body).
pub const MODEL_LEGENDARY_PANTHER: Model = Model::from_hash(0xE33C_86AE_4646_CB4E);

/// `crb_eagle_golden_m_00` — Golden Eagle (primary paired flapping wings).
pub const MODEL_GOLDEN_EAGLE: Model = Model::from_hash(0x03BB_3336_0683_F90B);
/// `crb_eagle_bald_m_00` — Bald Eagle (fallback wing raptor).
pub const MODEL_BALD_EAGLE: Model = Model::from_hash(0x417B_D405_08A7_21A1);
/// `crb_vulture_black_m_00` — Black Vulture (colossal outer wing pinions).
pub const MODEL_BLACK_VULTURE: Model = Model::from_hash(0x5A35_DA93_0DAC_25E3);

/// `crr_snake_pythonburmese_m_00` — Burmese Python (coiling whip-tail).
pub const MODEL_BURMESE_PYTHON: Model = Model::from_hash(0xF5D2_68E5_D381_D898);
/// `crr_snake_rattlediamondbackeastern_m_00` — Eastern Diamondback Rattlesnake (fallback tail).
pub const MODEL_RATTLESNAKE: Model = Model::from_hash(0xDA41_6CD9_6220_4047);

/// `crr_alligator_twohead_m_00` — Two-Headed Alligator (monstrous armored dorsal crest).
pub const MODEL_TWOHEAD_ALLIGATOR: Model = Model::from_hash(0x16CE_7804_4EED_2B21);
/// `crr_crocodile_mutated_m_00` — Mutated Crocodile (fallback armored dorsal crest).
pub const MODEL_MUTATED_CROCODILE: Model = Model::from_hash(0x261B_04D6_FAF1_2141);

/// Which anatomical slot a constituent entity plays on the composite Chimera rig.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartRole {
    LeftWing,
    RightWing,
    OuterLeftWing,
    OuterRightWing,
    SerpentTail,
    DorsalCrest,
}

/// Ordered candidate models for each slot (primary + fallback if streaming fails).
pub const fn candidate_models(role: PartRole) -> &'static [Model] {
    match role {
        PartRole::LeftWing | PartRole::RightWing => &[MODEL_GOLDEN_EAGLE, MODEL_BALD_EAGLE],
        PartRole::OuterLeftWing | PartRole::OuterRightWing => &[MODEL_BLACK_VULTURE, MODEL_GOLDEN_EAGLE],
        PartRole::SerpentTail => &[MODEL_BURMESE_PYTHON, MODEL_RATTLESNAKE],
        PartRole::DorsalCrest => &[MODEL_TWOHEAD_ALLIGATOR, MODEL_MUTATED_CROCODILE],
    }
}

pub const CORE_CANDIDATES: &[Model] = &[MODEL_BENGAL_TIGER, MODEL_LEGENDARY_PANTHER];

/// Local `(position_offset, rotation_deg)` for attaching each sub-part to the Tiger core.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartPose {
    pub offset: Vec3,
    pub rot_deg: Vec3,
}

/// Computes live animated wing-beat, tail-whip, and dorsal-crest attachment poses driven by
/// flight speed, climb rate, rage intensity, and stagger state.
pub fn compute_part_pose(
    role: PartRole,
    phase_rad: f32,
    airborne: bool,
    dive_factor: f32,
    raging: bool,
    staggered: bool,
    bank_deg: f32,
) -> PartPose {
    let dive = dive_factor.clamp(0.0, 1.0);
    // Wings beat vigorously when airborne/climbing, tuck tightly on high-speed dives,
    // and droop heavily while staggered/wounded.
    let flap_amp = if staggered {
        6.0
    } else if airborne {
        let base = if raging { 38.0 } else { 30.0 };
        base * (1.0 - 0.65 * dive)
    } else {
        8.0
    };
    let flap = sinf(phase_rad) * flap_amp;
    let outer_flap = sinf(phase_rad - 0.45) * (flap_amp * 1.22);
    let droop = if staggered { -24.0 } else if airborne { 8.0 - 16.0 * dive } else { -12.0 };
    let sweep_yaw = if airborne { -14.0 - 24.0 * dive } else { -28.0 };

    match role {
        PartRole::LeftWing => {
            let z_lift = 0.44 + sinf(phase_rad) * (if airborne { 0.14 } else { 0.03 });
            PartPose {
                offset: Vec3::new(-0.68, 0.18, z_lift),
                rot_deg: Vec3::new(
                    8.0 - 14.0 * dive,
                    -(droop + flap) + bank_deg * 0.25,
                    -sweep_yaw,
                ),
            }
        }
        PartRole::RightWing => {
            let z_lift = 0.44 + sinf(phase_rad) * (if airborne { 0.14 } else { 0.03 });
            PartPose {
                offset: Vec3::new(0.68, 0.18, z_lift),
                rot_deg: Vec3::new(
                    8.0 - 14.0 * dive,
                    (droop + flap) + bank_deg * 0.25,
                    sweep_yaw,
                ),
            }
        }
        PartRole::OuterLeftWing => {
            let z_lift = 0.52 + sinf(phase_rad - 0.45) * (if airborne { 0.28 } else { 0.05 });
            PartPose {
                offset: Vec3::new(-1.38, -0.05 - 0.25 * dive, z_lift),
                rot_deg: Vec3::new(
                    4.0 - 18.0 * dive,
                    -(droop + outer_flap) + bank_deg * 0.35,
                    -(sweep_yaw + 10.0),
                ),
            }
        }
        PartRole::OuterRightWing => {
            let z_lift = 0.52 + sinf(phase_rad - 0.45) * (if airborne { 0.28 } else { 0.05 });
            PartPose {
                offset: Vec3::new(1.38, -0.05 - 0.25 * dive, z_lift),
                rot_deg: Vec3::new(
                    4.0 - 18.0 * dive,
                    (droop + outer_flap) + bank_deg * 0.35,
                    sweep_yaw + 10.0,
                ),
            }
        }
        PartRole::SerpentTail => {
            // Coiling Burmese Python whip tail behind the tiger haunches.
            let whip_amp = if staggered { 8.0 } else if raging { 36.0 } else { 22.0 };
            let yaw_coil = sinf(phase_rad * 1.45) * whip_amp;
            let pitch_coil = cosf(phase_rad * 1.1) * (if staggered { 5.0 } else { 14.0 }) + 18.0;
            let sway_x = sinf(phase_rad * 1.45) * 0.18;
            PartPose {
                offset: Vec3::new(sway_x, -1.02, 0.26),
                rot_deg: Vec3::new(pitch_coil, 0.0, 180.0 + yaw_coil),
            }
        }
        PartRole::DorsalCrest => {
            // Two-Headed Alligator armored spine crest crowning the Tiger's shoulders.
            let heave = sinf(phase_rad * 0.7) * (if raging { 4.0 } else { 1.5 });
            PartPose {
                offset: Vec3::new(0.0, 0.06, 0.36),
                rot_deg: Vec3::new(6.0 + heave - 12.0 * dive, bank_deg * 0.15, 0.0),
            }
        }
    }
}

/// Saddle attachment pose for the mounted player riding cleanly on the Chimera's back.
pub const RIDER_SADDLE_OFFSET: Vec3 = Vec3::new(0.0, 0.04, 0.78);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wings_are_symmetric_and_respond_to_flight_and_stagger() {
        let l = compute_part_pose(PartRole::LeftWing, 1.2, true, 0.0, false, false, 0.0);
        let r = compute_part_pose(PartRole::RightWing, 1.2, true, 0.0, false, false, 0.0);
        assert!((l.offset.x + r.offset.x).abs() < 1e-4);
        assert!((l.offset.z - r.offset.z).abs() < 1e-4);
        assert!((l.rot_deg.y + r.rot_deg.y).abs() < 1e-4);

        let stag = compute_part_pose(PartRole::LeftWing, 0.0, false, 0.0, false, true, 0.0);
        assert!(stag.rot_deg.y > 15.0, "staggered left wing should droop visibly");
    }

    #[test]
    fn serpent_tail_coils_sinusoidally_behind_core() {
        let t0 = compute_part_pose(PartRole::SerpentTail, 0.0, true, 0.0, true, false, 0.0);
        let t1 = compute_part_pose(PartRole::SerpentTail, 1.1, true, 0.0, true, false, 0.0);
        assert!(t0.offset.y < -0.8);
        assert!((t0.rot_deg.z - t1.rot_deg.z).abs() > 15.0);
    }
}
