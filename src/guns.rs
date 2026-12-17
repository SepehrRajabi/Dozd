use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::abilities::{Active, Passive, RICOCHET_CHANCE};
use crate::boss::Keeper;
use crate::challenge::Rewards;
use crate::class::{Boons, Laser, RIOT_COLOR, RiotShield, SUPPLY_CHANCE};
use crate::combat::{
    AntimatterShot, CrewHit, FxKind, Grenade, Health, Hurtbox, Knockback, Noise, NovaOrb, Projectile, ProjectileLook, Team, fx,
    spawn_antimatter, spawn_grenade, spawn_nova, spawn_projectile,
};
use crate::enemies::Enemy;
use crate::hud::{self, HudSlot, Meter};
use crate::mission::Alarm;
use crate::net::{LocalPlayer, authority};
use crate::perks::{PerkKind, Perks};
use crate::player::{Aim, Controls, LocalAim, Player, PirateStatus};
use crate::room::RoomGrid;
use crate::skills::SkillRanks;
use crate::{GameState, Hud, Rng};

/// Where the gun is held relative to the player's origin.
const HAND: Vec2 = Vec2::new(0.0, -3.0);
const HOLD_DISTANCE: f32 = 5.0;
/// Distance from the gun's centre to its muzzle.
const BARREL: f32 = 8.0;

pub struct GunsPlugin;

impl Plugin for GunsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (switch_gun, reload, fire)
                .chain()
                .run_if(in_state(GameState::Playing))
                .run_if(authority),
        );
    }
}

pub struct GunsViewPlugin;

impl Plugin for GunsViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, (spawn_crosshair, spawn_weapon_hud, load_gun_images))
            .add_systems(Update, ((equip_held_gun, aim_held_guns, draw_charge_glows).chain(), update_weapon_hud));
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GunKind {
    BlasterPistol,
    ScatterCannon,
    PulseRifle,
    RailLance,
    ArcCoil,
    GrenadeLauncher,
    NovaCannon,
    /// Bought with banked credits (see `GunKind::price`): fires the
    /// anti-matter the containers hold.
    Annihilator,
}

/// How a gun turns a trigger pull into damage.
#[derive(Clone, Copy)]
enum FireMode {
    /// `pellets` projectiles flying straight.
    Shots,
    /// Instant arcs to the closest enemies within `range`. The gun's `damage` is
    /// shared between everything it hits, so a lone target takes all of it.
    Arc { targets: usize },
    /// A burst of grenades lobbed toward the aim point (at most `range` away),
    /// each landing within `scatter` of it and exploding in `radius`.
    Lob { burst: u32, gap: f32, radius: f32, scatter: f32 },
    /// Held to charge, one cell of the magazine every `cell_time`, and loosed
    /// on release as a slow orb. The orb's burst (`damage` at full charge,
    /// within `radius`) and the arcs it lashes passing guards with, up to
    /// `arc_reach` away, scale with the cells it burned.
    Charge { cell_time: f32, radius: f32, arc_damage: f32, arc_reach: f32 },
    /// A slow anti-matter round flying straight, that annihilates everything
    /// of the other side within `radius` on the first wall, guard or shield
    /// it meets, or at the end of its range.
    Annihilate { radius: f32 },
}

pub struct GunStats {
    pub name: &'static str,
    /// What it's good for, in a few words, for the loadout screen.
    pub role: &'static str,
    pub sprite: &'static str,
    mode: FireMode,
    look: ProjectileLook,
    pub color: Color,
    /// Seconds between shots.
    cooldown: f32,
    automatic: bool,
    pellets: u32,
    /// Full width of the firing cone, in radians.
    spread: f32,
    speed: f32,
    range: f32,
    damage: f32,
    knockback: f32,
    pierce: bool,
    magazine: u32,
    reload_time: f32,
    /// Spare rounds carried at the start of a run; `None` means unlimited.
    /// Pirates can carry up to twice this.
    reserve: Option<u32>,
}

const BLASTER_PISTOL: GunStats = GunStats {
    name: "Blaster Pistol",
    role: "never runs dry",
    mode: FireMode::Shots,
    sprite: "sprites/guns/blaster_pistol.png",
    look: ProjectileLook::CyanBolt,
    color: Color::srgb(0.4, 0.88, 1.0),
    cooldown: 0.2,
    automatic: false,
    pellets: 1,
    spread: 0.04,
    speed: 320.0,
    range: 240.0,
    damage: 14.0,
    knockback: 60.0,
    pierce: false,
    magazine: 12,
    reserve: None,
    reload_time: 0.9,
};

const SCATTER_CANNON: GunStats = GunStats {
    name: "Scatter Cannon",
    role: "close-range spread",
    mode: FireMode::Shots,
    sprite: "sprites/guns/scatter_cannon.png",
    look: ProjectileLook::OrangePellet,
    color: Color::srgb(1.0, 0.6, 0.2),
    cooldown: 0.65,
    automatic: false,
    pellets: 7,
    spread: 0.5,
    speed: 260.0,
    range: 110.0,
    damage: 9.0,
    knockback: 45.0,
    pierce: false,
    magazine: 4,
    reserve: Some(12),
    reload_time: 1.4,
};

const PULSE_RIFLE: GunStats = GunStats {
    name: "Pulse Rifle",
    role: "automatic, mid range",
    mode: FireMode::Shots,
    sprite: "sprites/guns/pulse_rifle.png",
    look: ProjectileLook::GreenBolt,
    color: Color::srgb(0.4, 1.0, 0.45),
    cooldown: 0.09,
    automatic: true,
    pellets: 1,
    spread: 0.12,
    speed: 360.0,
    range: 200.0,
    damage: 8.0,
    knockback: 25.0,
    pierce: false,
    magazine: 30,
    reserve: Some(90),
    reload_time: 1.6,
};

const RAIL_LANCE: GunStats = GunStats {
    name: "Rail Lance",
    role: "pierces, long range",
    mode: FireMode::Shots,
    sprite: "sprites/guns/rail_lance.png",
    look: ProjectileLook::RailBeam,
    color: Color::srgb(0.78, 0.45, 1.0),
    cooldown: 1.0,
    automatic: false,
    pellets: 1,
    spread: 0.0,
    speed: 900.0,
    range: 420.0,
    damage: 70.0,
    knockback: 140.0,
    pierce: true,
    magazine: 3,
    reserve: Some(6),
    reload_time: 2.0,
};

const ARC_COIL: GunStats = GunStats {
    name: "Arc Coil",
    role: "chains to 4 nearby",
    mode: FireMode::Arc { targets: 4 },
    sprite: "sprites/guns/arc_coil.png",
    look: ProjectileLook::CyanBolt,
    color: Color::srgb(1.0, 0.92, 0.35),
    cooldown: 0.4,
    automatic: true,
    pellets: 1,
    spread: 0.0,
    speed: 0.0,
    range: 80.0,
    damage: 40.0,
    knockback: 30.0,
    pierce: false,
    magazine: 16,
    reserve: Some(48),
    reload_time: 1.5,
};

const GRENADE_LAUNCHER: GunStats = GunStats {
    name: "Grenade Launcher",
    role: "3-grenade burst",
    mode: FireMode::Lob {
        burst: 3,
        gap: 0.14,
        radius: 26.0,
        scatter: 14.0,
    },
    sprite: "sprites/guns/grenade_launcher.png",
    look: ProjectileLook::Grenade,
    color: Color::srgb(1.0, 0.55, 0.2),
    cooldown: 1.2,
    automatic: false,
    pellets: 1,
    spread: 0.0,
    // Flight speed of a grenade, in pixels per second.
    speed: 170.0,
    range: 120.0,
    damage: 45.0,
    knockback: 160.0,
    pierce: false,
    magazine: 6,
    reserve: Some(12),
    reload_time: 2.2,
};

const NOVA_CANNON: GunStats = GunStats {
    name: "Nova Cannon",
    role: "charged, burns cells",
    mode: FireMode::Charge {
        cell_time: 0.4,
        radius: 44.0,
        arc_damage: 14.0,
        arc_reach: 60.0,
    },
    sprite: "sprites/guns/nova_cannon.png",
    look: ProjectileLook::NovaOrb,
    color: Color::srgb(0.45, 1.0, 0.35),
    cooldown: 0.8,
    automatic: false,
    pellets: 1,
    spread: 0.0,
    // The orb's crawl, in pixels per second.
    speed: 120.0,
    range: 260.0,
    damage: 200.0,
    knockback: 220.0,
    pierce: false,
    magazine: 4,
    reserve: Some(8),
    reload_time: 2.6,
};

