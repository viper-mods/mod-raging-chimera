//! Native RAGE9 `crSkeleton` sculpting: whole-animal resizing, anatomical part-hiding
//! (collapsing unwanted bird torsos/heads/legs and alligator rear/legs to micro-scale inside
//! the Bengal Tiger core), and live per-frame wing-beat, serpent-tail, and crest kinematics.
//!
//! By driving all dynamic animation and part-hiding directly on RAGE9's `crSkeleton::m_Buffer`
//! object transforms every frame (instead of re-calling `ATTACH_ENTITY_TO_ENTITY` at 20 Hz),
//! the Chimera renders as a single cohesive, zero-flicker mythical creature.

use alloc::vec;
use alloc::vec::Vec;
use libm::{cosf, sinf};
use viper::bone_rig;
use viper::facial::{
    joaat_lower, quat_from_euler, quat_mul, quat_normalize, quat_rotate_vec3, SkeletonBufferView,
};
use viper::native_mesh;
use viper::Ped;

use crate::models::PartRole;

/// Colossal Bengal Tiger core scale (`1.45x` normal tiger size).
pub const CORE_SCALE: f32 = 1.45;
/// Golden Eagle primary wings scale (large dragon/griffin wings erupting from tiger shoulders).
pub const PRIMARY_WING_SCALE: f32 = 2.35;
/// Black Vulture layered outer wing pinions scale (sweeping dark tips beyond eagle feathers).
pub const OUTER_WING_SCALE: f32 = 2.80;
/// Two-Headed Alligator anterior twin-head crest scale.
pub const CREST_SCALE: f32 = 0.78;
/// Burmese Python coiling whip-tail scale.
pub const TAIL_SCALE: f32 = 1.20;

/// Micro-scale used to collapse unwanted body parts cleanly to a point buried inside the core.
const HIDE_SCALE: f32 = 0.0001;

// Known RAGE lowercase JOAAT bone hashes used as hints alongside automatic spatial classification.
const HIDE_BIRD_BONES: &[u32] = &[
    joaat_lower("SKEL_Head"),
    joaat_lower("SKEL_Neck0"),
    joaat_lower("SKEL_Neck1"),
    joaat_lower("SKEL_Neck2"),
    joaat_lower("SKEL_Neck3"),
    joaat_lower("SKEL_L_Thigh"),
    joaat_lower("SKEL_R_Thigh"),
    joaat_lower("SKEL_L_Calf"),
    joaat_lower("SKEL_R_Calf"),
    joaat_lower("SKEL_L_Foot"),
    joaat_lower("SKEL_R_Foot"),
    joaat_lower("SKEL_L_Toe0"),
    joaat_lower("SKEL_R_Toe0"),
    joaat_lower("SKEL_Tail0"),
    joaat_lower("SKEL_Tail1"),
    joaat_lower("SKEL_Tail2"),
    joaat_lower("SKEL_Tail3"),
    joaat_lower("SKEL_Tail_01"),
    joaat_lower("SKEL_Tail_02"),
    joaat_lower("SKEL_Tail_03"),
];

const KEEP_LEFT_WING_BONES: &[u32] = &[
    joaat_lower("SKEL_L_Clavicle"),
    joaat_lower("SKEL_L_UpperArm"),
    joaat_lower("SKEL_L_Forearm"),
    joaat_lower("SKEL_L_Hand"),
    joaat_lower("SKEL_L_Wing0"),
    joaat_lower("SKEL_L_Wing1"),
    joaat_lower("SKEL_L_Wing2"),
    joaat_lower("SKEL_L_Wing3"),
    joaat_lower("SKEL_L_Wing_01"),
    joaat_lower("SKEL_L_Wing_02"),
];

const KEEP_RIGHT_WING_BONES: &[u32] = &[
    joaat_lower("SKEL_R_Clavicle"),
    joaat_lower("SKEL_R_UpperArm"),
    joaat_lower("SKEL_R_Forearm"),
    joaat_lower("SKEL_R_Hand"),
    joaat_lower("SKEL_R_Wing0"),
    joaat_lower("SKEL_R_Wing1"),
    joaat_lower("SKEL_R_Wing2"),
    joaat_lower("SKEL_R_Wing3"),
    joaat_lower("SKEL_R_Wing_01"),
    joaat_lower("SKEL_R_Wing_02"),
];

