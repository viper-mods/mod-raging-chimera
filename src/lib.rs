//! **Raging Chimera** (`raging-chimera` v0.1.0) for GTA VI (VIper).
//!
//! Requested by `bobinson (@sirbobinson)`:
//! Hunt, stagger, tame, and ride a colossal winged mythical Chimera forged from real GTA VI
//! wildlife assets:
//! - **Bengal Tiger** core predator (`crm_tiger_bengal_m_00`)
//! - **Golden Eagle** paired flapping wings (`crb_eagle_golden_m_00`) + optional **Black Vulture**
//!   colossal outer wing pinions (`crb_vulture_black_m_00`)
//! - **Burmese Python** coiling whip-tail (`crr_snake_pythonburmese_m_00`)
//! - **Two-Headed Alligator** armored dorsal crest (`crr_alligator_twohead_m_00`)

#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code))]

extern crate alloc;

mod ai;
mod config;
mod dualsense;
mod models;
mod mount;
mod natives;
mod sculpt;

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::button_prompt::ButtonPrompt;
use viper::controls;
use viper::menu::{Event, Menu, MenuHandler, Page, Row};
use viper::{
    Args, Blip, BlipType, DamageType, Error, Flow, Gait, Game, Key, Mod, Ped, Result,
    ScriptHandle, Vec3,
};
use viper_rt::keys::{self, Key as RtKey, KeyState};
use viper_rt::pad::{self, PadButton};

use crate::ai::{BossAction, BossBrain, BossPhase, Maneuver, TargetContext};
use crate::config::Config;
use crate::dualsense::{ChimeraFeedbackInput, DualSenseDriver, HapticImpulse};
use crate::models::{
    candidate_models, static_part_anchor, PartRole, CORE_CANDIDATES, RIDER_SADDLE_OFFSET,
};
use crate::mount::{FlightInput, FlightState};
use crate::natives::{ground_z_safe, play_aura_burst, set_ped_position_smooth, ChimeraNatives};
use crate::sculpt::{
    apply_core_sculpt, apply_part_sculpt, resolve_core_attach_bone, PartSculptProfile, SculptAnim,
};

#[cfg(not(test))]
viper::register!(register);

/// Core native health sentinel used so stray bullets never prematurely kill the core entity
/// before the unified multi-phase `BossBrain` HP pool depletes.
const CORE_SENTINEL_HP: i32 = 10_000;
const BOUNTY_REWARD: u32 = 20_000;

/// One constituent ped attached once onto the Tiger core, sculpted every frame in `crSkeleton`.
#[derive(Clone, Debug)]
struct AttachedPart {
    role: PartRole,
    handle: ScriptHandle,
    profile: Option<PartSculptProfile>,
}

/// Active Chimera entity rig & gameplay state.
struct ChimeraRig {
    core: ScriptHandle,
    parts: Vec<AttachedPart>,
    /// Sub-parts still waiting for async model streaming (`role`, candidate index, attempts).
    pending_parts: Vec<(PartRole, usize, u8)>,
    brain: BossBrain,
    flight: FlightState,
    mounted: bool,
    core_frozen: bool,
    blip: Option<Blip>,
    prev_core_hp: i32,
    cached_gz_chim: f32,
    cached_gz_target: f32,
    last_gz_ms: u64,
    last_ground_task_ms: u64,
    last_vfx_ms: u64,
    last_hud_ms: u64,
    last_ds_ms: u64,
    last_explosion_dmg_ms: u64,
}

/// Deferred spawn request while the Bengal Tiger core model streams asynchronously.
#[derive(Clone, Copy, Debug)]
struct PendingCoreSpawn {
    at: Vec3,
    heading: f32,
    tamed: bool,
    candidate_idx: usize,
    attempts: u8,
}

struct ModState {
    cfg: Config,
    natives: ChimeraNatives,
    ds: DualSenseDriver,
    rig: Option<ChimeraRig>,
    pending_core: Option<PendingCoreSpawn>,
    last_tick_ms: u64,
    /// Temporary fall/landing safety window right after a mid-air dismount.
    safe_landing_until_ms: u64,
    /// Next timestamp when a wild wilderness encounter may roll.
    next_wild_check_ms: u64,
    /// Edge latch for direct keyboard dismount key (`F`) while mounted.
    dismount_key_latched: bool,
}

impl ModState {
    fn new(cfg: Config) -> Self {
        Self {
            cfg,
            natives: ChimeraNatives::default(),
            ds: DualSenseDriver::default(),
            rig: None,
            pending_core: None,
            last_tick_ms: 0,
            safe_landing_until_ms: 0,
            next_wild_check_ms: 60_000,
            dismount_key_latched: false,
        }
    }
}

type SharedState = Rc<RefCell<ModState>>;

// ── Rig Spawn, Attachment & Teardown ────────────────────────────────────────────────────

fn set_ped_invincible(ped: &Ped<'_>, on: bool) {
    for i in 0..DamageType::COUNT {
        let _ = ped.set_proof(DamageType::from_index(i as u8), on);
    }
}

fn desired_part_roles(colossal_wings: bool) -> Vec<PartRole> {
    if colossal_wings {
        vec![
            PartRole::PrimaryWings,
            PartRole::OuterWings,
            PartRole::SerpentTail,
            PartRole::DorsalCrest,
        ]
    } else {
        vec![
            PartRole::PrimaryWings,
            PartRole::SerpentTail,
            PartRole::DorsalCrest,
        ]
    }
}

fn despawn_chimera(g: &Game<'_>, state: &SharedState) {
    let mut st = state.borrow_mut();
    st.ds.release();
    st.pending_core = None;
    let Some(rig) = st.rig.take() else {
        return;
    };

    // Safely detach rider first if currently mounted!
    if rig.mounted {
        if let Ok(me) = g.player() {
            if let Ok(ph) = me.handle() {
                st.natives.detach(ph, true);
                st.natives.set_frozen(ph, false);
                st.natives.set_collision(ph, true);
            }
            let _ = me.set_can_ragdoll(true);
            let _ = me.set_invincible(false);
        }
    }

    if let Some(blip) = rig.blip {
        let _ = g.remove_blip(blip);
    }

    for part in rig.parts {
        st.natives.detach(part.handle, false);
        if let Some(ped) = g.ped_from_handle(part.handle) {
            let _ = ped.entity().delete();
        }
    }
    if let Some(core_ped) = g.ped_from_handle(rig.core) {
        st.natives.set_frozen(rig.core, false);
        let _ = core_ped.entity().delete();
    }
    let _ = g.clear_help_text();
}

fn request_spawn_chimera(g: &Game<'_>, state: &SharedState, tamed: bool) -> Result<String> {
    despawn_chimera(g, state);
    let me = g.player()?;
    let heading = me.heading().unwrap_or(0.0);
    let ahead_dist = if tamed { 6.5 } else { 18.0 };
    let mut at = me.ahead(ahead_dist)?;
    let gz = ground_z_safe(at);
    at.z = if tamed { gz + 0.05 } else { (gz + 9.0).max(at.z + 7.0) };

    state.borrow_mut().pending_core = Some(PendingCoreSpawn {
        at,
        heading,
        tamed,
        candidate_idx: 0,
        attempts: 0,
    });

    // Try spawning immediately; if model is still streaming, the 50 ms tick finishes it cleanly.
    try_advance_pending_core(g, state);

    Ok(if tamed {
        "Summoning your bonded Chimera...".to_string()
    } else {
        "A Raging Chimera descends upon Leonida!".to_string()
    })
}