/// The Annihilator's anti-matter: the containers' violet.
const ANTIMATTER: Color = Color::srgb(0.85, 0.35, 1.0);

const ANNIHILATOR: GunStats = GunStats {
    name: "Annihilator",
    role: "anti-matter, huge blast",
    mode: FireMode::Annihilate { radius: 48.0 },
    sprite: "sprites/guns/annihilator.png",
    look: ProjectileLook::AntimatterOrb,
    color: ANTIMATTER,
    cooldown: 1.1,
    automatic: false,
    pellets: 1,
    spread: 0.0,
    // The round's drift, in pixels per second.
    speed: 150.0,
    range: 240.0,
    damage: 170.0,
    knockback: 320.0,
    pierce: false,
    magazine: 2,
    reserve: Some(4),
    reload_time: 2.8,
};

/// Banked credits to buy the Annihilator for good.
const ANNIHILATOR_PRICE: u32 = 15_000;

// A boosted ("MK II") gun, from a survival lucky box: every shot hits harder,
// the magazine holds more and reloads quicker, and it carries more spare rounds.
/// Damage of a boosted gun's shots, grenades, orbs and arcs, as a share of the plain gun's.
pub const BOOST_DAMAGE: f32 = 1.5;
/// A boosted gun's magazine, as a share of the plain one's (rounded).
pub const BOOST_MAGAZINE: f32 = 1.5;
/// A boosted gun's reload time, as a share of the plain one's.
pub const BOOST_RELOAD: f32 = 0.75;
/// A boosted gun's spare rounds at the start (and so its cap), times the plain one's.
pub const BOOST_RESERVE: u32 = 2;

impl GunKind {
    pub const ALL: [GunKind; 8] = [
        Self::BlasterPistol,
        Self::ScatterCannon,
        Self::PulseRifle,
        Self::RailLance,
        Self::ArcCoil,
        Self::GrenadeLauncher,
        Self::NovaCannon,
        Self::Annihilator,
    ];

    pub fn stats(self) -> &'static GunStats {
        match self {
            Self::BlasterPistol => &BLASTER_PISTOL,
            Self::ScatterCannon => &SCATTER_CANNON,
            Self::PulseRifle => &PULSE_RIFLE,
            Self::RailLance => &RAIL_LANCE,
            Self::ArcCoil => &ARC_COIL,
            Self::GrenadeLauncher => &GRENADE_LAUNCHER,
            Self::NovaCannon => &NOVA_CANNON,
            Self::Annihilator => &ANNIHILATOR,
        }
    }

    /// Banked credits to buy it for good, in each progression (solo and
    /// multiplayer apart), before it can be carried; `None` for the guns every
    /// pirate has from the start.
    pub fn price(self) -> Option<u32> {
        match self {
            Self::Annihilator => Some(ANNIHILATOR_PRICE),
            _ => None,
        }
    }

    /// Snake_case file stem shared by its gun and ammo sprites, e.g. "rail_lance".
    pub fn stem(self) -> &'static str {
        let sprite = self.stats().sprite;
        sprite.strip_prefix("sprites/guns/").and_then(|s| s.strip_suffix(".png")).unwrap_or(sprite)
    }

    /// Its boosted version's name in capitals, e.g. "PULSE RIFLE MK II".
    pub fn boosted_name(self) -> String {
        format!("{} MK II", self.stats().name.to_uppercase())
    }

    /// How its boosted version differs from the plain gun, stat by stat: the
    /// stat, the plain gun's figure, and the change, signed, e.g. ("DAMAGE",
    /// "14", "+7") or ("RELOAD", "0.9s", "-0.2s"). Worked out the same way
    /// the boost itself is, so it's always what the gun really gets. A gun
    /// that never runs dry has no spare rounds to add to.
    pub fn boost_changes(self) -> Vec<(&'static str, String, String)> {
        let (plain, boosted) = (Gun::new(self, false), Gun::new(self, true));
        let damage = self.stats().damage;
        let mut changes = vec![
            ("DAMAGE", figure(damage), signed(damage * boosted.damage_scale() - damage, "")),
            ("MAGAZINE", plain.magazine().to_string(), signed(boosted.magazine() as f32 - plain.magazine() as f32, "")),
            ("RELOAD", seconds(plain.reload_time()), signed(boosted.reload_time() - plain.reload_time(), "s")),
        ];
        if let (Some(was), Some(now)) = (plain.reserve(), boosted.reserve()) {
            changes.push(("SPARE", was.to_string(), signed(now as f32 - was as f32, "")));
        }
        changes
    }

    /// Its first word in capitals, for short labels: "RAIL", "NOVA".
    pub fn short_name(self) -> String {
        self.stats().name.split(' ').next().unwrap_or_default().to_uppercase()
    }

    /// Recoil distance in pixels.
    fn kick(self) -> f32 {
        match self {
            Self::BlasterPistol => 1.5,
            Self::ScatterCannon => 4.0,
            Self::PulseRifle => 1.0,
            Self::RailLance => 5.0,
            Self::ArcCoil => 1.0,
            Self::GrenadeLauncher => 3.5,
            Self::NovaCannon => 6.0,
            Self::Annihilator => 7.0,
        }
    }
}

/// A stat's figure: whole when it's big enough for tenths not to matter.
fn figure(value: f32) -> String {
    if value >= 10.0 || value.fract() == 0.0 { format!("{value:.0}") } else { format!("{value:.1}") }
}

/// Seconds to a tenth, e.g. "0.9s".
fn seconds(value: f32) -> String {
    format!("{value:.1}s")
}

/// A change with its sign, e.g. "+7" or "-0.2s".
fn signed(change: f32, unit: &str) -> String {
    let sign = if change < 0.0 { "-" } else { "+" };
    let size = if unit == "s" { format!("{:.1}", change.abs()) } else { figure(change.abs()) };
    format!("{sign}{size}{unit}")
}

#[derive(Serialize, Deserialize, Clone)]
struct Gun {
    kind: GunKind,
    ammo: u32,
    /// Rounds left to reload from; `None` is unlimited.
    spare: Option<u32>,
    /// A lucky box's "MK II": see `BOOST_DAMAGE` and the rest. Everything
    /// that reads the magazine, reload time or spare rounds goes through
    /// `magazine`, `reload_time`, `reserve` and `spare_cap`, so it applies
    /// everywhere.
    #[serde(default)]
    boosted: bool,
    /// A lucky box's Overdrive, put on this gun: it fires without using ammo
    /// for the rest of the run, like the perk does for every gun while it runs.
    #[serde(default)]
    endless: bool,
    /// Host only: seconds of reload done on it in the holster, by a hot swap.
    #[serde(skip)]
    holstered: f32,
}

impl Gun {
    /// A fresh `kind`, boosted or not: magazine full, its starting spare rounds.
    fn new(kind: GunKind, boosted: bool) -> Self {
        let mut gun = Self { kind, ammo: 0, spare: None, boosted, endless: false, holstered: 0.0 };
        gun.ammo = gun.magazine();
        gun.spare = gun.reserve();
        gun
    }

    /// Rounds a full magazine holds.
    fn magazine(&self) -> u32 {
        let magazine = self.kind.stats().magazine;
        if self.boosted { (magazine as f32 * BOOST_MAGAZINE).round() as u32 } else { magazine }
    }

    /// Seconds a reload takes.
    fn reload_time(&self) -> f32 {
        self.kind.stats().reload_time * if self.boosted { BOOST_RELOAD } else { 1.0 }
    }

    /// Spare rounds carried at the start; `None` for unlimited.
    fn reserve(&self) -> Option<u32> {
        self.kind.stats().reserve.map(|r| if self.boosted { r * BOOST_RESERVE } else { r })
    }

    /// The most spare rounds it carries: twice its reserve.
    fn spare_cap(&self) -> Option<u32> {
        self.reserve().map(|r| r * 2)
    }

    /// What its shots' damage is multiplied by.
    fn damage_scale(&self) -> f32 {
        if self.boosted { BOOST_DAMAGE } else { 1.0 }
    }

    /// Whether a reload would put rounds in it.
    fn can_reload(&self) -> bool {
        self.ammo < self.magazine() && self.spare.is_none_or(|s| s > 0)
    }