const HIDE_CREST_BONES: &[u32] = &[
    joaat_lower("SKEL_Pelvis"),
    joaat_lower("SKEL_L_Thigh"),
    joaat_lower("SKEL_R_Thigh"),
    joaat_lower("SKEL_L_Calf"),
    joaat_lower("SKEL_R_Calf"),
    joaat_lower("SKEL_L_Foot"),
    joaat_lower("SKEL_R_Foot"),
    joaat_lower("SKEL_L_Toe0"),
    joaat_lower("SKEL_R_Toe0"),
    joaat_lower("SKEL_L_UpperArm"),
    joaat_lower("SKEL_R_UpperArm"),
    joaat_lower("SKEL_L_Forearm"),
    joaat_lower("SKEL_R_Forearm"),
    joaat_lower("SKEL_L_Hand"),
    joaat_lower("SKEL_R_Hand"),
    joaat_lower("SKEL_Tail0"),
    joaat_lower("SKEL_Tail1"),
    joaat_lower("SKEL_Tail2"),
    joaat_lower("SKEL_Tail3"),
    joaat_lower("SKEL_Tail_01"),
    joaat_lower("SKEL_Tail_02"),
    joaat_lower("SKEL_Tail_03"),
];

const HEAD_HINT_BONES: &[u32] = &[
    joaat_lower("SKEL_Head"),
    joaat_lower("SKEL_Neck0"),
    joaat_lower("SKEL_Neck1"),
];

/// Per-bone visibility and kinematic role on a constituent Chimera sub-part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoneMask {
    /// Collapse to micro-scale at the attachment origin buried inside the Tiger torso.
    Hide,
    /// Keep at uniform part scale (e.g. Alligator twin heads & neck).
    Keep,
    /// Left wing subtree: keep, scale up, and flap/sweep around `left_pivot`.
    LeftWing,
    /// Right wing subtree: keep, scale up, and flap/sweep around `right_pivot`.
    RightWing,
    /// Serpent tail bone with normalized base-to-tip factor (`0..=255` -> `0.0..=1.0`).
    TailSegment(u8),
}

/// Cached per-part bone classification computed once from a sub-part's live bind pose.
#[derive(Clone, Debug)]
pub struct PartSculptProfile {
    pub role: PartRole,
    pub masks: Vec<BoneMask>,
    pub left_pivot: [f32; 3],
    pub right_pivot: [f32; 3],
    pub crest_pivot: [f32; 3],
    pub kept_count: usize,
    pub hidden_count: usize,
}

/// Live animation parameters passed into per-frame skeleton sculpting.
#[derive(Clone, Copy, Debug)]
pub struct SculptAnim {
    pub phase_rad: f32,
    pub airborne: bool,
    pub dive_factor: f32,
    pub raging: bool,
    pub staggered: bool,
    pub bank_deg: f32,
    pub pitch_rad: f32,
}

impl PartSculptProfile {
    /// Builds a sculpt profile from a live ped's `crSkeleton` bind pose.
    pub fn from_live_ped(ped: &Ped<'_>, role: PartRole) -> Option<Self> {
        let skel = native_mesh::ped_skeleton(ped);
        if skel == 0 {
            return None;
        }
        // SAFETY: `skel` is a live `crSkeleton*` from `CPed::GetSkeleton`.
        let view = unsafe { SkeletonBufferView::from_skeleton(skel)? };
        let total = view.total_bones();
        if total == 0 {
            return None;
        }
        let positions = bone_rig::bind_object_positions(skel);
        let parents: Vec<Option<usize>> = (0..total).map(|i| view.parent_index(i)).collect();
        let bone_ids = read_bone_ids_for_skel(skel, total);
        Some(Self::classify(role, &positions, &parents, &bone_ids))
    }