fn try_advance_pending_core(g: &Game<'_>, state: &SharedState) {
    let req = match state.borrow().pending_core {
        Some(r) => r,
        None => return,
    };
    let model = CORE_CANDIDATES
        .get(req.candidate_idx)
        .copied()
        .unwrap_or(CORE_CANDIDATES[0]);

    match g.spawn_ped(model, req.at, req.heading) {
        Ok(core_ped) => {
            let Ok(core_handle) = core_ped.handle() else {
                return;
            };
            let _ = core_ped.set_can_ragdoll(false);
            let _ = core_ped.set_max_health(CORE_SENTINEL_HP);
            let _ = core_ped.set_health(CORE_SENTINEL_HP);
            set_ped_invincible(&core_ped, req.tamed);

            let mut st = state.borrow_mut();
            st.pending_core = None;
            let start_frozen = !req.tamed;
            st.natives.set_frozen(core_handle, start_frozen);
            if start_frozen {
                let _ = core_ped.clear_tasks();
            }

            let blip = if st.cfg.show_blip {
                if let Ok(b) = g.add_blip_on_ped(BlipType::OBJECTIVE, &core_ped) {
                    let style = if req.tamed { BlipType::FRIENDLY } else { BlipType::ENEMY };
                    let _ = g.set_blip_style(b, style, true);
                    Some(b)
                } else {
                    None
                }
            } else {
                None
            };

            let pending_parts = desired_part_roles(st.cfg.colossal_wings)
                .into_iter()
                .map(|r| (r, 0usize, 0u8))
                .collect();

            let mut brain = BossBrain::new(st.cfg.difficulty, req.at, req.tamed);
            brain.heading = req.heading;
            let flight = FlightState::from_pose(req.at, req.heading);
            let gz0 = ground_z_safe(req.at);

            st.rig = Some(ChimeraRig {
                core: core_handle,
                parts: Vec::new(),
                pending_parts,
                brain,
                flight,
                mounted: false,
                core_frozen: start_frozen,
                blip,
                prev_core_hp: CORE_SENTINEL_HP,
                cached_gz_chim: gz0,
                cached_gz_target: gz0,
                last_gz_ms: 0,
                last_ground_task_ms: 0,
                last_vfx_ms: 0,
                last_hud_ms: 0,
                last_ds_ms: 0,
                last_explosion_dmg_ms: 0,
            });

            viper::log!(
                "raging-chimera: spawned core {:#018x} at ({:.1},{:.1},{:.1}) tamed={}",
                model.hash(),
                req.at.x,
                req.at.y,
                req.at.z,
                req.tamed
            );
            play_aura_burst(
                g,
                req.at,
                2.8,
                if req.tamed { [0.95, 0.80, 0.25, 0.95] } else { [1.0, 0.25, 0.05, 0.95] },
                !req.tamed,
            );
            let _ = g.notify(if req.tamed {
                "Raging Chimera: Your bonded mount has arrived! Approach & press E / Y to ride."
            } else {
                "RAGING CHIMERA APPEARED! Dodge its fiery dive to stagger & tame it!"
            });
        }
        Err(Error::ModelStreaming) => {
            let mut st = state.borrow_mut();
            if let Some(p) = &mut st.pending_core {
                p.attempts = p.attempts.saturating_add(1);
                if p.attempts > 45 {
                    if p.candidate_idx + 1 < CORE_CANDIDATES.len() {
                        p.candidate_idx += 1;
                        p.attempts = 0;
                    } else {
                        viper::log!("raging-chimera: core model streaming timed out");
                        st.pending_core = None;
                    }
                }
            }
        }
        Err(e) => {
            let mut st = state.borrow_mut();
            if let Some(p) = &mut st.pending_core {
                if p.candidate_idx + 1 < CORE_CANDIDATES.len() {
                    p.candidate_idx += 1;
                    p.attempts = 0;
                } else {
                    viper::log!("raging-chimera: core spawn failed: {e}");
                    st.pending_core = None;
                }
            }
        }
    }
}

fn try_spawn_pending_parts(g: &Game<'_>, state: &SharedState) {
    let mut st = state.borrow_mut();
    let (core_handle, core_pos, heading, pending) = {
        let Some(rig) = &mut st.rig else { return };
        if rig.pending_parts.is_empty() {
            return;
        }
        let items = core::mem::take(&mut rig.pending_parts);
        (rig.core, rig.brain.pos, rig.brain.heading, items)
    };

    let core_ped_opt = g.ped_from_handle(core_handle);
    let mut still_pending = Vec::new();
    for (role, mut cidx, mut attempts) in pending {
        let cands = candidate_models(role);
        let model = cands.get(cidx).copied().unwrap_or(cands[0]);
        match g.spawn_ped(model, core_pos, heading) {
            Ok(ped) => {
                if let Ok(h) = ped.handle() {
                    set_ped_invincible(&ped, true);
                    let _ = ped.set_can_ragdoll(false);
                    let _ = ped.clear_tasks();
                    let _ = ped.stand_still(Some(600_000));
                    st.natives.set_collision(h, false);
                    let bone_idx = core_ped_opt
                        .as_ref()
                        .map(|cp| resolve_core_attach_bone(cp, role))
                        .unwrap_or(0);
                    let anchor = static_part_anchor(role, bone_idx == 0);
                    // Attach ONCE at the flush anatomical anchor; all resizing, part-hiding, and
                    // live wing/tail/crest animation runs smoothly in crSkeleton space every frame.
                    st.natives.attach(h, core_handle, bone_idx, anchor.offset, anchor.rot_deg, true);
                    let profile = PartSculptProfile::from_live_ped(&ped, role);
                    let (kept, hidden) = profile
                        .as_ref()
                        .map(|p| (p.kept_count, p.hidden_count))
                        .unwrap_or((0, 0));
                    if let Some(rig) = &mut st.rig {
                        rig.parts.push(AttachedPart { role, handle: h, profile });
                    }
                    viper::log!(
                        "raging-chimera: attached {:?} ({:#018x}) bone={} kept={} hidden={}",
                        role,
                        model.hash(),
                        bone_idx,
                        kept,
                        hidden
                    );
                }
            }
            Err(Error::ModelStreaming) => {
                attempts = attempts.saturating_add(1);
                if attempts > 45 {
                    if cidx + 1 < cands.len() {
                        cidx += 1;
                        attempts = 0;
                        still_pending.push((role, cidx, attempts));
                    } else {
                        viper::log!("raging-chimera: part {:?} streaming timed out", role);
                    }
                } else {
                    still_pending.push((role, cidx, attempts));
                }
            }
            Err(_) => {
                if cidx + 1 < cands.len() {
                    still_pending.push((role, cidx + 1, 0));
                }
            }
        }
    }
    if let Some(rig) = &mut st.rig {
        rig.pending_parts = still_pending;
    }
}

