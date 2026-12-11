//! Pirate classes and loadouts. Each pirate picks a class and their guns in the
//! menu; the host spawns them with it. The Gunner carries an extra gun or fires
//! a lethal laser on Q, and keeps the whole crew supplied, so their shots
//! sometimes cost no ammo, and the Engineer wears heavier armour or overclocks
//! the crew, so every ability recharges sooner; the others
//! have an ability on Q: the Engineer drops a sentry gun, the Bulwark
//! carries a bulletproof riot shield, the Hacker turns the guards around their
//! crosshair against the station or freezes every guard on the deck, and the Doctor wards the crew nearby against all harm
//! or plants a leech mine that blasts the guards who trip it and heals the whole crew. The Doctor
//! also slowly patches up any crewmate close by, or lets the whole crew's hits
//! sometimes heal whoever landed them, the Bulwark's presence makes
//! the crew around them hit harder, and the Hacker jams the guards and bosses around them
//! so their attacks sometimes miss.
//!
//! The Bulwark's skill tree (see `skills`) builds on the riot shield: a mirror
//! plate throws the station's shots back (see `combat`), a charge siphon lets
//! the raised shield drink any Conductor's field to run longer, and a bastion
//! throws a bubble that soaks up harm around the crewmates nearby as the
//! shield goes up.
//!
//! The Hacker's tree widens their abilities from the first rank: a wide net
//! hacks the guards further from the crosshair, and a deep freeze makes a
//! blackout last longer and burn every guard it holds, a pulse at a time, the
//! damage and kills to the Hacker's name.

use std::collections::HashMap;
use std::path::PathBuf;
use std::fs;

use bevy::color::Mix;
use bevy::prelude::*;
use bevy_replicon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::abilities::{Active, LIFESTEAL_CHANCE, LIFESTEAL_SHARE, Passive, RICOCHET_CHANCE};
use crate::boss::Keeper;
use crate::challenge::Rewards;
use crate::combat::{CrewHit, Fade, FxKind, Health, Hurtbox, Knockback, Noise, Projectile, ProjectileLook, SentryShot, Shake, Team, fx, spawn_projectile};
use crate::kiosk::{self, BLOCKADE_COLOR, Blockade};
use crate::enemies::{ARC_CHARGE, ARC_RADIUS, EMPOWERED_COLOR, Enemy, WAR_CRY_POWER};
use crate::guns::{GunKind, muzzle};
use crate::hud::{self, HudSlot, Meter};
use crate::mission::Alarm;
use crate::net::{LocalId, LocalPlayer, authority};
use crate::perks::{PerkKind, Perks};
use crate::settings::config_file;
use crate::skills::{BlackoutStats, SkillRanks};
use crate::player::{Aim, Controls, HackAiming, LocalAim, MAX_SHIELD, PirateStatus, Player, move_players};
use crate::ring_view::{AuraRing, RING_AT};
use crate::room::RoomGrid;
use crate::{GameState, Level, PIXEL_SCALE, Rng};

/// Guns every pirate can carry; a Gunner with a spare gun gets one more.
pub const BASE_SLOTS: usize = 3;
/// Extra shield a Bulwark's armour carries, as a share of a pirate's usual.
pub const ARMOR_BONUS: f32 = 0.8;
/// Seconds a sentry keeps fighting.
pub const SENTRY_LIFE: f32 = 20.0;
/// Seconds from dropping a sentry until the next one is ready.
pub const SENTRY_COOLDOWN: f32 = 25.0;
const SENTRY_HEALTH: f32 = 140.0;
const SENTRY_RANGE: f32 = 145.0;
const SENTRY_FIRE_GAP: f32 = 0.18;
const SENTRY_DAMAGE: f32 = 9.0;
const SENTRY_SPREAD: f32 = 0.08;
const SENTRY_SHOT_SPEED: f32 = 340.0;
const SENTRY_COLOR: Color = Color::srgb(1.0, 0.62, 0.25);
/// How close the Engineer must be to pick their sentry back up.
const SENTRY_PICKUP: f32 = 16.0;
/// Picking a sentry up takes this share of its remaining life, as a share of
/// the full cooldown, off the cooldown: a fresh one comes back 75% ready.
const SENTRY_REFUND: f32 = 0.75;
/// Where the gun head turns, relative to the sentry's origin.
const SENTRY_PIVOT: Vec2 = Vec2::new(0.0, 0.5);
/// How much an Engineer's overclock cuts every crewmate's ability and dash
/// cooldowns and shield recharge wait and refill time, wherever they are, the
/// Engineer's own included.
pub const OVERCLOCK_CUT: f32 = 0.35;

/// Odds a shot by a Gunner or any crewmate of theirs, wherever they are, costs no ammo.
pub const SUPPLY_CHANCE: f32 = 0.3;
const GUNNER_COLOR: Color = Color::srgb(1.0, 0.82, 0.35);

/// Seconds the Gunner's laser fires for once started.
pub const LASER_LIFE: f32 = 3.0;
const LASER_COOLDOWN: f32 = 25.0;
/// Damage a second to everything in the beam: lethal, the toughest guard
/// lasts under a second in it.
const LASER_DPS: f32 = 420.0;
/// How far the beam reaches when no wall stops it.
const LASER_RANGE: f32 = 230.0;
/// Guards this close to the beam's line, past their hurtbox, are in it.
const LASER_HALF_WIDTH: f32 = 2.5;
/// How far the kick throws the beam off the aim, in radians, at most.
const LASER_KICK: f32 = 0.11;
/// The Gunner's walking speed while firing it, as a share of the usual.
pub const LASER_SLOW: f32 = 0.45;
pub const LASER_COLOR: Color = Color::srgb(1.0, 0.3, 0.25);

/// How close a crewmate must be to the Bulwark to be rallied. The Bulwark is
/// always rallied themselves.
pub const RALLY_RADIUS: f32 = 64.0;
/// Extra damage a rallied pirate deals, as a share of the gun's.
pub const RALLY_BOOST: f32 = 0.25;

/// Seconds of riot shield a full charge holds. Q raises and lowers it; it
/// drains while up, recharges while down, and can't be shot down.
pub const RIOT_LIFE: f32 = 10.0;
/// Seconds to recharge from empty to full.
const RIOT_RECHARGE: f32 = 22.0;
/// How much faster the ability recharges (cooldown, riot shield charge and
/// bastion alike) with a Recharge perk that lasts the run.
pub const RECHARGE_RATE: f32 = 2.0;
/// Charge needed to raise it, so it can't be flickered on and off.
const RIOT_MIN_CHARGE: f32 = 2.0;
/// Half the shield's width, across the Bulwark's aim: room for a pirate or two behind.
const RIOT_HALF: f32 = 13.0;
/// How far in front of the Bulwark it's held.
const RIOT_REACH: f32 = 11.0;
/// How far the middle of the shield bows out past its edges.
const RIOT_BULGE: f32 = 3.5;
/// Where the Bulwark holds it from, relative to his origin.
const RIOT_HAND: Vec2 = Vec2::new(0.0, -3.0);
/// Points along the curve, edge to edge.
pub const RIOT_POINTS: usize = 7;
/// Shots this close to the shield are stopped.
pub const RIOT_THICKNESS: f32 = 3.0;
pub const RIOT_COLOR: Color = Color::srgb(0.45, 0.85, 1.0);
/// What it burns down to as its time runs out.
const RIOT_SPENT: Color = Color::srgb(1.0, 0.3, 0.2);
/// Seconds between the arcs shown while a riot shield drinks a Conductor's
/// field: often enough to read as a steady draw, without an effect a frame.
const SIPHON_FX_GAP: f32 = 0.3;

const HACK_COOLDOWN: f32 = 30.0;
/// How far away a Hacker can reach a guard.
const HACK_RANGE: f32 = 140.0;
/// Guards this close to the crosshair are all hacked; a wide net reaches
/// further (see `SkillRanks::hack_radius`).
pub const HACK_RADIUS: f32 = 40.0;
/// Seconds a blackout freezes every guard on the deck, reinforcements
/// included; a deep freeze holds them longer (see `SkillRanks::blackout`).
pub const BLACKOUT_LIFE: f32 = 4.0;
/// Seconds between the pulses of a deep freeze's burn: steady enough to read
/// as a burn, without a hit and an effect on every guard every frame.
const BURN_PULSE: f32 = 0.25;
const BLACKOUT_COOLDOWN: f32 = 40.0;
const BLACKOUT_COLOR: Color = Color::srgb(0.55, 0.85, 1.0);
pub const HACK_COLOR: Color = Color::srgb(0.45, 1.0, 0.55);
/// Seconds a blockade an override raises holds; a deadbolt holds it longer
/// (see `SkillRanks::override_life`).
pub const OVERRIDE_LIFE: f32 = 8.0;
const OVERRIDE_COOLDOWN: f32 = 30.0;
/// How close guards must be to the Hacker to be jammed.
pub const JAM_RADIUS: f32 = 72.0;
/// Odds a jammed guard's attack misses: shots go wide, blows whiff.
pub const JAM_MISS: f32 = 0.35;

/// How close a crewmate must be for the Doctor to patch them up.
pub const HEAL_RADIUS: f32 = 56.0;
/// Hull per second the Doctor restores to each crewmate in reach.
pub const HEAL_RATE: f32 = 4.0;
/// Seconds the ward keeps the crew from harm.
pub const WARD_LIFE: f32 = 4.0;
const WARD_COOLDOWN: f32 = 28.0;
/// How close crewmates must be to share the Doctor's ward.
const WARD_RADIUS: f32 = 80.0;
pub const MEDIC_COLOR: Color = Color::srgb(1.0, 0.45, 0.55);
/// Seconds from planting a leech mine until the next one is ready.
const MINE_COOLDOWN: f32 = 14.0;
/// Seconds a freshly planted leech mine takes to arm.
pub const MINE_ARM: f32 = 0.8;
/// How close a guard must come, past its hurtbox, to set a leech mine off.
pub const MINE_TRIGGER: f32 = 28.0;
/// How far a leech mine's blast reaches, past each guard's hurtbox.
pub const MINE_RADIUS: f32 = 52.0;
/// Damage at the middle of a leech mine's blast, halving toward its edge.
pub const MINE_DAMAGE: f32 = 110.0;
/// The share of it a boss takes: built to stop a guard, not a keeper.
pub const MINE_BOSS_SHARE: f32 = 0.5;
/// How hard a leech mine's blast throws guards outward.
const MINE_KNOCKBACK: f32 = 160.0;
/// Share of a leech mine's damage dealt that heals each pirate in the crew.
pub const MINE_HEAL_SHARE: f32 = 0.4;
/// Live leech mines a Doctor can have down at once: one more replaces the oldest.
pub const MINE_MAX: usize = 3;

pub struct ClassPlugin;

impl Plugin for ClassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LocalLoadout>()
            .init_resource::<Loadouts>()
            .init_resource::<CrewNames>()
            .init_resource::<Blackout>()
            .add_systems(OnExit(GameState::Playing), |mut blackout: ResMut<Blackout>| *blackout = Blackout::default())
            .add_systems(
                Update,
                (
                    use_abilities,
                    run_blackout,
                    run_sentries,
                    run_leech_mines,
                    carry_riot_shields,
                    fire_lasers,
                    support_crew,
                    steal_life,
                )
                    .chain()
                    .after(move_players)
                    .run_if(in_state(GameState::Playing))
                    .run_if(authority),
            );
    }
}

pub struct ClassViewPlugin;

impl Plugin for ClassViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(dress_sentry)
            .add_observer(dress_riot_shield)
            .add_observer(dress_laser)
            .add_systems(Startup, spawn_hack_reticle)
            .add_observer(dress_medic_auras)
            .add_systems(Startup, spawn_ability_hud)
            .add_systems(Update, (draw_sentries, draw_riot_shields, draw_lasers, draw_hack_reticle, draw_medic_auras, heal_motes, update_ability_hud));
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum PirateClass {
    /// Carries a fourth gun, or a laser.
    #[default]
    Gunner,
    /// Drops a sentry gun.
    Engineer,
    /// Carries a bulletproof riot shield.
    Bulwark,
    /// Turns a guard against the station.
    Hacker,
    /// Heals crewmates nearby and wards them against harm.
    Doctor,
}

/// A class ability's timings and look.
pub struct AbilityStats {
    pub cooldown: f32,
    /// Seconds the effect lasts.
    pub life: f32,
    pub color: Color,
}

impl PirateClass {
    pub const ALL: [PirateClass; 5] = [Self::Gunner, Self::Engineer, Self::Bulwark, Self::Hacker, Self::Doctor];

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(raw))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Gunner => "GUNNER",
            Self::Engineer => "ENGINEER",
            Self::Bulwark => "BULWARK",
            Self::Hacker => "HACKER",
            Self::Doctor => "DOCTOR",
        }
    }

    pub fn perk(self) -> &'static str {
        match self {
            Self::Gunner => "Brings the firepower",
            Self::Engineer => "Builds, digs in",
            Self::Bulwark => "Holds the line",
            Self::Hacker => "Turns the station",
            Self::Doctor => "Keeps the crew alive",
        }
    }

    pub fn sprite(self) -> &'static str {
        match self {
            Self::Gunner => "sprites/player.png",
            Self::Engineer => "sprites/player_engineer.png",
            Self::Bulwark => "sprites/player_bulwark.png",
            Self::Hacker => "sprites/player_hacker.png",
            Self::Doctor => "sprites/player_doctor.png",
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::Gunner => GUNNER_COLOR,
            Self::Engineer => SENTRY_COLOR,
            Self::Bulwark => RIOT_COLOR,
            Self::Hacker => HACK_COLOR,
            Self::Doctor => MEDIC_COLOR,
        }
    }
}

impl Passive {
    /// The shield a pirate with this passive starts each run with.
    pub fn shield(self) -> f32 {
        match self {
            Self::Armor => MAX_SHIELD * (1.0 + ARMOR_BONUS),
            _ => MAX_SHIELD,
        }
    }
}

impl Active {
    /// Its timings and look, for the HUD; `None` for one with nothing on Q.
    pub fn stats(self) -> Option<AbilityStats> {
        Some(match self {
            Self::SpareGun => return None,
            Self::Laser => AbilityStats {
                cooldown: LASER_COOLDOWN,
                life: LASER_LIFE,
                color: LASER_COLOR,
            },
            Self::Sentry => AbilityStats {
                cooldown: SENTRY_COOLDOWN,
                life: SENTRY_LIFE,
                color: SENTRY_COLOR,
            },
            Self::RiotShield => AbilityStats {
                // Unused: the shield runs on `Ability::charge` instead.
                cooldown: RIOT_RECHARGE,
                life: RIOT_LIFE,
                color: RIOT_COLOR,
            },
            Self::Hack => AbilityStats {
                cooldown: HACK_COOLDOWN,
                // A hacked guard stays the crew's for good: nothing to time.
                life: 0.0,
                color: HACK_COLOR,
            },
            Self::Blackout => AbilityStats {
                cooldown: BLACKOUT_COOLDOWN,
                life: BLACKOUT_LIFE,
                color: BLACKOUT_COLOR,
            },
            Self::Override => AbilityStats {
                cooldown: OVERRIDE_COOLDOWN,
                life: OVERRIDE_LIFE,
                color: BLOCKADE_COLOR,
            },
            Self::Ward => AbilityStats {
                cooldown: WARD_COOLDOWN,
                life: WARD_LIFE,
                color: MEDIC_COLOR,
            },
            Self::LeechMine => AbilityStats {
                cooldown: MINE_COOLDOWN,
                // A mine waits for a guard however long it takes: nothing to time.
                life: 0.0,
                color: MEDIC_COLOR,
            },
        })
    }

    /// `stats`, for a pirate with `ranks` in their class's tree: a deep freeze
    /// makes a blackout last longer, and a focus lens a laser.
    pub fn stats_with(self, ranks: &SkillRanks) -> Option<AbilityStats> {
        let mut stats = self.stats()?;
        match self {
            Self::Blackout => stats.life = ranks.blackout().life,
            Self::Laser => stats.life = ranks.laser().life,
            Self::Override => stats.life = ranks.override_life(),
            _ => {}
        }
        Some(stats)
    }
}

/// A class, its picks of passive and active ability, and the guns it carries
/// in slot order.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Loadout {
    pub class: PirateClass,
    pub passive: Passive,
    /// Always set once sanitized; optional for loadouts from older versions.
    pub active: Option<Active>,
    pub guns: Vec<GunKind>,
    /// The display name its player chose; empty for none (see `crew_label`).
    pub name: String,
    /// The ranks bought in its class's skill tree. Not saved with the
    /// loadout: filled in from this machine's `Progress`.
    #[serde(default)]
    pub skills: SkillRanks,
}

/// How long a display name can be.
pub const NAME_LEN: usize = 12;

/// Whether `c` can be part of a display name: what the game's font can draw.
pub fn name_allows(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')
}

/// A display name as the game keeps it, whatever was typed or sent: only
/// allowed characters, no spaces around it, and no more than `NAME_LEN` long.
pub fn clean_name(raw: &str) -> String {
    let allowed: String = raw.chars().filter(|c| name_allows(*c)).collect();
    allowed.trim().chars().take(NAME_LEN).collect::<String>().trim_end().to_string()
}

