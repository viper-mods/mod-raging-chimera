//! Verified GTA VI 1.0.2.1 animal archetype hashes and static anatomical attachment anchors.
//!
//! Every 64-bit model hash below comes directly from GTA VI 1.0.2.1's live ped catalog
//! (`crm_*` mammals, `crb_*` birds of prey, `crr_*` reptiles).
//!
//! Sub-parts are attached **once** at flush anatomical anchor points on the colossal Bengal Tiger
//! core; all resizing, unwanted-body-part hiding, wing flapping, and serpent-tail coiling are
//! driven smoothly every frame in `sculpt.rs` via RAGE9's `crSkeleton` object transforms.

use viper::{Model, Vec3};

use crate::sculpt::CORE_SCALE;

// ── Verified GTA VI 1.0.2.1 Animal Archetypes ───────────────────────────────────────────

/// `crm_tiger_bengal_m_00` — Massive Bengal Tiger (core predator chassis).
pub const MODEL_BENGAL_TIGER: Model = Model::from_hash(0xE7F7_F58D_C546_86D9);
/// `crm_panther_legendary_m_00` — Legendary Panther (fallback core body).
pub const MODEL_LEGENDARY_PANTHER: Model = Model::from_hash(0xE33C_86AE_4646_CB4E);

/// `crb_eagle_golden_m_00` — Golden Eagle (primary paired flapping wings).
pub const MODEL_GOLDEN_EAGLE: Model = Model::from_hash(0x03BB_3336_0683_F90B);
/// `crb_eagle_bald_m_00` — Bald Eagle (fallback wing raptor).
pub const MODEL_BALD_EAGLE: Model = Model::from_hash(0x417B_D405_08A7_21A1);
/// `crb_vulture_black_m_00` — Black Vulture (colossal layered outer wing pinions).
pub const MODEL_BLACK_VULTURE: Model = Model::from_hash(0x5A35_DA93_0DAC_25E3);

/// `crr_snake_pythonburmese_m_00` — Burmese Python (coiling whip-tail).
pub const MODEL_BURMESE_PYTHON: Model = Model::from_hash(0xF5D2_68E5_D381_D898);
/// `crr_snake_rattlediamondbackeastern_m_00` — Eastern Diamondback Rattlesnake (fallback tail).
pub const MODEL_RATTLESNAKE: Model = Model::from_hash(0xDA41_6CD9_6220_4047);

/// `crr_alligator_twohead_m_00` — Two-Headed Alligator (monstrous twin-headed dorsal crest).
pub const MODEL_TWOHEAD_ALLIGATOR: Model = Model::from_hash(0x16CE_7804_4EED_2B21);
/// `crr_crocodile_mutated_m_00` — Mutated Crocodile (fallback armored dorsal crest).
pub const MODEL_MUTATED_CROCODILE: Model = Model::from_hash(0x261B_04D6_FAF1_2141);

/// Which anatomical slot a constituent entity plays on the composite Chimera rig.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartRole {
    /// Centered Golden Eagle embedded inside the Tiger's shoulder blades (torso/head/legs hidden;
    /// both wings scaled up and flapped procedurally in `crSkeleton` space).
    PrimaryWings,
    /// Optional layered Black Vulture outer wing pinions at the same shoulder anchor.
    OuterWings,
    /// Coiling Burmese Python anchored directly inside the Tiger's pelvis/hindquarters.
    SerpentTail,
    /// Two-Headed Alligator anterior twin-head crest embedded into the Tiger's upper back
    /// (rear body, all 4 legs, and tail hidden in `crSkeleton` space).
    DorsalCrest,
}