    /// Tops the magazine up from the spare rounds.
    fn load(&mut self) {
        let wanted = self.magazine().saturating_sub(self.ammo);
        let loaded = self.spare.map_or(wanted, |s| s.min(wanted));
        self.ammo += loaded;
        if let Some(spare) = &mut self.spare {
            *spare -= loaded;
        }
    }
}

/// The guns a pirate is carrying and the state of the one in hand.
#[derive(Component, Serialize, Deserialize, Clone)]
pub struct Arsenal {
    guns: Vec<Gun>,
    current: usize,
    cooldown: f32,
    /// Seconds left until the reload finishes.
    reloading: Option<f32>,
    /// Shots fired so far, so every machine can play recoil even when ammo doesn't drop.
    shots: u32,
    /// Shots still to come from the current burst, and the time until the next.
    burst_left: u32,
    burst_timer: f32,
    /// Seconds a charging gun's trigger has been held.
    charge: f32,
}

impl Arsenal {
    pub fn new(kinds: &[GunKind]) -> Self {
        Self {
            guns: kinds.iter().map(|&kind| Gun::new(kind, false)).collect(),
            current: 0,
            cooldown: 0.0,
            reloading: None,
            shots: 0,
            burst_left: 0,
            burst_timer: 0.0,
            charge: 0.0,
        }
    }

    /// Fills every magazine and cancels any reload.
    pub fn refill(&mut self) {
        for gun in &mut self.guns {
            gun.ammo = gun.magazine();
        }
        self.reloading = None;
    }

    /// Fills every magazine, packs every gun with as many spare rounds as it
    /// can carry (twice its reserve), and cancels any reload.
    pub fn resupply(&mut self) {
        self.refill();
        for gun in &mut self.guns {
            if let Some(cap) = gun.spare_cap()
                && let Some(spare) = gun.spare.as_mut()
            {
                *spare = (*spare).max(cap);
            }
        }
    }

    /// Adds a magazine's worth of spare rounds to `kind`, up to twice its
    /// reserve. Returns the rounds actually added.
    pub fn add_ammo_for(&mut self, kind: GunKind) -> u32 {
        let Some(gun) = self.guns.iter_mut().find(|g| g.kind == kind) else { return 0 };
        let (magazine, cap) = (gun.magazine(), gun.spare_cap());
        let (Some(spare), Some(cap)) = (gun.spare.as_mut(), cap) else { return 0 };
        let before = *spare;
        *spare = (*spare + magazine).min(cap).max(before);
        *spare - before
    }

    /// Whether this pirate carries `kind` and has room for more of its spare rounds.
    pub fn needs_ammo_for(&self, kind: GunKind) -> bool {
        self.guns
            .iter()
            .any(|gun| gun.kind == kind && matches!((gun.spare, gun.spare_cap()), (Some(spare), Some(cap)) if spare < cap))
    }

    /// A lucky box's gun: `kind`, boosted ("MK II"). One already carried is
    /// boosted where it is and refilled, magazine and a full load of spare
    /// rounds; otherwise it takes the place of the gun in hand, boosted and
    /// full. Says whether it was one already carried.
    pub fn grant_boosted(&mut self, kind: GunKind) -> bool {
        let carried = self.guns.iter().position(|g| g.kind == kind);
        let index = carried.unwrap_or(self.current);
        let gun = &mut self.guns[index];
        if carried.is_some() {
            gun.boosted = true;
            gun.ammo = gun.magazine();
            gun.spare = match (gun.spare, gun.reserve()) {
                (Some(spare), Some(reserve)) => Some(spare.max(reserve)),
                (_, reserve) => reserve,
            };
            gun.holstered = 0.0;
        } else {
            *gun = Gun::new(kind, true);
        }
        if index == self.current {
            self.reloading = None;
            self.burst_left = 0;
            self.charge = 0.0;
        }
        carried.is_some()
    }

    /// The slot `kind` is carried in, if it is, and whether it's boosted.
    pub fn slot_of(&self, kind: GunKind) -> Option<(usize, bool)> {
        self.guns.iter().position(|g| g.kind == kind).map(|i| (i, self.guns[i].boosted))
    }

    /// Whether a lucky box's `kind` would do nothing for this pirate: they
    /// carry it boosted already, and it has no spare rounds to refill.
    pub fn boost_wasted(&self, kind: GunKind) -> bool {
        self.guns.iter().any(|g| g.kind == kind && g.boosted && g.spare.is_none())
    }

    /// Whether every gun carried never uses ammo already.
    pub fn all_endless(&self) -> bool {
        self.guns.iter().all(|g| g.endless)
    }

    /// A lucky box's Overdrive, on the gun in hand: a full magazine, and no
    /// ammo used from it for the rest of the run.
    pub fn make_endless_in_hand(&mut self) {
        let current = self.current;
        let gun = &mut self.guns[current];
        gun.endless = true;
        gun.ammo = gun.magazine();
        self.reloading = None;
    }

    /// Every carried gun, in slot order, as the HUD shows them.
    pub fn carried(&self) -> impl Iterator<Item = CarriedGun> + '_ {
        self.guns.iter().map(CarriedGun::of)
    }

    /// The gun in hand, as the HUD shows it.
    pub fn in_hand(&self) -> CarriedGun {
        CarriedGun::of(self.gun())
    }

    /// Shots fired so far.
    #[cfg(test)]
    pub fn shots(&self) -> u32 {
        self.shots
    }

    /// The slot of the gun in hand.
    pub fn current(&self) -> usize {
        self.current
    }

    /// The carried guns with limited ammo.
    pub fn limited_guns(&self) -> impl Iterator<Item = GunKind> + '_ {
        self.guns.iter().filter(|gun| gun.spare.is_some()).map(|gun| gun.kind)
    }

    fn gun(&self) -> &Gun {
        &self.guns[self.current]
    }

    pub fn select(&mut self, index: usize) {
        if index != self.current && index < self.guns.len() {
            // A reload cut short by the swap carries on in the holster, for
            // a Gunner who hot swaps.
            let current = self.current;
            if let Some(left) = self.reloading {
                let gun = &mut self.guns[current];
                gun.holstered = (gun.reload_time() - left).max(0.0);
            }
            self.guns[index].holstered = 0.0;
            self.current = index;
            self.reloading = None;
            self.burst_left = 0;
            self.charge = 0.0;
            self.cooldown = 0.15;
        }
    }

    /// For a charging gun: how much of a full charge is built up, and the cells
    /// it would burn if loosed now (at least one).
    pub fn charged(&self) -> Option<(f32, u32)> {
        let FireMode::Charge { cell_time, .. } = self.gun().kind.stats().mode else { return None };
        let magazine = self.gun().magazine();
        (self.charge > 0.0).then(|| {
            let cells = ((self.charge / cell_time).ceil() as u32).clamp(1, magazine);
            (self.charge / (cell_time * magazine as f32), cells)
        })
    }

    fn start_reload(&mut self) {
        if self.reloading.is_none() && self.gun().can_reload() {
            self.reloading = Some(self.gun().reload_time());
        }
    }

    /// Reloads the guns not in hand, `dt` seconds' worth at `rate` of their
    /// usual speed: a Gunner's hot swap.
    fn reload_holstered(&mut self, dt: f32, rate: f32) {
        let current = self.current;
        for (i, gun) in self.guns.iter_mut().enumerate() {
            if i == current || !gun.can_reload() {
                gun.holstered = 0.0;
                continue;
            }
            gun.holstered += dt * rate;
            if gun.holstered >= gun.reload_time() {
                gun.load();
                gun.holstered = 0.0;
            }
        }
    }
}

/// One carried gun as the HUD shows it, from `Arsenal::carried` or
/// `Arsenal::in_hand`: the figures already have any boost in them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CarriedGun {
    pub kind: GunKind,
    /// A lucky box's "MK II" (see `GunKind::boosted_name`).
    pub boosted: bool,
    /// Rounds in the magazine.
    pub ammo: u32,
    /// Rounds a full magazine holds.
    pub magazine: u32,
    /// Spare rounds; `None` is unlimited.
    pub spare: Option<u32>,
    /// Seconds a reload takes.
    pub reload_time: f32,
    /// Never uses ammo, for the run: a lucky box's Overdrive.
    pub endless: bool,
}

impl CarriedGun {
    fn of(gun: &Gun) -> Self {
        Self {
            kind: gun.kind,
            boosted: gun.boosted,
            ammo: gun.ammo,
            magazine: gun.magazine(),
            spare: gun.spare,
            reload_time: gun.reload_time(),
            endless: gun.endless,
        }
    }