/// What to call the pirate in `slot`: their display name, or `P1`, `P2`... if
/// they chose none.
pub fn crew_label(name: &str, slot: usize) -> String {
    if name.is_empty() { format!("P{}", slot + 1) } else { name.to_string() }
}

impl Loadout {
    /// The class with its slots filled from a sensible default list.
    pub fn new(class: PirateClass) -> Self {
        const DEFAULT: [GunKind; 4] = [
            GunKind::BlasterPistol,
            GunKind::PulseRifle,
            GunKind::ScatterCannon,
            GunKind::RailLance,
        ];
        let mut loadout = Self {
            class,
            passive: Self::default_passive(class),
            active: class.actives().next(),
            guns: DEFAULT.to_vec(),
            name: String::new(),
            skills: SkillRanks::default(),
        };
        loadout.guns.truncate(loadout.slots());
        loadout
    }

    /// How many guns it can carry.
    pub fn slots(&self) -> usize {
        if self.active == Some(Active::SpareGun) { BASE_SLOTS + 1 } else { BASE_SLOTS }
    }

    fn default_passive(class: PirateClass) -> Passive {
        class.passives().next().expect("every class has a passive")
    }

    pub fn is_full(&self) -> bool {
        self.guns.len() >= self.slots()
    }

    /// Switches class, dropping guns from the end that no longer fit, and
    /// taking the new class's default abilities.
    pub fn set_class(&mut self, class: PirateClass) {
        if class != self.class {
            self.class = class;
            self.passive = Self::default_passive(class);
            self.active = class.actives().next();
        }
        self.guns.truncate(self.slots());
    }

    /// Picks the active ability, dropping guns from the end that no longer fit.
    pub fn set_active(&mut self, active: Active) {
        self.active = Some(active);
        self.guns.truncate(self.slots());
    }

    /// Equips `gun` in the next free slot, or unequips it. Returns false if
    /// there was no room.
    pub fn toggle(&mut self, gun: GunKind) -> bool {
        if let Some(i) = self.guns.iter().position(|&g| g == gun) {
            self.guns.remove(i);
        } else if self.is_full() {
            return false;
        } else {
            self.guns.push(gun);
        }
        true
    }

    /// Makes a loadout from another machine legal: abilities of its own class,
    /// no repeated guns, no more guns than slots, at least one gun, and a
    /// clean name.
    pub fn sanitized(mut self) -> Self {
        self.name = clean_name(&self.name);
        self.skills = self.skills.sanitized(self.class);
        if self.passive.class() != self.class {
            self.passive = Self::default_passive(self.class);
        }
        if self.active.is_none_or(|a| a.class() != self.class) {
            self.active = self.class.actives().next();
        }
        let mut seen = Vec::new();
        self.guns.retain(|g| {
            let fresh = !seen.contains(g);
            seen.push(*g);
            fresh
        });
        self.guns.truncate(self.slots());
        if self.guns.is_empty() {
            self.guns.push(GunKind::BlasterPistol);
        }
        self
    }
}

impl Loadout {
    /// Where this machine's pick is remembered between launches.
    fn path() -> Option<PathBuf> {
        config_file("loadout.txt")
    }

    /// The pick saved by `save`, if there is a readable one.
    pub fn load() -> Option<Self> {
        Self::parse(&fs::read_to_string(Self::path()?).ok()?)
    }

    /// Reads back what `to_text` wrote, or an older version's shorter file.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let class = PirateClass::parse(lines.next()?.trim())?;
        let guns = lines
            .next()?
            .split(',')
            .map(|name| GunKind::ALL.into_iter().find(|g| format!("{g:?}") == name.trim()))
            .collect::<Option<Vec<_>>>()?;
        // Abilities and names came later; older files go without, and get the
        // defaults.
        let mut loadout = Self { guns, ..Self::new(class) };
        if let Some(passive) = lines.next().and_then(Passive::parse) {
            loadout.passive = passive;
        }
        if let Some(active) = lines.next().and_then(Active::parse) {
            loadout.active = Some(active);
        }
        if let Some(name) = lines.next() {
            loadout.name = name.to_string();
        }
        Some(loadout.sanitized())
    }

    /// Remembers this pick for the next launch. Failing to is harmless.
    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Err(error) = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(&path, self.to_text())) {
            warn!("couldn't save the loadout to {}: {error}", path.display());
        }
    }

    /// One line each: class, guns, passive, active and name.
    fn to_text(&self) -> String {
        let guns: Vec<String> = self.guns.iter().map(|g| format!("{g:?}")).collect();
        let active = self.active.map_or("-".to_string(), |a| format!("{a:?}"));
        format!("{}\n{}\n{:?}\n{active}\n{}\n", self.class.name(), guns.join(","), self.passive, self.name)
    }
}

impl Default for Loadout {
    fn default() -> Self {
        Self::new(PirateClass::default())
    }
}

/// This machine's pick from the menu; sent to the host on joining.
#[derive(Resource, Default)]
pub struct LocalLoadout(pub Loadout);

/// Host-side: what each pirate chose, by `Player::owner`. Pirates not listed
/// (the host's own) use `LocalLoadout`.
#[derive(Resource, Default)]
pub struct Loadouts(pub HashMap<u64, Loadout>);

impl Loadouts {
    pub fn get<'a>(&'a self, owner: u64, local: &'a LocalLoadout) -> &'a Loadout {
        self.0.get(&owner).unwrap_or(&local.0)
    }
}

/// Host-side: the name each client goes by, by `NetworkId`. Apart from
/// `Loadouts` because a joiner whose class is taken has no loadout stored yet,
/// and the crew should still see their name.
#[derive(Resource, Default)]
pub struct CrewNames(pub HashMap<u64, String>);

/// What the crew's passives are doing for a pirate right now, worked out by
/// the host and shared so every HUD can show it.
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Boons {
    /// A Doctor is patching up their hull.
    pub healing: bool,
    /// A Bulwark is close: their shots hit `RALLY_BOOST` harder.
    pub rallied: bool,
    /// A Gunner is in the crew: their shots cost no ammo `SUPPLY_CHANCE` of the time.
    pub supplied: bool,
    /// A Doctor with lifesteal is in the crew: their hits on guards heal them
    /// `LIFESTEAL_SHARE` of the damage dealt `LIFESTEAL_CHANCE` of the time.
    pub leeching: bool,
    /// An Engineer with overclock is in the crew: their ability and dash
    /// recharge, their shield refills and their sentry fires `OVERCLOCK_CUT`
    /// sooner (see `cooldown_rate`).
    pub overclocked: bool,
    /// For a Doctor, Bulwark, Gunner or overclocking Engineer: how many
    /// crewmates their passive reaches.
    pub aura: u8,
    /// For a Hacker: how many guards they're jamming.
    pub jamming: u8,
    /// Heard a hacked Herald's war cry: hits `WAR_CRY_POWER` harder for the
    /// rest of the run.
    pub empowered: bool,
    /// Inside a hacked Conductor's field: their shield comes back `ARC_CHARGE`
    /// times as fast (see `shield_rate`).
    pub charged: bool,
}

impl Boons {
    /// What their guns' damage is multiplied by.
    pub fn damage(self) -> f32 {
        let rally = if self.rallied { 1.0 + RALLY_BOOST } else { 1.0 };
        let cry = if self.empowered { WAR_CRY_POWER } else { 1.0 };
        rally * cry
    }

    /// How many seconds of cooldown their ability and dash shed each second.
    pub fn cooldown_rate(self) -> f32 {
        if self.overclocked { 1.0 / (1.0 - OVERCLOCK_CUT) } else { 1.0 }
    }

    /// How many seconds of shield recharge pass each second.
    pub fn shield_rate(self) -> f32 {
        self.cooldown_rate() * if self.charged { ARC_CHARGE } else { 1.0 }
    }
}

/// The effects on a pirate, as short HUD labels in their colours.
pub fn effects(health: &Health, boons: &Boons) -> Vec<(String, Color)> {
    let mut effects = Vec::new();
    if health.warded > 0.0 && !health.is_dead() {
        effects.push((format!("WARDED {:.0}s", health.warded.ceil()), MEDIC_COLOR));
    }
    if health.bubble > 0.0 && !health.is_dead() {
        effects.push((format!("BUBBLE {:.0}", health.bubble.ceil()), RIOT_COLOR));
    }
    if boons.healing {
        effects.push(("HEALING".into(), MEDIC_COLOR));
    }
    if boons.rallied {
        effects.push((format!("+{:.0}% DMG", RALLY_BOOST * 100.0), RIOT_COLOR));
    }
    if boons.supplied {
        effects.push((format!("SUPPLIED {:.0}%", SUPPLY_CHANCE * 100.0), GUNNER_COLOR));
    }
    if boons.leeching {
        effects.push((format!("LIFESTEAL {:.0}%", LIFESTEAL_CHANCE * 100.0), MEDIC_COLOR));
    }
    if boons.overclocked {
        effects.push((format!("OVERCLOCK -{:.0}% CD", OVERCLOCK_CUT * 100.0), SENTRY_COLOR));
    }
    if boons.empowered {
        effects.push((format!("WAR CRY +{:.0}%", (WAR_CRY_POWER - 1.0) * 100.0), EMPOWERED_COLOR));
    }
    if boons.charged {
        effects.push((format!("SHIELD CHARGE x{ARC_CHARGE:.0}"), HACK_COLOR));
    }
    effects
}

/// How a crewmate's ability stands, as a short HUD tag, and whether it's
/// ready to use; `None` for one with nothing on Q.
pub fn ability_status(active: Active, ability: &Ability, boons: &Boons) -> Option<(String, bool)> {
    active.stats()?;
    Some(if ability.active > 0.0 {
        (format!("ACTIVE {:.0}s", ability.active.ceil()), false)
    } else if active == Active::RiotShield {
        if ability.charge < RIOT_MIN_CHARGE { ("CHARGING".into(), false) } else { ("READY".into(), true) }
    } else if ability.cooldown > 0.0 {
        (format!("{:.0}s", (ability.cooldown / boons.cooldown_rate()).ceil()), false)
    } else {
        ("READY".into(), true)
    })
}

/// How a pirate's own passive is doing, as a short HUD tag: its strength, or
/// how many crewmates or guards it's reaching right now (`None` if nobody).
pub fn passive_tag(passive: Passive, boons: &Boons) -> Option<String> {
    match passive {
        Passive::Armor => Some(format!("+{:.0}% SHIELD", ARMOR_BONUS * 100.0)),
        Passive::Ricochet => Some(format!("{:.0}% BOUNCE", RICOCHET_CHANCE * 100.0)),
        Passive::Jamming => (boons.jamming > 0).then(|| format!("JAMMING {}", boons.jamming)),
        _ if boons.aura == 1 => Some("REACHING 1 CREW".into()),
        _ => (boons.aura > 1).then(|| format!("REACHING {} CREW", boons.aura)),
    }
}

/// A pirate's class ability, ready when `cooldown` reaches zero.
#[derive(Component, Serialize, Deserialize, Clone)]
pub struct Ability {
    pub cooldown: f32,
    /// Seconds left on the effect last used.
    pub active: f32,
    /// A Bulwark's riot shield charge, in seconds of shield.
    pub charge: f32,
    /// Seconds before raising a Bulwark's riot shield throws a bastion again.
    /// Sped up by overclock like `cooldown`.
    pub bastion: f32,
}

impl Default for Ability {
    fn default() -> Self {
        Self { cooldown: 0.0, active: 0.0, charge: RIOT_LIFE, bastion: 0.0 }
    }
}

/// A Bulwark's riot shield, held out in front of them wherever they aim. Stops
/// every shot, from either side, until it times out; with a mirror plate it
/// throws the station's back (see `combat`).
#[derive(Component, Serialize, Deserialize, Clone)]
pub struct RiotShield {
    pub owner: u64,
    pub left: f32,
    /// Which way it faces: the Bulwark's aim.
    pub facing: Vec2,
    /// Drinking a Conductor's field through a charge siphon right now.
    pub siphoning: bool,
}

impl RiotShield {
    /// The shield's curve in the world, edge to edge, given where it's held.
    pub fn outline(&self, center: Vec2) -> [Vec2; RIOT_POINTS] {
        riot_curve().map(|p| center + self.facing * p.x + self.facing.perp() * p.y)
    }
}

/// The shield's curve relative to where it's held: `x` outward, `y` across.
fn riot_curve() -> [Vec2; RIOT_POINTS] {
    std::array::from_fn(|i| {
        let t = i as f32 / (RIOT_POINTS - 1) as f32 * 2.0 - 1.0;
        Vec2::new(RIOT_BULGE * (1.0 - t * t), t * RIOT_HALF)
    })
}

/// Host-side: the blackout running, if any. Every guard on the deck but the
/// crew's, even those arriving after it started, stays frozen until it runs
/// out, and with a deep freeze burns while it lasts (see `run_blackout`).
#[derive(Resource, Default)]
struct Blackout {
    /// Seconds left; none is running at zero.
    left: f32,
    /// Damage a second it deals each guard it freezes; 0 for no burn.
    dps: f32,
    /// `Player::owner` of the Hacker who cast it last, credited with the burn's
    /// damage and kills.
    owner: u64,
    /// Seconds since the burn last pulsed.
    since_pulse: f32,
}

impl Blackout {
    /// A Hacker with `stats` casts one. Cast while another runs, it keeps the
    /// longer time and the stronger burn, and the burn goes to the new caster's
    /// name.
    fn cast(&mut self, owner: u64, stats: BlackoutStats) {
        if self.left <= 0.0 {
            *self = Self::default();
        }
        self.left = self.left.max(stats.life);
        self.dps = self.dps.max(stats.dps);
        self.owner = owner;
    }
}

/// The ring around a Hacker's crosshair while they aim a hack: who a click
/// would hack.
#[derive(Component, Default)]
struct HackReticle {
    /// Seconds left showing.
    left: f32,
    /// How bright it flashed: brighter if the crosshair was in reach.
    alpha: f32,
}

/// Seconds the hack ring shows after Q.
const HACK_FLASH: f32 = 0.6;

/// A Gunner's laser: a beam from their gun along their aim, thrown about by its
/// kick, that burns through every guard in it until a wall stops it.
#[derive(Component, Serialize, Deserialize, Clone)]
pub struct Laser {
    pub owner: u64,
    /// Seconds left firing.
    pub left: f32,
    /// Where the beam points, kick and all.
    pub dir: Vec2,
    /// How far it reaches before a wall stops it.
    pub length: f32,
    /// Seconds it's been firing, to drive the kick.
    age: f32,
}

/// The beam's bright core or its soft glow, stretched along the laser.
#[derive(Component)]
struct LaserPart {
    glow: bool,
}

/// The flare where the beam hits.
#[derive(Component)]
struct LaserImpact;

/// A Doctor's leech mine, planted on the floor. Once armed, the first hostile
/// guard or boss to come within `MINE_TRIGGER` sets it off: it blasts every
/// hostile in `MINE_RADIUS` and heals the whole crew, the Doctor included, a
/// share of the damage it dealt.
#[derive(Component, Serialize, Deserialize, Clone)]
pub struct LeechMine {
    /// `Player::owner` of the Doctor who planted it.
    pub owner: u64,
    /// Seconds left before it's armed; armed at zero.
    pub arm: f32,
}

/// Host only: when a leech mine was planted, so a Doctor's oldest goes first.
#[derive(Component)]
struct PlantedAt(f32);

/// An Engineer's sentry gun. Shoots the closest enemy it can see until its time
/// runs out or it's destroyed.
#[derive(Component, Serialize, Deserialize, Clone)]
pub struct Sentry {
    /// `Player::owner` of the Engineer who dropped it.
    pub owner: u64,
    /// Seconds left before it shuts down.
    pub left: f32,
    pub aim: Vec2,
    reload: f32,
}

#[derive(Component)]
struct SentryHead;

/// A piece of a riot shield's curve: the bright core, or its soft glow.
#[derive(Component)]
struct RiotPart {
    glow: bool,
}

/// Time-left bar over a sentry: the backing, or the fill when `fill` is set.
#[derive(Component)]
struct SentryBar {
    fill: bool,
}

/// How far a Doctor's healing or a Hacker's jamming reaches, drawn faintly on
/// the floor around them.
#[derive(Component)]
struct ClassAura;

/// The bubble around a warded pirate.
#[derive(Component)]
struct WardBubble;

/// A little "+" drifting up off a pirate being patched up.
#[derive(Component)]
struct HealMote {
    age: f32,
}

#[derive(Component)]
struct AbilityPanel;

#[derive(Component)]
struct AbilityLabel;

#[derive(Component)]
struct AbilityFill;

#[derive(Component)]
struct AbilityText;

/// The ability's key cap, lit in its colour while it's ready.
#[derive(Component)]
struct AbilityKey;

#[derive(Component)]
struct AbilityKeyText;

fn can_act(player: &Player, health: &Health) -> bool {
    player.status == PirateStatus::Active && !health.is_dead()
}

