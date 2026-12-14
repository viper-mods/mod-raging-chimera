# Changelog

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