// ── Taming, Mounting & Dismounting ──────────────────────────────────────────────────────

fn perform_tame(g: &Game<'_>, state: &SharedState) -> bool {
    let mut st = state.borrow_mut();
    st.ds.release();
    let Some(rig) = &mut st.rig else {
        return false;
    };
    rig.brain.tame();
    rig.flight = FlightState::from_pose(rig.brain.pos, rig.brain.heading);
    if let Some(core) = g.ped_from_handle(rig.core) {
        set_ped_invincible(&core, true);
    }
    if let Some(b) = rig.blip {
        let _ = g.set_blip_style(b, BlipType::ENEMY, false);
        let _ = g.set_blip_style(b, BlipType::FLASH, false);
        let _ = g.set_blip_style(b, BlipType::FRIENDLY, true);
    }
    let pos = rig.brain.pos;
    st.cfg.tamed = true;
    st.cfg.save(g);
    st.ds.trigger_impulse(HapticImpulse::TamedBond, g.now_ms());
    drop(st);

    play_aura_burst(g, pos, 3.6, [1.0, 0.85, 0.25, 1.0], false);
    let _ = g.clear_help_text();
    let _ = g.notify("CHIMERA TAMED! You are now bonded — press E / Y to mount & fly!");
    viper::log!("raging-chimera: TAMED and saved to config");
    true
}

fn mount_chimera(g: &Game<'_>, state: &SharedState) -> Result<()> {
    let me = g.player()?;
    if me.vehicle()?.is_some() {
        return Err(Error::Refused("exit your vehicle before mounting the Chimera"));
    }
    let ph = me.handle()?;
    let mut st = state.borrow_mut();
    st.ds.release();
    let Some(rig) = &mut st.rig else {
        return Err(Error::NotFound);
    };
    if rig.brain.phase != BossPhase::Tamed {
        return Err(Error::Refused("tame the Chimera first"));
    }
    if rig.mounted {
        return Ok(());
    }

    rig.mounted = true;
    rig.core_frozen = true;
    rig.flight.pos = rig.brain.pos;
    rig.flight.heading = rig.brain.heading;
    let core_h = rig.core;
    let saddle_pos = rig.flight.pos + RIDER_SADDLE_OFFSET;
    let heading = rig.flight.heading;

    st.natives.set_frozen(core_h, true);
    st.natives.set_frozen(ph, true);
    st.natives.set_collision(ph, false);
    let _ = me.set_can_ragdoll(false);
    set_ped_position_smooth(&me, saddle_pos);
    let _ = me.entity().set_heading(heading);
    st.natives.attach(ph, core_h, 0, RIDER_SADDLE_OFFSET, Vec3::ZERO, true);
    st.dismount_key_latched = true;
    let _ = g.notify("Mounted Chimera! Space/RT: Fly · Ctrl/LT: Dive · Shift/A: Boost · LMB/RB: Fire-Strike · F/Y: Dismount");
    viper::log!("raging-chimera: player mounted Chimera at ({:.1},{:.1},{:.1})", saddle_pos.x, saddle_pos.y, saddle_pos.z);
    Ok(())
}

fn dismount_chimera(g: &Game<'_>, state: &SharedState) -> Result<()> {
    let me = g.player()?;
    let ph = me.handle()?;
    let now = g.now_ms();

    let mut st = state.borrow_mut();
    st.ds.release();
    let Some(rig) = &mut st.rig else {
        return Ok(());
    };
    if !rig.mounted {
        return Ok(());
    }
    rig.mounted = false;
    let pos = rig.flight.pos;
    let gz = ground_z_safe(pos);
    let alt = (pos.z - gz).max(0.0);

    st.natives.detach(ph, true);
    st.natives.set_frozen(ph, false);
    st.natives.set_collision(ph, true);
    let _ = me.set_can_ragdoll(true);
    let _ = me.entity().set_position(Vec3::new(pos.x + 1.8, pos.y, pos.z + 0.5));

    // Mid-air dismount safety buffer so the player never splats accidentally.
    if alt > 6.0 {
        let _ = me.set_invincible(true);
        st.safe_landing_until_ms = now.saturating_add(4500);
        let _ = g.notify("Dismounted mid-air — safe landing protection active!");
    } else {
        let _ = g.notify("Dismounted Chimera.");
    }
    let _ = g.clear_help_text();
    viper::log!("raging-chimera: player dismounted at alt={:.1}m", alt);
    Ok(())
}

// ── Per-Tick Master Simulation Loop (50 ms) ─────────────────────────────────────────────

fn sample_flight_input(g: &Game<'_>, now: u64) -> FlightInput {
    let kt = keys::read_game_keyboard();
    let pad_st = pad::read_game_pad(now);

    let mut throttle = -controls::value(g, controls::MOVE_UD);
    // Native DualSense / DualSense Edge left-stick fallback (no XInput wrapper required).
    let stick_y = (pad_st.left_stick_y as f32) / 32767.0;
    if stick_y.abs() > 0.14 && throttle.abs() < stick_y.abs() {
        throttle = stick_y;
    }
    if kt.is_down(RtKey::W) { throttle = 1.0; }
    if kt.is_down(RtKey::S) { throttle = -1.0; }

    let mut steer = controls::value(g, controls::MOVE_LR);
    let stick_x = (pad_st.left_stick_x as f32) / 32767.0;
    if stick_x.abs() > 0.14 && steer.abs() < stick_x.abs() {
        steer = stick_x;
    }
    if kt.is_down(RtKey::D) { steer = 1.0; }
    if kt.is_down(RtKey::A) { steer = -1.0; }

    let ascend = kt.is_down(RtKey::Space)
        || pad_st.right_trigger > 35
        || controls::pressed(g, controls::JUMP);
    let descend = kt.is_down(RtKey::Ctrl)
        || kt.is_down(RtKey::C)
        || pad_st.left_trigger > 35;
    let boost = kt.is_down(RtKey::Shift)
        || pad_st.is_down(PadButton::A)
        || controls::pressed(g, controls::SPRINT);
    let fire_strike = pad_st.is_down(PadButton::Rb)
        || controls::pressed(g, controls::ATTACK)
        || controls::just_pressed(g, controls::ATTACK);

    let cam_heading = Some(g.gameplay_camera().rotation.yaw);

    FlightInput {
        throttle: throttle.clamp(-1.0, 1.0),
        steer: steer.clamp(-1.0, 1.0),
        ascend,
        descend,
        boost,
        fire_strike,
        cam_heading,
    }
}