fn use_abilities(
    mut commands: Commands,
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut blackout: ResMut<Blackout>,
    mut players: Query<(&Player, &mut Health, &Controls, &Transform, &Aim, &mut Ability, &Boons, &SkillRanks, Option<&Perks>)>,
    sentries: Query<(Entity, &Sentry, &Transform), Without<Player>>,
    riot_shields: Query<(Entity, &RiotShield)>,
    mines: Query<(Entity, &LeechMine, &PlantedAt)>,
    lasers: Query<&Laser>,
    mut enemies: Query<(&mut Enemy, &Transform, &Health), Without<Player>>,
    mut blockades: Query<(Entity, &mut Blockade, &Transform), Without<Player>>,
) {
    let dt = time.delta_secs();
    // Where Doctors raised a ward this frame; the crew around them is warded below.
    let mut wards = Vec::new();
    // Which Bulwarks threw a bastion this frame, from where and how strong;
    // the crewmates around them are bubbled below.
    let mut bastions = Vec::new();
    for (player, health, controls, transform, aim, mut ability, boons, ranks, perks) in &mut players {
        let health = &*health;
        // Overclock speeds up the recharge, not the effect, and so does a
        // Recharge that lasts the run (a survival lucky box's).
        let lasting = perks.is_some_and(|p| p.lasting(PerkKind::Recharge));
        let rate = boons.cooldown_rate() * if lasting { RECHARGE_RATE } else { 1.0 };
        // Only ticked while running, so a ready ability isn't resent every frame.
        if ability.cooldown > 0.0 {
            ability.cooldown = (ability.cooldown - dt * rate).max(0.0);
        }
        if ability.bastion > 0.0 {
            ability.bastion = (ability.bastion - dt * rate).max(0.0);
        }
        if ability.active > 0.0 {
            ability.active = (ability.active - dt).max(0.0);
        }
        let Some(active) = player.active else { continue };
        let Some(stats) = active.stats_with(ranks) else { continue };
        let pos = transform.translation.truncate();

        // The riot shield toggles, running on its charge rather than a cooldown.
        if active == Active::RiotShield {
            let raised = riot_shields.iter().find(|(_, s)| s.owner == player.owner).map(|(e, _)| e);
            if raised.is_none() && ability.charge < RIOT_LIFE {
                ability.charge = (ability.charge + dt * rate * RIOT_LIFE / RIOT_RECHARGE).min(RIOT_LIFE);
            }
            if !controls.ability || !can_act(player, health) {
                continue;
            }
            match raised {
                // Lowered: whatever charge is left stays for next time.
                Some(entity) => {
                    commands.entity(entity).despawn();
                }
                None if ability.charge >= RIOT_MIN_CHARGE => {
                    let shield = RiotShield { owner: player.owner, left: ability.charge, facing: aim.dir, siphoning: false };
                    let transform = riot_transform(pos, aim.dir);
                    fx(&mut commands, FxKind::Burst, transform.translation.truncate(), 0.0, RIOT_COLOR);
                    commands.spawn((Level, Replicated, shield, transform));
                    if let Some(bastion) = ranks.bastion()
                        && ability.bastion <= 0.0
                    {
                        bastions.push((player.owner, pos, bastion));
                    }
                }
                None => fx(&mut commands, FxKind::Spark, pos + aim.dir * RIOT_REACH, 0.0, RIOT_SPENT),
            }
            continue;
        }

        // Standing by their own sentry, the Engineer packs it up instead, and
        // the time it had left comes back as a shorter cooldown.
        if active == Active::Sentry && controls.ability && can_act(player, health) {
            let nearby = sentries.iter().find(|(_, s, t)| {
                s.owner == player.owner && t.translation.truncate().distance(pos) <= SENTRY_PICKUP
            });
            if let Some((entity, sentry, t)) = nearby {
                let refund = SENTRY_REFUND * (sentry.left / SENTRY_LIFE).clamp(0.0, 1.0) * SENTRY_COOLDOWN;
                ability.cooldown = (ability.cooldown - refund).max(0.0);
                ability.active = 0.0;
                fx(&mut commands, FxKind::Burst, t.translation.truncate(), 0.0, SENTRY_COLOR);
                commands.entity(entity).despawn();
                continue;
            }
        }

        if !controls.ability || ability.cooldown > 0.0 || !can_act(player, health) {
            continue;
        }
        match active {
            // Handled above, or nothing on Q.
            Active::RiotShield | Active::SpareGun => {}
            Active::LeechMine => {
                // A few down at once: one more takes up the oldest.
                let mut own: Vec<(Entity, f32)> = mines
                    .iter()
                    .filter(|(_, m, _)| m.owner == player.owner)
                    .map(|(e, _, at)| (e, at.0))
                    .collect();
                if own.len() >= MINE_MAX {
                    own.sort_by(|a, b| a.1.total_cmp(&b.1));
                    for &(entity, _) in &own[..=own.len() - MINE_MAX] {
                        commands.entity(entity).despawn();
                    }
                }
                commands.spawn((
                    Level,
                    Replicated,
                    LeechMine { owner: player.owner, arm: MINE_ARM },
                    PlantedAt(time.elapsed_secs()),
                    // On the floor, under everyone's feet.
                    Transform::from_translation(pos.extend(1.5)),
                ));
                fx(&mut commands, FxKind::Burst, pos, 0.0, MEDIC_COLOR);
            }
            Active::Laser => {
                // A feedback loop can keep a beam firing past its cooldown:
                // one at a time.
                if lasers.iter().any(|l| l.owner == player.owner) {
                    continue;
                }
                let laser = Laser { owner: player.owner, left: stats.life, dir: aim.dir, length: 0.0, age: 0.0 };
                let from = muzzle(pos, aim.dir);
                fx(&mut commands, FxKind::Burst, from, 0.0, LASER_COLOR);
                commands.spawn((Level, Replicated, laser, laser_transform(from, aim.dir)));
            }
            Active::Ward => {
                wards.push(pos);
                fx(&mut commands, FxKind::Burst, pos, 0.0, MEDIC_COLOR);
            }
            Active::Sentry => {
                // One sentry each: a new one replaces the old.
                for (entity, sentry, _) in &sentries {
                    if sentry.owner == player.owner {
                        commands.entity(entity).despawn();
                    }
                }
                let ahead = pos + aim.dir * 10.0;
                let spot = if grid.is_solid_at(ahead) { pos } else { ahead };
                commands.spawn((
                    Level,
                    Replicated,
                    Sentry {
                        owner: player.owner,
                        left: SENTRY_LIFE,
                        aim: aim.dir,
                        reload: 0.5,
                    },
                    Team::Player,
                    Health::new(SENTRY_HEALTH, 0.0),
                    Hurtbox(6.0),
                    Transform::from_translation(spot.extend(9.0)),
                ));
                fx(&mut commands, FxKind::Burst, spot, 0.0, SENTRY_COLOR);
            }
            Active::Hack => {
                // Every guard the circle round the crosshair touches, as far
                // as their wide net reaches (see `hack_catches`), if the
                // crosshair is in the Hacker's reach at all.
                let radius = ranks.hack_radius();
                let mut hacked = 0;
                let in_reach = hack_in_reach(&grid, pos, aim.target);
                for (mut enemy, t, h) in &mut enemies {
                    let at = t.translation.truncate();
                    let reached = in_reach
                        && !enemy.is_hacked()
                        && !h.is_dead()
                        && hack_catches(&grid, pos, aim.target, radius, at, enemy.kind().hurtbox());
                    if reached {
                        enemy.hack();
                        fx(&mut commands, FxKind::Zap(at), pos, 0.0, HACK_COLOR);
                        fx(&mut commands, FxKind::Burst, at, 0.0, HACK_COLOR);
                        hacked += 1;
                    }
                }
                if hacked == 0 {
                    // Nothing to hack: a fizzle, and the ability stays ready.
                    fx(&mut commands, FxKind::Spark, aim.target, 0.0, HACK_COLOR.with_alpha(0.5));
                    continue;
                }
            }
            Active::Override => {
                // The blockade nearest the crosshair, in the Hacker's reach,
                // raised (or the acid sprayer started) for free, or kept up
                // longer if it's up already.
                let spots = blockades.iter().map(|(e, _, t)| (e, t.translation.truncate()));
                let Some(target) = kiosk::override_target(pos, aim.target, spots) else {
                    // Nothing to override: a fizzle, and the ability stays ready.
                    fx(&mut commands, FxKind::Spark, aim.target, 0.0, BLOCKADE_COLOR.with_alpha(0.5));
                    continue;
                };
                let Ok((entity, mut blockade, t)) = blockades.get_mut(target) else { continue };
                let at = t.translation.truncate();
                kiosk::raise(&mut commands, entity, &mut blockade, ranks.override_life(), player.owner);
                fx(&mut commands, FxKind::Zap(at), pos, 0.0, blockade.color());
                fx(&mut commands, FxKind::Burst, at, 0.0, blockade.color());
            }
            Active::Blackout => {
                blackout.cast(player.owner, ranks.blackout());
                fx(&mut commands, FxKind::Burst, pos, 0.0, BLACKOUT_COLOR);
                for (_, t, h) in &enemies {
                    if !h.is_dead() {
                        fx(&mut commands, FxKind::Spark, t.translation.truncate(), 0.0, BLACKOUT_COLOR);
                    }
                }
            }
        }
        ability.cooldown = stats.cooldown;
        // Ranked, so a deep freeze's longer blackout shows its whole time.
        ability.active = stats.life;
    }

    if wards.is_empty() && bastions.is_empty() {
        return;
    }
    // How many crewmates each bastion bubbled: one that reached nobody isn't spent.
    let mut bubbled = vec![0; bastions.len()];
    for (player, mut health, _, transform, ..) in &mut players {
        if !can_act(player, &health) {
            continue;
        }
        let pos = transform.translation.truncate();
        let covered = wards
            .iter()
            .any(|&at| at.distance(pos) <= WARD_RADIUS && grid.line_of_sight(at, pos));
        if covered {
            health.warded = WARD_LIFE;
            fx(&mut commands, FxKind::Burst, pos, 0.0, MEDIC_COLOR);
        }
        // A bastion bubbles everyone near its Bulwark but the Bulwark, who has
        // the shield. Only marked changed if a bubble went up, so a crewmate
        // with a stronger one isn't resent for nothing.
        for (i, &(owner, at, stats)) in bastions.iter().enumerate() {
            let reached = owner != player.owner && at.distance(pos) <= stats.radius && grid.line_of_sight(at, pos);
            if reached && health.bypass_change_detection().give_bubble(stats.strength, stats.life) {
                health.set_changed();
                bubbled[i] += 1;
                fx(&mut commands, FxKind::Burst, pos, 0.0, RIOT_COLOR);
            }
        }
    }
    for (player, _, _, _, _, mut ability, ..) in &mut players {
        if let Some(i) = bastions.iter().position(|(owner, ..)| *owner == player.owner)
            && bubbled[i] > 0
        {
            ability.bastion = bastions[i].2.cooldown;
        }
    }
}

/// Each Doctor patches up the crewmates around them, a little at a time, each
/// Bulwark rallies themselves and the crewmates around them to hit harder, and
/// a Gunner keeps the whole crew, near or far and themselves included,
/// supplied, so their shots sometimes cost no ammo. A Doctor with lifesteal
/// reaches the whole crew the same way, so their hits sometimes heal them (see
/// `steal_life`), and an Engineer with overclock speeds every crew ability's
/// recharge, theirs included, wherever they are. Field medic alone doesn't help its Doctor: it needs a crew. Records who's getting what in everyone's `Boons`.
fn support_crew(
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut players: Query<(&Player, &mut Health, &Transform, &mut Boons)>,
) {
    let supporters: Vec<(u64, Passive, Vec2)> = players
        .iter()
        .filter(|(p, h, ..)| matches!(p.passive, Passive::Healing | Passive::Rally | Passive::Supply | Passive::Lifesteal | Passive::Overclock) && can_act(p, h))
        .map(|(p, _, t, _)| (p.owner, p.passive, t.translation.truncate()))
        .collect();
    // Who each supporter reaches, by index into `supporters`.
    let mut reached = vec![0u8; supporters.len()];
    let dt = time.delta_secs();
    for (player, mut health, transform, mut boons) in &mut players {
        let pos = transform.translation.truncate();
        let mut medics = 0;
        let mut rallied = false;
        let mut supplied = false;
        let mut leeching = false;
        let mut overclocked = false;
        if can_act(player, &health) {
            for (i, &(owner, passive, at)) in supporters.iter().enumerate() {
                let own = owner == player.owner;
                // Only field medic leaves out the Doctor themselves.
                if own && passive == Passive::Healing {
                    continue;
                }
                let radius = match passive {
                    Passive::Healing => Some(HEAL_RADIUS),
                    Passive::Rally => Some(RALLY_RADIUS),
                    // Supply, lifesteal and overclock reach everyone.
                    _ => None,
                };
                if radius.is_some_and(|r| at.distance(pos) > r || !grid.line_of_sight(at, pos)) {
                    continue;
                }
                if !own {
                    reached[i] += 1;
                }
                match passive {
                    Passive::Healing => medics += 1,
                    Passive::Rally => rallied = true,
                    Passive::Lifesteal => leeching = true,
                    Passive::Overclock => overclocked = true,
                    _ => supplied = true,
                }
            }
        }
        // Two Doctors heal twice as fast.
        let healing = medics > 0 && health.current < health.max;
        if healing {
            health.heal(HEAL_RATE * medics as f32 * dt);
        }
        let current = Boons { healing, rallied, supplied, leeching, overclocked, ..*boons };
        boons.set_if_neq(current);
    }
    for (player, _, _, mut boons) in &mut players {
        let aura = supporters
            .iter()
            .position(|(owner, ..)| *owner == player.owner)
            .map_or(0, |i| reached[i]);
        if boons.aura != aura {
            boons.aura = aura;
        }
    }
}

/// Each crew hit on a guard heals whoever landed it, if a Doctor with lifesteal
/// is in the crew, `LIFESTEAL_SHARE` of the damage dealt `LIFESTEAL_CHANCE` of
/// the time. Hull only. Leech mine blasts don't count: they heal the crew
/// already.
fn steal_life(
    mut hits: MessageReader<CrewHit>,
    mut rng: ResMut<Rng>,
    mut players: Query<(&Player, &mut Health, &Boons)>,
) {
    for hit in hits.read().filter(|hit| hit.drains) {
        let Some((_, mut health, _)) = players
            .iter_mut()
            .find(|(p, h, b)| p.owner == hit.owner && b.leeching && can_act(p, h))
        else {
            continue;
        };
        if rng.unit() < LIFESTEAL_CHANCE {
            health.heal(hit.dealt * LIFESTEAL_SHARE);
        }
    }
}

/// Where a riot shield sits for a Bulwark at `pos` aiming along `facing`.
fn riot_transform(pos: Vec2, facing: Vec2) -> Transform {
    let center = pos + RIOT_HAND + facing * RIOT_REACH;
    // In front of the Bulwark, unless held up and away from the camera.
    let z = if facing.y > 0.4 { 9.7 } else { 10.4 };
    Transform::from_translation(center.extend(z)).with_rotation(Quat::from_rotation_z(facing.to_angle()))
}

/// Keeps each riot shield in its Bulwark's hands, draining their charge, until
/// it runs dry or they fall or leave. A Bulwark with the charge siphon standing
/// in a Conductor's field, the station's or a hacked one's, on the same terms
/// as its jolts (see `enemies`), wins charge back while the shield is up: from
/// the fifth rank it holds steady there, past it it fills.
fn carry_riot_shields(
    mut commands: Commands,
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut players: Query<(&Player, &Health, &Transform, &Aim, &mut Ability, &SkillRanks)>,
    mut shields: Query<(Entity, &mut RiotShield, &mut Transform), Without<Player>>,
    conductors: Query<(&Enemy, &Transform), (Without<Player>, Without<RiotShield>)>,
) {
    let dt = time.delta_secs();
    let fields: Vec<Vec2> = conductors
        .iter()
        .filter(|(enemy, _)| enemy.look().arcing())
        .map(|(_, transform)| transform.translation.truncate())
        .collect();
    // Whether this frame crosses into the next `SIPHON_FX_GAP`: time to show
    // each siphoning shield's arc again.
    let now = time.elapsed_secs();
    let show_arc = (now / SIPHON_FX_GAP).floor() != ((now - dt) / SIPHON_FX_GAP).floor();
    for (entity, mut shield, mut transform) in &mut shields {
        let holder = players
            .iter_mut()
            .find(|(p, h, ..)| p.owner == shield.owner && can_act(p, h));
        let Some((_, _, holder, aim, mut ability, ranks)) = holder else {
            commands.entity(entity).despawn();
            continue;
        };
        let at = holder.translation.truncate();
        // The nearest field the Bulwark stands in, if they can drink it.
        let siphon = ranks.siphon().and_then(|rate| {
            let fields = fields.iter().copied().filter(|f| f.distance(at) <= ARC_RADIUS && grid.line_of_sight(*f, at));
            fields.min_by(|a, b| a.distance(at).total_cmp(&b.distance(at))).map(|from| (rate, from))
        });
        let gain = siphon.map_or(0.0, |(rate, _)| rate * dt);
        ability.charge = (ability.charge - dt + gain).clamp(0.0, RIOT_LIFE);
        shield.left = ability.charge;
        if shield.siphoning != siphon.is_some() {
            shield.siphoning = siphon.is_some();
        }
        if ability.charge <= 0.0 {
            fx(&mut commands, FxKind::Burst, transform.translation.truncate(), 0.0, RIOT_SPENT);
            commands.entity(entity).despawn();
            continue;
        }
        if shield.facing != aim.dir {
            shield.facing = aim.dir;
        }
        let held = riot_transform(at, aim.dir);
        if *transform != held {
            *transform = held;
        }
        // The field's arc, drawn into the shield.
        if let Some((_, from)) = siphon
            && show_arc
        {
            fx(&mut commands, FxKind::Zap(held.translation.truncate()), from, 0.0, RIOT_COLOR);
        }
    }
}

