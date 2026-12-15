# Changelog

## v0.1.2

- **Cohesive Single-Entity Chimera Sculpting (`crSkeleton` Resizing & Partial Invisibility)**:
  - Resized the **Bengal Tiger** core to colossal proportions (`1.45x`) with smooth airborne banking & dive-pitch posture.
  - Replaced floating whole birds with a single centered **Golden Eagle** (plus optional layered **Black Vulture** outer pinions) embedded inside the Tiger's shoulder blades: the bird's head, beak, neck, torso, legs, and tail bones are collapsed to micro-scale (`0.0001`) inside the Tiger's chest while both wings are scaled up (`2.35x` / `2.80x`) and flapped procedurally around the shoulder joints every frame.
  - Sculpted the **Two-Headed Alligator** dorsal crest (`0.78x`) to hide its rear body, all 4 legs, and tail so only the twin horned reptile heads & armored neck emerge organically from the Tiger's shoulders.
  - Fused the **Burmese Python** (`1.20x`) directly into the Tiger's pelvis/hindquarters with a live traveling sinusoidal whip-tail wave.
  - Sub-parts are now attached **once** to resolved anatomical spine/pelvis bones (never re-attached every tick) and silenced with cleared AI tasks.
- **Silky-Smooth Per-Frame Movement & Grounding (Fixed Stepped Appear/Disappear Jumps)**:
  - Upgraded the master simulation & skeleton loop from `50 ms` (20 Hz) to per-frame `1 ms` (~60 FPS) with cached 50 ms terrain raycasts.
  - Replaced teleporting `set_position(..., warp = true)` with non-warping `engine::set_ped_position(..., false)` + velocity syncing during flight, eliminating step-jumps and LOD/culling pop.
  - Unfroze the Bengal Tiger core during grounded phases (`MeleeFrenzy`, `Staggered`, `BrokenDown`, and perched tamed companion) so all 4 paws rest solidly on terrain and `MeleeFrenzy` runs with real GTA VI quadruped sprinting animations.
  - Tightened aerial circling altitude (`+7.5 m`–`+10.5 m`), orbit radius (`12.5 m`), and dive telegraph height (`+11.5 m`) so the Chimera stays continuously visible in-frame instead of vanishing into the sky between passes.

## v0.1.1

- Added full, non-invasive **DualSense & DualSense Edge** support (USB `0x02` & Bluetooth `0x31` with IEEE CRC-32, zero inline detours, never touches Edge NVRAM/profile reports, auto-releases cleanly to neutral `Off` on despawn/dismount/menu/unload, plus cooperative `viper-dualsense-options::aircraft_haptics` bus bridge):
  - **Adaptive Triggers (`R2` / `L2`)**: Rhythmic `R2` wing-beat & climb/boost feedback synced to live flap phase, progressive `L2` swoop air-brake resistance scaling with airspeed, and brief boss roar / dive-bomb trigger warning pulses.
  - **Haptics & Rumble**: Wing-flap downstroke thumps, wild Chimera proximity hunting pulse (< 35 m), Fire-Strike / Dive-Bomb / Phase 2 Enrage / Stagger shockwave bursts, and warm golden tameable heartbeat pulse.
  - **Phase & Flight Lightbar LED**: Amber (Phase 1 Stalker), Pulsing Crimson (Phase 2 Rage), Gold (Phase 3 Tameable), Royal Teal (Tamed Flight), and Flame Orange flash (Fire-Strike).
  - Native PS5 Left Stick + `R2`/`L2`/`Cross`/`R1`/`Triangle` flight controls without needing an XInput wrapper.
- Added **`F8 > DualSense & Haptics`** submenu and Launcher HTML UI toggles + Feedback Strength slider (`10–100%`, default `85%`).

## v0.1.0

- Initial release of **Raging Chimera** (`raging-chimera`) for GTA VI (VIper).
- Composite multi-entity Chimera rig built from verified GTA VI 1.0.2.1 animal models: **Bengal Tiger** core (`crm_tiger_bengal_m_00`), twin animated **Golden Eagle** wings (`crb_eagle_golden_m_00`), coiling **Burmese Python** tail (`crr_snake_pythonburmese_m_00`), **Two-Headed Alligator** armored crest (`crr_alligator_twohead_m_00`), and optional **Black Vulture** outer wing pinions (`crb_vulture_black_m_00`).
- Smart 3-phase boss AI with lead-target intercept, vehicle/aircraft adaptation, gunfire evasion jukes, telegraphed fiery dive-bombs, stagger weakpoint windows, 20-second Golden Tameable phase (Tame or Slay), and persistent tamed bond.
- Full 3D riding & flight kinematics (ground sprint, leap-to-fly takeoff, dynamic banking & wing-beat animation, boost, fire-strike roar blast, safe mid-air dismount) + faithful tamed companion follow/guard AI.
- Interactive `F8` menu, Boss HUD & Radar Blip, optional wild wilderness encounters, Difficulty presets (`Normal` / `Apex` / `Nightmare`), bus commands, and custom Launcher HTML Settings UI (`viper_raging_chimera.ui.html`).