    /// Pure-math bone classifier (100% host unit-testable!).
    pub fn classify(
        role: PartRole,
        positions: &[Option<[f32; 3]>],
        parents: &[Option<usize>],
        bone_ids: &[u32],
    ) -> Self {
        let n = positions.len();
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        for p in positions.iter().flatten() {
            for a in 0..3 {
                if p[a].is_finite() {
                    if p[a] < min_p[a] { min_p[a] = p[a]; }
                    if p[a] > max_p[a] { max_p[a] = p[a]; }
                }
            }
        }
        for a in 0..3 {
            if !min_p[a].is_finite() { min_p[a] = 0.0; }
            if !max_p[a].is_finite() { max_p[a] = 0.0; }
        }
        let span = [
            (max_p[0] - min_p[0]).max(0.01),
            (max_p[1] - min_p[1]).max(0.01),
            (max_p[2] - min_p[2]).max(0.01),
        ];

        let mut masks = vec![BoneMask::Hide; n];
        let mut left_pivot = [-0.14, 0.0, 0.0];
        let mut right_pivot = [0.14, 0.0, 0.0];
        let mut crest_pivot = [0.0, 0.0, 0.0];

        match role {
            PartRole::PrimaryWings | PartRole::OuterWings => {
                let half_x = max_p[0].abs().max(min_p[0].abs()).max(0.05);
                let wing_x_thresh = half_x * 0.16;
                let leg_z_cut = min_p[2] + span[2] * 0.22;

                // Mark explicitly forbidden subtrees (head/neck/legs/tail).
                let mut explicit_hide = vec![false; n];
                for i in 0..n {
                    let bid = bone_ids.get(i).copied().unwrap_or(0);
                    if bid != 0 && HIDE_BIRD_BONES.contains(&bid) {
                        explicit_hide[i] = true;
                    }
                }
                propagate_bool_to_descendants(parents, &mut explicit_hide);

                // First pass: explicit wing bone hashes + spatial lateral wing detection.
                for i in 0..n {
                    let bid = bone_ids.get(i).copied().unwrap_or(0);
                    if bid != 0 && KEEP_LEFT_WING_BONES.contains(&bid) {
                        masks[i] = BoneMask::LeftWing;
                        continue;
                    }
                    if bid != 0 && KEEP_RIGHT_WING_BONES.contains(&bid) {
                        masks[i] = BoneMask::RightWing;
                        continue;
                    }
                    if explicit_hide[i] {
                        continue;
                    }
                    if let Some(p) = positions[i] {
                        if p[0].abs() >= wing_x_thresh && p[2] >= leg_z_cut {
                            masks[i] = if p[0] < 0.0 {
                                BoneMask::LeftWing
                            } else {
                                BoneMask::RightWing
                            };
                        }
                    }
                }
                propagate_mask_to_descendants(parents, &mut masks);

                // Safety fallback: if unusual bind pose classified < 4 wing bones, keep outermost 60% by |x|.
                let wing_count = masks
                    .iter()
                    .filter(|m| matches!(m, BoneMask::LeftWing | BoneMask::RightWing))
                    .count();
                if wing_count < 4 && n >= 4 {
                    let fallback_x = half_x * 0.08;
                    for i in 0..n {
                        if explicit_hide[i] {
                            continue;
                        }
                        if let Some(p) = positions[i] {
                            if p[0].abs() >= fallback_x {
                                masks[i] = if p[0] < 0.0 {
                                    BoneMask::LeftWing
                                } else {
                                    BoneMask::RightWing
                                };
                            }
                        }
                    }
                }

                // Locate innermost shoulder pivot for each wing so flapping hinges cleanly.
                let mut best_lx = f32::INFINITY;
                let mut best_rx = f32::INFINITY;
                for i in 0..n {
                    if let Some(p) = positions[i] {
                        match masks[i] {
                            BoneMask::LeftWing if p[0].abs() < best_lx => {
                                best_lx = p[0].abs();
                                left_pivot = p;
                            }
                            BoneMask::RightWing if p[0].abs() < best_rx => {
                                best_rx = p[0].abs();
                                right_pivot = p;
                            }
                            _ => {}
                        }
                    }
                }
            }
            PartRole::DorsalCrest => {
                // Keep ONLY the Two-Headed Alligator's anterior twin heads, necks, and upper crest;
                // hide the rear body, all 4 legs, and long tail.
                let long_axis = if span[1] >= span[0] { 1usize } else { 0usize };
                let mid_long = 0.5 * (min_p[long_axis] + max_p[long_axis]);
                let mut fwd_positive = true;
                for i in 0..n {
                    let bid = bone_ids.get(i).copied().unwrap_or(0);
                    if bid != 0 && HEAD_HINT_BONES.contains(&bid) {
                        if let Some(p) = positions[i] {
                            fwd_positive = p[long_axis] >= mid_long;
                            break;
                        }
                    }
                }

                let mut explicit_hide = vec![false; n];
                for i in 0..n {
                    let bid = bone_ids.get(i).copied().unwrap_or(0);
                    if bid != 0 && HIDE_CREST_BONES.contains(&bid) {
                        explicit_hide[i] = true;
                    }
                }
                propagate_bool_to_descendants(parents, &mut explicit_hide);

                let z_leg_cut = min_p[2] + span[2] * 0.25;
                for i in 0..n {
                    if explicit_hide[i] {
                        continue;
                    }
                    if let Some(p) = positions[i] {
                        let t_fwd = if fwd_positive {
                            (p[long_axis] - min_p[long_axis]) / span[long_axis]
                        } else {
                            (max_p[long_axis] - p[long_axis]) / span[long_axis]
                        };
                        if t_fwd >= 0.52 && p[2] >= z_leg_cut {
                            masks[i] = BoneMask::Keep;
                        }
                    }
                }

                // Safety fallback: ensure twin heads are always visible even on compact rigs.
                let kept = masks.iter().filter(|&&m| m == BoneMask::Keep).count();
                if kept < 4 {
                    for i in 0..n {
                        if let Some(p) = positions[i] {
                            let t_fwd = if fwd_positive {
                                (p[long_axis] - min_p[long_axis]) / span[long_axis]
                            } else {
                                (max_p[long_axis] - p[long_axis]) / span[long_axis]
                            };
                            if t_fwd >= 0.48 {
                                masks[i] = BoneMask::Keep;
                            }
                        }
                    }
                }

                // Anchor crest pivot at the base of the kept neck region.
                let mut best_t = f32::INFINITY;
                for i in 0..n {
                    if masks[i] == BoneMask::Keep {
                        if let Some(p) = positions[i] {
                            let t_fwd = if fwd_positive {
                                (p[long_axis] - min_p[long_axis]) / span[long_axis]
                            } else {
                                (max_p[long_axis] - p[long_axis]) / span[long_axis]
                            };
                            if t_fwd < best_t {
                                best_t = t_fwd;
                                crest_pivot = p;
                            }
                        }
                    }
                }
            }
            PartRole::SerpentTail => {
                // Keep the full Burmese Python body, indexing each vertebra 0..255 from base to tip
                // so a live traveling sine wave whips from the Tiger's hindquarters outward.
                let long_axis = if span[1] >= span[0] { 1usize } else { 0usize };
                for i in 0..n {
                    let t = match positions[i] {
                        Some(p) => ((p[long_axis] - min_p[long_axis]) / span[long_axis]).clamp(0.0, 1.0),
                        None => (i as f32 / n.max(1) as f32).clamp(0.0, 1.0),
                    };
                    masks[i] = BoneMask::TailSegment((t * 255.0) as u8);
                }
            }
        }

        let hidden_count = masks.iter().filter(|&&m| m == BoneMask::Hide).count();
        let kept_count = n.saturating_sub(hidden_count);
        Self {
            role,
            masks,
            left_pivot,
            right_pivot,
            crest_pivot,
            kept_count,
            hidden_count,
        }
    }
}