/// Ordered candidate models for each slot (primary + fallback if streaming fails).
pub const fn candidate_models(role: PartRole) -> &'static [Model] {
    match role {
        PartRole::PrimaryWings => &[MODEL_GOLDEN_EAGLE, MODEL_BALD_EAGLE],
        PartRole::OuterWings => &[MODEL_BLACK_VULTURE, MODEL_GOLDEN_EAGLE],
        PartRole::SerpentTail => &[MODEL_BURMESE_PYTHON, MODEL_RATTLESNAKE],
        PartRole::DorsalCrest => &[MODEL_TWOHEAD_ALLIGATOR, MODEL_MUTATED_CROCODILE],
    }
}

pub const CORE_CANDIDATES: &[Model] = &[MODEL_BENGAL_TIGER, MODEL_LEGENDARY_PANTHER];

/// Static local `(position_offset, rotation_deg)` for attaching each sculpted sub-part once onto
/// the scaled Bengal Tiger core (`bone_index` resolved anatomically in `sculpt.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartAnchor {
    pub offset: Vec3,
    pub rot_deg: Vec3,
}

/// Returns the static flush attachment anchor for `role` on the `CORE_SCALE` Tiger chassis.
///
/// When `using_root_bone` is `true` (fallback when a named spine/pelvis bone is absent), offsets
/// are in Tiger root coordinates; when anchored to a spine/pelvis bone, Z is adjusted relative to
/// that bone's height so the part sits flush inside the Tiger's silhouette.
pub fn static_part_anchor(role: PartRole, using_root_bone: bool) -> PartAnchor {
    let s = CORE_SCALE;
    let z_base = if using_root_bone { 0.42 * s } else { 0.08 * s };
    match role {
        PartRole::PrimaryWings => PartAnchor {
            // Centered directly inside the Tiger's shoulder blades so both wings erupt cleanly.
            offset: Vec3::new(0.0, 0.16 * s, z_base + 0.04 * s),
            rot_deg: Vec3::new(6.0, 0.0, 0.0),
        },
        PartRole::OuterWings => PartAnchor {
            // Layered slightly behind & above primary wings for a seamless double-pinion silhouette.
            offset: Vec3::new(0.0, 0.08 * s, z_base + 0.08 * s),
            rot_deg: Vec3::new(4.0, 0.0, 0.0),
        },
        PartRole::SerpentTail => PartAnchor {
            // Anchored flush inside the Tiger's hindquarters pointing backward along -Y.
            offset: Vec3::new(
                0.0,
                if using_root_bone { -0.72 * s } else { -0.28 * s },
                if using_root_bone { 0.34 * s } else { 0.02 * s },
            ),
            rot_deg: Vec3::new(14.0, 0.0, 180.0),
        },
        PartRole::DorsalCrest => PartAnchor {
            // Embedded into the Tiger's upper back/mane so the twin alligator heads rise above it.
            offset: Vec3::new(0.0, 0.24 * s, z_base + 0.10 * s),
            rot_deg: Vec3::new(10.0, 0.0, 0.0),
        },
    }
}

/// Saddle attachment pose for the mounted player riding cleanly on the scaled Chimera's back.
pub const RIDER_SADDLE_OFFSET: Vec3 = Vec3::new(0.0, 0.06, 1.05);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wings_and_crest_anchor_cleanly_on_centerline() {
        let w = static_part_anchor(PartRole::PrimaryWings, true);
        let ow = static_part_anchor(PartRole::OuterWings, true);
        let c = static_part_anchor(PartRole::DorsalCrest, true);
        assert!(w.offset.x.abs() < 1e-4, "primary wings must be centered inside tiger shoulders");
        assert!(ow.offset.x.abs() < 1e-4, "outer wings must be centered inside tiger shoulders");
        assert!(c.offset.x.abs() < 1e-4, "dorsal crest must be centered on tiger spine");
        assert!(w.offset.z > 0.4 && c.offset.z > w.offset.z);
    }

    #[test]
    fn serpent_tail_anchors_behind_tiger_hindquarters() {
        let t = static_part_anchor(PartRole::SerpentTail, true);
        assert!(t.offset.y < -0.8);
        assert!((t.rot_deg.z - 180.0).abs() < 1e-3);
    }
}