    /// Its name in capitals, "MK II" and all.
    pub fn name(&self) -> String {
        if self.boosted { self.kind.boosted_name() } else { self.kind.stats().name.to_uppercase() }
    }
}

/// The gun sprite in a pirate's hands. Purely visual; exists on every machine.
#[derive(Component)]
struct HeldGun {
    kind: Option<GunKind>,
    kick: f32,
    /// `Arsenal::shots` last frame; a change triggers recoil for any pirate.
    last_shots: u32,
}

/// The orb swelling at the muzzle of a charging gun.
#[derive(Component)]
struct ChargeGlow;

#[derive(Component)]
struct Crosshair;

#[derive(Component)]
struct WeaponIcon;

#[derive(Component)]
struct WeaponName;

#[derive(Component)]
struct AmmoText;

#[derive(Component)]
struct SpareText;

/// The magazine, or the reload's progress while reloading.
#[derive(Component)]
struct MagazineBar;

/// The panel around the weapon readout; its top edge takes the gun's colour.
#[derive(Component)]
struct WeaponPanel;

/// One of the carried guns in the strip along the top of the weapon panel.
#[derive(Component)]
struct WeaponSlot(usize);

/// Every gun's sprite, loaded once for the weapon panel rather than looked up
/// by path every frame.
#[derive(Resource)]
struct GunImages(Vec<(GunKind, Handle<Image>)>);

impl GunImages {
    fn get(&self, kind: GunKind) -> &Handle<Image> {
        &self.0.iter().find(|(k, _)| *k == kind).expect("every gun's image is loaded").1
    }
}

/// The end of the barrel of the gun held by a pirate at `pos` aiming along `dir`.
pub fn muzzle(pos: Vec2, dir: Vec2) -> Vec2 {
    pos + HAND + dir * (HOLD_DISTANCE + BARREL)
}

fn can_act(player: &Player, health: &Health) -> bool {
    player.status == PirateStatus::Active && !health.is_dead()
}

pub(crate) fn switch_gun(mut players: Query<(&Player, &Health, &Controls, &mut Arsenal)>) {
    for (player, health, controls, mut arsenal) in &mut players {
        if !can_act(player, health) {
            continue;
        }
        if let Some(slot) = controls.slot {
            arsenal.select(slot as usize);
        }
        let count = arsenal.guns.len();
        match controls.cycle {
            1 => {
                let next = (arsenal.current + 1) % count;
                arsenal.select(next);
            }
            -1 => {
                let prev = (arsenal.current + count - 1) % count;
                arsenal.select(prev);
            }
            _ => {}
        }
    }
}