/// Keeps every guard on the deck frozen while a blackout lasts, except those
/// fighting for the crew. A deep freeze's blackout also burns each living guard
/// it holds, every `BURN_PULSE`, the damage and kills to its Hacker's name.
fn run_blackout(
    mut commands: Commands,
    time: Res<Time>,
    mut blackout: ResMut<Blackout>,
    mut crew_hits: MessageWriter<CrewHit>,
    mut enemies: Query<(&mut Enemy, &mut Health, &Transform)>,
) {
    if blackout.left <= 0.0 {
        return;
    }
    let dt = time.delta_secs();
    // Whether the burn pulses this frame. Without one, no guard's health is touched.
    let mut pulse = false;
    if blackout.dps > 0.0 {
        blackout.since_pulse += dt;
        if blackout.since_pulse >= BURN_PULSE {
            blackout.since_pulse -= BURN_PULSE;
            pulse = true;
        }
    }
    let (damage, owner) = (blackout.dps * BURN_PULSE, blackout.owner);
    for (mut enemy, mut health, transform) in &mut enemies {
        if enemy.is_hacked() {
            continue;
        }
        enemy.stun(blackout.left);
        if pulse
            && !health.is_dead()
            && let Some(dealt) = health.jolt(damage)
        {
            crew_hits.write(CrewHit { owner, dealt, killed: health.is_dead(), drains: false });
            fx(&mut commands, FxKind::Spark, transform.translation.truncate(), 0.0, BLACKOUT_COLOR);
        }
    }
    blackout.left = (blackout.left - dt).max(0.0);
}

/// A laser fired from `from` along `dir`.
fn laser_transform(from: Vec2, dir: Vec2) -> Transform {
    Transform::from_translation(from.extend(12.0)).with_rotation(Quat::from_rotation_z(dir.to_angle()))
}

/// Swings each laser with its Gunner's aim, shaken by its kick (steadied by a
/// focus lens), and burns every guard in the beam, until its time runs out or
/// its Gunner falls or leaves. With a feedback loop, every guard it kills
/// keeps it firing longer and shortens its cooldown.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn fire_lasers(
    mut commands: Commands,
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut rng: ResMut<Rng>,
    mut noise: ResMut<Noise>,
    mut alarm: ResMut<Alarm>,
    mut crew_hits: MessageWriter<CrewHit>,
    mut players: Query<(&Player, &Health, &Transform, &Aim, &Boons, &Rewards, &SkillRanks, &mut Ability)>,
    mut lasers: Query<(Entity, &mut Laser, &mut Transform), Without<Player>>,
    mut enemies: Query<(&Transform, &mut Health, &Hurtbox, &mut Knockback, &Team), (Or<(With<Enemy>, With<Keeper>)>, Without<Player>, Without<Laser>)>,
) {
    let dt = time.delta_secs();
    for (entity, mut laser, mut transform) in &mut lasers {
        let holder = players.iter_mut().find(|(p, h, ..)| p.owner == laser.owner && can_act(p, h));
        laser.left -= dt;
        laser.age += dt;
        let Some((_, _, holder, aim, boons, rewards, ranks, mut ability)) = holder.filter(|_| laser.left > 0.0) else {
            fx(&mut commands, FxKind::Burst, transform.translation.truncate(), 0.0, LASER_COLOR);
            commands.entity(entity).despawn();
            continue;
        };

        // The kick: a shudder that never settles, and worsens as it heats up.
        let t = laser.age;
        let lens = ranks.laser();
        let heat = 0.6 + 0.4 * (t / lens.life).min(1.0);
        let kick = LASER_KICK * lens.kick * heat * (0.55 * (t * 19.0).sin() + 0.3 * (t * 43.0 + 1.3).sin() + 0.15 * rng.signed());
        let dir = Vec2::from_angle(aim.dir.to_angle() + kick);
        let pos = holder.translation.truncate();
        let from = muzzle(pos, aim.dir);
        let mut length = 0.0;
        while length < LASER_RANGE && !grid.is_solid_at(from + dir * (length + 2.0)) {
            length += 2.0;
        }
        laser.dir = dir;
        laser.length = length;
        *transform = laser_transform(from, dir);

        let damage = LASER_DPS * boons.damage() * rewards.damage() * dt;
        for (t, mut health, hurtbox, mut knockback, team) in &mut enemies {
            let at = t.translation.truncate();
            let along = (at - from).dot(dir).clamp(0.0, length);
            let in_beam = at.distance(from + dir * along) <= hurtbox.0 + LASER_HALF_WIDTH;
            if *team == Team::Enemy
                && in_beam
                && let Some(dealt) = health.hurt_for(damage)
            {
                knockback.0 += dir * 400.0 * dt;
                let killed = health.is_dead();
                crew_hits.write(CrewHit { owner: laser.owner, dealt, killed, drains: true });
                if killed && let Some(feedback) = ranks.feedback() {
                    laser.left += feedback.extend;
                    ability.active += feedback.extend;
                    ability.cooldown = (ability.cooldown - feedback.refund).max(0.0);
                    fx(&mut commands, FxKind::Burst, at, 0.0, LASER_COLOR);
                }
            }
        }
        // As loud as any gun, the whole time it fires.
        noise.0.push(pos);
        alarm.alert();
    }
}

fn run_sentries(
    mut commands: Commands,
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut rng: ResMut<Rng>,
    mut noise: ResMut<Noise>,
    mut alarm: ResMut<Alarm>,
    mut sentries: Query<(Entity, &mut Sentry, &Health, &Transform)>,
    enemies: Query<(&Transform, &Health, &Hurtbox, &Team), Or<(With<Enemy>, With<Keeper>)>>,
    crew: Query<(&Player, &Boons)>,
) {
    let dt = time.delta_secs();
    for (entity, mut sentry, health, transform) in &mut sentries {
        // An overclocked crew's sentries fire faster too.
        let rate = crew.iter().find(|(p, _)| p.owner == sentry.owner).map_or(1.0, |(_, b)| b.cooldown_rate());
        let pos = transform.translation.truncate();
        sentry.left -= dt;
        if sentry.left <= 0.0 || health.is_dead() {
            fx(&mut commands, FxKind::Burst, pos, 0.0, SENTRY_COLOR);
            commands.entity(entity).despawn();
            continue;
        }

        sentry.reload = (sentry.reload - dt * rate).max(0.0);
        let pivot = pos + SENTRY_PIVOT;
        let target = enemies
            .iter()
            .filter(|(t, h, hurtbox, team)| {
                let at = t.translation.truncate();
                **team == Team::Enemy && !h.is_dead() && at.distance(pivot) <= SENTRY_RANGE + hurtbox.0 && grid.line_of_sight(pivot, at)
            })
            .map(|(t, ..)| t.translation.truncate())
            .min_by(|a, b| a.distance(pivot).total_cmp(&b.distance(pivot)));
        let Some(target) = target else { continue };

        let dir = (target - pivot).normalize_or(sentry.aim);
        if sentry.aim != dir {
            sentry.aim = dir;
        }
        if sentry.reload > 0.0 {
            continue;
        }
        sentry.reload = SENTRY_FIRE_GAP;
        let muzzle = pivot + dir * 8.0;
        let angle = dir.to_angle() + rng.signed() * SENTRY_SPREAD / 2.0;
        spawn_projectile(
            &mut commands,
            Projectile {
                team: Team::Player,
                // A sentry's shots aren't the Engineer's own: see `SentryShot`.
                owner: None,
                velocity: Vec2::from_angle(angle) * SENTRY_SHOT_SPEED,
                remaining: SENTRY_RANGE * 1.5,
                damage: SENTRY_DAMAGE,
                knockback: 20.0,
                pierce: false,
                color: SENTRY_COLOR,
                hits: Vec::new(),
                ricochet: 0.0,
            },
            ProjectileLook::OrangePellet,
            muzzle,
        )
        .insert(SentryShot(sentry.owner));
        fx(&mut commands, FxKind::MuzzleFlash, muzzle, dir.to_angle(), SENTRY_COLOR);
        // Gunfire is gunfire: guards hear a sentry like any pirate.
        noise.0.push(pivot);
        alarm.alert();
    }
}

/// Arms each leech mine, and sets it off once a hostile guard or awake boss
/// it can see comes close: it blasts every hostile it can see in reach, and
/// heals the whole crew, wherever they are, `MINE_HEAL_SHARE` of the damage
/// it dealt.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn run_leech_mines(
    mut commands: Commands,
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut noise: ResMut<Noise>,
    mut crew_hits: MessageWriter<CrewHit>,
    mut mines: Query<(Entity, &mut LeechMine, &Transform)>,
    mut enemies: Query<(&Enemy, &Transform, &mut Health, &Hurtbox, Option<&mut Knockback>), (Without<Keeper>, Without<Player>)>,
    mut keepers: Query<(&Keeper, &Transform, &mut Health, &Hurtbox), (Without<Enemy>, Without<Player>)>,
    mut players: Query<(&Player, &mut Health, &Transform), (Without<Enemy>, Without<Keeper>)>,
) {
    let dt = time.delta_secs();
    for (entity, mut mine, transform) in &mut mines {
        if mine.arm > 0.0 {
            mine.arm = (mine.arm - dt).max(0.0);
            continue;
        }
        let pos = transform.translation.truncate();
        let in_reach = |t: &Transform, hurtbox: &Hurtbox, reach: f32| {
            let at = t.translation.truncate();
            at.distance(pos) <= reach + hurtbox.0 && grid.line_of_sight(pos, at)
        };
        let tripped = enemies
            .iter()
            .any(|(e, t, h, hurtbox, _)| !e.is_hacked() && !h.is_dead() && in_reach(t, hurtbox, MINE_TRIGGER))
            || keepers
                .iter()
                .any(|(k, t, h, hurtbox)| k.awake && !h.is_dead() && in_reach(t, hurtbox, MINE_TRIGGER));
        if !tripped {
            continue;
        }

        // Like any blast: full damage at the middle, halving toward the edge.
        let falloff = |t: &Transform, hurtbox: &Hurtbox| {
            let reach = MINE_RADIUS + hurtbox.0;
            let offset = t.translation.truncate() - pos;
            in_reach(t, hurtbox, MINE_RADIUS).then(|| (offset, 1.0 - 0.5 * offset.length() / reach))
        };
        let mut total = 0.0;
        for (enemy, t, mut health, hurtbox, knockback) in &mut enemies {
            let Some((offset, falloff)) = falloff(t, hurtbox).filter(|_| !enemy.is_hacked()) else { continue };
            let Some(dealt) = health.hurt_for(MINE_DAMAGE * falloff) else { continue };
            total += dealt;
            crew_hits.write(CrewHit { owner: mine.owner, dealt, killed: health.is_dead(), drains: false });
            if let Some(mut knockback) = knockback {
                knockback.0 += offset.normalize_or(Vec2::X) * MINE_KNOCKBACK * falloff;
            }
        }
        for (keeper, t, mut health, hurtbox) in &mut keepers {
            let Some((_, falloff)) = falloff(t, hurtbox).filter(|_| keeper.awake) else { continue };
            let Some(dealt) = health.hurt_for(MINE_DAMAGE * MINE_BOSS_SHARE * falloff) else { continue };
            total += dealt;
            crew_hits.write(CrewHit { owner: mine.owner, dealt, killed: health.is_dead(), drains: false });
        }
        if total > 0.0 {
            for (player, mut health, t) in &mut players {
                if can_act(player, &health) {
                    health.heal(total * MINE_HEAL_SHARE);
                    fx(&mut commands, FxKind::Burst, t.translation.truncate(), 0.0, MEDIC_COLOR);
                }
            }
        }
        noise.0.push(pos);
        fx(&mut commands, FxKind::Explosion, pos, 0.0, MEDIC_COLOR);
        commands.entity(entity).despawn();
    }
}

fn dress_sentry(add: On<Add<Sentry>>, mut commands: Commands, assets: Res<AssetServer>) {
    commands
        .entity(add.entity)
        .insert((Visibility::default(), Sprite::from_image(assets.load("sprites/sentry.png"))))
        .with_children(|parent| {
            parent.spawn((
                Sprite::from_image(assets.load("sprites/shadow.png")),
                Transform::from_xyz(0.0, -1.0, -0.1),
            ));
            parent.spawn((
                SentryHead,
                Sprite::from_image(assets.load("sprites/sentry_gun.png")),
                Transform::from_translation(SENTRY_PIVOT.extend(0.1)),
            ));
            parent.spawn((
                SentryBar { fill: false },
                Sprite::from_color(Color::srgba(0.0, 0.0, 0.0, 0.75), Vec2::new(14.0, 3.0)),
                Transform::from_xyz(0.0, 9.0, 1.0),
            ));
            parent.spawn((
                SentryBar { fill: true },
                Sprite::from_color(SENTRY_COLOR, Vec2::new(12.0, 1.0)),
                Transform::from_xyz(0.0, 9.0, 1.1),
            ));
        });
}

fn draw_sentries(
    time: Res<Time>,
    sentries: Query<(&Sentry, &Health)>,
    mut bodies: Query<(&Sentry, &Health, &mut Sprite), (Without<SentryHead>, Without<SentryBar>)>,
    mut heads: Query<(&ChildOf, &mut Transform, &mut Sprite), (With<SentryHead>, Without<SentryBar>)>,
    mut bars: Query<(&ChildOf, &SentryBar, &mut Transform, &mut Sprite), Without<SentryHead>>,
) {
    // Flickers as it runs down, so the crew knows it's about to go.
    let blink = (time.elapsed_secs() * 10.0).sin() > 0.0;
    let tint = |sentry: &Sentry, health: &Health| {
        if health.flash > 0.0 {
            Color::srgb(1.0, 0.3, 0.3)
        } else if sentry.left < 3.0 && blink {
            Color::srgba(1.0, 1.0, 1.0, 0.5)
        } else {
            Color::WHITE
        }
    };
    for (sentry, health, mut sprite) in &mut bodies {
        sprite.color = tint(sentry, health);
    }
    for (parent, mut transform, mut sprite) in &mut heads {
        let Ok((sentry, health)) = sentries.get(parent.parent()) else { continue };
        let dir = sentry.aim;
        // Pivot near the back of the gun so it swings like a turret, not a propeller.
        transform.translation = (SENTRY_PIVOT + dir * 3.0).extend(if dir.y > 0.4 { -0.05 } else { 0.1 });
        transform.rotation = Quat::from_rotation_z(dir.to_angle());
        sprite.flip_y = dir.x < 0.0;
        sprite.color = tint(sentry, health);
    }
    for (parent, bar, mut transform, mut sprite) in &mut bars {
        if !bar.fill {
            continue;
        }
        let Ok((sentry, _)) = sentries.get(parent.parent()) else { continue };
        let frac = (sentry.left / SENTRY_LIFE).clamp(0.0, 1.0);
        sprite.custom_size = Some(Vec2::new(12.0 * frac, 1.0));
        transform.translation.x = -6.0 * (1.0 - frac);
    }
}

/// Draws the shield's curve as short strokes: a soft glow under a bright core.
fn dress_riot_shield(add: On<Add<RiotShield>>, mut commands: Commands) {
    commands.entity(add.entity).insert(Visibility::default()).with_children(|parent| {
        for (glow, width, z) in [(true, 5.0, 0.0), (false, 2.0, 0.1)] {
            for pair in riot_curve().windows(2) {
                let (a, b) = (pair[0], pair[1]);
                parent.spawn((
                    RiotPart { glow },
                    Sprite::from_color(RIOT_COLOR, Vec2::new(a.distance(b) + 1.0, width)),
                    Transform::from_translation(((a + b) / 2.0).extend(z))
                        .with_rotation(Quat::from_rotation_z((b - a).to_angle())),
                ));
            }
        }
    });
}