fn tick_chimera(g: &Game<'_>, state: &SharedState) -> Result<()> {
    let now = g.now_ms();

    // Clear temporary mid-air dismount protection once expired.
    {
        let mut st = state.borrow_mut();
        if st.safe_landing_until_ms != 0 && now >= st.safe_landing_until_ms {
            st.safe_landing_until_ms = 0;
            if let Ok(me) = g.player() {
                let _ = me.set_invincible(false);
            }
        }
    }

    // Advance any async model streaming for core + wings/tail/crest.
    try_advance_pending_core(g, state);
    try_spawn_pending_parts(g, state);

    // Optional wild wilderness random encounter spawner.
    {
        let should_roll = {
            let st = state.borrow();
            st.cfg.wild_encounters
                && st.rig.is_none()
                && st.pending_core.is_none()
                && now >= st.next_wild_check_ms
        };
        if should_roll {
            state.borrow_mut().next_wild_check_ms = now.saturating_add(120_000);
            let (hour, _) = g.clock();
            let is_night = hour >= 20 || hour <= 5;
            if is_night && g.player().is_ok() {
                let _ = request_spawn_chimera(g, state, false);
            }
        }
    }

    let dt = {
        let mut st = state.borrow_mut();
        let prev = st.last_tick_ms;
        st.last_tick_ms = now;
        if prev == 0 {
            0.016
        } else {
            ((now.saturating_sub(prev)) as f32 / 1000.0).clamp(0.004, 0.08)
        }
    };

    let Ok(me) = g.player() else {
        return Ok(());
    };
    let Ok(me_pos) = me.position() else {
        return Ok(());
    };
    let me_vel = me.entity().velocity().unwrap_or(Vec3::ZERO);
    let me_veh = me.vehicle().ok().flatten();

    let has_rig = state.borrow().rig.is_some();
    if !has_rig {
        state.borrow_mut().ds.release();
        return Ok(());
    }

    // Check core entity still exists in the world.
    let core_handle = state.borrow().rig.as_ref().map(|r| r.core).unwrap();
    let Some(core_ped) = g.ped_from_handle(core_handle) else {
        despawn_chimera(g, state);
        return Ok(());
    };

    // Refresh terrain raycasts every 50 ms (cached between 60 FPS frames for low overhead).
    let (gz_chim, gz_target) = {
        let mut st = state.borrow_mut();
        let r = st.rig.as_mut().unwrap();
        if r.last_gz_ms == 0 || now.saturating_sub(r.last_gz_ms) >= 50 {
            r.last_gz_ms = now;
            let chim_p = if r.brain.phase == BossPhase::Tamed { r.flight.pos } else { r.brain.pos };
            r.cached_gz_chim = ground_z_safe(chim_p);
            r.cached_gz_target = ground_z_safe(me_pos);
        }
        (r.cached_gz_chim, r.cached_gz_target)
    };
    let me_in_air = (me_pos.z - gz_target) > 6.0;

    // Route incoming player damage from the core tiger + nearby explosions into `BossBrain`.
    let (phase_now, mounted_now) = {
        let st = state.borrow();
        let r = st.rig.as_ref().unwrap();
        (r.brain.phase, r.mounted)
    };

    if !matches!(phase_now, BossPhase::Tamed | BossPhase::Slain) {
        let cur_hp = core_ped.health().unwrap_or(CORE_SENTINEL_HP);
        let mut incoming = 0.0f32;
        {
            let mut st = state.borrow_mut();
            let r = st.rig.as_mut().unwrap();
            if cur_hp < r.prev_core_hp {
                incoming += (r.prev_core_hp - cur_hp) as f32 * 2.2;
                let _ = core_ped.set_health(CORE_SENTINEL_HP);
                r.prev_core_hp = CORE_SENTINEL_HP;
            }
            if now.saturating_sub(r.last_explosion_dmg_ms) >= 450
                && g.explosion_near(None, r.brain.pos, 5.5).unwrap_or(false)
            {
                r.last_explosion_dmg_ms = now;
                incoming += 165.0;
            }
        }
        if incoming > 0.0 {
            let dmg_event = state.borrow_mut().rig.as_mut().unwrap().brain.apply_damage(incoming);
            handle_boss_action(g, state, &me, &core_ped, dmg_event);
        }
    }

    // Re-read phase in case damage just slew or broke the Chimera.
    if state.borrow().rig.is_none() {
        return Ok(());
    }
    let (phase, mounted) = {
        let st = state.borrow();
        let r = st.rig.as_ref().unwrap();
        (r.brain.phase, r.mounted)
    };

    // Advance either: (A) Mounted Flight, (B) Tamed Companion Follow, or (C) Smart Wild Boss AI.
    let mut fired_strike = false;
    let mut boss_action = BossAction::None;
    let mut last_flight_input = FlightInput::default();

    if phase == BossPhase::Tamed && mounted {
        // Sample inputs BEFORE disabling on-foot JUMP/ATTACK so Space & LMB always register!
        let kt_now = keys::read_game_keyboard();
        let f_down = kt_now.is_down(RtKey::F);
        let want_dismount = {
            let mut st = state.borrow_mut();
            let edge = f_down && !st.dismount_key_latched;
            st.dismount_key_latched = f_down;
            edge
        };
        if want_dismount {
            let _ = dismount_chimera(g, state);
            return Ok(());
        }

        let input = sample_flight_input(g, now);
        last_flight_input = input;
        controls::disable(g, controls::JUMP);
        controls::disable(g, controls::ATTACK);

        let gz = gz_chim;

        let (new_pos, new_h, new_vel, boost_on, airborne, spd) = {
            let mut st_guard = state.borrow_mut();
            let st = &mut *st_guard;
            let r = st.rig.as_mut().unwrap();
            fired_strike = r.flight.step_mounted(dt, input, gz);
            r.brain.pos = r.flight.pos;
            r.brain.heading = r.flight.heading;
            r.brain.pitch_rad = r.flight.pitch_rad;
            r.brain.bank_deg = r.flight.bank_deg;
            r.brain.wing_phase = r.flight.wing_phase;
            if !r.core_frozen {
                r.core_frozen = true;
                st.natives.set_frozen(core_handle, true);
            }
            (
                r.flight.pos,
                r.flight.heading,
                r.flight.vel,
                input.boost,
                r.flight.airborne,
                r.flight.speed(),
            )
        };

        set_ped_position_smooth(&core_ped, new_pos);
        let _ = core_ped.entity().set_heading(new_h);
        let _ = core_ped.entity().set_velocity(new_vel);
        let _ = g.offer_prompt("chimera_dismount", "Dismount Chimera");

        if boost_on && airborne {
            let mut st = state.borrow_mut();
            let r = st.rig.as_mut().unwrap();
            if now.saturating_sub(r.last_vfx_ms) >= 180 {
                r.last_vfx_ms = now;
                play_aura_burst(g, new_pos, 1.5, [1.0, 0.55, 0.12, 0.85], true);
            }
        }

        if state.borrow().cfg.show_boss_hud {
            let mut st = state.borrow_mut();
            let r = st.rig.as_mut().unwrap();
            if now.saturating_sub(r.last_hud_ms) >= 300 {
                r.last_hud_ms = now;
                let alt = (new_pos.z - gz).max(0.0);
                let mode = if airborne { "FLYING" } else { "GROUND" };
                let _ = g.help_text(
                    &format!("CHIMERA MOUNT [{mode}] · {:.0} m/s · ALT {:.0}m · LMB/RB: Fire-Strike · F/Y: Dismount", spd, alt),
                    650,
                );
            }
        }
    } else if phase == BossPhase::Tamed {
        // Faithful companion autopilot + mount prompt when player approaches!
        let gz = gz_chim;
        let (new_pos, new_h, new_vel, airborne) = {
            let mut st_guard = state.borrow_mut();
            let st = &mut *st_guard;
            let r = st.rig.as_mut().unwrap();
            r.flight.step_companion(dt, me_pos, me_vel.length(), gz);
            r.brain.pos = r.flight.pos;
            r.brain.heading = r.flight.heading;
            r.brain.pitch_rad = r.flight.pitch_rad;
            r.brain.bank_deg = r.flight.bank_deg;
            r.brain.wing_phase = r.flight.wing_phase;
            let want_frozen = r.flight.airborne;
            if r.core_frozen != want_frozen {
                r.core_frozen = want_frozen;
                st.natives.set_frozen(core_handle, want_frozen);
                if want_frozen {
                    let _ = core_ped.clear_tasks();
                } else {
                    let _ = core_ped.stand_still(Some(60_000));
                }
            }
            (r.flight.pos, r.flight.heading, r.flight.vel, r.flight.airborne)
        };
        if airborne {
            set_ped_position_smooth(&core_ped, new_pos);
            let _ = core_ped.entity().set_heading(new_h);
            let _ = core_ped.entity().set_velocity(new_vel);
        } else if let Ok(real_pos) = core_ped.position() {
            let mut st = state.borrow_mut();
            if let Some(r) = &mut st.rig {
                r.flight.pos = real_pos;
                r.brain.pos = real_pos;
            }
        }

        if me_pos.distance(new_pos) <= 5.5 && me_veh.is_none() {
            let _ = g.offer_prompt("chimera_interact", "Mount Chimera");
        }
    } else if phase != BossPhase::Slain {
        // Wild Smart 3-Phase Boss Hunter AI!
        // Sync real grounded position back into BossBrain while the Tiger is running on all fours.
        {
            let mut st = state.borrow_mut();
            if let Some(r) = &mut st.rig {
                if !r.core_frozen {
                    if let Ok(real_pos) = core_ped.position() {
                        r.brain.pos = real_pos;
                    }
                    if let Ok(real_h) = core_ped.heading() {
                        r.brain.heading = real_h;
                    }
                }
            }
        }

        let ctx = TargetContext {
            pos: me_pos,
            vel: me_vel,
            in_vehicle: me_veh.is_some(),
            in_air: me_in_air,
            ground_z_at_chimera: gz_chim,
            ground_z_at_target: gz_target,
        };
        let (new_pos, new_h, new_vel, hud_line, raging, broken, show_hud, want_frozen, maneuver, issue_ground_task) = {
            let mut st_guard = state.borrow_mut();
            let st = &mut *st_guard;
            let show_hud = st.cfg.show_boss_hud;
            let r = st.rig.as_mut().unwrap();
            boss_action = r.brain.step(dt, &ctx);
            let want_frozen = r.brain.is_airborne();
            let transitioned = r.core_frozen != want_frozen;
            if transitioned {
                r.core_frozen = want_frozen;
                st.natives.set_frozen(core_handle, want_frozen);
                if want_frozen {
                    let _ = core_ped.clear_tasks();
                } else {
                    r.last_ground_task_ms = 0;
                }
            }
            let issue_ground_task = !want_frozen
                && (transitioned || now.saturating_sub(r.last_ground_task_ms) >= 400);
            if issue_ground_task {
                r.last_ground_task_ms = now;
            }
            (
                r.brain.pos,
                r.brain.heading,
                r.brain.vel,
                r.brain.format_boss_bar(),
                r.brain.is_raging(),
                r.brain.phase == BossPhase::BrokenTameable,
                show_hud,
                want_frozen,
                r.brain.maneuver,
                issue_ground_task,
            )
        };

        if want_frozen {
            // Smooth, non-warping per-frame aerial flight!
            set_ped_position_smooth(&core_ped, new_pos);
            let _ = core_ped.entity().set_heading(new_h);
            let _ = core_ped.entity().set_velocity(new_vel);
        } else if issue_ground_task {
            // Real grounded Tiger locomotion (all 4 paws on terrain, real sprinting/panting anims!).
            match maneuver {
                Maneuver::MeleeFrenzy => {
                    let _ = core_ped.go_to(me_pos, Gait::Sprint);
                }
                Maneuver::Staggered | Maneuver::BrokenDown => {
                    let _ = core_ped.stand_still(Some(5000));
                }
                _ => {}
            }
        }

        // Offer Golden Tameable context prompt when broken & nearby!
        if broken && me_pos.distance(new_pos) <= 6.5 {
            let _ = g.offer_prompt("chimera_interact", "Tame Raging Chimera");
        }

        // Periodic phase aura VFX (crimson fire in Phase 2, golden shimmer when broken).
        {
            let mut st = state.borrow_mut();
            let r = st.rig.as_mut().unwrap();
            let vfx_period = if broken { 320 } else if raging { 260 } else { 900 };
            if now.saturating_sub(r.last_vfx_ms) >= vfx_period {
                r.last_vfx_ms = now;
                if broken {
                    play_aura_burst(g, new_pos, 2.2, [1.0, 0.85, 0.20, 0.95], false);
                } else if raging {
                    play_aura_burst(g, new_pos, 1.9, [1.0, 0.20, 0.05, 0.90], true);
                }
            }
            if show_hud && now.saturating_sub(r.last_hud_ms) >= 350 {
                r.last_hud_ms = now;
                let _ = g.help_text(&hud_line, 700);
            }
        }
    }

    // Enact discrete Wild Boss combat actions (claw/tail strikes, dive warnings, dive impacts, slay).
    if !matches!(boss_action, BossAction::None) {
        handle_boss_action(g, state, &me, &core_ped, boss_action);
    }

    // Enact Mounted Fire-Strike breath attack!
    if fired_strike {
        state.borrow_mut().ds.trigger_impulse(HapticImpulse::FireStrike, now);
        let (origin, fwd) = {
            let st = state.borrow();
            let r = st.rig.as_ref().unwrap();
            (r.flight.pos, r.flight.forward_vec())
        };
        let strike_at = origin + fwd * 14.0;
        let _ = g.add_explosion(strike_at, 0, 1.2, true, false, 0.55);
        let _ = g.start_fire(strike_at);
        play_aura_burst(g, origin + fwd * 2.2, 2.6, [1.0, 0.45, 0.05, 1.0], true);

        let my_addr = me.address();
        let mut st = state.borrow_mut();
        for p in g.peds_near(strike_at, 8.0) {
            if p.address() == my_addr || p.address() == core_ped.address() {
                continue;
            }
            let _ = st.natives.damage_ped(&p, Some(&me), 120);
        }
    }

    // Apply per-frame RAGE9 crSkeleton sculpting (resizing, hiding unwanted body parts, and
    // live wing-beat, serpent-tail whip, and dorsal-crest animation) with ZERO attach flicker!
    let sculpt_anim_opt = {
        let st = state.borrow();
        st.rig.as_ref().map(|r| {
            let air = if r.brain.phase == BossPhase::Tamed {
                r.flight.airborne
            } else {
                r.brain.is_airborne()
            };
            let pitch = if r.brain.phase == BossPhase::Tamed {
                r.flight.pitch_rad
            } else {
                r.brain.pitch_rad
            };
            SculptAnim {
                phase_rad: r.brain.wing_phase,
                airborne: air,
                dive_factor: r.brain.dive_factor(),
                raging: r.brain.is_raging() || (mounted_now && air),
                staggered: r.brain.is_staggered_or_broken(),
                bank_deg: r.brain.bank_deg,
                pitch_rad: pitch,
            }
        })
    };
    if let Some(anim) = sculpt_anim_opt {
        apply_core_sculpt(&core_ped, anim);
        let mut st = state.borrow_mut();
        if let Some(rig) = &mut st.rig {
            for part in &mut rig.parts {
                if let Some(part_ped) = g.ped_from_handle(part.handle) {
                    if part.profile.is_none() {
                        part.profile = PartSculptProfile::from_live_ped(&part_ped, part.role);
                    }
                    if let Some(prof) = &part.profile {
                        apply_part_sculpt(&part_ped, prof, anim);
                    }
                }
            }
        }
    }

    // Drive non-invasive DualSense & DualSense Edge haptics (throttled to ~25 ms for clean HID IO).
    let run_ds = {
        let mut st = state.borrow_mut();
        if let Some(r) = &mut st.rig {
            if now.saturating_sub(r.last_ds_ms) >= 25 {
                r.last_ds_ms = now;
                true
            } else {
                false
            }
        } else {
            true
        }
    };
    if run_ds {
        let menu_open = g.menu_blocks_game_input();
        let (cfg_copy, feedback_inp) = {
            let st = state.borrow();
            let inp = match &st.rig {
                Some(r) => ChimeraFeedbackInput {
                    active: true,
                    mounted: r.mounted,
                    phase: r.brain.phase,
                    maneuver: r.brain.maneuver,
                    wing_phase: r.brain.wing_phase,
                    airborne: if r.brain.phase == BossPhase::Tamed { r.flight.airborne } else { r.brain.is_airborne() },
                    speed: if r.brain.phase == BossPhase::Tamed { r.flight.speed() } else { r.brain.vel.length() },
                    boost: r.mounted && last_flight_input.boost,
                    ascend: r.mounted && last_flight_input.ascend,
                    descend: r.mounted && last_flight_input.descend,
                    player_dist: me_pos.distance(r.brain.pos),
                    active_impulse: None,
                },
                None => ChimeraFeedbackInput {
                    active: false,
                    mounted: false,
                    phase: BossPhase::Slain,
                    maneuver: Maneuver::BrokenDown,
                    wing_phase: 0.0,
                    airborne: false,
                    speed: 0.0,
                    boost: false,
                    ascend: false,
                    descend: false,
                    player_dist: 999.0,
                    active_impulse: None,
                },
            };
            (st.cfg, inp)
        };
        state.borrow_mut().ds.update(g, &cfg_copy, now, menu_open, feedback_inp);
    }

    Ok(())
}