/// Reloads the gun in hand when asked or run dry and, for a Gunner with the
/// spare gun and a hot swap, the guns in the holster as well.
fn reload(time: Res<Time>, mut players: Query<(&Player, &Health, &Controls, &mut Arsenal, Option<&SkillRanks>)>) {
    let dt = time.delta_secs();
    for (player, health, controls, mut arsenal, ranks) in &mut players {
        if !can_act(player, health) {
            continue;
        }
        if player.active == Some(Active::SpareGun)
            && let Some(rate) = ranks.and_then(SkillRanks::hot_swap)
        {
            arsenal.reload_holstered(dt, rate);
        }
        if controls.reload {
            arsenal.start_reload();
        }
        if let Some(left) = arsenal.reloading {
            let left = left - dt;
            if left <= 0.0 {
                let current = arsenal.current;
                arsenal.guns[current].load();
                arsenal.reloading = None;
            } else {
                arsenal.reloading = Some(left);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fire(
    mut commands: Commands,
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut rng: ResMut<Rng>,
    mut noise: ResMut<Noise>,
    mut alarm: ResMut<Alarm>,
    mut players: Query<(&Player, &Health, &Controls, &Transform, &Aim, &mut Arsenal, &mut Perks, &Boons, &Rewards)>,
    mut enemies: Query<(Entity, &Transform, &mut Health, &Hurtbox, &mut Knockback, &Team), (Or<(With<Enemy>, With<Keeper>)>, Without<Player>)>,
    riot_shields: Query<&RiotShield>,
    lasers: Query<&Laser>,
    mut crew_hits: MessageWriter<CrewHit>,
) {
    let dt = time.delta_secs();
    for (player, health, controls, transform, aim, mut arsenal, mut perks, boons, rewards) in &mut players {
        if arsenal.cooldown > 0.0 {
            arsenal.cooldown = (arsenal.cooldown - dt).max(0.0);
        }
        // A Bulwark needs both hands for the riot shield, and a Gunner for the laser.
        let busy = riot_shields.iter().any(|s| s.owner == player.owner) || lasers.iter().any(|l| l.owner == player.owner);
        if !can_act(player, health) || busy {
            // Only when there's something to drop: any write resends the arsenal.
            if arsenal.burst_left != 0 || arsenal.charge != 0.0 {
                arsenal.burst_left = 0;
                arsenal.charge = 0.0;
            }
            continue;
        }

        let stats = arsenal.gun().kind.stats();
        let magazine = arsenal.gun().magazine();
        let infinite = perks.has(PerkKind::Overdrive) || arsenal.gun().endless;
        // Rounds the shot burns: one, or a charging gun's cells.
        let mut cells = 1;
        if let FireMode::Charge { cell_time, .. } = stats.mode {
            // Can't charge past what's in the magazine.
            let loaded = if infinite { magazine } else { arsenal.gun().ammo };
            if arsenal.reloading.is_some() || loaded == 0 {
                if arsenal.charge != 0.0 {
                    arsenal.charge = 0.0;
                }
                if loaded == 0 && controls.fire_pressed {
                    arsenal.start_reload();
                }
                continue;
            }
            if controls.fire && arsenal.cooldown <= 0.0 {
                arsenal.charge = (arsenal.charge + dt).min(cell_time * loaded as f32);
                continue;
            }
            let Some((_, charged)) = arsenal.charged() else { continue };
            cells = charged.min(loaded);
            arsenal.charge = 0.0;
        } else if arsenal.burst_left > 0 {
            // The rest of a burst fires on its own.
            arsenal.burst_timer -= dt;
            if arsenal.burst_timer > 0.0 {
                continue;
            }
        } else {
            let trigger = if stats.automatic { controls.fire } else { controls.fire_pressed };
            if !trigger || arsenal.cooldown > 0.0 || arsenal.reloading.is_some() {
                continue;
            }
        }
        if arsenal.gun().ammo == 0 && !infinite {
            arsenal.burst_left = 0;
            arsenal.start_reload();
            continue;
        }

        // A Bulwark nearby, a challenge's reward, or a boosted gun makes every
        // shot count for more.
        let boost = boons.damage() * rewards.damage() * arsenal.gun().damage_scale();
        let damage = stats.damage * boost;
        let ricochet = if player.passive == Passive::Ricochet { RICOCHET_CHANCE } else { 0.0 };
        let origin = transform.translation.truncate();
        let muzzle = muzzle(origin, aim.dir);
        let aim_angle = aim.dir.to_angle();

        match stats.mode {
            FireMode::Shots => {
                for i in 0..stats.pellets {
                    let (angle, speed) = if stats.pellets > 1 {
                        // Fan pellets evenly across the cone, with a little jitter.
                        let t = i as f32 / (stats.pellets - 1) as f32 - 0.5;
                        let jitter = rng.signed() * 0.5 / stats.pellets as f32;
                        (
                            aim_angle + (t + jitter) * stats.spread,
                            stats.speed * (1.0 + rng.signed() * 0.08),
                        )
                    } else {
                        (aim_angle + rng.signed() * stats.spread / 2.0, stats.speed)
                    };

                    spawn_projectile(
                        &mut commands,
                        Projectile {
                            team: Team::Player,
                            owner: Some(player.owner),
                            velocity: Vec2::from_angle(angle) * speed,
                            remaining: stats.range,
                            damage,
                            knockback: stats.knockback,
                            pierce: stats.pierce,
                            color: stats.color,
                            hits: Vec::new(),
                            ricochet,
                        },
                        stats.look,
                        muzzle,
                    );
                }
                fx(&mut commands, FxKind::MuzzleFlash, muzzle, aim_angle, stats.color);
            }

            FireMode::Arc { targets } => {
                let mut in_reach: Vec<(f32, Entity)> = enemies
                    .iter()
                    .filter(|(_, t, h, hurtbox, _, team)| {
                        let pos = t.translation.truncate();
                        **team == Team::Enemy && !h.is_dead() && pos.distance(origin) <= stats.range + hurtbox.0 && grid.line_of_sight(origin, pos)
                    })
                    .map(|(e, t, ..)| (t.translation.truncate().distance(origin), e))
                    .collect();
                if in_reach.is_empty() {
                    // Nothing to jump to: the charge crackles out into the air,
                    // costing a round like any other shot.
                    let end = muzzle + Vec2::from_angle(aim_angle + rng.signed() * 0.4) * stats.range * 0.3;
                    fx(&mut commands, FxKind::Zap(end), muzzle, 0.0, stats.color.with_alpha(0.5));
                } else {
                    in_reach.sort_by(|a, b| a.0.total_cmp(&b.0));
                    in_reach.truncate(targets);
                    let share = damage / in_reach.len() as f32;
                    for &(_, target) in &in_reach {
                        let Ok((_, t, mut h, _, mut knockback, _)) = enemies.get_mut(target) else { continue };
                        let pos = t.translation.truncate();
                        if let Some(dealt) = h.hurt_for(share) {
                            crew_hits.write(CrewHit { owner: player.owner, dealt, killed: h.is_dead(), drains: true });
                            knockback.0 += (pos - origin).normalize_or_zero() * stats.knockback;
                            fx(&mut commands, FxKind::Zap(pos), muzzle, 0.0, stats.color);
                        }
                    }
                }
            }

            FireMode::Lob { burst, gap, radius, scatter } => {
                if arsenal.burst_left == 0 {
                    arsenal.burst_left = burst;
                }
                arsenal.burst_left -= 1;
                arsenal.burst_timer = gap;

                let reach = (aim.target - origin).clamp_length_max(stats.range);
                let spread = Vec2::from_angle(rng.unit() * std::f32::consts::TAU) * rng.unit().sqrt() * scatter;
                let to = landing_spot(&grid, muzzle, origin + reach + spread);
                let flight = (muzzle.distance(to) / stats.speed).max(0.3);
                spawn_grenade(
                    &mut commands,
                    Grenade {
                        team: Team::Player,
                        owner: Some(player.owner),
                        from: muzzle,
                        to,
                        age: 0.0,
                        flight,
                        damage,
                        radius,
                        knockback: stats.knockback,
                        color: stats.color,
                    },
                );
                fx(&mut commands, FxKind::MuzzleFlash, muzzle, aim_angle, stats.color);
            }

            FireMode::Charge { radius, arc_damage, arc_reach, .. } => {
                // Everything scales with the cells it burns, as a share of a
                // plain gun's magazine: a boosted one's extra cells go past a
                // full charge, so it never hits softer for the same cells.
                let power = cells as f32 / stats.magazine as f32;
                spawn_nova(
                    &mut commands,
                    NovaOrb {
                        team: Team::Player,
                        owner: Some(player.owner),
                        velocity: aim.dir * stats.speed,
                        remaining: stats.range,
                        damage: damage * power,
                        radius: radius * (0.5 + 0.5 * power),
                        knockback: stats.knockback * power,
                        arc_damage: arc_damage * boost,
                        arc_reach: arc_reach * (0.5 + 0.5 * power),
                        arc_timer: 0.0,
                        color: stats.color,
                    },
                    muzzle,
                    0.5 + 0.5 * power,
                );
                fx(&mut commands, FxKind::MuzzleFlash, muzzle, aim_angle, stats.color);
            }

            FireMode::Annihilate { radius } => {
                spawn_antimatter(
                    &mut commands,
                    AntimatterShot {
                        team: Team::Player,
                        owner: Some(player.owner),
                        velocity: aim.dir * stats.speed,
                        remaining: stats.range,
                        damage,
                        radius,
                        knockback: stats.knockback,
                        color: stats.color,
                    },
                    muzzle,
                );
                fx(&mut commands, FxKind::MuzzleFlash, muzzle, aim_angle, stats.color);
            }
        }

        let current = arsenal.current;
        // A Gunner in the crew sometimes spares a round.
        let spent = (0..cells)
            .filter(|_| !(boons.supplied && rng.unit() < SUPPLY_CHANCE))
            .count() as u32;
        if !infinite {
            arsenal.guns[current].ammo -= spent;
        }
        arsenal.shots = arsenal.shots.wrapping_add(1);
        arsenal.cooldown = stats.cooldown;
        // Muzzle flash gives the cloak away.
        if perks.has(PerkKind::Cloak) {
            perks.end(PerkKind::Cloak);
        }
        noise.0.push(origin);
        alarm.alert();

        if arsenal.gun().ammo == 0 && arsenal.burst_left == 0 {
            arsenal.start_reload();
        }
    }
}

/// Where a grenade thrown from `from` toward `to` comes down: short of the first wall.
fn landing_spot(grid: &RoomGrid, from: Vec2, to: Vec2) -> Vec2 {
    let steps = (from.distance(to) / 4.0).ceil().max(1.0) as u32;
    let mut last = from;
    for i in 1..=steps {
        let p = from.lerp(to, i as f32 / steps as f32);
        if grid.is_solid_at(p) {
            break;
        }
        last = p;
    }
    last
}

fn equip_held_gun(mut commands: Commands, assets: Res<AssetServer>, new: Query<Entity, Added<Arsenal>>) {
    for entity in &new {
        commands.entity(entity).with_child((
            HeldGun { kind: None, kick: 0.0, last_shots: 0 },
            Sprite::default(),
            Transform::default(),
            children![(
                ChargeGlow,
                Sprite::from_image(assets.load(ProjectileLook::NovaOrb.sprite())),
                Transform::from_xyz(BARREL, 0.0, 0.1),
                Visibility::Hidden,
            )],
        ));
    }
}

/// Grows the orb at a charging gun's muzzle with the charge, throbbing once full.
fn draw_charge_glows(
    time: Res<Time>,
    players: Query<&Arsenal>,
    held: Query<&ChildOf, With<HeldGun>>,
    mut glows: Query<(&ChildOf, &mut Visibility, &mut Transform, &mut Sprite), With<ChargeGlow>>,
) {
    let t = time.elapsed_secs();
    for (parent, mut visibility, mut transform, mut sprite) in &mut glows {
        let charged = held
            .get(parent.parent())
            .ok()
            .and_then(|gun| players.get(gun.parent()).ok())
            .and_then(Arsenal::charged);
        let Some((frac, _)) = charged else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        let throb = if frac >= 1.0 { 0.12 * (t * 14.0).sin() } else { 0.05 * (t * 9.0).sin() };
        transform.scale = Vec3::splat(0.25 + 0.6 * frac + throb);
        sprite.color = Color::WHITE.with_alpha(0.6 + 0.4 * frac);
    }
}

fn aim_held_guns(
    time: Res<Time>,
    assets: Res<AssetServer>,
    local_aim: Res<LocalAim>,
    players: Query<(&Player, &Aim, &Arsenal, Option<&Perks>, Has<LocalPlayer>)>,
    riot_shields: Query<&RiotShield>,
    mut held: Query<(&ChildOf, &mut HeldGun, &mut Sprite, &mut Transform)>,
    mut crosshair: Single<&mut Transform, (With<Crosshair>, Without<HeldGun>)>,
) {
    crosshair.translation = local_aim.target.extend(50.0);

    for (parent, mut gun, mut sprite, mut transform) in &mut held {
        let Ok((player, aim, arsenal, perks, local)) = players.get(parent.parent()) else { continue };
        let current = arsenal.gun();
        if gun.kind != Some(current.kind) {
            gun.kind = Some(current.kind);
            gun.last_shots = arsenal.shots;
            sprite.image = assets.load(current.kind.stats().sprite);
        }
        if arsenal.shots != gun.last_shots {
            gun.kick = current.kind.kick();
        }
        gun.last_shots = arsenal.shots;
        let cloaked = perks.is_some_and(|p| p.has(PerkKind::Cloak));
        // Put away while both hands hold a riot shield.
        let shielding = riot_shields.iter().any(|s| s.owner == player.owner);
        let alpha = match (shielding, cloaked) {
            (true, _) => 0.0,
            (false, true) => 0.3,
            (false, false) => 1.0,
        };
        sprite.color = Color::WHITE.with_alpha(alpha);
        gun.kick = (gun.kick - gun.kick * 18.0 * time.delta_secs()).max(0.0);

        let dir = if local { local_aim.dir } else { aim.dir };
        let pos = HAND + dir * (HOLD_DISTANCE - gun.kick);
        // Tuck the gun behind the pirate when aiming upward.
        let z = if dir.y > 0.4 { -0.2 } else { 0.2 };
        transform.translation = pos.extend(z);
        transform.rotation = Quat::from_rotation_z(dir.to_angle());
        sprite.flip_y = dir.x < 0.0;
    }
}

fn spawn_crosshair(mut commands: Commands, assets: Res<AssetServer>) {
    commands.spawn((
        Hud,
        Crosshair,
        Sprite::from_image(assets.load("sprites/ui/crosshair.png")),
        Transform::from_xyz(0.0, 0.0, 50.0),
    ));
}

fn spawn_weapon_hud(mut commands: Commands, slots: Query<(Entity, &HudSlot)>) {
    commands.entity(hud::slot(&slots, HudSlot::Weapon)).with_children(|slot| {
        slot.spawn((
            WeaponPanel,
            hud::panel(Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(10.0)),
                min_width: Val::Px(190.0),
                ..default()
            }),
        ))
        .with_children(|panel| {
            panel
                .spawn(Node {
                    column_gap: Val::Px(4.0),
                    ..default()
                })
                .with_children(|strip| {
                    for i in 0..GunKind::ALL.len().min(4) {
                        strip.spawn((
                            WeaponSlot(i),
                            Node {
                                width: Val::Px(36.0),
                                height: Val::Px(20.0),
                                border: UiRect::all(Val::Px(1.0)),
                                padding: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BorderColor::all(hud::EDGE),
                            ImageNode::default(),
                        ));
                    }
                });
            panel.spawn((
                WeaponIcon,
                ImageNode::default(),
                Node {
                    width: Val::Px(96.0),
                    height: Val::Px(48.0),
                    ..default()
                },
            ));
            panel.spawn((WeaponName, hud::text("", 16.0, Color::WHITE)));
            panel.spawn(Node {
                column_gap: Val::Px(6.0),
                align_items: AlignItems::Baseline,
                ..default()
            })
            .with_children(|row| {
                row.spawn((AmmoText, hud::text("", 26.0, Color::WHITE)));
                row.spawn((SpareText, hud::text("", 14.0, hud::DIM)));
            });
            panel.spawn((MagazineBar, hud::meter(168.0, 5.0, Color::WHITE)));
        });
    });
}

fn load_gun_images(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(GunImages(GunKind::ALL.iter().map(|&kind| (kind, assets.load(kind.stats().sprite))).collect()));
}

/// Fills in the weapon panel. It only writes what changed, so the HUD isn't
/// laid out afresh every frame.
fn update_weapon_hud(
    images: Res<GunImages>,
    arsenal: Option<Single<(&Player, &Arsenal, &Perks), With<LocalPlayer>>>,
    riot_shields: Query<&RiotShield>,
    mut panel: Single<&mut BorderColor, (With<WeaponPanel>, Without<WeaponSlot>)>,
    mut strip: Query<(&WeaponSlot, &mut Node, &mut ImageNode, &mut BorderColor), Without<WeaponIcon>>,
    mut icon: Single<&mut ImageNode, With<WeaponIcon>>,
    name: Single<(&mut Text, &mut TextColor), (With<WeaponName>, Without<AmmoText>, Without<SpareText>)>,
    ammo: Single<(&mut Text, &mut TextColor), (With<AmmoText>, Without<SpareText>)>,
    mut spare: Single<&mut Text, With<SpareText>>,
    mut magazine: Single<&mut Meter, With<MagazineBar>>,
) {
    let Some(arsenal) = arsenal else { return };
    let (player, arsenal, perks) = *arsenal;
    let shielding = riot_shields.iter().any(|s| s.owner == player.owner);
    // With any lucky box boost in its magazine, reload and name.
    let gun = arsenal.in_hand();
    let stats = gun.kind.stats();

    let image = images.get(gun.kind);
    if icon.image != *image {
        icon.image = image.clone();
    }
    panel.set_if_neq(BorderColor { top: stats.color, ..BorderColor::all(hud::EDGE) });
    for (slot, mut node, mut image, mut border) in &mut strip {
        let carried = arsenal.guns.get(slot.0);
        let display = if carried.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        let Some(carried) = carried else { continue };
        let handle = images.get(carried.kind);
        if image.image != *handle {
            image.image = handle.clone();
        }
        let current = slot.0 == arsenal.current;
        let empty = carried.ammo == 0 && carried.spare == Some(0);
        let color = Color::WHITE.with_alpha(if current { 1.0 } else if empty { 0.2 } else { 0.45 });
        if image.color != color {
            image.color = color;
        }
        border.set_if_neq(BorderColor::all(if current { stats.color } else { hud::EDGE }));
    }

    let (mut name_text, mut name_color) = name.into_inner();
    name_text.set_if_neq(Text(format!("{}  {}", arsenal.current + 1, gun.name())));
    name_color.set_if_neq(TextColor(stats.color));

    let (mut ammo_text, mut ammo_color) = ammo.into_inner();
    let red = Color::srgb(1.0, 0.35, 0.35);
    let (big, small, color, frac, bar) = if let (false, Some((frac, cells))) = (shielding, arsenal.charged()) {
        let label = if frac >= 1.0 { "FULL CHARGE" } else { "CHARGING" };
        (format!("{cells} / {}", gun.magazine), label.into(), stats.color, frac, stats.color)
    } else {
        match arsenal.reloading {
            _ if shielding => ("SHIELD UP".into(), String::new(), RIOT_COLOR, 1.0, RIOT_COLOR),
            _ if perks.has(PerkKind::Overdrive) || gun.endless => {
                let color = PerkKind::Overdrive.color();
                ("INFINITE".into(), String::new(), color, 1.0, color)
            }
            Some(left) => {
                let amber = Color::srgb(1.0, 0.8, 0.3);
                ("RELOADING".into(), format!("{left:.1}s"), amber, 1.0 - left / gun.reload_time, amber)
            }
            None if gun.ammo == 0 && gun.spare == Some(0) => ("EMPTY".into(), "no spare ammo".into(), red, 0.0, red),
            None => {
                let spare = gun.spare.map_or("/ INF".to_string(), |s| format!("/ {s}"));
                let frac = gun.ammo as f32 / gun.magazine as f32;
                let color = if gun.ammo == 0 { red } else { Color::WHITE };
                let bar = if frac <= 0.25 { red } else { Color::srgba(1.0, 1.0, 1.0, 0.85) };
                (gun.ammo.to_string(), spare, color, frac, bar)
            }
        }
    };
    ammo_text.set_if_neq(Text(big));
    ammo_color.set_if_neq(TextColor(color));
    spare.set_if_neq(Text(small));
    if magazine.frac != frac || magazine.color != bar {
        magazine.frac = frac;
        magazine.color = bar;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::challenge::Reward;
    use crate::class::{Loadout, Loadouts, PirateClass};
    use crate::net::{HOST_ID, NetMode, StartSession};
    use crate::player::CrewSize;
    use crate::room::NextSeed;
    use crate::{GamePlugins, GameState};

    /// What a MK II gets is read off the plain and boosted gun, stat by
    /// stat, with no spare rounds to add on a gun that never runs dry.
    #[test]
    fn the_boost_reads_out_each_stat() {
        let changes = |kind: GunKind| -> Vec<(&str, String, String)> { kind.boost_changes() };
        assert_eq!(
            changes(GunKind::BlasterPistol),
            [
                ("DAMAGE", "14".to_string(), "+7".to_string()),
                ("MAGAZINE", "12".into(), "+6".into()),
                ("RELOAD", "0.9s".into(), "-0.2s".into()),
            ]
        );
        let rifle = changes(GunKind::PulseRifle);
        let spare = rifle.iter().find(|(stat, ..)| *stat == "SPARE").expect("a limited gun's spares");
        let was: u32 = spare.1.parse().unwrap();
        assert_eq!(spare.2, format!("+{}", was * (BOOST_RESERVE - 1)));
    }

    /// A resupply fills every magazine and packs every limited gun with as
    /// many spare rounds as it carries, never taking any away.
    #[test]
    fn resupply_fills_every_gun() {
        let kinds = [GunKind::BlasterPistol, GunKind::PulseRifle, GunKind::GrenadeLauncher];
        let mut arsenal = Arsenal::new(&kinds);
        for gun in &mut arsenal.guns {
            gun.ammo = 0;
            if let Some(spare) = gun.spare.as_mut() {
                *spare = 1;
            }
        }
        arsenal.reloading = Some(1.0);
        arsenal.resupply();
        assert_eq!(arsenal.reloading, None);
        for gun in &arsenal.guns {
            let stats = gun.kind.stats();
            assert_eq!(gun.ammo, stats.magazine, "{:?} magazine", gun.kind);
            assert_eq!(gun.spare, stats.reserve.map(|r| r * 2), "{:?} spare", gun.kind);
        }
        // Already full, it changes nothing.
        let before: Vec<_> = arsenal.guns.iter().map(|g| (g.ammo, g.spare)).collect();
        arsenal.resupply();
        assert_eq!(before, arsenal.guns.iter().map(|g| (g.ammo, g.spare)).collect::<Vec<_>>());
    }

    /// A lucky box's gun already carried is boosted where it is and filled,
    /// magazine and spare rounds, leaving the gun in hand alone.
    #[test]
    fn a_gun_prize_boosts_one_carried_in_place() {
        let mut arsenal = Arsenal::new(&[GunKind::BlasterPistol, GunKind::PulseRifle]);
        arsenal.guns[1].ammo = 3;
        arsenal.guns[1].spare = Some(5);
        assert!(arsenal.grant_boosted(GunKind::PulseRifle));
        assert_eq!(arsenal.current(), 0);
        let kinds: Vec<_> = arsenal.carried().map(|g| (g.kind, g.boosted)).collect();
        assert_eq!(kinds, [(GunKind::BlasterPistol, false), (GunKind::PulseRifle, true)]);
        let rifle = arsenal.carried().nth(1).unwrap();
        assert_eq!(rifle.magazine, 45, "30 x 1.5");
        assert_eq!((rifle.ammo, rifle.spare), (45, Some(180)), "full, and twice the spare rounds");
        assert_eq!(rifle.name(), "PULSE RIFLE MK II");
        assert_eq!(GunKind::PulseRifle.boosted_name(), "PULSE RIFLE MK II");
        // More spare than a full load already: kept.
        arsenal.guns[1].spare = Some(300);
        arsenal.grant_boosted(GunKind::PulseRifle);
        assert_eq!(arsenal.carried().nth(1).unwrap().spare, Some(300));
    }

    /// One not carried takes the place of the gun in hand, boosted and full,
    /// cancelling whatever the old one was doing.
    #[test]
    fn a_gun_prize_replaces_the_gun_in_hand() {
        let mut arsenal = Arsenal::new(&[GunKind::BlasterPistol, GunKind::PulseRifle]);
        arsenal.select(1);
        arsenal.guns[1].ammo = 0;
        arsenal.reloading = Some(1.0);
        assert!(!arsenal.grant_boosted(GunKind::RailLance));
        assert_eq!(arsenal.reloading, None);
        let hand = arsenal.in_hand();
        assert_eq!((hand.kind, hand.boosted), (GunKind::RailLance, true));
        assert_eq!((hand.ammo, hand.magazine, hand.spare), (5, 5, Some(12)), "3 x 1.5 rounded; 6 x 2 spare");
        assert_eq!(arsenal.carried().next().unwrap().kind, GunKind::BlasterPistol, "the other slot untouched");
        assert_eq!(arsenal.carried().count(), 2);
    }

    /// A boosted gun's bigger magazine, quicker reload and doubled spare cap
    /// apply everywhere: reloads by hand and in the holster, refills,
    /// resupplies, ammo boxes and a charging gun's cells.
    #[test]
    fn a_boosted_gun_reloads_quicker_and_carries_more() {
        let rifle = GunKind::PulseRifle.stats();
        let mut arsenal = Arsenal::new(&[GunKind::PulseRifle, GunKind::NovaCannon]);
        arsenal.grant_boosted(GunKind::PulseRifle);
        arsenal.guns[0].ammo = 0;
        arsenal.start_reload();
        assert_eq!(arsenal.reloading, Some(rifle.reload_time * BOOST_RELOAD));
        arsenal.reloading = None;
        arsenal.guns[0].load();
        assert_eq!(arsenal.guns[0].ammo, 45);
        assert_eq!(arsenal.guns[0].spare, Some(180 - 45));

        // Ammo boxes: a boosted magazine's worth at a time, up to the doubled cap.
        assert!(arsenal.needs_ammo_for(GunKind::PulseRifle));
        assert_eq!(arsenal.add_ammo_for(GunKind::PulseRifle), 45);
        while arsenal.needs_ammo_for(GunKind::PulseRifle) {
            arsenal.add_ammo_for(GunKind::PulseRifle);
        }
        assert_eq!(arsenal.guns[0].spare, Some(360));
        arsenal.guns[0].ammo = 1;
        arsenal.refill();
        assert_eq!(arsenal.guns[0].ammo, 45);
        arsenal.guns[0].spare = Some(0);
        arsenal.resupply();
        assert_eq!(arsenal.guns[0].spare, Some(360));

        // In the holster, on a hot swap, at the boosted pace.
        arsenal.select(1);
        arsenal.guns[0].ammo = 0;
        arsenal.reload_holstered(rifle.reload_time * BOOST_RELOAD - 0.01, 1.0);
        assert_eq!(arsenal.guns[0].ammo, 0);
        arsenal.reload_holstered(0.02, 1.0);
        assert_eq!(arsenal.guns[0].ammo, 45);

        // A boosted Nova Cannon charges up to its bigger magazine.
        arsenal.grant_boosted(GunKind::NovaCannon);
        let FireMode::Charge { cell_time, .. } = GunKind::NovaCannon.stats().mode else { panic!("charges") };
        arsenal.charge = cell_time * 100.0;
        assert_eq!(arsenal.charged().map(|(_, cells)| cells), Some(6), "4 x 1.5 cells");
    }

    #[test]
    fn a_hot_swap_reloads_the_holstered_guns_only() {
        let mut arsenal = Arsenal::new(&[GunKind::BlasterPistol, GunKind::PulseRifle]);
        for gun in &mut arsenal.guns {
            gun.ammo = 0;
        }
        let rifle = GunKind::PulseRifle.stats();
        // Half its reload's worth at half speed: a quarter done.
        arsenal.reload_holstered(rifle.reload_time / 2.0, 0.5);
        assert_eq!(arsenal.guns[1].ammo, 0);
        arsenal.reload_holstered(rifle.reload_time * 1.5, 0.5);
        assert_eq!(arsenal.guns[1].ammo, rifle.magazine);
        assert_eq!(arsenal.guns[1].spare, rifle.reserve.map(|r| r - rifle.magazine), "from its spare rounds");
        assert_eq!(arsenal.guns[0].ammo, 0, "the gun in hand reloads only by hand");
        assert_eq!(arsenal.reloading, None);
    }

    #[test]
    fn a_reload_cut_short_by_a_swap_carries_on_in_the_holster() {
        let mut arsenal = Arsenal::new(&[GunKind::PulseRifle, GunKind::BlasterPistol]);
        let rifle = GunKind::PulseRifle.stats();
        arsenal.guns[0].ammo = 0;
        // Three quarters through its reload, the rifle goes back in the holster.
        arsenal.reloading = Some(rifle.reload_time / 4.0);
        arsenal.select(1);
        arsenal.reload_holstered(rifle.reload_time / 4.0 - 0.01, 1.0);
        assert_eq!(arsenal.guns[0].ammo, 0);
        arsenal.reload_holstered(0.02, 1.0);
        assert_eq!(arsenal.guns[0].ammo, rifle.magazine, "finished in the holster");
        // Drawn again, it starts any reload afresh.
        arsenal.guns[0].ammo = 0;
        arsenal.reload_holstered(rifle.reload_time / 2.0, 1.0);
        arsenal.select(0);
        assert_eq!(arsenal.guns[0].holstered, 0.0);
    }

    #[test]
    fn only_a_gunner_with_the_spare_gun_hot_swaps() {
        let hot_swapped = |class: PirateClass, active: Active| {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(0.5)))
                .add_systems(Update, reload);
            let player = Player {
                owner: HOST_ID,
                class,
                passive: Passive::Supply,
                active: Some(active),
                slot: 0,
                credits: 0,
                items: 0,
                status: PirateStatus::Active,
                left_early: false,
                payout: 0,
                deck: 0,
                name: String::new(),
            };
            let mut arsenal = Arsenal::new(&[GunKind::BlasterPistol, GunKind::PulseRifle]);
            arsenal.guns[1].ammo = 0;
            let ranks = SkillRanks::default().with(crate::skills::SkillPath::HotSwap, 8);
            let pirate = app.world_mut().spawn((player, Health::new(100.0, 0.0), Controls::default(), arsenal, ranks)).id();
            for _ in 0..12 {
                app.update();
            }
            app.world().get::<Arsenal>(pirate).unwrap().guns[1].ammo > 0
        };
        assert!(hot_swapped(PirateClass::Gunner, Active::SpareGun));
        assert!(!hot_swapped(PirateClass::Gunner, Active::Laser), "a laser Gunner gets nothing from it");
    }

    /// The Annihilator fires one anti-matter round, its own, for one round
    /// of the magazine. A Hacker, so no Gunner's supply spares the round.
    #[test]
    fn the_annihilator_fires_anti_matter() {
        let mut app = App::new();
        let loadout = Loadout { guns: vec![GunKind::Annihilator], ..Loadout::new(PirateClass::Hacker) };
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(1.0 / 60.0)))
            .add_plugins(GamePlugins)
            .insert_resource(Loadouts([(HOST_ID, loadout)].into_iter().collect()))
            .insert_resource(NextSeed(7))
            .insert_resource(Rng::new(7));
        app.world_mut().trigger(StartSession(NetMode::Solo));
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(*app.world().resource::<State<GameState>>().get(), GameState::Playing);

        let mut pirates = app.world_mut().query::<(&mut Controls, &Arsenal)>();
        let (mut controls, arsenal) = pirates.single_mut(app.world_mut()).unwrap();
        assert_eq!(arsenal.gun().kind, GunKind::Annihilator);
        assert_eq!(arsenal.gun().ammo, ANNIHILATOR.magazine);
        controls.fire = true;
        controls.fire_pressed = true;
        app.update();

        let mut shots = app.world_mut().query::<(&AntimatterShot, &ProjectileLook)>();
        let fired: Vec<_> = shots.iter(app.world()).collect();
        assert_eq!(fired.len(), 1, "one round");
        let (shot, look) = fired[0];
        assert_eq!(shot.owner, Some(HOST_ID));
        assert_eq!((shot.team, shot.radius, shot.remaining), (Team::Player, 48.0, ANNIHILATOR.range));
        assert!(matches!(look, ProjectileLook::AntimatterOrb));
        let arsenal = app.world_mut().query::<&Arsenal>().single(app.world()).unwrap();
        assert_eq!(arsenal.gun().ammo, ANNIHILATOR.magazine - 1, "a round spent");
        assert_eq!(app.world_mut().query::<&Projectile>().iter(app.world()).count(), 0, "no plain shots");
    }

    /// A boosted gun's shots hit `BOOST_DAMAGE` times as hard.
    #[test]
    fn a_boosted_gun_hits_harder() {
        let mut app = App::new();
        let loadout = Loadout { guns: vec![GunKind::PulseRifle], ..Loadout::new(PirateClass::Hacker) };
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(1.0 / 60.0)))
            .add_plugins(GamePlugins)
            .insert_resource(Loadouts([(HOST_ID, loadout)].into_iter().collect()))
            .insert_resource(NextSeed(7))
            .insert_resource(Rng::new(7));
        app.world_mut().trigger(StartSession(NetMode::Solo));
        for _ in 0..5 {
            app.update();
        }
        let mut pirates = app.world_mut().query::<(&mut Controls, &mut Arsenal, &Boons)>();
        let (mut controls, mut arsenal, boons) = pirates.single_mut(app.world_mut()).unwrap();
        arsenal.grant_boosted(GunKind::PulseRifle);
        let expected = PULSE_RIFLE.damage * BOOST_DAMAGE * boons.damage();
        controls.fire = true;
        controls.fire_pressed = true;
        app.update();
        let fired: Vec<f32> = app.world_mut().query::<&Projectile>().iter(app.world()).map(|p| p.damage).collect();
        assert!(!fired.is_empty());
        for damage in fired {
            assert!((damage - expected).abs() < 1e-4, "shot for {damage}, expected {expected}");
        }
    }

    /// A boosted Nova Cannon's orb hits `BOOST_DAMAGE` times as hard as a plain
    /// one's for the same cells, with the same blast; its extra cells add more.
    #[test]
    fn a_boosted_nova_hits_harder_for_the_same_cells() {
        let orb = |boosted: bool, cells: u32| {
            let mut app = App::new();
            let loadout = Loadout { guns: vec![GunKind::NovaCannon], ..Loadout::new(PirateClass::Hacker) };
            app.add_plugins((MinimalPlugins, StatesPlugin))
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(1.0 / 60.0)))
                .add_plugins(GamePlugins)
                .insert_resource(Loadouts([(HOST_ID, loadout)].into_iter().collect()))
                .insert_resource(NextSeed(7))
                .insert_resource(Rng::new(7));
            app.world_mut().trigger(StartSession(NetMode::Solo));
            for _ in 0..5 {
                app.update();
            }
            let FireMode::Charge { cell_time, .. } = NOVA_CANNON.mode else { panic!("charges") };
            let mut arsenals = app.world_mut().query::<&mut Arsenal>();
            let mut arsenal = arsenals.single_mut(app.world_mut()).unwrap();
            // In hand whatever the loadout came to.
            arsenal.guns = vec![Gun::new(GunKind::NovaCannon, boosted)];
            arsenal.current = 0;
            // Built up and let go of, part way into the last cell.
            arsenal.charge = cell_time * (cells as f32 - 0.5);
            app.update();
            let orb = app.world_mut().query::<&NovaOrb>().single(app.world()).expect("one orb");
            (orb.damage, orb.radius, orb.knockback)
        };
        for cells in 1..=NOVA_CANNON.magazine {
            let (plain, boosted) = (orb(false, cells), orb(true, cells));
            assert!((boosted.0 - plain.0 * BOOST_DAMAGE).abs() < 1e-2, "{cells} cells: {} against {}", boosted.0, plain.0);
            assert_eq!((boosted.1, boosted.2), (plain.1, plain.2), "{cells} cells: blast");
        }
        assert!(orb(true, 6).0 > orb(true, 4).0);
    }

    /// A challenge's damage reward multiplies a pirate's shots on top of their
    /// boons: two Gunners fire the same frame, one with +30% running.
    #[test]
    fn damage_reward_multiplies_shots() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(1.0 / 60.0)))
            .add_plugins(GamePlugins)
            .insert_resource(CrewSize(2))
            .insert_resource(Loadouts(
                (0..2).map(|i| (HOST_ID + i, Loadout::new(PirateClass::Gunner))).collect(),
            ))
            .insert_resource(NextSeed(7))
            .insert_resource(Rng::new(7));
        app.world_mut().trigger(StartSession(NetMode::Solo));
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(*app.world().resource::<State<GameState>>().get(), GameState::Playing);

        let bonus = 0.3;
        let mut pirates = app.world_mut().query::<(&Player, &mut Controls, &mut Rewards, &Arsenal, &Boons)>();
        let mut expected = Vec::new();
        for (player, mut controls, mut rewards, arsenal, boons) in pirates.iter_mut(app.world_mut()) {
            let stats = arsenal.gun().kind.stats();
            assert!(matches!(stats.mode, FireMode::Shots), "test expects a plain gun in hand");
            let boosted = player.owner == HOST_ID;
            if boosted {
                rewards.grant(Reward::Damage { bonus, secs: 45.0 });
            }
            controls.fire = true;
            controls.fire_pressed = true;
            let reward = if boosted { 1.0 + bonus } else { 1.0 };
            expected.push((player.owner, stats.damage * boons.damage() * reward));
        }
        assert_eq!(expected.len(), 2);
        app.update();

        let mut shots = app.world_mut().query::<&Projectile>();
        for (owner, damage) in expected {
            let fired: Vec<f32> = shots.iter(app.world()).filter(|p| p.owner == Some(owner)).map(|p| p.damage).collect();
            assert!(!fired.is_empty(), "pirate {owner} didn't fire");
            for d in fired {
                assert!((d - damage).abs() < 1e-4, "pirate {owner}: shot for {d}, expected {damage}");
            }
        }
    }
}