/// Burns from cyan down to red and fades as the shield's time runs out,
/// flickering over the last moments.
fn draw_riot_shields(
    time: Res<Time>,
    shields: Query<&RiotShield>,
    mut parts: Query<(&ChildOf, &RiotPart, &mut Sprite)>,
) {
    let t = time.elapsed_secs();
    for (parent, part, mut sprite) in &mut parts {
        let Ok(shield) = shields.get(parent.parent()) else { continue };
        let life = (shield.left / RIOT_LIFE).clamp(0.0, 1.0);
        let color = Srgba::from(RIOT_SPENT).mix(&Srgba::from(RIOT_COLOR), life);
        let mut alpha = if part.glow {
            (0.12 + 0.18 * life) * (1.0 + 0.3 * (t * 5.0).sin())
        } else {
            0.3 + 0.6 * life
        };
        if shield.left < 1.5 && (t * 16.0).sin() < 0.0 {
            alpha *= 0.3;
        }
        sprite.color = color.with_alpha(alpha).into();
    }
}

/// The beam is drawn along the laser's own `x`: a soft glow under a white-hot
/// core, and a flare where it hits.
fn dress_laser(add: On<Add<Laser>>, mut commands: Commands, assets: Res<AssetServer>) {
    commands.entity(add.entity).insert(Visibility::default()).with_children(|parent| {
        for (glow, z) in [(true, 0.0), (false, 0.1)] {
            parent.spawn((LaserPart { glow }, Sprite::from_color(LASER_COLOR, Vec2::ONE), Transform::from_xyz(0.0, 0.0, z)));
        }
        parent.spawn((
            LaserImpact,
            Sprite { image: assets.load("sprites/fx/spark.png"), color: LASER_COLOR, ..default() },
            Transform::from_xyz(0.0, 0.0, 0.2),
        ));
    });
}

/// Stretches each beam to its length, flickering, throws sparks off where it
/// hits, and rattles the camera of the Gunner firing it.
#[allow(clippy::type_complexity)]
fn draw_lasers(
    mut commands: Commands,
    time: Res<Time>,
    local: Res<LocalId>,
    mut shake: ResMut<Shake>,
    mut rng: Local<Rng>,
    lasers: Query<(&Laser, &Transform)>,
    mut parts: Query<(&ChildOf, &LaserPart, &mut Sprite, &mut Transform), (Without<LaserImpact>, Without<Laser>)>,
    mut impacts: Query<(&ChildOf, &mut Transform), (With<LaserImpact>, Without<Laser>)>,
) {
    let t = time.elapsed_secs();
    let flicker = 0.8 + 0.2 * (t * 60.0).sin();
    for (parent, part, mut sprite, mut transform) in &mut parts {
        let Ok((laser, _)) = lasers.get(parent.parent()) else { continue };
        // Thins out over its last half second.
        let fading = (laser.left / 0.5).clamp(0.2, 1.0);
        let (width, color) = if part.glow {
            (6.0 * flicker * fading, LASER_COLOR.with_alpha(0.35))
        } else {
            (2.0 * fading, Srgba::from(LASER_COLOR).mix(&Srgba::WHITE, 0.6).into())
        };
        sprite.custom_size = Some(Vec2::new(laser.length, width));
        sprite.color = color;
        transform.translation.x = laser.length / 2.0;
    }
    for (parent, mut transform) in &mut impacts {
        let Ok((laser, _)) = lasers.get(parent.parent()) else { continue };
        transform.translation.x = laser.length;
        transform.scale = Vec3::splat(1.2 + 0.4 * flicker);
    }
    for (laser, transform) in &lasers {
        if laser.owner == local.0 {
            shake.0 = shake.0.max(0.45);
        }
        let end = transform.translation.truncate() + laser.dir * laser.length;
        if rng.unit() < 0.5 {
            let spray = Vec2::new(rng.signed(), rng.signed()) * 3.0 - laser.dir * 2.0;
            commands.spawn((
                Level,
                Fade { age: 0.0, life: 0.2 },
                Sprite::from_color(LASER_COLOR, Vec2::ONE),
                Transform::from_translation((end + spray).extend(16.0)),
            ));
        }
    }
}

/// Whether a Hacker at `from` can set a hack off round a crosshair at `aim`:
/// it's within `HACK_RANGE` of them, and in their sight. The reticle lights up
/// on exactly these terms, so a lit circle always goes off.
pub fn hack_in_reach(grid: &RoomGrid, from: Vec2, aim: Vec2) -> bool {
    from.distance(aim) <= HACK_RANGE && grid.line_of_sight(from, aim)
}

/// Whether a hack `radius` round `aim`, set off by a Hacker at `from`, takes a
/// guard at `at` with `hurtbox`: any of it inside the circle, as the circle is
/// drawn, however far that is from the Hacker. Only a wall between it and both
/// the circle's middle and the Hacker shields it, so a circle reaching over a
/// wall into the next room doesn't take the guards there.
pub fn hack_catches(grid: &RoomGrid, from: Vec2, aim: Vec2, radius: f32, at: Vec2, hurtbox: f32) -> bool {
    at.distance(aim) <= radius + hurtbox && (grid.line_of_sight(aim, at) || grid.line_of_sight(from, at))
}

fn spawn_hack_reticle(mut commands: Commands, assets: Res<AssetServer>) {
    commands.spawn((
        HackReticle::default(),
        Visibility::Hidden,
        // Drawn at HACK_RADIUS, 1:1; scaled to a wide net's reach.
        Sprite { image: assets.load("sprites/fx/hack_ring.png"), color: HACK_COLOR, ..default() },
        Transform::from_xyz(0.0, 0.0, 49.0),
    ));
}

/// Rings a Hacker's crosshair while they're aiming a hack (after Q, until
/// they click), as far round it as their hack reaches (a wide net's included,
/// from their replicated ranks), brighter when the crosshair is within reach
/// (`hack_in_reach`, as the host judges it), then flashes it out where the
/// hack went off.
#[allow(clippy::type_complexity)]
fn draw_hack_reticle(
    time: Res<Time>,
    state: Res<State<GameState>>,
    local_aim: Res<LocalAim>,
    aiming: Res<HackAiming>,
    grid: Option<Res<RoomGrid>>,
    player: Option<Single<(&Transform, Option<&SkillRanks>), (With<LocalPlayer>, With<Player>)>>,
    mut reticle: Single<(&mut HackReticle, &mut Visibility, &mut Sprite, &mut Transform), Without<Player>>,
    mut was_aiming: Local<bool>,
) {
    let (reticle, visibility, sprite, transform) = &mut *reticle;
    let playing = *state.get() == GameState::Playing;
    let player = player.map(|p| (p.0.translation.truncate(), p.1.map_or(HACK_RADIUS, SkillRanks::hack_radius)));
    let radius = player.map_or(HACK_RADIUS, |(_, radius)| radius);
    let in_reach = player.zip(grid).is_some_and(|((at, _), grid)| hack_in_reach(&grid, at, local_aim.target));
    let peak = if in_reach { 0.42 } else { 0.12 };
    if aiming.0 {
        let pulse = 0.03 * (time.elapsed_secs() * 4.0).sin();
        reticle.left = 0.0;
        reticle.alpha = peak;
        sprite.color = HACK_COLOR.with_alpha(if in_reach { 0.32 + pulse } else { 0.1 });
        transform.translation = local_aim.target.extend(49.0);
        // The sprite's ring is drawn at HACK_RADIUS.
        let scale = radius / HACK_RADIUS;
        transform.scale = Vec3::new(scale, scale, 1.0);
    } else if *was_aiming {
        // Let go (or called off): it fades where it was.
        reticle.left = HACK_FLASH;
    }
    *was_aiming = aiming.0;
    reticle.left = (reticle.left - time.delta_secs()).max(0.0);
    let fading = reticle.left > 0.0;
    if fading {
        sprite.color = HACK_COLOR.with_alpha(reticle.alpha * reticle.left / HACK_FLASH);
    }
    let shown = playing && (aiming.0 || fading);
    visibility.set_if_neq(if shown { Visibility::Visible } else { Visibility::Hidden });
}

/// Gives every pirate a ward bubble, hidden until warded, and each Doctor and
/// Hacker the ring that shows how far their passive reaches.
fn dress_medic_auras(add: On<Add<Player>>, mut commands: Commands, assets: Res<AssetServer>, players: Query<&Player>) {
    let Ok(player) = players.get(add.entity) else { return };
    commands.entity(add.entity).with_children(|parent| {
        parent.spawn((
            WardBubble,
            Visibility::Hidden,
            Sprite { image: assets.load("sprites/fx/ward_ring.png"), color: MEDIC_COLOR, ..default() },
            Transform::from_xyz(0.0, 0.0, 0.5),
        ));
        let reach = match player.passive {
            Passive::Healing => HEAL_RADIUS,
            Passive::Jamming => JAM_RADIUS,
            _ => return,
        };
        parent.spawn((
            ClassAura,
            AuraRing::new(reach, 0.06),
            Visibility::Hidden,
            Transform::from_translation(RING_AT),
        ));
    });
}

fn draw_medic_auras(
    time: Res<Time>,
    players: Query<(&Player, &Health)>,
    mut bubbles: Query<(&ChildOf, &mut Visibility, &mut Sprite), (With<WardBubble>, Without<ClassAura>)>,
    mut auras: Query<(&ChildOf, &mut Visibility, &mut AuraRing), With<ClassAura>>,
) {
    let t = time.elapsed_secs();
    for (parent, mut visibility, mut sprite) in &mut bubbles {
        let Ok((_, health)) = players.get(parent.parent()) else { continue };
        let warded = health.warded > 0.0 && !health.is_dead();
        visibility.set_if_neq(if warded { Visibility::Inherited } else { Visibility::Hidden });
        if !warded {
            continue;
        }
        // Breathes while it holds, and flickers out over the last second.
        let mut alpha = 0.75 + 0.2 * (t * 6.0).sin();
        if health.warded < 1.0 && (t * 18.0).sin() < 0.0 {
            alpha *= 0.3;
        }
        sprite.color = MEDIC_COLOR.with_alpha(alpha);
    }
    for (parent, mut visibility, mut ring) in &mut auras {
        let Ok((player, health)) = players.get(parent.parent()) else { continue };
        let on = can_act(player, health);
        visibility.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
        ring.color = player.class.color().with_alpha(0.22 + 0.03 * (t * 2.0).sin());
    }
}

/// Floats a "+" off pirates whose hull is climbing, wherever the healing came from.
fn heal_motes(
    mut commands: Commands,
    time: Res<Time>,
    mut rng: Local<Rng>,
    players: Query<(Entity, &Health, &Transform), With<Player>>,
    mut last: Local<HashMap<Entity, (f32, f32)>>,
    mut motes: Query<(Entity, &mut HealMote, &mut Transform, &mut TextColor), Without<Player>>,
) {
    const LIFETIME: f32 = 0.9;
    /// Hull restored per mote.
    const PER_MOTE: f32 = 3.0;
    let dt = time.delta_secs();
    last.retain(|entity, _| players.contains(*entity));
    for (entity, health, transform) in &players {
        let (previous, gained) = last.entry(entity).or_insert((health.current, 0.0));
        let delta = health.current - *previous;
        // Small steps only: a full heal from a perk or a new deck isn't a Doctor's work.
        if delta > 0.0 && delta < 10.0 {
            *gained += delta;
        }
        *previous = health.current;
        if *gained >= PER_MOTE {
            *gained -= PER_MOTE;
            let at = transform.translation.truncate() + Vec2::new(rng.signed() * 6.0, rng.signed() * 4.0 + 4.0);
            commands.spawn((
                Level,
                HealMote { age: 0.0 },
                Text2d::new("+"),
                TextFont::from_font_size(9.0 * PIXEL_SCALE),
                TextColor(MEDIC_COLOR),
                Transform::from_translation(at.extend(20.0)).with_scale(Vec3::splat(1.0 / PIXEL_SCALE)),
            ));
        }
    }
    for (entity, mut mote, mut transform, mut color) in &mut motes {
        mote.age += dt;
        transform.translation.y += 14.0 * dt;
        color.0.set_alpha(1.0 - (mote.age / LIFETIME).powi(2));
        if mote.age >= LIFETIME {
            commands.entity(entity).despawn();
        }
    }
}