/// Scales the Bengal Tiger core ped to colossal Chimera proportions (`CORE_SCALE`) and applies
/// smooth airborne bank/pitch posture directly on its `crSkeleton` object transforms.
pub fn apply_core_sculpt(ped: &Ped<'_>, anim: SculptAnim) {
    let skel = native_mesh::ped_skeleton(ped);
    if skel == 0 {
        return;
    }
    // SAFETY: `skel` is a live `crSkeleton*` from `CPed::GetSkeleton`.
    let Some(mut view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else {
        return;
    };
    apply_core_sculpt_view(&mut view, anim);
}

/// Pure-view core sculpt helper (unit-testable on synthetic `SkeletonBufferView`).
pub fn apply_core_sculpt_view(view: &mut SkeletonBufferView, anim: SculptAnim) {
    let deg2rad = core::f32::consts::PI / 180.0;
    let pitch = if anim.airborne {
        (anim.pitch_rad - anim.dive_factor * 0.42).clamp(-0.75, 0.55)
    } else if anim.staggered {
        -0.18
    } else {
        0.0
    };
    let roll = if anim.airborne {
        (anim.bank_deg * deg2rad).clamp(-0.68, 0.68)
    } else {
        0.0
    };
    let has_posture = pitch.abs() > 0.005 || roll.abs() > 0.005;
    let q_posture = if has_posture {
        quat_from_euler(pitch, 0.0, roll)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    };
    let pivot = [0.0f32, 0.0, 0.55 * CORE_SCALE];

    let active = view.active_bones();
    for slot in 0..active {
        let Some(mut obj) = view.read_object(slot) else {
            continue;
        };
        obj.trans[0] *= CORE_SCALE;
        obj.trans[1] *= CORE_SCALE;
        obj.trans[2] *= CORE_SCALE;
        obj.scale[0] *= CORE_SCALE;
        obj.scale[1] *= CORE_SCALE;
        obj.scale[2] *= CORE_SCALE;

        if has_posture {
            let rel = [
                obj.trans[0] - pivot[0],
                obj.trans[1] - pivot[1],
                obj.trans[2] - pivot[2],
            ];
            let rot_rel = quat_rotate_vec3(q_posture, rel);
            obj.trans[0] = pivot[0] + rot_rel[0];
            obj.trans[1] = pivot[1] + rot_rel[1];
            obj.trans[2] = pivot[2] + rot_rel[2];
            obj.rot = quat_normalize(quat_mul(q_posture, obj.rot));
        }
        view.write_object(slot, obj);
    }
}

/// Applies per-frame part resizing, unwanted-body-part hiding, and procedural wing/tail/crest
/// animation directly onto a constituent sub-part's `crSkeleton`.
pub fn apply_part_sculpt(ped: &Ped<'_>, profile: &PartSculptProfile, anim: SculptAnim) {
    let skel = native_mesh::ped_skeleton(ped);
    if skel == 0 {
        return;
    }
    // SAFETY: `skel` is a live `crSkeleton*` from `CPed::GetSkeleton`.
    let Some(mut view) = (unsafe { SkeletonBufferView::from_skeleton(skel) }) else {
        return;
    };
    apply_part_sculpt_view(&mut view, profile, anim);
}

/// Pure-view sub-part sculpt helper (unit-testable on synthetic `SkeletonBufferView`).
pub fn apply_part_sculpt_view(
    view: &mut SkeletonBufferView,
    profile: &PartSculptProfile,
    anim: SculptAnim,
) {
    let deg2rad = core::f32::consts::PI / 180.0;
    let dive = anim.dive_factor.clamp(0.0, 1.0);
    let phase = if profile.role == PartRole::OuterWings {
        anim.phase_rad - 0.32
    } else {
        anim.phase_rad
    };

    // Wing kinematics: strong flapping in flight, swept back in dive, drooped when staggered.
    let flap_amp_deg = if anim.staggered {
        6.0
    } else if anim.airborne {
        let base = if anim.raging { 42.0 } else { 34.0 };
        let mult = if profile.role == PartRole::OuterWings { 1.15 } else { 1.0 };
        base * mult * (1.0 - 0.62 * dive)
    } else {
        7.5
    };
    let flap_deg = sinf(phase) * flap_amp_deg;
    let droop_deg = if anim.staggered {
        -22.0
    } else if anim.airborne {
        10.0 - 16.0 * dive
    } else {
        -10.0
    };
    let sweep_yaw_deg = if anim.airborne {
        -10.0 - 26.0 * dive
    } else {
        -24.0
    };
    let wing_pitch_deg = 6.0 - 14.0 * dive;

    let q_left_wing = quat_from_euler(
        wing_pitch_deg * deg2rad,
        -sweep_yaw_deg * deg2rad,
        -(droop_deg + flap_deg) * deg2rad,
    );
    let q_right_wing = quat_from_euler(
        wing_pitch_deg * deg2rad,
        sweep_yaw_deg * deg2rad,
        (droop_deg + flap_deg) * deg2rad,
    );
    let wing_scale = if profile.role == PartRole::OuterWings {
        OUTER_WING_SCALE
    } else {
        PRIMARY_WING_SCALE
    };

    // Dorsal crest subtle breathing / rage heave.
    let crest_heave = sinf(anim.phase_rad * 0.8) * (if anim.raging { 0.10 } else { 0.04 });
    let crest_yaw = cosf(anim.phase_rad * 0.55) * (if anim.raging { 0.12 } else { 0.05 });
    let q_crest = quat_from_euler(crest_heave - 0.18 * dive, crest_yaw, 0.0);

    // Serpent tail traveling whip amplitude.
    let tail_amp = if anim.staggered {
        0.25
    } else if anim.raging {
        1.35
    } else {
        0.85
    };

    let count = profile.masks.len().min(view.total_bones());
    for bone_idx in 0..count {
        let Some(slot) = view.bone_to_slot(bone_idx) else {
            continue;
        };
        let Some(mut obj) = view.read_object(slot) else {
            continue;
        };
        match profile.masks[bone_idx] {
            BoneMask::Hide => {
                obj.scale = [HIDE_SCALE, HIDE_SCALE, HIDE_SCALE, 0.0];
                obj.trans = [0.0, 0.0, 0.0, obj.trans[3]];
            }
            BoneMask::LeftWing => {
                let rel = [
                    (obj.trans[0] - profile.left_pivot[0]) * wing_scale,
                    (obj.trans[1] - profile.left_pivot[1]) * wing_scale,
                    (obj.trans[2] - profile.left_pivot[2]) * wing_scale,
                ];
                let r = quat_rotate_vec3(q_left_wing, rel);
                // Pull wing root flush into the Tiger's left shoulder blade.
                obj.trans[0] = -0.22 + r[0];
                obj.trans[1] = r[1];
                obj.trans[2] = r[2];
                obj.rot = quat_normalize(quat_mul(q_left_wing, obj.rot));
                obj.scale[0] *= wing_scale;
                obj.scale[1] *= wing_scale;
                obj.scale[2] *= wing_scale;
            }
            BoneMask::RightWing => {
                let rel = [
                    (obj.trans[0] - profile.right_pivot[0]) * wing_scale,
                    (obj.trans[1] - profile.right_pivot[1]) * wing_scale,
                    (obj.trans[2] - profile.right_pivot[2]) * wing_scale,
                ];
                let r = quat_rotate_vec3(q_right_wing, rel);
                // Pull wing root flush into the Tiger's right shoulder blade.
                obj.trans[0] = 0.22 + r[0];
                obj.trans[1] = r[1];
                obj.trans[2] = r[2];
                obj.rot = quat_normalize(quat_mul(q_right_wing, obj.rot));
                obj.scale[0] *= wing_scale;
                obj.scale[1] *= wing_scale;
                obj.scale[2] *= wing_scale;
            }
            BoneMask::Keep => {
                let rel = [
                    (obj.trans[0] - profile.crest_pivot[0]) * CREST_SCALE,
                    (obj.trans[1] - profile.crest_pivot[1]) * CREST_SCALE,
                    (obj.trans[2] - profile.crest_pivot[2]) * CREST_SCALE,
                ];
                let r = quat_rotate_vec3(q_crest, rel);
                obj.trans[0] = r[0];
                obj.trans[1] = r[1];
                obj.trans[2] = r[2];
                obj.rot = quat_normalize(quat_mul(q_crest, obj.rot));
                obj.scale[0] *= CREST_SCALE;
                obj.scale[1] *= CREST_SCALE;
                obj.scale[2] *= CREST_SCALE;
            }
            BoneMask::TailSegment(t_u8) => {
                let t = (t_u8 as f32) / 255.0;
                let wave_x = sinf(anim.phase_rad * 1.65 - t * 3.8) * (0.28 * t * tail_amp);
                let wave_z = cosf(anim.phase_rad * 1.15 - t * 2.5) * (0.14 * t * tail_amp);
                obj.trans[0] = obj.trans[0] * TAIL_SCALE + wave_x;
                obj.trans[1] *= TAIL_SCALE;
                obj.trans[2] = obj.trans[2] * TAIL_SCALE + wave_z;
                obj.scale[0] *= TAIL_SCALE;
                obj.scale[1] *= TAIL_SCALE;
                obj.scale[2] *= TAIL_SCALE;
            }
        }
        view.write_object(slot, obj);
    }
}

/// Resolves the best anatomical bone index on the Tiger core for a given sub-part role
/// (falling back to `0` if the animal skeleton uses non-humanoid bone IDs).
pub fn resolve_core_attach_bone(core_ped: &Ped<'_>, role: PartRole) -> i32 {
    let skel = native_mesh::ped_skeleton(core_ped);
    if skel == 0 {
        return 0;
    }
    let candidates: &[u32] = match role {
        PartRole::PrimaryWings | PartRole::OuterWings => &[
            joaat_lower("SKEL_Spine2"),
            joaat_lower("SKEL_Spine3"),
            joaat_lower("SKEL_Spine1"),
            joaat_lower("SKEL_Spine0"),
        ],
        PartRole::DorsalCrest => &[
            joaat_lower("SKEL_Spine3"),
            joaat_lower("SKEL_Neck0"),
            joaat_lower("SKEL_Spine2"),
        ],
        PartRole::SerpentTail => &[
            joaat_lower("SKEL_Pelvis"),
            joaat_lower("SKEL_Spine0"),
        ],
    };
    for &bid in candidates {
        if let Some(idx) = native_mesh::skeleton_bone_index(skel, bid) {
            if idx >= 0 {
                return idx;
            }
        }
    }
    0
}

fn propagate_bool_to_descendants(parents: &[Option<usize>], flags: &mut [bool]) {
    for _ in 0..8 {
        let mut changed = false;
        for i in 0..flags.len() {
            if !flags[i] {
                if let Some(p) = parents.get(i).copied().flatten() {
                    if flags.get(p).copied().unwrap_or(false) {
                        flags[i] = true;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

fn propagate_mask_to_descendants(parents: &[Option<usize>], masks: &mut [BoneMask]) {
    for _ in 0..8 {
        let mut changed = false;
        for i in 0..masks.len() {
            if masks[i] == BoneMask::Hide {
                if let Some(p) = parents.get(i).copied().flatten() {
                    let pm = masks.get(p).copied().unwrap_or(BoneMask::Hide);
                    if matches!(pm, BoneMask::LeftWing | BoneMask::RightWing) {
                        masks[i] = pm;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Reads 32-bit JOAAT bone IDs from a live `crSkeleton`'s `crSkeletonData` tables.
fn read_bone_ids_for_skel(skel: usize, total: usize) -> Vec<u32> {
    use viper_rt::layout::game::native_mesh as nm;
    let mut ids = vec![0u32; total];
    if !native_mesh::plausible(skel) {
        return ids;
    }
    // SAFETY: `skel` is a live `crSkeleton*` verified plausible above; sub-skeleton tables are bounds-checked.
    unsafe {
        let num_sub = core::ptr::read_unaligned((skel + nm::SKEL_NUM_SUB_SKELS) as *const i32)
            .clamp(0, 16) as usize;
        let mut base = 0usize;
        for s in 0..num_sub {
            let sd = core::ptr::read_unaligned((skel + nm::SKEL_DATA_ARRAY + s * 8) as *const usize);
            if !native_mesh::plausible(sd) {
                continue;
            }
            let cnt = core::ptr::read_unaligned((sd + nm::SKEL_DATA_NUM_BONES) as *const u16) as usize;
            let bones = core::ptr::read_unaligned((sd + nm::SKEL_DATA_BONES) as *const usize);
            if native_mesh::plausible(bones) {
                for local_i in 0..cnt {
                    if base + local_i >= total {
                        break;
                    }
                    let b = bones + local_i * nm::BONE_DATA_STRIDE;
                    ids[base + local_i] =
                        core::ptr::read_unaligned((b + nm::BONE_DATA_ID_OFF) as *const u32);
                }
            }
            base = base.saturating_add(cnt);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use viper::facial::TransformV;

    fn make_synthetic_view(n: usize) -> (Vec<u8>, Vec<i16>) {
        let bytes = SkeletonBufferView::required_buffer_bytes(n, n);
        let mut buf = vec![0u8; bytes + 16];
        let base = buf.as_mut_ptr();
        let align_off = (16 - (base as usize % 16)) % 16;
        let aligned = unsafe { base.add(align_off) };
        let parents = vec![-1i16; n];
        // Initialize boneToSlot[i] = i and identity object transforms.
        let mut view =
            unsafe { SkeletonBufferView::from_raw_parts(aligned, n, n, parents.as_ptr(), n) }
                .unwrap();
        let b2s_off = (2 * n + 1) * 0x30;
        for i in 0..n {
            unsafe {
                core::ptr::write_unaligned(aligned.add(b2s_off + i * 2) as *mut i16, i as i16);
            }
            view.write_object(i, TransformV::IDENTITY);
        }
        (buf, parents)
    }

    #[test]
    fn bird_profile_hides_torso_head_legs_and_keeps_both_wings() {
        // Synthetic bird: 0=root, 1=head, 2=left leg, 3=right leg, 4..5=left wing, 6..7=right wing
        let positions = vec![
            Some([0.0, 0.0, 0.4]),   // 0 torso
            Some([0.0, 0.35, 0.55]), // 1 head
            Some([-0.06, 0.0, 0.0]), // 2 left foot
            Some([0.06, 0.0, 0.0]),  // 3 right foot
            Some([-0.35, 0.05, 0.45]), // 4 left inner wing
            Some([-0.85, 0.0, 0.48]),  // 5 left wing tip
            Some([0.35, 0.05, 0.45]),  // 6 right inner wing
            Some([0.85, 0.0, 0.48]),   // 7 right wing tip
        ];
        let parents = vec![None, Some(0), Some(0), Some(0), Some(0), Some(4), Some(0), Some(6)];
        let ids = vec![
            0,
            joaat_lower("SKEL_Head"),
            joaat_lower("SKEL_L_Foot"),
            joaat_lower("SKEL_R_Foot"),
            0,
            0,
            0,
            0,
        ];
        let prof = PartSculptProfile::classify(PartRole::PrimaryWings, &positions, &parents, &ids);
        assert_eq!(prof.masks[0], BoneMask::Hide);
        assert_eq!(prof.masks[1], BoneMask::Hide);
        assert_eq!(prof.masks[2], BoneMask::Hide);
        assert_eq!(prof.masks[3], BoneMask::Hide);
        assert_eq!(prof.masks[4], BoneMask::LeftWing);
        assert_eq!(prof.masks[5], BoneMask::LeftWing);
        assert_eq!(prof.masks[6], BoneMask::RightWing);
        assert_eq!(prof.masks[7], BoneMask::RightWing);
        assert_eq!(prof.kept_count, 4);
        assert_eq!(prof.hidden_count, 4);
    }

    #[test]
    fn alligator_profile_hides_tail_and_legs_keeps_anterior_twin_heads() {
        let positions = vec![
            Some([0.0, -0.9, 0.25]),  // 0 tail tip
            Some([0.0, -0.3, 0.30]),  // 1 pelvis
            Some([-0.25, 0.4, 0.02]), // 2 front left foot (low z)
            Some([0.25, 0.4, 0.02]),  // 3 front right foot (low z)
            Some([0.0, 0.45, 0.42]),  // 4 neck base
            Some([-0.15, 0.85, 0.48]), // 5 left head
            Some([0.15, 0.85, 0.48]),  // 6 right head
            Some([0.0, 0.72, 0.50]),   // 7 dorsal skull ridge
        ];
        let parents = vec![Some(1), None, Some(1), Some(1), Some(1), Some(4), Some(4), Some(4)];
        let ids = vec![0; 8];
        let prof = PartSculptProfile::classify(PartRole::DorsalCrest, &positions, &parents, &ids);
        assert_eq!(prof.masks[0], BoneMask::Hide);
        assert_eq!(prof.masks[1], BoneMask::Hide);
        assert_eq!(prof.masks[2], BoneMask::Hide);
        assert_eq!(prof.masks[3], BoneMask::Hide);
        assert_eq!(prof.masks[4], BoneMask::Keep);
        assert_eq!(prof.masks[5], BoneMask::Keep);
        assert_eq!(prof.masks[6], BoneMask::Keep);
        assert_eq!(prof.masks[7], BoneMask::Keep);
    }

    #[test]
    fn core_and_part_sculpt_write_scaled_and_hidden_transforms() {
        let n = 4;
        let (mut buf, parents) = make_synthetic_view(n);
        let align_off = (16 - (buf.as_ptr() as usize % 16)) % 16;
        let aligned = unsafe { buf.as_mut_ptr().add(align_off) };
        let mut view =
            unsafe { SkeletonBufferView::from_raw_parts(aligned, n, n, parents.as_ptr(), n) }
                .unwrap();

        let anim = SculptAnim {
            phase_rad: 1.2,
            airborne: true,
            dive_factor: 0.0,
            raging: true,
            staggered: false,
            bank_deg: 20.0,
            pitch_rad: 0.1,
        };
        apply_core_sculpt_view(&mut view, anim);
        let s0 = view.read_object(0).unwrap();
        assert!((s0.scale[0] - CORE_SCALE).abs() < 1e-4);

        // Reset object transforms and apply a wing sculpt where bone 0 is hidden and bone 1 is LeftWing.
        for i in 0..n {
            view.write_object(i, TransformV::IDENTITY);
        }
        let prof = PartSculptProfile {
            role: PartRole::PrimaryWings,
            masks: vec![BoneMask::Hide, BoneMask::LeftWing, BoneMask::RightWing, BoneMask::Hide],
            left_pivot: [-0.2, 0.0, 0.0],
            right_pivot: [0.2, 0.0, 0.0],
            crest_pivot: [0.0, 0.0, 0.0],
            kept_count: 2,
            hidden_count: 2,
        };
        apply_part_sculpt_view(&mut view, &prof, anim);
        let hidden = view.read_object(0).unwrap();
        let left = view.read_object(1).unwrap();
        assert!(hidden.scale[0] < 0.001, "hidden body bone should collapse to micro-scale");
        assert!((left.scale[0] - PRIMARY_WING_SCALE).abs() < 1e-3, "wing bone should scale up");
    }
}
