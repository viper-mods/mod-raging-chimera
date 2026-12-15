//! Verified GTA VI 1.0.2.1 native wrappers for multi-entity rigging, damage, terrain & VFX.

use viper::{EffectOptions, Game, ParticleEffect, Ped, ScriptHandle, Vec3};
use viper_rt::command::{self as raw_cmd, Args};
use viper_rt::engine;
use viper_rt::link::game_addr;

/// `ENTITY::ATTACH_ENTITY_TO_ENTITY` (14 slots, 0 ret) — verified in GTA VI 1.0.2.1.
const HASH_ATTACH_ENTITY_TO_ENTITY: u64 = 0x54F8_6920_9464_42C7;
/// `ENTITY::DETACH_ENTITY` — verified in GTA VI 1.0.2.1.
const HASH_DETACH_ENTITY: u64 = 0x4071_352C_9B32_1629;
/// `ENTITY::SET_ENTITY_COLLISION` — verified in GTA VI 1.0.2.1.
const HASH_SET_ENTITY_COLLISION: u64 = 0xF6BA_C473_0990_7DF6;
/// `ENTITY::FREEZE_ENTITY_POSITION` — verified in GTA VI 1.0.2.1.
const HASH_FREEZE_ENTITY_POSITION: u64 = 0x294E_68AB_8261_0485;
/// `PED::APPLY_DAMAGE_TO_PED` — verified in GTA VI 1.0.2.1.
const HASH_APPLY_DAMAGE_TO_PED: u64 = 0x29C0_E72B_968E_A831;

/// Lazily resolved GTA VI 1.0.2.1 native handlers.
#[derive(Default)]
pub struct ChimeraNatives {
    resolved: bool,
    attach_entity: Option<usize>,
    detach_entity: Option<usize>,
    set_collision: Option<usize>,
    freeze_pos: Option<usize>,
    apply_damage: Option<usize>,
}

impl ChimeraNatives {
    pub fn ensure(&mut self) {
        if self.resolved {
            return;
        }
        self.resolved = true;
        // SAFETY: runs inside VIper's game hook on a verified patched image.
        let idx = unsafe { raw_cmd::index_running_game() };
        let find = |hash: u64| {
            idx.binary_search_by_key(&hash, |e| e.0)
                .ok()
                .map(|i| game_addr(idx[i].1))
        };
        self.attach_entity = find(HASH_ATTACH_ENTITY_TO_ENTITY);
        self.detach_entity = find(HASH_DETACH_ENTITY);
        self.set_collision = find(HASH_SET_ENTITY_COLLISION);
        self.freeze_pos = find(HASH_FREEZE_ENTITY_POSITION);
        self.apply_damage = find(HASH_APPLY_DAMAGE_TO_PED);
        viper::log!(
            "raging-chimera: natives resolved attach={} detach={} coll={} freeze={} dmg={}",
            self.attach_entity.is_some(),
            self.detach_entity.is_some(),
            self.set_collision.is_some(),
            self.freeze_pos.is_some(),
            self.apply_damage.is_some()
        );
    }

    /// Attaches `child` rigidly onto `parent` at `bone_idx` with zero self-collision and exact relative angles.
    pub fn attach(
        &mut self,
        child: ScriptHandle,
        parent: ScriptHandle,
        bone_idx: i32,
        offset: Vec3,
        rot_deg: Vec3,
        is_ped: bool,
    ) -> bool {
        self.ensure();
        let Some(handler) = self.attach_entity else {
            return false;
        };
        let mut a = Args::new();
        a.handle(child)
            .handle(parent)
            .i32(bone_idx)
            .vec3(offset)
            .vec3(rot_deg)
            .bool(false)
            .bool(false)
            .bool(is_ped)
            .bool(true)
            .i32(2);
        // SAFETY: verified ATTACH_ENTITY_TO_ENTITY (0x54F8_6920_9464_42C7) 14-slot layout.
        unsafe { raw_cmd::invoke(handler, &a, 0) };
        true
    }

    /// Detaches an entity cleanly (re-enabling collision optionally).
    pub fn detach(&mut self, ent: ScriptHandle, restore_collision: bool) {
        self.ensure();
        if let Some(handler) = self.detach_entity {
            let mut a = Args::new();
            a.handle(ent).bool(false).bool(restore_collision);
            // SAFETY: verified DETACH_ENTITY (0x4071_352C_9B32_1629) handler.
            unsafe { raw_cmd::invoke(handler, &a, 0) };
        }
    }