fn spawn_ability_hud(mut commands: Commands, slots: Query<(Entity, &HudSlot)>) {
    // Under the shield, hull and dash bars: the key, the ability's name and
    // how it stands, over a bar of its charge.
    commands.entity(hud::slot(&slots, HudSlot::Ability)).with_child((
        AbilityPanel,
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(5.0),
            display: Display::None,
            ..default()
        },
        children![
            (
                Node {
                    column_gap: Val::Px(8.0),
                    align_items: AlignItems::Center,
                    ..default()
                },
                children![
                    (
                        AbilityKey,
                        Node {
                            padding: UiRect::axes(Val::Px(6.0), Val::Px(1.0)),
                            border: UiRect { bottom: Val::Px(2.0), ..UiRect::all(Val::Px(1.0)) },
                            ..default()
                        },
                        BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.08)),
                        BorderColor::all(hud::EDGE),
                        children![(AbilityKeyText, hud::text("Q", 13.0, hud::TEXT))],
                    ),
                    (AbilityLabel, hud::text("", 14.0, hud::TEXT)),
                    Node { flex_grow: 1.0, ..default() },
                    (AbilityText, hud::text("", 12.0, Color::WHITE)),
                ],
            ),
            (AbilityFill, hud::meter_ticked(Val::Percent(100.0), 8.0, SENTRY_COLOR, 0)),
        ],
    ));
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_ability_hud(
    local: Res<LocalId>,
    hack_aiming: Res<HackAiming>,
    player: Option<Single<(&Player, &Ability, &Boons, &Transform, Option<&SkillRanks>), With<LocalPlayer>>>,
    sentries: Query<(&Sentry, &Transform), Without<LocalPlayer>>,
    riot_shields: Query<&RiotShield>,
    mut panel: Single<&mut Node, (With<AbilityPanel>, Without<AbilityFill>)>,
    mut name: Single<(&mut Text, &mut TextColor), (With<AbilityLabel>, Without<AbilityText>, Without<AbilityKeyText>)>,
    mut fill: Single<(&mut Meter, &mut Node), (With<AbilityFill>, Without<AbilityPanel>)>,
    mut text: Single<(&mut Text, &mut TextColor), (With<AbilityText>, Without<AbilityKeyText>)>,
    mut key: Single<&mut BorderColor, With<AbilityKey>>,
    mut key_text: Single<(&mut Text, &mut TextColor), With<AbilityKeyText>>,
    device: Res<hud::LastDevice>,
) {
    let active = player.as_ref().and_then(|p| p.0.active);
    let display = if active.is_some() { Display::Flex } else { Display::None };
    if panel.display != display {
        panel.display = display;
    }
    let (Some(player), Some(active)) = (player, active) else { return };
    let (player, ability, boons, transform, ranks) = *player;
    let (name_text, name_color) = &mut *name;
    if name_text.0 != active.name() {
        name_text.0 = active.name().into();
    }
    let (text, text_color) = &mut *text;
    let (fill, fill_node) = &mut *fill;
    let dim = Color::srgba(1.0, 1.0, 1.0, 0.6);

    // A spare gun is carried, not used: nothing on Q, nothing to charge. The
    // stats are ranked, so a deep freeze's longer blackout fills the bar right.
    let Some(stats) = active.stats_with(ranks.unwrap_or(&SkillRanks::default())) else {
        name_color.set_if_neq(TextColor(player.class.color()));
        let content = "4TH GUN SLOT";
        if text.0 != content {
            text.0 = content.into();
        }
        text_color.set_if_neq(TextColor(hud::DIM));
        if fill_node.display != Display::None {
            fill_node.display = Display::None;
        }
        key.set_if_neq(BorderColor::all(hud::EDGE));
        let (key_text, key_color) = &mut *key_text;
        if key_text.0 != "-" {
            key_text.0 = "-".into();
        }
        key_color.set_if_neq(TextColor(hud::DIM));
        return;
    };
    if fill_node.display != Display::Flex {
        fill_node.display = Display::Flex;
    }
    name_color.set_if_neq(TextColor(stats.color));
    let (key_text, key_color) = &mut *key_text;
    let q = device.glyph("Q");
    if key_text.0 != q {
        key_text.0 = q.into();
    }

    // A sentry can be destroyed early, so ask it rather than the timer.
    let sentry = sentries.iter().find(|(s, _)| s.owner == local.0);
    let running = match player.active {
        Some(Active::Sentry) => sentry.map(|(s, _)| s.left),
        _ => (ability.active > 0.0).then_some(ability.active),
    };
    let in_reach = sentry.is_some_and(|(_, t)| {
        t.translation.truncate().distance(transform.translation.truncate()) <= SENTRY_PICKUP
    });
    let (frac, color, label, label_color, ready) = if player.active == Some(Active::RiotShield) {
        // The bar is the shield's charge.
        let frac = ability.charge / RIOT_LIFE;
        if riot_shields.iter().any(|s| s.owner == local.0) {
            (frac, stats.color, format!("UP {:.0}s", ability.charge.ceil()), stats.color, false)
        } else if ability.charge < RIOT_MIN_CHARGE {
            (frac, hud::SPENT, "CHARGING".into(), dim, false)
        } else {
            (frac, stats.color, "READY".into(), Color::WHITE, true)
        }
    } else if let Some(left) = running {
        let label = if in_reach { format!("PICK UP  [{}]", device.glyph("Q")) } else { format!("ACTIVE {:.0}s", left.ceil()) };
        (left / stats.life, stats.color, label, stats.color, in_reach)
    } else if hack_aiming.0 {
        let release = if *device == hud::LastDevice::Pad { "RT TO HACK" } else { "CLICK TO HACK" };
        (1.0, stats.color, release.into(), stats.color, true)
    } else if ability.cooldown > 0.0 {
        let ready = 1.0 - ability.cooldown / stats.cooldown;
        // Overclocked, the cooldown drains faster than the clock: show real seconds.
        let left = ability.cooldown / boons.cooldown_rate();
        (ready, hud::SPENT, format!("{:.0}s", left.ceil()), dim, false)
    } else {
        (1.0, stats.color, "READY".into(), Color::WHITE, true)
    };
    fill.frac = frac;
    fill.color = color;
    if text.0 != label {
        text.0 = label;
    }
    text_color.set_if_neq(TextColor(label_color));
    // The key lights up while pressing it does something.
    key.set_if_neq(BorderColor::all(if ready { stats.color } else { hud::EDGE }));
    key_color.set_if_neq(TextColor(if ready { Color::WHITE } else { hud::DIM }));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::combat::Fx;
    use crate::deckgen::{COLS, ROWS};
    use crate::enemies::{EnemyKind, EnemyLook, spawn_enemy, spawn_summoned};
    use crate::net::{HOST_ID, NetMode, PlayerInput, StartSession};
    use crate::kiosk::BlockadeKind;
    use crate::skills::SkillPath;
    use crate::player::{CrewSize, DASH_COOLDOWN, Dash};
    use crate::room::{Heist, NextSeed, TILE};
    use crate::GamePlugins;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn overclock_cuts_cooldowns() {
        let plain = Boons::default();
        assert_eq!(plain.cooldown_rate(), 1.0);
        let overclocked = Boons { overclocked: true, ..plain };
        // A cooldown takes 65% as long.
        let secs = 20.0 / overclocked.cooldown_rate();
        assert!((secs - 20.0 * (1.0 - OVERCLOCK_CUT)).abs() < 1e-4);
    }

    #[test]
    fn a_charged_shield_stacks_with_overclock_but_cooldowns_dont_charge() {
        let plain = Boons::default();
        let charged = Boons { charged: true, ..plain };
        let both = Boons { overclocked: true, ..charged };
        assert_eq!(charged.shield_rate(), ARC_CHARGE);
        assert_eq!(charged.cooldown_rate(), 1.0, "only the shield");
        assert_eq!(both.shield_rate(), ARC_CHARGE * both.cooldown_rate());
    }

    /// A host running a solo session with an overclocking Engineer and a
    /// Doctor carrying leech mines, both warded so stray guards can't hurt them.
    fn engineer_and_doctor() -> App {
        let mut app = App::new();
        let engineer = Loadout { passive: Passive::Overclock, ..Loadout::new(PirateClass::Engineer) };
        let doctor = Loadout { active: Some(Active::LeechMine), ..Loadout::new(PirateClass::Doctor) };
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(DT)))
            .add_plugins(GamePlugins)
            .insert_resource(CrewSize(2))
            .insert_resource(Loadouts([(HOST_ID, engineer), (HOST_ID + 1, doctor)].into_iter().collect()))
            .insert_resource(NextSeed(7))
            .insert_resource(Rng::new(7));
        app.world_mut().trigger(StartSession(NetMode::Solo));
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(*app.world().resource::<State<GameState>>().get(), GameState::Playing);
        let mut pirates = app.world_mut().query::<&mut Health>();
        for mut health in pirates.iter_mut(app.world_mut()) {
            health.warded = 1000.0;
        }
        app
    }

    /// The Doctor's pirate, by query.
    fn doctor_mut(app: &mut App) -> (Mut<'_, Health>, Mut<'_, Ability>, Mut<'_, Controls>, Boons, Vec2) {
        let mut pirates = app.world_mut().query::<(&Player, &mut Health, &mut Ability, &mut Controls, &Boons, &Transform)>();
        let (_, health, ability, controls, boons, transform) = pirates
            .iter_mut(app.world_mut())
            .find(|(p, ..)| p.active == Some(Active::LeechMine))
            .expect("a Doctor");
        (health, ability, controls, *boons, transform.translation.truncate())
    }

    #[test]
    fn overclock_reaches_the_crew() {
        let mut app = engineer_and_doctor();
        app.update();
        let (_, mut ability, _, boons, _) = doctor_mut(&mut app);
        assert!(boons.overclocked, "overclock reaches the Doctor");
        ability.cooldown = 10.0;
        for _ in 0..60 {
            app.update();
        }
        let (_, ability, ..) = doctor_mut(&mut app);
        let expected = 10.0 - 1.0 / (1.0 - OVERCLOCK_CUT);
        assert!((ability.cooldown - expected).abs() < 0.05, "cooldown {} after a second, expected {expected}", ability.cooldown);
    }

    #[test]
    fn leech_mine_blasts_guards_and_heals_crew() {
        let mut app = engineer_and_doctor();
        let (mut health, _, mut controls, _, at) = doctor_mut(&mut app);
        health.current -= 60.0;
        controls.ability = true;
        app.update();
        doctor_mut(&mut app).2.ability = false;
        let mut mines = app.world_mut().query::<(&LeechMine, &Transform)>();
        let (mine, transform) = mines.single(app.world()).expect("one mine down");
        assert!(mine.arm > MINE_ARM - 2.0 * DT, "not armed yet");
        let spot = transform.translation.truncate();
        assert!(spot.distance(at) < 4.0, "planted at the Doctor's feet");

        // Armed, and nothing near it yet.
        for _ in 0..(MINE_ARM / DT) as usize + 2 {
            app.update();
        }
        assert_eq!(mines.single(app.world()).unwrap().0.arm, 0.0);

        let warden = spawn_enemy(&mut app.world_mut().commands(), EnemyKind::Warden, spot + Vec2::X * 6.0, false);
        app.world_mut().flush();
        app.world_mut().get_mut::<Enemy>(warden).unwrap().stun(10.0);
        let mut guards = app.world_mut().query_filtered::<&Health, With<Enemy>>();
        let before: f32 = guards.iter(app.world()).map(|h| h.current + h.shield).sum();
        let hull = doctor_mut(&mut app).0.current;
        app.update();

        assert!(mines.iter(app.world()).next().is_none(), "the mine went off");
        let after: f32 = guards.iter(app.world()).map(|h| h.current + h.shield).sum();
        let dealt = before - after;
        assert!(dealt > MINE_DAMAGE * 0.5, "dealt {dealt}");
        let healed = doctor_mut(&mut app).0.current - hull;
        assert!((healed - dealt * MINE_HEAL_SHARE).abs() < 0.01, "healed {healed} of {dealt} dealt");
    }

    #[test]
    fn overclock_speeds_dashes_and_shield_refill() {
        let mut app = engineer_and_doctor();
        app.update();
        let mut pirates = app.world_mut().query::<(&Player, &mut Health, &mut Dash)>();
        for (_, mut health, mut dash) in pirates.iter_mut(app.world_mut()) {
            dash.cooldown = DASH_COOLDOWN;
            health.shield = 0.0;
            health.since_hit = 0.0;
        }
        // The dash's 1.1 s, cut by 35%, and a bit.
        for _ in 0..(0.8 / DT) as usize {
            app.update();
        }
        for (player, _, dash) in pirates.iter(app.world()) {
            assert_eq!(dash.cooldown, 0.0, "{:?} dash back in under {DASH_COOLDOWN}s", player.class);
        }
        // The usual 3 s wait before the shield refills, cut by 35%, and a bit.
        for _ in 0..(1.3 / DT) as usize {
            app.update();
        }
        for (player, health, _) in pirates.iter(app.world()) {
            assert!(health.shield > 0.0, "{:?} shield refilling before 3s", player.class);
        }
    }

    #[test]
    fn armour_is_the_bulwarks() {
        assert_eq!(Passive::Armor.class(), PirateClass::Bulwark);
        assert_eq!(PirateClass::Bulwark.passives().next(), Some(Passive::Rally), "rally stays the default");
        assert_eq!(PirateClass::Engineer.passives().collect::<Vec<_>>(), [Passive::Overclock]);
        assert!(Passive::Armor.shield() > Passive::Overclock.shield());
        assert_eq!(Passive::Overclock.shield(), MAX_SHIELD);
    }

    #[test]
    fn hacked_summons_outlive_their_boss() {
        let mut app = engineer_and_doctor();
        let mut keepers = app.world_mut().query_filtered::<(Entity, &Transform), With<Keeper>>();
        let (keeper, at) = keepers.single(app.world()).map(|(e, t)| (e, t.translation.truncate())).expect("a keeper");
        let mut commands = app.world_mut().commands();
        let turned = spawn_summoned(&mut commands, EnemyKind::Warden, at + Vec2::X * 30.0);
        let loyal = spawn_summoned(&mut commands, EnemyKind::Warden, at - Vec2::X * 30.0);
        app.world_mut().flush();
        app.world_mut().get_mut::<Enemy>(turned).unwrap().hack();
        app.world_mut().get_mut::<Health>(keeper).unwrap().current = 0.0;
        app.update();
        assert!(app.world().get_entity(loyal).is_err(), "its own guards go down with it");
        assert!(app.world().get::<Enemy>(turned).is_some_and(Enemy::is_hacked), "the hacked one fights on");
        assert!(app.world().get::<EnemyLook>(turned).unwrap().empowered, "still enraged");
    }

    #[test]
    fn hacked_guards_ride_down_with_the_crew() {
        let mut app = engineer_and_doctor();
        let (.., at) = doctor_mut(&mut app);
        let mut commands = app.world_mut().commands();
        let turned = spawn_enemy(&mut commands, EnemyKind::Warden, at + Vec2::X * 20.0, false);
        let station = spawn_enemy(&mut commands, EnemyKind::Warden, at - Vec2::X * 20.0, false);
        app.world_mut().flush();
        app.world_mut().get_mut::<Enemy>(turned).unwrap().hack();
        app.update();

        // The lift goes down.
        app.world_mut().resource_mut::<Heist>().deck += 1;
        let mut pirates = app.world_mut().query::<&mut Player>();
        for mut player in pirates.iter_mut(app.world_mut()) {
            player.deck += 1;
        }
        app.update();
        app.update();

        assert!(app.world().get_entity(station).is_err(), "the station's guards stay behind");
        assert!(app.world().get::<Enemy>(turned).is_some_and(Enemy::is_hacked), "the hacked guard came along");
        let spawn = app.world().resource::<RoomGrid>().crew_spawn;
        let landed = app.world().get::<Transform>(turned).unwrap().translation.truncate();
        assert!(landed.distance(spawn) < TILE * 6.0, "landed with the crew: {landed} vs {spawn}");
        assert!(!app.world().resource::<RoomGrid>().collides(landed, Vec2::splat(6.0)), "on open floor");
    }

    #[test]
    fn loadouts_respect_slots() {
        let mut loadout = Loadout::new(PirateClass::Gunner);
        assert_eq!(loadout.guns.len(), 4);
        assert!(!loadout.toggle(GunKind::ArcCoil), "a full loadout takes no more");
        loadout.set_active(Active::Laser);
        assert_eq!(loadout.guns.len(), 3, "the laser takes the spare gun's slot");
        loadout.set_active(Active::SpareGun);
        assert!(loadout.toggle(GunKind::ArcCoil));
        loadout.set_class(PirateClass::Engineer);
        assert_eq!(loadout.guns.len(), 3);
        assert!(loadout.toggle(GunKind::PulseRifle));
        assert!(loadout.toggle(GunKind::ArcCoil));
        assert_eq!(loadout.guns.last(), Some(&GunKind::ArcCoil));

        let cheat = Loadout {
            passive: Passive::Ricochet,
            active: None,
            guns: vec![GunKind::RailLance; 3].into_iter().chain(GunKind::ALL).collect(),
            ..Loadout::new(PirateClass::Engineer)
        };
        let fixed = cheat.sanitized();
        assert_eq!(fixed.guns, [GunKind::RailLance, GunKind::BlasterPistol, GunKind::ScatterCannon]);
        assert_eq!((fixed.passive, fixed.active), (Passive::Overclock, Some(Active::Sentry)), "abilities must match the class");
        let empty = Loadout { guns: Vec::new(), ..Loadout::new(PirateClass::Gunner) }.sanitized();
        assert_eq!(empty.guns, [GunKind::BlasterPistol]);
        // From before the Gunner had actives: no pick means the spare gun.
        let old = Loadout { active: None, ..Loadout::new(PirateClass::Gunner) }.sanitized();
        assert_eq!((old.active, old.guns.len()), (Some(Active::SpareGun), 4));
        let laser = Loadout { active: Some(Active::Laser), ..Loadout::new(PirateClass::Gunner) }.sanitized();
        assert_eq!(laser.guns.len(), 3, "a laser Gunner can't smuggle a 4th gun");
    }

    #[test]
    fn names_keep_only_what_the_font_can_draw() {
        assert_eq!(clean_name("Mira_the-2.0"), "Mira_the-2.0", "everything allowed stays");
        assert_eq!(clean_name("Zo\u{eb}\u{202e}!<b>"), "Zob", "symbols and non-ASCII go");
        assert_eq!(clean_name("\u{663}\u{ff21}x"), "x", "letters and digits beyond ASCII too");
        assert_eq!(clean_name("a\tb\nc\r\0d\u{7f}"), "abcd", "control characters and newlines go");
    }

    #[test]
    fn names_are_trimmed_and_capped() {
        assert_eq!(clean_name("   Mira  "), "Mira");
        assert_eq!(clean_name("\u{e9} Mira"), "Mira", "spaces left bare by a stripped character go too");
        assert_eq!(clean_name("   "), "", "nothing but spaces is no name");
        assert_eq!(clean_name("abcdefghijklmnop"), "abcdefghijkl");
        assert_eq!(clean_name("abcdefghijklmnop").len(), NAME_LEN);
        assert_eq!(clean_name("abcdefghijk lmnop"), "abcdefghijk", "a 12th character that's a space goes");
    }

    #[test]
    fn a_blank_name_falls_back_on_the_slot() {
        assert_eq!(crew_label("Mira", 1), "Mira");
        assert_eq!(crew_label("", 0), "P1");
        assert_eq!(crew_label("", 3), "P4");
    }

    #[test]
    fn a_saved_name_comes_back() {
        let loadout = Loadout { name: "Mira the Red".into(), ..Loadout::new(PirateClass::Doctor) };
        assert_eq!(Loadout::parse(&loadout.to_text()), Some(loadout));
        let blank = Loadout::new(PirateClass::Hacker);
        assert_eq!(Loadout::parse(&blank.to_text()), Some(blank));
    }

    #[test]
    fn a_file_from_before_names_loads_with_none() {
        let old = "GUNNER\nBlasterPistol,PulseRifle,ScatterCannon\nSupply\nSpareGun\n";
        let loadout = Loadout::parse(old).expect("an older file still reads");
        assert_eq!((loadout.class, loadout.name.as_str()), (PirateClass::Gunner, ""));
        assert_eq!(loadout.guns.len(), 3);
    }

    #[test]
    fn a_doctored_file_cant_load_a_dirty_name() {
        let file = "GUNNER\nBlasterPistol\nSupply\nSpareGun\n  Mira\u{202e}!! and then some more\nignored\n";
        assert_eq!(Loadout::parse(file).expect("readable").name, "Mira and the");
    }

    #[test]
    fn a_hostile_loadout_comes_out_clean() {
        let hostile = Loadout { name: "\n\u{1b}[2J <Mira>\u{0}\u{202e} and the rest of the crew".into(), ..Loadout::new(PirateClass::Bulwark) };
        let clean = hostile.sanitized();
        assert_eq!(clean.name, "2J Mira and");
        assert!(clean.name.len() <= NAME_LEN && clean.name.chars().all(name_allows));
    }

    /// Riot shield arcs shown so far: a charge siphon drinking a field.
    #[derive(Resource, Default)]
    struct SiphonArcs(u32);

    /// A solo host with a lead pirate, a Bulwark or a Hacker, and a Gunner
    /// crewmate, the deck's guards cleared out and both warded so nothing
    /// hurts them. The lead stands at `at`, on a run of open floor in sight of
    /// them 80 either way along x; the crewmate stands 30 behind them.
    struct Crew {
        app: App,
        at: Vec2,
        /// The Bulwark or Hacker.
        lead: Entity,
        mate: Entity,
    }

    impl Crew {
        /// With a Bulwark holding `ranks` in the lead.
        fn new(ranks: SkillRanks) -> Self {
            Self::with(Loadout { active: Some(Active::RiotShield), skills: ranks, ..Loadout::new(PirateClass::Bulwark) })
        }

        /// With a Hacker carrying `active` and holding `ranks` in the lead.
        fn hacker(active: Active, ranks: SkillRanks) -> Self {
            Self::with(Loadout { active: Some(active), skills: ranks, ..Loadout::new(PirateClass::Hacker) })
        }

        fn with(lead: Loadout) -> Self {
            let mut app = App::new();
            let gunner = Loadout::new(PirateClass::Gunner);
            app.add_plugins((MinimalPlugins, StatesPlugin))
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(DT)))
                .add_plugins(GamePlugins)
                .insert_resource(CrewSize(2))
                .insert_resource(Loadouts([(HOST_ID, lead), (HOST_ID + 1, gunner)].into_iter().collect()))
                .insert_resource(NextSeed(7))
                .insert_resource(Rng::new(7))
                .init_resource::<SiphonArcs>()
                .add_observer(|fx: On<Fx>, mut arcs: ResMut<SiphonArcs>| {
                    if matches!(fx.kind, FxKind::Zap(_)) && fx.color == RIOT_COLOR {
                        arcs.0 += 1;
                    }
                });
            // Only a real run does this, and it's what wires up effects like `Fx`.
            app.finish();
            app.world_mut().trigger(StartSession(NetMode::Solo));
            for _ in 0..5 {
                app.update();
            }
            assert_eq!(*app.world().resource::<State<GameState>>().get(), GameState::Playing);

            let mut guards = app.world_mut().query_filtered::<Entity, With<Enemy>>();
            for guard in guards.iter(app.world()).collect::<Vec<_>>() {
                app.world_mut().despawn(guard);
            }
            let grid = app.world().resource::<RoomGrid>();
            let clear = Vec2::splat(6.0);
            let mut tiles: Vec<Vec2> = (0..ROWS)
                .flat_map(|row| (0..COLS).map(move |col| (col, row)))
                .map(|(col, row)| grid.tile_center(col, row))
                .collect();
            tiles.sort_by(|a, b| a.distance(grid.crew_spawn).total_cmp(&b.distance(grid.crew_spawn)));
            let at = tiles
                .into_iter()
                .find(|c| {
                    (-8..=8).all(|i| {
                        let spot = *c + Vec2::X * (i as f32 * 10.0);
                        !grid.collides(spot, clear) && grid.line_of_sight(*c, spot)
                    })
                })
                .expect("a clear run of floor");

            let mut pirates = app.world_mut().query::<(Entity, &Player, &mut Health)>();
            let (mut lead, mut mate) = (None, None);
            for (entity, player, mut health) in pirates.iter_mut(app.world_mut()) {
                health.warded = 1000.0;
                *(if player.owner == HOST_ID { &mut lead } else { &mut mate }) = Some(entity);
            }
            let mut crew = Self { app, at, lead: lead.expect("a lead"), mate: mate.expect("a crewmate") };
            crew.put(crew.lead, at);
            crew.put(crew.mate, at - Vec2::X * 30.0);
            crew
        }

        fn put(&mut self, entity: Entity, at: Vec2) {
            let mut transform = self.app.world_mut().get_mut::<Transform>(entity).unwrap();
            transform.translation.x = at.x;
            transform.translation.y = at.y;
        }

        /// Presses Q for a frame, aiming along +x: raises the riot shield, or
        /// lowers it if it's up.
        fn toggle_shield(&mut self) {
            self.press_q(self.at + Vec2::X * 100.0);
        }

        /// Presses Q for a frame with the crosshair at `aim`.
        fn press_q(&mut self, aim: Vec2) {
            let mut controls = self.app.world_mut().get_mut::<Controls>(self.lead).unwrap();
            controls.apply(&PlayerInput { aim, ability: true, ..default() });
            self.app.update();
        }

        /// Spawns a guard of `kind` at `at`, hunting.
        fn guard(&mut self, kind: EnemyKind, at: Vec2) -> Entity {
            let guard = spawn_enemy(&mut self.app.world_mut().commands(), kind, at, true);
            self.app.world_mut().flush();
            guard
        }

        /// A guard's shield and hull, all told.
        fn toughness(&mut self, guard: Entity) -> f32 {
            let h = self.health(guard);
            h.current + h.shield
        }

        fn shield(&mut self) -> Option<(RiotShield, Vec2)> {
            let mut shields = self.app.world_mut().query::<(&RiotShield, &Transform)>();
            shields.iter(self.app.world()).next().map(|(s, t)| (s.clone(), t.translation.truncate()))
        }

        fn ability(&mut self) -> Mut<'_, Ability> {
            self.app.world_mut().get_mut::<Ability>(self.lead).unwrap()
        }

        fn health(&mut self, entity: Entity) -> Mut<'_, Health> {
            self.app.world_mut().get_mut::<Health>(entity).unwrap()
        }

        /// Fires a shot of `team`'s, credited to `owner`, at the raised shield
        /// from 30 in front of it.
        fn shoot_at_shield(&mut self, team: Team, owner: Option<u64>) {
            let (_, center) = self.shield().expect("the shield is up");
            let shot = Projectile {
                team,
                owner,
                velocity: Vec2::NEG_X * 200.0,
                remaining: 200.0,
                damage: 10.0,
                knockback: 50.0,
                pierce: false,
                color: Color::WHITE,
                hits: Vec::new(),
                ricochet: 0.0,
            };
            spawn_projectile(&mut self.app.world_mut().commands(), shot, ProjectileLook::EnemyBolt, center + Vec2::X * 30.0);
            self.app.world_mut().flush();
        }

        /// Every shot in flight: its side, who it's credited to, its damage,
        /// knockback and velocity.
        fn shots(&mut self) -> Vec<(Team, Option<u64>, f32, f32, Vec2)> {
            let mut shots = self.app.world_mut().query::<&Projectile>();
            shots.iter(self.app.world()).map(|p| (p.team, p.owner, p.damage, p.knockback, p.velocity)).collect()
        }

        fn run(&mut self, frames: usize) {
            for _ in 0..frames {
                self.app.update();
            }
        }
    }

    #[test]
    fn a_mirror_plate_throws_the_stations_shots_back_as_the_bulwarks() {
        let ranks = SkillRanks::default().with(SkillPath::Reflect, 3);
        let stats = ranks.reflect().unwrap();
        let mut crew = Crew::new(ranks);
        crew.toggle_shield();
        assert_eq!(crew.shield().expect("raised").0.facing, Vec2::X);
        crew.shoot_at_shield(Team::Enemy, None);
        // 30 at 200 a second: there inside 9 frames.
        let mut thrown = None;
        for _ in 0..20 {
            crew.run(1);
            if let Some(shot) = crew.shots().into_iter().find(|s| s.0 == Team::Player) {
                thrown = Some(shot);
                break;
            }
        }
        let (_, owner, damage, knockback, velocity) = thrown.expect("thrown back as a crew shot");
        assert_eq!(owner, Some(HOST_ID), "the Bulwark's to its name");
        assert!((damage - 10.0 * stats.damage).abs() < 1e-4, "damage {damage}");
        assert!((knockback - 50.0 * stats.damage).abs() < 1e-4, "knockback {knockback}");
        assert!(velocity.x > 0.0 && (velocity.length() - 200.0).abs() < 1e-3, "away off the shield's face: {velocity}");
        assert_eq!(crew.shots().len(), 1, "the station's shot is gone");
        // It flies clear of the plate it left, rather than stopping on it.
        crew.run(3);
        assert!(crew.shots().iter().any(|s| s.0 == Team::Player), "still flying");
    }

    /// Crew hits seen so far, by whose they were.
    #[derive(Resource, Default)]
    struct HitLog(Vec<u64>);

    #[test]
    fn a_thrown_back_shot_hurts_the_guard_it_seeks_to_the_bulwarks_name() {
        let mut crew = Crew::new(SkillRanks::default().with(SkillPath::Reflect, 6));
        crew.app.init_resource::<HitLog>().add_systems(Update, |mut hits: MessageReader<CrewHit>, mut log: ResMut<HitLog>| {
            log.0.extend(hits.read().map(|hit| hit.owner));
        });
        let at = crew.at;
        let warden = spawn_enemy(&mut crew.app.world_mut().commands(), EnemyKind::Warden, at + Vec2::X * 75.0, true);
        crew.app.world_mut().flush();
        crew.app.world_mut().get_mut::<Enemy>(warden).unwrap().stun(1000.0);
        let full = |crew: &mut Crew| {
            let h = crew.health(warden);
            h.current + h.shield
        };
        let before = full(&mut crew);
        crew.toggle_shield();
        // A few, as some go wide.
        for _ in 0..5 {
            crew.shoot_at_shield(Team::Enemy, None);
            crew.run(30);
        }
        assert!(full(&mut crew) < before, "the guard was hit");
        let log = &crew.app.world().resource::<HitLog>().0;
        assert!(!log.is_empty() && log.iter().all(|owner| *owner == HOST_ID), "credited to the Bulwark: {log:?}");
    }

    #[test]
    fn a_shield_still_just_stops_crew_shots_and_unplated_ones_stop_all() {
        let mut crew = Crew::new(SkillRanks::default().with(SkillPath::Reflect, 6));
        crew.toggle_shield();
        crew.shoot_at_shield(Team::Player, Some(HOST_ID + 1));
        crew.run(20);
        assert!(crew.shots().is_empty(), "a crewmate's shot stops dead");

        let mut plain = Crew::new(SkillRanks::default());
        plain.toggle_shield();
        plain.shoot_at_shield(Team::Enemy, None);
        plain.run(20);
        assert!(plain.shots().is_empty(), "no mirror plate, nothing thrown back");
    }

    #[test]
    fn a_charge_siphon_drinks_a_conductors_field() {
        let ranks = SkillRanks::default().with(SkillPath::Siphon, 6);
        let rate = ranks.siphon().unwrap();
        let mut crew = Crew::new(ranks);
        let at = crew.at;
        // Behind the Bulwark, well inside its reach.
        let conductor = spawn_enemy(&mut crew.app.world_mut().commands(), EnemyKind::Conductor, at - Vec2::X * 20.0, true);
        crew.app.world_mut().flush();
        crew.toggle_shield();
        crew.ability().charge = 5.0;
        crew.run(60);
        let charge = crew.ability().charge;
        assert!((charge - (5.0 - 1.0 + rate)).abs() < 0.1, "charge {charge} after a second in the field");
        assert!(crew.shield().expect("still up").0.siphoning);
        let arcs = crew.app.world().resource::<SiphonArcs>().0;
        assert!((2..=4).contains(&arcs), "{arcs} arcs in a second, one about every {SIPHON_FX_GAP}s");

        // Out of the field, it drains as usual again.
        crew.app.world_mut().despawn(conductor);
        crew.run(30);
        let drained = crew.ability().charge;
        assert!((drained - (charge - 0.5)).abs() < 0.05, "charge {drained} after half a second out of it");
        assert!(!crew.shield().expect("still up").0.siphoning);
    }

    #[test]
    fn a_shield_without_the_siphon_drains_in_a_field() {
        let mut crew = Crew::new(SkillRanks::default());
        let at = crew.at;
        spawn_enemy(&mut crew.app.world_mut().commands(), EnemyKind::Conductor, at - Vec2::X * 20.0, true);
        crew.app.world_mut().flush();
        crew.toggle_shield();
        crew.ability().charge = 5.0;
        crew.run(60);
        assert!((crew.ability().charge - 4.0).abs() < 0.05);
        assert!(!crew.shield().unwrap().0.siphoning);
        assert_eq!(crew.app.world().resource::<SiphonArcs>().0, 0);
    }

    #[test]
    fn a_bastion_bubbles_the_crewmates_nearby_and_waits_out_its_cooldown() {
        let ranks = SkillRanks::default().with(SkillPath::Bastion, 1);
        let stats = ranks.bastion().unwrap();
        let mut crew = Crew::new(ranks);
        let (bulwark, mate) = (crew.lead, crew.mate);
        crew.toggle_shield();
        let bubble = crew.health(mate).clone();
        assert_eq!((bubble.bubble, bubble.bubble_max), (stats.strength, stats.strength), "the crewmate 30 away");
        assert!((bubble.bubble_left - stats.life).abs() < 1e-4);
        assert_eq!(crew.health(bulwark).bubble, 0.0, "not the Bulwark, who has the shield");
        assert_eq!(crew.ability().bastion, stats.cooldown);
        let shown = effects(&crew.health(mate).clone(), &Boons::default());
        assert!(shown.contains(&(format!("BUBBLE {:.0}", stats.strength), RIOT_COLOR)), "{shown:?}");

        // Raised again while it's cooling down: nothing.
        crew.toggle_shield();
        crew.health(mate).bubble = 0.0;
        crew.toggle_shield();
        assert_eq!(crew.health(mate).bubble, 0.0, "still cooling down");

        // Ready again, but the crewmate's out of reach: nothing, and nothing spent.
        crew.toggle_shield();
        crew.ability().bastion = 0.0;
        crew.put(mate, crew.at - Vec2::X * (stats.radius + 10.0));
        crew.toggle_shield();
        assert_eq!(crew.health(mate).bubble, 0.0, "out of reach");
        assert_eq!(crew.ability().bastion, 0.0, "a bastion that bubbled no one isn't spent");

        // Back in reach, it's thrown, and it fades on its own.
        crew.toggle_shield();
        crew.put(mate, crew.at - Vec2::X * 30.0);
        crew.toggle_shield();
        assert_eq!(crew.health(mate).bubble, stats.strength);
        crew.run((stats.life / DT) as usize + 2);
        assert_eq!(crew.health(mate).bubble, 0.0, "faded");
    }

    #[test]
    fn a_wide_net_hacks_guards_further_from_the_crosshair() {
        // 55 from the crosshair: past a plain hack's reach even counting the
        // Warden's hurtbox, inside a full wide net's.
        let hack_from = |ranks: SkillRanks| {
            let mut crew = Crew::hacker(Active::Hack, ranks);
            let at = crew.at;
            let guard = crew.guard(EnemyKind::Warden, at + Vec2::X * 60.0);
            crew.app.world_mut().get_mut::<Enemy>(guard).unwrap().stun(1000.0);
            crew.press_q(at + Vec2::X * 5.0);
            crew.app.world().get::<Enemy>(guard).unwrap().is_hacked()
        };
        const { assert!(55.0 > HACK_RADIUS + 7.5) };
        assert!(!hack_from(SkillRanks::default()), "out of a plain hack's reach");
        let wide = SkillRanks::default().with(SkillPath::WideNet, 10);
        assert!(wide.hack_radius() > 55.0);
        assert!(hack_from(wide), "caught in the wide net");
    }

    /// A Hacker with a full wide net at the far end of the run of clear floor,
    /// and guards, stunned so they stay put, at each of `spots` along it.
    fn hacker_among(spots: &[f32]) -> (Crew, Vec<Entity>) {
        let mut crew = Crew::hacker(Active::Hack, SkillRanks::default().with(SkillPath::WideNet, 10));
        let at = crew.at;
        crew.put(crew.lead, at - Vec2::X * 80.0);
        let guards = spots
            .iter()
            .map(|&x| {
                let guard = crew.guard(EnemyKind::Warden, at + Vec2::X * x);
                crew.app.world_mut().get_mut::<Enemy>(guard).unwrap().stun(1000.0);
                guard
            })
            .collect();
        (crew, guards)
    }

    #[test]
    fn a_hack_takes_every_guard_the_circle_touches() {
        let radius = SkillRanks::default().with(SkillPath::WideNet, 10).hack_radius();
        let hurtbox = EnemyKind::Warden.hurtbox();
        // The crosshair 130 from the Hacker, in reach. One guard 160 from the
        // Hacker, past where a hack used to stop; one at the circle's middle;
        // one whose middle is just outside the circle but whose body is in it.
        let edge = 50.0 - (radius + hurtbox - 1.0);
        let (mut crew, guards) = hacker_among(&[80.0, 50.0, edge]);
        let at = crew.at;
        assert!(edge.abs() < 80.0, "on the clear floor");
        crew.press_q(at + Vec2::X * 50.0);
        for (guard, what) in guards.iter().zip(["far from the Hacker", "in the middle", "at the edge"]) {
            assert!(crew.app.world().get::<Enemy>(*guard).unwrap().is_hacked(), "{what}");
        }
        assert!(crew.ability().cooldown > 0.0, "spent");
    }

    #[test]
    fn a_hack_out_of_reach_takes_nobody_and_stays_ready() {
        // The crosshair 155 from the Hacker: the circle reaches back over
        // guards in range, but a hack only goes off where its circle lights up.
        let (mut crew, guards) = hacker_among(&[0.0, 70.0]);
        let at = crew.at;
        assert!(!hack_in_reach(crew.app.world().resource::<RoomGrid>(), at - Vec2::X * 80.0, at + Vec2::X * 75.0));
        crew.press_q(at + Vec2::X * 75.0);
        for guard in guards {
            assert!(!crew.app.world().get::<Enemy>(guard).unwrap().is_hacked());
        }
        assert_eq!(crew.ability().cooldown, 0.0, "a fizzle stays ready");
    }

    #[test]
    fn a_hack_never_reaches_through_a_wall_into_the_next_room() {
        let crew = Crew::hacker(Active::Hack, SkillRanks::default());
        let grid = crew.app.world().resource::<RoomGrid>();
        // Two open tiles close together, with a wall between them.
        let open: Vec<Vec2> = (0..ROWS)
            .flat_map(|row| (0..COLS).map(move |col| (col, row)))
            .map(|(col, row)| grid.tile_center(col, row))
            .filter(|p| !grid.collides(*p, Vec2::splat(6.0)))
            .collect();
        let (a, b) = open
            .iter()
            .flat_map(|a| open.iter().map(move |b| (*a, *b)))
            .find(|(a, b)| a.distance(*b) <= 40.0 && !grid.line_of_sight(*a, *b))
            .expect("a wall on the deck");
        assert!(!hack_catches(grid, a, a, 100.0, b, 7.5), "walled off from the Hacker and the middle alike");
        assert!(hack_catches(grid, a, b, 100.0, b, 7.5), "in sight of the middle");
        assert!(hack_catches(grid, b, a, 100.0, b, 7.5), "in sight of the Hacker");
    }

    #[test]
    fn a_blackout_merges_into_the_one_running() {
        let mut blackout = Blackout::default();
        blackout.cast(1, BlackoutStats { life: 8.0, dps: 14.0 });
        blackout.cast(2, BlackoutStats { life: 4.0, dps: 0.0 });
        assert_eq!((blackout.left, blackout.dps, blackout.owner), (8.0, 14.0, 2), "the longer and stronger, to the newer caster");
        // Once it's run out, a new one starts afresh: no burn left over.
        blackout.left = 0.0;
        blackout.cast(3, BlackoutStats { life: 4.0, dps: 0.0 });
        assert_eq!((blackout.left, blackout.dps, blackout.owner), (4.0, 0.0, 3));
    }

    /// Crew hits seen so far, in full.
    #[derive(Resource, Default)]
    struct HitsSeen(Vec<CrewHit>);

    /// Blackout-coloured sparks shown so far.
    #[derive(Resource, Default)]
    struct BlackoutSparks(u32);

    /// A Hacker with `ranks` and a blackout on Q, a stunned Warden and a
    /// stunned hacked one in front of them, and every crew hit and blackout
    /// spark logged. Returns the crew and both guards.
    fn blackout_crew(ranks: SkillRanks) -> (Crew, Entity, Entity) {
        let mut crew = Crew::hacker(Active::Blackout, ranks);
        crew.app
            .init_resource::<HitsSeen>()
            .init_resource::<BlackoutSparks>()
            .add_systems(Update, |mut hits: MessageReader<CrewHit>, mut seen: ResMut<HitsSeen>| seen.0.extend(hits.read().copied()))
            .add_observer(|fx: On<Fx>, mut sparks: ResMut<BlackoutSparks>| {
                if matches!(fx.kind, FxKind::Spark) && fx.color == BLACKOUT_COLOR {
                    sparks.0 += 1;
                }
            });
        let at = crew.at;
        let station = crew.guard(EnemyKind::Warden, at + Vec2::X * 40.0);
        let turned = crew.guard(EnemyKind::Warden, at + Vec2::X * 60.0);
        for guard in [station, turned] {
            crew.app.world_mut().get_mut::<Enemy>(guard).unwrap().stun(1000.0);
        }
        crew.app.world_mut().get_mut::<Enemy>(turned).unwrap().hack();
        (crew, station, turned)
    }

    #[test]
    fn a_deep_freeze_blackout_lasts_longer() {
        let ranks = SkillRanks::default().with(SkillPath::DeepFreeze, 10);
        let life = ranks.blackout().life;
        assert!(life > BLACKOUT_LIFE);
        let (mut crew, ..) = blackout_crew(ranks);
        let at = crew.at;
        let fresh = crew.guard(EnemyKind::Warden, at - Vec2::X * 40.0);
        crew.press_q(at + Vec2::X * 100.0);
        let active = crew.ability().active;
        assert!((active - life).abs() < 2.0 * DT, "ability active {active}, life {life}");
        let shown = ability_status(Active::Blackout, &crew.ability().clone(), &Boons::default());
        assert_eq!(shown, Some((format!("ACTIVE {:.0}s", life.ceil()), false)));
        // Past where a plain blackout ends, it still holds.
        crew.run(((BLACKOUT_LIFE + 1.0) / DT) as usize);
        assert!(crew.app.world().resource::<Blackout>().left > 0.0);
        assert!(crew.app.world().get::<Enemy>(fresh).unwrap().look().stunned, "still frozen");
        crew.run(((life - BLACKOUT_LIFE) / DT) as usize);
        assert_eq!(crew.app.world().resource::<Blackout>().left, 0.0, "over");

        // A plain one runs its usual time.
        let (mut plain, ..) = blackout_crew(SkillRanks::default());
        plain.press_q(plain.at + Vec2::X * 100.0);
        assert!((plain.ability().active - BLACKOUT_LIFE).abs() < 2.0 * DT);
        plain.run(((BLACKOUT_LIFE + 0.1) / DT) as usize);
        assert_eq!(plain.app.world().resource::<Blackout>().left, 0.0);
    }

    #[test]
    fn a_deep_freeze_burns_the_frozen_to_the_hackers_name() {
        let ranks = SkillRanks::default().with(SkillPath::DeepFreeze, 10);
        let dps = ranks.blackout().dps;
        let (mut crew, station, turned) = blackout_crew(ranks);
        let (before, turned_before) = (crew.toughness(station), crew.toughness(turned));
        crew.press_q(crew.at + Vec2::X * 100.0);
        // The cast's own sparks, one a guard, show a frame later: not the burn's.
        crew.run(1);
        crew.app.world_mut().resource_mut::<BlackoutSparks>().0 = 0;
        crew.run(59);
        let burned = before - crew.toughness(station);
        // Four pulses in a second, give or take one at the edge.
        assert!((burned - dps).abs() <= dps * BURN_PULSE + 0.01, "burned {burned} in a second at {dps} a second");
        assert_eq!(crew.toughness(turned), turned_before, "the crew's own guard isn't burned");
        let hits = crew.app.world().resource::<HitsSeen>().0.clone();
        assert!(!hits.is_empty() && hits.iter().all(|h| h.owner == HOST_ID && !h.drains), "to the Hacker's name: {hits:?}");
        let dealt: f32 = hits.iter().map(|h| h.dealt).sum();
        assert!((dealt - burned).abs() < 0.01, "every bit of it reported: {dealt} of {burned}");
        assert_eq!(crew.app.world().resource::<BlackoutSparks>().0 as usize, hits.len(), "a spark a burn");

        // Burned down, the kill's the Hacker's.
        let mut health = crew.health(station);
        (health.current, health.shield) = (1.0, 0.0);
        crew.app.world_mut().resource_mut::<HitsSeen>().0.clear();
        crew.run((BURN_PULSE / DT) as usize + 2);
        let hits = &crew.app.world().resource::<HitsSeen>().0;
        assert!(hits.iter().any(|h| h.owner == HOST_ID && h.killed), "{hits:?}");
    }

    #[test]
    fn a_plain_blackout_burns_nobody() {
        let (mut crew, station, _) = blackout_crew(SkillRanks::default());
        let before = crew.toughness(station);
        crew.press_q(crew.at + Vec2::X * 100.0);
        // The cast's own sparks, one a guard, show a frame later: not a burn's.
        crew.run(1);
        crew.app.world_mut().resource_mut::<BlackoutSparks>().0 = 0;
        crew.run(120);
        assert_eq!(crew.toughness(station), before);
        assert!(crew.app.world().resource::<HitsSeen>().0.is_empty());
        assert_eq!(crew.app.world().resource::<BlackoutSparks>().0, 0);
        assert!(crew.app.world().get::<Enemy>(station).unwrap().look().stunned, "frozen all the same");
    }

    /// A Gunner with a laser on Q and `ranks` in the lead.
    fn laser_crew(ranks: SkillRanks) -> Crew {
        Crew::with(Loadout { active: Some(Active::Laser), skills: ranks, ..Loadout::new(PirateClass::Gunner) })
    }

    impl Crew {
        /// The lead's laser, if it's firing.
        fn laser(&mut self) -> Option<Laser> {
            let mut lasers = self.app.world_mut().query::<&Laser>();
            lasers.iter(self.app.world()).next().cloned()
        }

        /// Fires the laser along +x and runs until `guard` dies, or the beam
        /// runs out. Returns whether it died.
        fn burn(&mut self, guard: Entity) -> bool {
            self.press_q(self.at + Vec2::X * 100.0);
            while self.laser().is_some() {
                if self.app.world().get::<Health>(guard).is_none_or(Health::is_dead) {
                    return true;
                }
                self.run(1);
            }
            false
        }
    }

    #[test]
    fn a_focus_lens_fires_the_laser_longer() {
        let ranks = SkillRanks::default().with(SkillPath::FocusLens, 10);
        let life = ranks.laser().life;
        assert!(life > LASER_LIFE);
        let mut crew = laser_crew(ranks);
        crew.press_q(crew.at + Vec2::X * 100.0);
        assert!((crew.ability().active - life).abs() < 2.0 * DT, "the HUD shows its whole time");
        crew.run(((LASER_LIFE + 0.5) / DT) as usize);
        assert!(crew.laser().is_some(), "past where a plain laser stops");
        crew.run(((life - LASER_LIFE) / DT) as usize);
        assert!(crew.laser().is_none(), "over");
    }

    #[test]
    fn a_feedback_loop_kill_keeps_the_beam_firing_and_cuts_the_cooldown() {
        let ranks = SkillRanks::default().with(SkillPath::Feedback, 6);
        let feedback = ranks.feedback().unwrap();
        let mut crew = laser_crew(ranks);
        let at = crew.at;
        let guard = crew.guard(EnemyKind::SentryDrone, at + Vec2::X * 30.0);
        crew.app.world_mut().get_mut::<Enemy>(guard).unwrap().stun(1000.0);
        assert!(crew.burn(guard), "the beam kills it");
        let laser = crew.laser().expect("still firing");
        let total = laser.left + laser.age;
        assert!((total - (LASER_LIFE + feedback.extend)).abs() < 2.0 * DT, "fires {total}s in all");
        let ability = crew.ability().clone();
        assert!((ability.active - laser.left).abs() < 2.0 * DT, "the HUD keeps up");
        let expected = LASER_COOLDOWN - laser.age - feedback.refund;
        assert!((ability.cooldown - expected).abs() < 3.0 * DT, "cooldown {} expected {expected}", ability.cooldown);

        // Cooled down while still firing, Q waits for the beam to end.
        crew.ability().cooldown = 0.0;
        crew.press_q(at + Vec2::X * 100.0);
        let mut lasers = crew.app.world_mut().query::<&Laser>();
        assert_eq!(lasers.iter(crew.app.world()).count(), 1, "one beam at a time");
        assert_eq!(crew.ability().cooldown, 0.0, "and Q stays ready");
    }

    #[test]
    fn a_plain_laser_kill_gives_nothing_back() {
        let mut crew = laser_crew(SkillRanks::default());
        let at = crew.at;
        let guard = crew.guard(EnemyKind::SentryDrone, at + Vec2::X * 30.0);
        crew.app.world_mut().get_mut::<Enemy>(guard).unwrap().stun(1000.0);
        assert!(crew.burn(guard));
        let laser = crew.laser().expect("still firing");
        assert!((laser.left + laser.age - LASER_LIFE).abs() < 2.0 * DT);
        let ability = crew.ability().clone();
        assert!((ability.cooldown - (LASER_COOLDOWN - laser.age)).abs() < 3.0 * DT);
    }

    impl Crew {
        /// A blockade, down, across a doorway centred on `at`.
        fn blockade(&mut self, at: Vec2) -> Entity {
            let mut query = self.app.world_mut().query_filtered::<Entity, With<Blockade>>();
            let before: Vec<Entity> = query.iter(self.app.world()).collect();
            kiosk::spawn_blockade(&mut self.app.world_mut().commands(), at, false, 0);
            self.app.world_mut().flush();
            query.iter(self.app.world()).find(|e| !before.contains(e)).expect("just spawned")
        }

        fn up(&self, blockade: Entity) -> u32 {
            self.app.world().get::<Blockade>(blockade).unwrap().up
        }

        fn credits(&self) -> u32 {
            self.app.world().get::<Player>(self.lead).unwrap().credits
        }
    }

    /// A Hacker with `ranks` and an override on Q, and every blockade on the
    /// deck taken away.
    fn override_crew(ranks: SkillRanks) -> Crew {
        let mut crew = Crew::hacker(Active::Override, ranks);
        let mut blockades = crew.app.world_mut().query_filtered::<Entity, With<Blockade>>();
        for entity in blockades.iter(crew.app.world()).collect::<Vec<_>>() {
            crew.app.world_mut().despawn(entity);
        }
        crew.app.update();
        crew
    }

    #[test]
    fn an_override_raises_the_blockade_aimed_at_for_free() {
        let mut crew = override_crew(SkillRanks::default());
        let at = crew.at;
        let aimed = crew.blockade(at + Vec2::X * 100.0);
        let beside = crew.blockade(at + Vec2::new(100.0, 70.0));
        let credits = crew.credits();
        crew.press_q(at + Vec2::new(100.0, 10.0));
        assert_eq!(crew.up(aimed), OVERRIDE_LIFE.ceil() as u32);
        assert_eq!(crew.up(beside), 0, "only the one aimed at");
        assert_eq!(crew.credits(), credits, "free");
        let ability = crew.ability().clone();
        assert_eq!((ability.cooldown, ability.active), (OVERRIDE_COOLDOWN, OVERRIDE_LIFE));
        crew.run(((OVERRIDE_LIFE + 0.1) / DT) as usize);
        assert_eq!(crew.up(aimed), 0, "dropped in its time");
    }

    #[test]
    fn an_override_starts_an_acid_sprayer_for_its_own_time() {
        let ranks = SkillRanks::default().with(SkillPath::Deadbolt, 3);
        let life = ranks.override_life();
        let mut crew = override_crew(ranks);
        let at = crew.at + Vec2::X * 100.0;
        let mut query = crew.app.world_mut().query_filtered::<Entity, With<Blockade>>();
        kiosk::spawn_blocker(&mut crew.app.world_mut().commands(), Blockade::of(BlockadeKind::Acid, false, 0), at);
        crew.app.world_mut().flush();
        let sprayer = query.iter(crew.app.world()).next().expect("just spawned");
        let credits = crew.credits();
        crew.press_q(at);
        assert_eq!(crew.up(sprayer), life.ceil() as u32);
        assert_eq!(crew.credits(), credits, "free");
        assert!(crew.app.world().resource::<RoomGrid>().barred_tiles().is_empty(), "it bars nobody");
        crew.run(((life + 0.1) / DT) as usize);
        assert_eq!(crew.up(sprayer), 0, "stopped in its time");
    }

    #[test]
    fn a_deadbolt_holds_an_overridden_blockade_longer() {
        let ranks = SkillRanks::default().with(SkillPath::Deadbolt, 10);
        let life = ranks.override_life();
        assert!(life > OVERRIDE_LIFE + 1.0);
        let mut crew = override_crew(ranks);
        let at = crew.at;
        let blockade = crew.blockade(at + Vec2::X * 100.0);
        crew.press_q(at + Vec2::X * 100.0);
        assert_eq!(crew.up(blockade), life.ceil() as u32);
        assert_eq!(crew.ability().active, life, "the HUD shows its whole time");
        crew.run(((OVERRIDE_LIFE + 0.5) / DT) as usize);
        assert!(crew.up(blockade) > 0, "past where a plain override drops");
    }

    #[test]
    fn an_override_with_nothing_aimed_at_fizzles_and_stays_ready() {
        let mut crew = override_crew(SkillRanks::default());
        let at = crew.at;
        let near = crew.blockade(at + Vec2::X * 100.0);
        let far = crew.blockade(at - Vec2::X * (kiosk::OVERRIDE_RANGE + 20.0));
        // Wide of the near one.
        crew.press_q(at + Vec2::new(100.0, kiosk::OVERRIDE_AIM + 10.0));
        // Right on the far one, out of the Hacker's reach.
        crew.press_q(at - Vec2::X * (kiosk::OVERRIDE_RANGE + 20.0));
        assert_eq!((crew.up(near), crew.up(far)), (0, 0));
        let ability = crew.ability().clone();
        assert_eq!((ability.cooldown, ability.active), (0.0, 0.0), "still ready");
    }

    #[test]
    fn an_override_on_a_raised_blockade_keeps_it_up_longer() {
        let mut crew = override_crew(SkillRanks::default());
        let at = crew.at;
        let blockade = crew.blockade(at + Vec2::X * 100.0);
        crew.press_q(at + Vec2::X * 100.0);
        crew.run((4.0 / DT) as usize);
        assert_eq!(crew.up(blockade), OVERRIDE_LIFE.ceil() as u32 - 4);
        crew.ability().cooldown = 0.0;
        crew.press_q(at + Vec2::X * 100.0);
        assert_eq!(crew.up(blockade), OVERRIDE_LIFE.ceil() as u32, "topped back up");
        assert_eq!(crew.ability().cooldown, OVERRIDE_COOLDOWN, "and spent");
        crew.run(((OVERRIDE_LIFE - 0.5) / DT) as usize);
        assert!(crew.up(blockade) > 0, "from the second override");
    }
}