fn handle_boss_action(
    g: &Game<'_>,
    state: &SharedState,
    me: &viper::Ped<'_>,
    core_ped: &viper::Ped<'_>,
    action: BossAction,
) {
    match action {
        BossAction::None => {}
        BossAction::PhaseChanged(BossPhase::RagingTempest) => {
            let now = g.now_ms();
            state.borrow_mut().ds.trigger_impulse(HapticImpulse::PhaseEnrage, now);
            let pos = state.borrow().rig.as_ref().map(|r| r.brain.pos).unwrap_or(Vec3::ZERO);
            play_aura_burst(g, pos, 4.0, [1.0, 0.15, 0.05, 1.0], true);
            let _ = g.subtitle("The Chimera ignites in RAGING TEMPEST! Dodge its fiery dive-bombs to stagger it!", 4500);
        }
        BossAction::PhaseChanged(BossPhase::BrokenTameable) => {
            let now = g.now_ms();
            state.borrow_mut().ds.trigger_impulse(HapticImpulse::StaggerCrash, now);
            let pos = state.borrow().rig.as_ref().map(|r| r.brain.pos).unwrap_or(Vec3::ZERO);
            if let Some(b) = state.borrow().rig.as_ref().and_then(|r| r.blip) {
                let _ = g.set_blip_style(b, BlipType::FLASH, true);
            }
            play_aura_burst(g, pos, 3.8, [1.0, 0.85, 0.2, 1.0], false);
            let _ = g.subtitle("THE CHIMERA IS BROKEN! Approach & press E / Y to TAME it (20s) or finish it off!", 5500);
        }
        BossAction::PhaseChanged(_) => {}
        BossAction::MeleeStrike { damage, tail_whip } => {
            let now = g.now_ms();
            {
                let mut st = state.borrow_mut();
                st.ds.trigger_impulse(HapticImpulse::MeleeHit, now);
                st.natives.damage_ped(me, Some(core_ped), damage);
            }
            if let Ok(p) = me.position() {
                play_aura_burst(g, p, 1.4, [1.0, 0.35, 0.08, 0.9], true);
            }
            let _ = g.subtitle(
                if tail_whip {
                    "Chimera SERPENT TAIL-WHIP!"
                } else {
                    "Chimera TIGER CLAW POUNCE!"
                },
                1400,
            );
        }
        BossAction::DiveWarning { target } => {
            state.borrow_mut().ds.trigger_impulse(HapticImpulse::RoarTelegraph, g.now_ms());
            play_aura_burst(g, target, 3.2, [1.0, 0.55, 0.05, 1.0], true);
            let _ = g.subtitle("CHIMERA ROARS! Fiery Dive-Bomb incoming — DODGE NOW!", 1700);
        }
        BossAction::DiveImpact { at, missed_stagger, damage } => {
            state.borrow_mut().ds.trigger_impulse(
                if missed_stagger { HapticImpulse::StaggerCrash } else { HapticImpulse::DiveImpact },
                g.now_ms(),
            );
            let _ = g.add_explosion(at, 0, if missed_stagger { 0.15 } else { 0.9 }, true, false, 0.85);
            let _ = g.start_fire(at);
            play_aura_burst(g, at, 3.6, [1.0, 0.30, 0.05, 1.0], true);
            if missed_stagger {
                let _ = g.subtitle("DODGED! Chimera crashed & STAGGERED (+50% weakpoint damage!)", 3500);
            } else {
                if damage > 0 {
                    state.borrow_mut().natives.damage_ped(me, Some(core_ped), damage);
                }
                if let Ok(p) = g.player() {
                    if let Ok(Some(veh)) = p.vehicle() {
                        let cur = veh.entity().velocity().unwrap_or(Vec3::ZERO);
                        let _ = veh.entity().set_velocity(Vec3::new(cur.x * 0.4, cur.y * 0.4, 7.5));
                    }
                }
            }
        }
        BossAction::SecondWind => {
            let _ = g.subtitle("The Chimera caught its SECOND WIND and takes flight!", 3500);
        }
        BossAction::Slain => {
            let pos = state.borrow().rig.as_ref().map(|r| r.brain.pos).unwrap_or(Vec3::ZERO);
            let _ = g.add_explosion(pos, 0, 0.4, true, false, 0.7);
            play_aura_burst(g, pos, 4.5, [1.0, 0.5, 0.1, 1.0], true);
            if let Ok(p) = g.player() {
                let _ = p.give_cash(BOUNTY_REWARD);
            }
            let _ = g.notify("RAGING CHIMERA SLAIN! +$20,000 Apex Hunter Bounty!");
            despawn_chimera(g, state);
        }
    }
}