    /// Enables or disables collision on an entity without breaking world streaming.
    pub fn set_collision(&mut self, ent: ScriptHandle, enabled: bool) {
        self.ensure();
        if let Some(handler) = self.set_collision {
            let mut a = Args::new();
            a.handle(ent).bool(enabled).bool(false).bool(false);
            // SAFETY: verified SET_ENTITY_COLLISION (0xF6BA_C473_0990_7DF6) handler.
            unsafe { raw_cmd::invoke(handler, &a, 0) };
        }
    }

    /// Freezes or unfreezes entity physics position (used for smooth airborne kinematics).
    pub fn set_frozen(&mut self, ent: ScriptHandle, frozen: bool) {
        self.ensure();
        if let Some(handler) = self.freeze_pos {
            let mut a = Args::new();
            a.handle(ent).bool(frozen);
            // SAFETY: verified FREEZE_ENTITY_POSITION (0x294E_68AB_8261_0485) handler.
            unsafe { raw_cmd::invoke(handler, &a, 0) };
        }
    }

    /// Applies real GTA VI damage from `source` to `target` with hit reaction & credit.
    pub fn damage_ped(&mut self, target: &Ped<'_>, source: Option<&Ped<'_>>, amount: i32) -> bool {
        self.ensure();
        let Some(handler) = self.apply_damage else {
            return false;
        };
        let Ok(th) = target.handle() else {
            return false;
        };
        let sh = source.and_then(|s| s.handle().ok()).unwrap_or(th);
        let mut a = Args::new();
        a.handle(th).i32(amount.max(1)).i32(-1).handle(sh).bool(false).u32(0);
        // SAFETY: verified APPLY_DAMAGE_TO_PED (0x29C0_E72B_968E_A831) layout.
        unsafe { raw_cmd::invoke(handler, &a, 0) };
        true
    }
}

/// Moves a ped smoothly (`warp = false`) without resetting RAGE9 interpolation, culling, or
/// attached child matrices. Falls back to `entity().set_position()` if unavailable.
pub fn set_ped_position_smooth(ped: &Ped<'_>, pos: Vec3) {
    if !pos.is_finite() {
        return;
    }
    let ptr = ped.address();
    if ptr != 0 {
        // SAFETY: `ped` is a live checked handle from `Game`; `warp = false` moves continuously.
        unsafe { engine::set_ped_position(ptr, pos, false) };
    } else {
        let _ = ped.entity().set_position(pos);
    }
}

/// Safe terrain height query with fallback to current Z if outside loaded collision.
pub fn ground_z_safe(at: Vec3) -> f32 {
    let probe = Vec3::new(at.x, at.y, (at.z + 80.0).min(1200.0));
    // SAFETY: calls GTA VI's read-only ground raycast inside VIper's hook.
    engine::ground_z(probe)
        .filter(|z| z.is_finite() && *z > -200.0 && *z < 2000.0)
        .unwrap_or(at.z - 2.0)
}

/// Plays a tinted one-shot particle burst from loaded GTA VI particle effects with graceful fallback.
pub fn play_aura_burst(g: &Game<'_>, pos: Vec3, scale: f32, colour: [f32; 4], fiery: bool) {
    const FIRE_FX: &[&str] = &[
        "exp_air_molotov",
        "ent_amb_smoke_foundry",
        "ent_sht_steam",
        "exp_grd_bzgas_smoke",
    ];
    const GOLDEN_FX: &[&str] = &[
        "ent_sht_steam",
        "veh_respray_smoke",
        "exp_grd_bzgas_smoke",
    ];
    let opts = EffectOptions {
        rotation: Vec3::ZERO,
        scale: scale.clamp(0.4, 8.0),
        colour: Some(colour),
    };
    let list = if fiery { FIRE_FX } else { GOLDEN_FX };
    for &name in list {
        let eff = ParticleEffect::from_name(name);
        if g.is_particle_effect_loaded(eff) && g.play_particle_effect(eff, pos, opts).is_ok() {
            return;
        }
    }
    if let Some(&eff) = g.particle_effects().first() {
        let _ = g.play_particle_effect(eff, pos, opts);
    }
}
