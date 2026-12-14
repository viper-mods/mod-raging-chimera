//! Persistent user configuration and tamed-bond storage (`mods/viper_raging_chimera.toml`).

use viper::{Game, Mod};

/// Boss encounter difficulty scaling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difficulty {
    Normal,
    Apex,
    Nightmare,
}

impl Difficulty {
    pub const ALL: &'static [Difficulty] = &[
        Difficulty::Normal,
        Difficulty::Apex,
        Difficulty::Nightmare,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Difficulty::Normal => "normal",
            Difficulty::Apex => "apex",
            Difficulty::Nightmare => "nightmare",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Difficulty::Normal => "Normal (1200 HP)",
            Difficulty::Apex => "Apex (2000 HP)",
            Difficulty::Nightmare => "Nightmare (3200 HP)",
        }
    }

    pub fn from_slug(s: &str) -> Self {
        match s.trim() {
            "normal" => Difficulty::Normal,
            "nightmare" => Difficulty::Nightmare,
            _ => Difficulty::Apex,
        }
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&d| d == self).unwrap_or(1);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// Unified Chimera boss health pool.
    pub const fn max_hp(self) -> f32 {
        match self {
            Difficulty::Normal => 1200.0,
            Difficulty::Apex => 2000.0,
            Difficulty::Nightmare => 3200.0,
        }
    }

    /// Damage dealt per melee pounce / tail-whip strike.
    pub const fn strike_damage(self) -> i32 {
        match self {
            Difficulty::Normal => 22,
            Difficulty::Apex => 34,
            Difficulty::Nightmare => 48,
        }
    }

    /// Cruise speed multiplier during hunting & dive attacks.
    pub const fn speed_mult(self) -> f32 {
        match self {
            Difficulty::Normal => 0.90,
            Difficulty::Apex => 1.05,
            Difficulty::Nightmare => 1.25,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub difficulty: Difficulty,
    pub wild_encounters: bool,
    pub colossal_wings: bool,
    pub show_boss_hud: bool,
    pub show_blip: bool,
    pub tamed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            difficulty: Difficulty::Apex,
            wild_encounters: false,
            colossal_wings: true,
            show_boss_hud: true,
            show_blip: true,
            tamed: false,
        }
    }
}

impl Config {
    pub fn from_mod(m: &mut Mod) -> Self {
        let mut cfg = Self::default();
        if let Some(s) = m.setting("difficulty") {
            cfg.difficulty = Difficulty::from_slug(s);
        }
        if let Some(v) = m.setting_bool("wild_encounters") {
            cfg.wild_encounters = v;
        }
        if let Some(v) = m.setting_bool("colossal_wings") {
            cfg.colossal_wings = v;
        }
        if let Some(v) = m.setting_bool("show_boss_hud") {
            cfg.show_boss_hud = v;
        }
        if let Some(v) = m.setting_bool("show_blip") {
            cfg.show_blip = v;
        }
        if let Some(v) = m.setting_bool("tamed") {
            cfg.tamed = v;
        }
        cfg
    }

    pub fn save(&self, g: &Game<'_>) {
        let s = g.settings();
        let _ = s.set("difficulty", self.difficulty.slug());
        let _ = s.set("wild_encounters", self.wild_encounters);
        let _ = s.set("colossal_wings", self.colossal_wings);
        let _ = s.set("show_boss_hud", self.show_boss_hud);
        let _ = s.set("show_blip", self.show_blip);
        let _ = s.set("tamed", self.tamed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficulty_roundtrips_cycles_and_scales_monotonically() {
        for &d in Difficulty::ALL {
            assert_eq!(Difficulty::from_slug(d.slug()), d);
        }
        assert_eq!(Difficulty::from_slug("unknown"), Difficulty::Apex);
        assert_eq!(Difficulty::Normal.next(), Difficulty::Apex);
        assert_eq!(Difficulty::Apex.next(), Difficulty::Nightmare);
        assert_eq!(Difficulty::Nightmare.next(), Difficulty::Normal);
        assert!(Difficulty::Normal.max_hp() < Difficulty::Apex.max_hp());
        assert!(Difficulty::Apex.max_hp() < Difficulty::Nightmare.max_hp());
        assert!(Difficulty::Normal.strike_damage() < Difficulty::Nightmare.strike_damage());
    }
}