// ── F8 Interactive Menu ─────────────────────────────────────────────────────────────────

struct ChimeraMenu {
    state: SharedState,
}

impl ChimeraMenu {
    fn new(state: SharedState) -> Self {
        Self { state }
    }

    fn build_rows(&self) -> Vec<Row> {
        let st = self.state.borrow();
        let active_status = match &st.rig {
            Some(r) if r.mounted => "Dismount Chimera (Currently Flying)",
            Some(r) if r.brain.phase == BossPhase::Tamed => "Mount Tamed Chimera",
            Some(r) if r.brain.phase == BossPhase::BrokenTameable => "Tame Broken Chimera Now",
            Some(_) => "Hunt Active (Despawn Chimera below)",
            None => "Mount Chimera (Summon Tamed first)",
        };
        let tamed_str = if st.cfg.tamed { "BONDED" } else { "Not yet tamed" };

        vec![
            Row::action("Summon Wild Raging Chimera (Start Hunt)")
                .description("Spawns the colossal winged boss overhead — fight, dodge dives, stagger & tame!"),
            Row::action(&format!("Summon / Recall Tamed Chimera ({tamed_str})"))
                .description("Calls your permanently bonded Chimera mount right to your side"),
            Row::action(active_status)
                .description("Mount or dismount your active tamed Chimera (or tame when broken)"),
            Row::action("Despawn Active Chimera")
                .description("Cleanly removes the current Chimera & restores player state"),
            Row::action(&format!("Difficulty: {}", st.cfg.difficulty.label()))
                .description("Cycle Normal (1200 HP) / Apex (2000 HP) / Nightmare (3200 HP)"),
            Row::toggle("Colossal Outer Wing Pinions", st.cfg.colossal_wings)
                .description("Adds extra Black Vulture outer wing pinions for a wider wingspan"),
            Row::toggle("Wild Nighttime Encounters", st.cfg.wild_encounters)
                .description("Occasionally spawns a wild hunting Chimera at night in Leonida"),
            Row::toggle("Boss HUD & Telemetry", st.cfg.show_boss_hud)
                .description("Shows boss HP bar, stagger alerts, and flight speed/altitude"),
            Row::toggle("Radar Blip", st.cfg.show_blip)
                .description("Shows red hunter blip / green bonded mount blip on radar"),
            Row::submenu("DualSense & Haptics")
                .description("Configure DualSense & Edge adaptive triggers, wing-beat haptics, lightbar & strength"),
            Row::action("Reset Tamed Bond")
                .description("Clears saved tamed state so you can earn the hunt again"),
        ]
    }

    fn build_dualsense_rows(&self) -> Vec<Row> {
        let st = self.state.borrow();
        let status = st.ds.status_label();
        vec![
            Row::toggle("DualSense & Edge Feedback", st.cfg.dualsense_enabled)
                .description(&format!("Master toggle (Status: {status}; auto-releases when Chimera is inactive)")),
            Row::toggle("Adaptive Triggers (R2 / L2)", st.cfg.dualsense_triggers)
                .description("R2 wing-beat & boost resistance, L2 airspeed air-brake, boss roar pulse"),
            Row::toggle("Haptics & Rumble", st.cfg.dualsense_haptics)
                .description("Wing-flap thumps, hunting proximity pulse, dive-bomb & Fire-Strike shockwaves"),
            Row::toggle("Phase & Flight Lightbar LED", st.cfg.dualsense_lightbar)
                .description("Amber Stalker · Crimson Rage · Gold Tameable · Teal Flight · Flame Fire-Strike"),
            Row::action(&format!("Feedback Strength: {}%", st.cfg.dualsense_strength))
                .description("Cycle DualSense haptic & trigger intensity (25% / 50% / 75% / 85% / 100%)"),
        ]
    }
}

impl MenuHandler for ChimeraMenu {
    fn open(&mut self, _g: &Game<'_>) -> Result<Page> {
        Ok(Page::new(1, "Raging Chimera", self.build_rows()))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        match event {
            Event::Selected { page: 1, row } => match row {
                0 => {
                    let msg = request_spawn_chimera(g, &self.state, false)?;
                    let _ = g.notify(&msg);
                    if let Some(p) = menu.page_mut() { p.set_rows(self.build_rows()); }
                }
                1 => {
                    if !self.state.borrow().cfg.tamed {
                        let _ = g.notify("Tame a wild Chimera first (weaken below 20% HP or stagger 3 dives, then press E / Y)!");
                    } else {
                        let msg = request_spawn_chimera(g, &self.state, true)?;
                        let _ = g.notify(&msg);
                    }
                    if let Some(p) = menu.page_mut() { p.set_rows(self.build_rows()); }
                }
                2 => {
                    let action_kind = {
                        let st = self.state.borrow();
                        st.rig.as_ref().map(|r| (r.mounted, r.brain.phase))
                    };
                    match action_kind {
                        Some((true, _)) => { dismount_chimera(g, &self.state)?; }
                        Some((false, BossPhase::Tamed)) => { mount_chimera(g, &self.state)?; }
                        Some((false, BossPhase::BrokenTameable)) => { perform_tame(g, &self.state); }
                        _ => { let _ = g.notify("Summon your tamed Chimera first!"); }
                    }
                    if let Some(p) = menu.page_mut() { p.set_rows(self.build_rows()); }
                }
                3 => {
                    despawn_chimera(g, &self.state);
                    let _ = g.notify("Chimera dismissed.");
                    if let Some(p) = menu.page_mut() { p.set_rows(self.build_rows()); }
                }
                4 => {
                    {
                        let mut st = self.state.borrow_mut();
                        st.cfg.difficulty = st.cfg.difficulty.next();
                        st.cfg.save(g);
                    }
                    if let Some(p) = menu.page_mut() { p.set_rows(self.build_rows()); }
                }
                9 => {
                    menu.push(Page::new(2, "DualSense & Haptics", self.build_dualsense_rows()));
                }
                10 => {
                    {
                        let mut st = self.state.borrow_mut();
                        st.cfg.tamed = false;
                        st.cfg.save(g);
                    }
                    let _ = g.notify("Tamed Chimera bond reset.");
                    if let Some(p) = menu.page_mut() { p.set_rows(self.build_rows()); }
                }
                _ => {}
            },
            Event::Selected { page: 2, row: 4 } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.cfg.dualsense_strength = Config::next_strength(st.cfg.dualsense_strength);
                    st.cfg.save(g);
                }
                if let Some(p) = menu.page_mut() { p.set_rows(self.build_dualsense_rows()); }
            }
            Event::Toggled { page: 1, row, on } => {
                let mut st = self.state.borrow_mut();
                match row {
                    5 => st.cfg.colossal_wings = on,
                    6 => st.cfg.wild_encounters = on,
                    7 => st.cfg.show_boss_hud = on,
                    8 => st.cfg.show_blip = on,
                    _ => {}
                }
                st.cfg.save(g);
            }
            Event::Toggled { page: 2, row, on } => {
                let mut st = self.state.borrow_mut();
                match row {
                    0 => {
                        st.cfg.dualsense_enabled = on;
                        if !on { st.ds.release(); }
                    }
                    1 => {
                        st.cfg.dualsense_triggers = on;
                        if !on { st.ds.release(); }
                    }
                    2 => st.cfg.dualsense_haptics = on,
                    3 => st.cfg.dualsense_lightbar = on,
                    _ => {}
                }
                st.cfg.save(g);
            }
            _ => {}
        }
        Ok(())
    }
}

// ── Mod Registration ────────────────────────────────────────────────────────────────────

fn register(m: &mut Mod) {
    let cfg = Config::from_mod(m);
    let state: SharedState = Rc::new(RefCell::new(ModState::new(cfg)));

    // F8 interactive Chimera menu (rebindable in Key Bindings)
    m.menu(Key::F8, ChimeraMenu::new(Rc::clone(&state)));

    // Context button prompt: Tame when broken, Mount when tamed
    let st_interact = Rc::clone(&state);
    m.button_prompt(
        ButtonPrompt::new("chimera_interact", PadButton::Y, Key::E).priority(75),
        move |g| {
            let phase = st_interact.borrow().rig.as_ref().map(|r| r.brain.phase);
            match phase {
                Some(BossPhase::BrokenTameable) => {
                    perform_tame(g, &st_interact);
                }
                Some(BossPhase::Tamed) => {
                    let _ = mount_chimera(g, &st_interact);
                }
                _ => {}
            }
            Ok(())
        },
    );

    // Context button prompt: Dismount while riding
    let st_dismount = Rc::clone(&state);
    m.button_prompt(
        ButtonPrompt::new("chimera_dismount", PadButton::Y, Key::F).priority(90),
        move |g| {
            let _ = dismount_chimera(g, &st_dismount);
            Ok(())
        },
    );

    // Startup: initialize natives & start per-frame (~60 FPS) master simulation & skeleton loop
    let st_start = Rc::clone(&state);
    m.on_start(move |g| {
        st_start.borrow_mut().natives.ensure();
        viper::log!(
            "raging-chimera v0.1.2 started (difficulty={}, tamed={}, colossal_wings={}, dualsense={}@{}%)",
            st_start.borrow().cfg.difficulty.slug(),
            st_start.borrow().cfg.tamed,
            st_start.borrow().cfg.colossal_wings,
            st_start.borrow().cfg.dualsense_enabled,
            st_start.borrow().cfg.dualsense_strength
        );
        let st_loop = Rc::clone(&st_start);
        g.every(1, move |g| {
            let _ = tick_chimera(g, &st_loop);
            Ok(Flow::Continue)
        });
        Ok(())
    });

    // Clean teardown on unload: never leave detached animals or frozen player behind!
    let st_unload = Rc::clone(&state);
    m.on_unload(move |g| {
        despawn_chimera(g, &st_unload);
        st_unload.borrow_mut().ds.shutdown();
        Ok(())
    });

    // ── VIper Bus Commands (controllable from VIper Phone OS & console!) ────────────────

    let st_cmd_spawn = Rc::clone(&state);
    m.command("chimera_spawn", "Summon a Wild Raging Chimera to hunt you", move |g, _| {
        let msg = request_spawn_chimera(g, &st_cmd_spawn, false)?;
        Ok(Args::new().with(msg.as_str()))
    });

    let st_cmd_tamed = Rc::clone(&state);
    m.command("chimera_summon_tamed", "Summon your bonded tamed Chimera mount", move |g, _| {
        let msg = request_spawn_chimera(g, &st_cmd_tamed, true)?;
        Ok(Args::new().with(msg.as_str()))
    });

    let st_cmd_tame = Rc::clone(&state);
    m.command("chimera_tame", "Tame the active Chimera", move |g, _| {
        let ok = perform_tame(g, &st_cmd_tame);
        Ok(Args::new().with(if ok { "Chimera tamed" } else { "No active Chimera" }))
    });

    let st_cmd_mount = Rc::clone(&state);
    m.command("chimera_mount", "Mount your active tamed Chimera", move |g, _| {
        mount_chimera(g, &st_cmd_mount)?;
        Ok(Args::new().with("Mounted Chimera"))
    });

    let st_cmd_dismount = Rc::clone(&state);
    m.command("chimera_dismount", "Dismount the Chimera safely", move |g, _| {
        dismount_chimera(g, &st_cmd_dismount)?;
        Ok(Args::new().with("Dismounted Chimera"))
    });

    let st_cmd_despawn = Rc::clone(&state);
    m.command("chimera_despawn", "Dismiss the active Chimera", move |g, _| {
        despawn_chimera(g, &st_cmd_despawn);
        Ok(Args::new().with("Chimera dismissed"))
    });

    let st_cmd_status = Rc::clone(&state);
    m.export("chimera_status", "Return live Chimera rig & phase telemetry", move |_, _| {
        let st = st_cmd_status.borrow();
        let summary = match &st.rig {
            Some(r) => format!(
                "active phase={} parts={} pending={} hp={:.0}/{:.0} mounted={}",
                r.brain.phase.label(),
                r.parts.len(),
                r.pending_parts.len(),
                r.brain.hp,
                r.brain.max_hp,
                r.mounted
            ),
            None => format!("idle tamed={}", st.cfg.tamed),
        };
        Ok(Args::new().with(summary.as_str()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_role_list_toggles_colossal_outer_wings() {
        assert_eq!(desired_part_roles(true).len(), 4);
        assert_eq!(desired_part_roles(false).len(), 3);
    }

    #[test]
    fn verified_gta6_animal_hashes_are_distinct_and_nonzero() {
        let all = [
            models::MODEL_BENGAL_TIGER.hash(),
            models::MODEL_LEGENDARY_PANTHER.hash(),
            models::MODEL_GOLDEN_EAGLE.hash(),
            models::MODEL_BALD_EAGLE.hash(),
            models::MODEL_BLACK_VULTURE.hash(),
            models::MODEL_BURMESE_PYTHON.hash(),
            models::MODEL_RATTLESNAKE.hash(),
            models::MODEL_TWOHEAD_ALLIGATOR.hash(),
            models::MODEL_MUTATED_CROCODILE.hash(),
        ];
        for (i, &h) in all.iter().enumerate() {
            assert_ne!(h, 0);
            for (j, &h2) in all.iter().enumerate() {
                if i != j {
                    assert_ne!(h, h2, "duplicate model hash at {i} and {j}");
                }
            }
        }
    }
}
