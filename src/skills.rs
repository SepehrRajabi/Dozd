//! Skill trees: each class has a few paths of upgrades, bought rank by rank
//! with the credits a player banks from their runs. A path's first rank
//! unlocks its effect; every rank after that improves it.
//!
//! Solo raids and multiplayer runs keep separate progressions (`Track`): each
//! banks only its own runs' payouts and has its own ranks, and a session
//! plays with the ranks of its own. What a machine has bought is its
//! `Progression`, both kept in the DOZD folder. The
//! ranks of the class a pirate plays travel to the host in their `Loadout` as
//! `SkillRanks`, and the host spawns them with it. For now the host takes a
//! joiner's ranks on trust; trusted progression servers come later.
//!
//! Banked credits also buy guns that have a price (`GunKind::price`), for
//! good, in one progression. Solo, a bought gun is simply kept. For
//! multiplayer, a gun is bought in a crew lobby: its server signs a `Receipt`
//! for it, which the multiplayer progress keeps, and a loadout carries it
//! only while its session's server accepts the receipt (see `trust` and
//! `carries`). The host takes a joiner's word for their bank, though.
//!
//! The Bulwark's paths all build on their riot shield:
//! - Mirror plate: shots the shield stops bounce back at the station, weaker
//!   and not always on target.
//! - Charge siphon: a raised shield inside a Conductor's field drinks its
//!   charge, running longer.
//! - Bastion: raising the shield throws a short-lived bubble around the
//!   crewmates nearby that soaks up harm. They can't steer or drop it.
//!
//! The Hacker's paths each widen one of their abilities, from the first rank
//! on, with nothing to unlock:
//! - Wide net: a hack takes the guards further from the crosshair.
//! - Deep freeze: a blackout freezes longer, and burns the frozen guards.
//! - Deadbolt: a blocker started by an override, barrier or acid sprayer, runs longer.
//!
//! The Gunner's paths split between their two actives:
//! - Focus lens: the laser fires longer and kicks less, from the first rank.
//! - Feedback loop: every guard the laser kills keeps it firing a little
//!   longer and takes some of its cooldown off.
//! - Hot swap: with the spare gun, the guns not in hand reload themselves.

use std::collections::BTreeMap;
use std::fs;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::GameState;
use crate::abilities::Active;
use crate::class::{BLACKOUT_LIFE, HACK_RADIUS, LASER_LIFE, LocalLoadout, OVERRIDE_LIFE, PirateClass};
use crate::net::{LocalPlayer, NetMode};
use crate::guns::GunKind;
use crate::trust::{AcceptedGuns, Receipt};
use crate::player::Player;
use crate::settings::config_file;

/// One line of upgrades in a class's tree.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SkillPath {
    /// Bulwark: the riot shield reflects the shots it stops.
    Reflect,
    /// Bulwark: the raised riot shield drains Conductors' fields to run longer.
    Siphon,
    /// Bulwark: raising the riot shield bubbles the crewmates nearby.
    Bastion,
    /// Hacker: a hack reaches further around the crosshair.
    WideNet,
    /// Hacker: a blackout lasts longer and hurts the guards it freezes.
    DeepFreeze,
    /// Gunner: the laser fires longer and kicks less.
    FocusLens,
    /// Gunner: the laser's kills keep it firing and shorten its cooldown.
    Feedback,
    /// Gunner: with the spare gun, holstered guns reload themselves.
    HotSwap,
    /// Hacker: a blocker started by an override runs longer.
    Deadbolt,
}

/// Credits to buy each rank of the mirror plate, first to last.
const REFLECT_COSTS: [u32; 6] = [1500, 2000, 2600, 3300, 4100, 5000];
/// The share of a reflected shot's damage it keeps, by rank.
const REFLECT_DAMAGE: [f32; 6] = [0.30, 0.38, 0.46, 0.54, 0.62, 0.70];
/// Odds a reflected shot goes wide instead of seeking a guard, by rank.
const REFLECT_MISS: [f32; 6] = [0.50, 0.42, 0.35, 0.28, 0.21, 0.15];

/// Credits to buy each rank of the charge siphon, first to last.
const SIPHON_COSTS: [u32; 6] = [1200, 1600, 2100, 2700, 3400, 4200];
/// Seconds of riot shield charge won back each second inside a Conductor's
/// field while it's raised, by rank. The shield burns one a second, so from
/// the fifth rank on it no longer runs down in a field, and past it fills.
const SIPHON_RATE: [f32; 6] = [0.35, 0.50, 0.65, 0.80, 1.00, 1.20];

/// Credits to buy each rank of the bastion, first to last.
const BASTION_COSTS: [u32; 11] = [1800, 900, 1050, 1200, 1400, 1600, 1850, 2100, 2400, 2750, 3150];

/// Credits to buy each rank of the wide net, first to last.
const WIDE_NET_COSTS: [u32; 10] = [1000, 1150, 1300, 1500, 1700, 1950, 2200, 2500, 2850, 3250];
/// How much further around the crosshair a hack reaches with each rank.
const WIDE_NET_STEP: f32 = 6.0;

/// Credits to buy each rank of the deep freeze, first to last.
const DEEP_FREEZE_COSTS: [u32; 10] = [1300, 1500, 1750, 2000, 2300, 2650, 3000, 3400, 3850, 4350];
/// Seconds longer a blackout lasts with each rank.
const DEEP_FREEZE_STEP: f32 = 0.4;
/// Damage a second a blackout deals each guard it freezes, by rank: at the
/// top, over its whole 8 s, enough to finish a Sentry Drone and most of a
/// Stalker, but only a fifth of a Brute.
const DEEP_FREEZE_DPS: [f32; 10] = [1.5, 2.0, 2.5, 3.0, 3.5, 4.5, 5.0, 6.0, 7.0, 8.0];

/// Credits to buy each rank of the focus lens, first to last.
const FOCUS_LENS_COSTS: [u32; 10] = [1100, 1250, 1450, 1650, 1900, 2150, 2450, 2800, 3200, 3650];
/// Seconds longer the laser fires with each rank.
const FOCUS_LENS_STEP: f32 = 0.2;
/// How much of the laser's kick each rank steadies: at the top, 40% is left.
const FOCUS_LENS_STEADY: f32 = 0.06;

/// Credits to buy each rank of the feedback loop, first to last.
const FEEDBACK_COSTS: [u32; 6] = [1600, 2100, 2700, 3400, 4200, 5100];
/// Seconds of beam each guard the laser kills adds, by rank.
const FEEDBACK_EXTEND: [f32; 6] = [0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
/// Seconds each guard the laser kills takes off its cooldown, by rank.
const FEEDBACK_REFUND: [f32; 6] = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0];

/// Credits to buy each rank of the hot swap, first to last.
const HOT_SWAP_COSTS: [u32; 8] = [1700, 1100, 1300, 1500, 1750, 2000, 2300, 2650];
/// How fast a holstered gun reloads, as a share of its usual reload, by rank:
/// past the sixth, faster than in hand.
const HOT_SWAP_RATE: [f32; 8] = [0.35, 0.45, 0.55, 0.65, 0.75, 0.9, 1.05, 1.2];

/// Credits to buy each rank of the deadbolt, first to last.
const DEADBOLT_COSTS: [u32; 10] = [1200, 1350, 1550, 1750, 2000, 2300, 2600, 2950, 3350, 3800];
/// Seconds longer a blocker started by an override runs with each rank.
const DEADBOLT_STEP: f32 = 1.2;

/// A Gunner's laser at some rank of the focus lens.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LaserStats {
    /// Seconds it fires for.
    pub life: f32,
    /// The share of its kick left.
    pub kick: f32,
}

/// A rank's feedback loop: what each guard the laser kills gives back.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FeedbackStats {
    /// Seconds more the beam fires.
    pub extend: f32,
    /// Seconds off the laser's cooldown.
    pub refund: f32,
}

/// A hacker's blackout at some rank of the deep freeze.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BlackoutStats {
    /// Seconds it freezes every guard on the deck.
    pub life: f32,
    /// Damage a second it deals each guard it freezes; 0 below the first rank.
    pub dps: f32,
}

/// A piece of a path's description: plain words, or one of the numbers its
/// ranks raise, for the menu to pick out.
#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    pub text: String,
    pub stat: bool,
}

fn words(text: impl Into<String>) -> Part {
    Part { text: text.into(), stat: false }
}

fn stat(text: impl Into<String>) -> Part {
    Part { text: text.into(), stat: true }
}

/// A rank's mirror plate: what reflected shots keep, and how often they miss.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ReflectStats {
    /// The share of the stopped shot's damage the reflection carries.
    pub damage: f32,
    /// Odds the reflection flies off at random rather than at a guard.
    pub miss: f32,
}

/// A rank's bastion bubble.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BastionStats {
    /// Seconds each bubble lasts.
    pub life: f32,
    /// Damage each bubble soaks up before it pops.
    pub strength: f32,
    /// Seconds after throwing bubbles before raising the shield throws more.
    pub cooldown: f32,
    /// How close crewmates must be to the Bulwark, walls blocking, to get one.
    pub radius: f32,
}

impl SkillPath {
    pub const ALL: [SkillPath; 9] = [
        Self::Reflect,
        Self::Siphon,
        Self::Bastion,
        Self::WideNet,
        Self::DeepFreeze,
        Self::FocusLens,
        Self::Feedback,
        Self::HotSwap,
        Self::Deadbolt,
    ];

    pub fn class(self) -> PirateClass {
        match self {
            Self::Reflect | Self::Siphon | Self::Bastion => PirateClass::Bulwark,
            Self::WideNet | Self::DeepFreeze | Self::Deadbolt => PirateClass::Hacker,
            Self::FocusLens | Self::Feedback | Self::HotSwap => PirateClass::Gunner,
        }
    }

    /// The active ability it builds on: it does nothing for a pirate who
    /// picked the class's other one.
    pub fn active(self) -> Active {
        match self {
            Self::Reflect | Self::Siphon | Self::Bastion => Active::RiotShield,
            Self::WideNet => Active::Hack,
            Self::DeepFreeze => Active::Blackout,
            Self::FocusLens | Self::Feedback => Active::Laser,
            Self::HotSwap => Active::SpareGun,
            Self::Deadbolt => Active::Override,
        }
    }

    /// Whether its first rank unlocks something new, rather than improving
    /// what the ability already does.
    pub fn unlocks(self) -> bool {
        !matches!(self, Self::WideNet | Self::DeepFreeze | Self::FocusLens | Self::Deadbolt)
    }

    /// A class's paths, in the order its tree shows them.
    pub fn of(class: PirateClass) -> impl Iterator<Item = SkillPath> {
        Self::ALL.into_iter().filter(move |p| p.class() == class)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Reflect => "MIRROR PLATE",
            Self::Siphon => "CHARGE SIPHON",
            Self::Bastion => "BASTION",
            Self::WideNet => "WIDE NET",
            Self::DeepFreeze => "DEEP FREEZE",
            Self::FocusLens => "FOCUS LENS",
            Self::Feedback => "FEEDBACK LOOP",
            Self::HotSwap => "HOT SWAP",
            Self::Deadbolt => "DEADBOLT",
        }
    }

    /// What the path does, in a line.
    pub fn blurb(self) -> &'static str {
        match self {
            Self::Reflect => "The riot shield throws the shots it stops back at the station",
            Self::Siphon => "A raised riot shield drinks a Conductor's field to run longer",
            Self::Bastion => "Raising the riot shield bubbles the crewmates nearby",
            Self::WideNet => "A hack takes the guards further from the crosshair",
            Self::DeepFreeze => "A blackout freezes longer and burns the guards it holds",
            Self::FocusLens => "The laser fires longer and kicks less",
            Self::Feedback => "Laser kills extend the beam and cut its cooldown",
            Self::HotSwap => "Guns in the holster reload themselves",
            Self::Deadbolt => "An override keeps its blocker running longer",
        }
    }

    /// How many ranks it has: the unlock, if it has one, and its upgrades.
    pub fn max_rank(self) -> u8 {
        self.costs().len() as u8
    }

    fn costs(self) -> &'static [u32] {
        match self {
            Self::Reflect => &REFLECT_COSTS,
            Self::Siphon => &SIPHON_COSTS,
            Self::Bastion => &BASTION_COSTS,
            Self::WideNet => &WIDE_NET_COSTS,
            Self::DeepFreeze => &DEEP_FREEZE_COSTS,
            Self::FocusLens => &FOCUS_LENS_COSTS,
            Self::Feedback => &FEEDBACK_COSTS,
            Self::HotSwap => &HOT_SWAP_COSTS,
            Self::Deadbolt => &DEADBOLT_COSTS,
        }
    }

    /// Credits to buy `rank` (the first is 1), or `None` past the last.
    pub fn cost(self, rank: u8) -> Option<u32> {
        self.costs().get((rank as usize).checked_sub(1)?).copied()
    }

    /// What having `rank` of it does, as a short line: empty at rank 0 for a
    /// path that unlocks something, the ability as it comes otherwise.
    #[cfg(test)]
    pub fn describe(self, rank: u8) -> String {
        self.describe_parts(rank).into_iter().map(|part| part.text).collect()
    }

    /// `describe`, in pieces, with the numbers its ranks raise marked. Every
    /// rank of a path has the same pieces in the same order, so the menu can
    /// line one rank's numbers up against the next's.
    pub fn describe_parts(self, rank: u8) -> Vec<Part> {
        let ranks = SkillRanks::default().with(self, rank);
        match self {
            Self::Reflect => ranks.reflect().map(|s| {
                vec![
                    words("Reflects at "),
                    stat(format!("{:.0}%", s.damage * 100.0)),
                    words(" damage, "),
                    stat(format!("{:.0}%", s.miss * 100.0)),
                    words(" miss"),
                ]
            }),
            Self::Siphon => ranks.siphon().map(|rate| vec![stat(format!("+{rate:.2}s")), words(" of shield a second in a field")]),
            Self::Bastion => ranks.bastion().map(|s| {
                vec![
                    stat(format!("{:.0} HP", s.strength)),
                    words(" for "),
                    stat(format!("{:.1}s", s.life)),
                    words(", reach "),
                    stat(format!("{:.0}", s.radius)),
                    words(", every "),
                    stat(format!("{:.0}s", s.cooldown)),
                ]
            }),
            Self::WideNet => Some(vec![
                words("Hacks guards within "),
                stat(format!("{:.0}", ranks.hack_radius())),
                words(" of the crosshair"),
            ]),
            Self::DeepFreeze => {
                let s = ranks.blackout();
                let mut parts = vec![words("Freezes the deck for "), stat(format!("{:.1}s", s.life))];
                if s.dps > 0.0 {
                    parts.extend([words(", burning "), stat(format!("{:.1}", s.dps)), words(" a second")]);
                }
                Some(parts)
            }
            Self::FocusLens => {
                let s = ranks.laser();
                Some(vec![
                    words("Fires for "),
                    stat(format!("{:.1}s", s.life)),
                    words(", kick "),
                    stat(format!("{:.0}%", s.kick * 100.0)),
                ])
            }
            Self::Feedback => ranks.feedback().map(|s| {
                vec![
                    words("A kill: "),
                    stat(format!("+{:.1}s", s.extend)),
                    words(" of beam, "),
                    stat(format!("-{:.1}s", s.refund)),
                    words(" cooldown"),
                ]
            }),
            Self::HotSwap => ranks.hot_swap().map(|rate| {
                vec![words("Holstered guns reload at "), stat(format!("{:.0}%", rate * 100.0)), words(" speed")]
            }),
            Self::Deadbolt => Some(vec![words("An override runs a blocker for "), stat(format!("{:.1}s", ranks.override_life()))]),
        }
        .unwrap_or_default()
    }

    /// By its code name, e.g. `reflect`, as saved and typed on the command line.
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| format!("{p:?}").eq_ignore_ascii_case(raw.trim()))
    }
}

/// The ranks a pirate has in each path of their class's tree. Paths not
/// listed are at rank 0, locked.
#[derive(Component, Serialize, Deserialize, Clone, Default, PartialEq, Eq, Debug)]
pub struct SkillRanks(BTreeMap<SkillPath, u8>);

impl SkillRanks {
    pub fn rank(&self, path: SkillPath) -> u8 {
        self.0.get(&path).copied().unwrap_or(0)
    }

    /// The same, with `path` at `rank` (clamped to its last).
    pub fn with(mut self, path: SkillPath, rank: u8) -> Self {
        self.set(path, rank);
        self
    }

    pub fn set(&mut self, path: SkillPath, rank: u8) {
        let rank = rank.min(path.max_rank());
        if rank == 0 {
            self.0.remove(&path);
        } else {
            self.0.insert(path, rank);
        }
    }

    /// Every path with a rank, and its rank.
    pub fn iter(&self) -> impl Iterator<Item = (SkillPath, u8)> + '_ {
        self.0.iter().map(|(&p, &r)| (p, r))
    }

    /// Makes ranks from another machine legal for `class`: only its own
    /// paths, none past their last rank.
    pub fn sanitized(self, class: PirateClass) -> Self {
        Self(
            self.0
                .into_iter()
                .filter(|(p, r)| p.class() == class && *r > 0)
                .map(|(p, r)| (p, r.min(p.max_rank())))
                .collect(),
        )
    }

    /// The index into a path's per-rank tables, if it's unlocked.
    fn index(&self, path: SkillPath) -> Option<usize> {
        (self.rank(path) as usize).checked_sub(1)
    }

    /// The mirror plate, if unlocked.
    pub fn reflect(&self) -> Option<ReflectStats> {
        let i = self.index(SkillPath::Reflect)?;
        Some(ReflectStats { damage: REFLECT_DAMAGE[i], miss: REFLECT_MISS[i] })
    }

    /// The charge siphon, if unlocked: seconds of shield won back each second.
    pub fn siphon(&self) -> Option<f32> {
        Some(SIPHON_RATE[self.index(SkillPath::Siphon)?])
    }

    /// How far around the crosshair a hack reaches: `HACK_RADIUS`, and more
    /// with each rank of the wide net.
    pub fn hack_radius(&self) -> f32 {
        HACK_RADIUS + WIDE_NET_STEP * self.rank(SkillPath::WideNet) as f32
    }

    /// How long a blackout freezes the deck and how hard it burns the frozen:
    /// `BLACKOUT_LIFE` and no burn, and more of both with each rank of the deep
    /// freeze.
    pub fn blackout(&self) -> BlackoutStats {
        let rank = self.rank(SkillPath::DeepFreeze);
        BlackoutStats {
            life: BLACKOUT_LIFE + DEEP_FREEZE_STEP * rank as f32,
            dps: self.index(SkillPath::DeepFreeze).map_or(0.0, |i| DEEP_FREEZE_DPS[i]),
        }
    }

    /// How long a laser fires and how much it kicks: `LASER_LIFE` and all of
    /// it, longer and steadier with each rank of the focus lens.
    pub fn laser(&self) -> LaserStats {
        let rank = self.rank(SkillPath::FocusLens) as f32;
        LaserStats { life: LASER_LIFE + FOCUS_LENS_STEP * rank, kick: 1.0 - FOCUS_LENS_STEADY * rank }
    }

    /// How long a blocker an override starts runs: `OVERRIDE_LIFE`, and
    /// longer with each rank of the deadbolt.
    pub fn override_life(&self) -> f32 {
        OVERRIDE_LIFE + DEADBOLT_STEP * self.rank(SkillPath::Deadbolt) as f32
    }

    /// The feedback loop, if unlocked.
    pub fn feedback(&self) -> Option<FeedbackStats> {
        let i = self.index(SkillPath::Feedback)?;
        Some(FeedbackStats { extend: FEEDBACK_EXTEND[i], refund: FEEDBACK_REFUND[i] })
    }

    /// The hot swap, if unlocked: how fast a holstered gun reloads, as a
    /// share of its usual reload.
    pub fn hot_swap(&self) -> Option<f32> {
        Some(HOT_SWAP_RATE[self.index(SkillPath::HotSwap)?])
    }

    /// The bastion, if unlocked. Rank 1 is the unlock; each of the ten after
    /// it makes the bubble last longer, soak more, reach further and come
    /// back sooner.
    pub fn bastion(&self) -> Option<BastionStats> {
        let step = self.index(SkillPath::Bastion)? as f32;
        Some(BastionStats {
            life: 2.5 + 0.3 * step,
            strength: 25.0 + 8.0 * step,
            cooldown: 24.0 - step,
            radius: 64.0 + 4.0 * step,
        })
    }
}

/// Why a rank couldn't be bought.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuyError {
    /// The path is already at its last rank.
    Maxed,
    /// Not enough credits banked; this many more are needed.
    Short(u32),
}

/// Which progression a session plays with and banks into. Solo raids and
/// multiplayer runs, hosted or joined, each keep their own credits and ranks,
/// and neither touches the other's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum Track {
    #[default]
    Solo,
    Multiplayer,
}

impl Track {
    pub const ALL: [Track; 2] = [Self::Solo, Self::Multiplayer];

    /// The progression a session in `mode` plays with.
    pub fn of(mode: &NetMode) -> Self {
        match mode {
            NetMode::Solo => Self::Solo,
            NetMode::Host { .. } | NetMode::Join { .. } => Self::Multiplayer,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Solo => "SOLO",
            Self::Multiplayer => "MULTIPLAYER",
        }
    }

    /// Where its progress is kept in the DOZD folder.
    fn file(self) -> &'static str {
        match self {
            Self::Solo => "progress-solo.txt",
            Self::Multiplayer => "progress-multiplayer.txt",
        }
    }
}

/// This machine's progressions, solo and multiplayer, kept apart: what each
/// has banked, and the ranks it bought with it.
#[derive(Resource, Clone, Default, PartialEq, Eq, Debug)]
pub struct Progression {
    solo: Progress,
    multiplayer: Progress,
}

impl Progression {
    pub fn get(&self, track: Track) -> &Progress {
        match track {
            Track::Solo => &self.solo,
            Track::Multiplayer => &self.multiplayer,
        }
    }

    pub fn get_mut(&mut self, track: Track) -> &mut Progress {
        match track {
            Track::Solo => &mut self.solo,
            Track::Multiplayer => &mut self.multiplayer,
        }
    }

    /// Both, as `save` left them. Progress from before solo and multiplayer
    /// were kept apart, in `progress.txt`, carries on as the solo progress
    /// until there's solo progress of its own.
    pub fn load() -> Self {
        let solo = Progress::load(Track::Solo).or_else(|| Progress::load_file("progress.txt"));
        Self { solo: solo.unwrap_or_default(), multiplayer: Progress::load(Track::Multiplayer).unwrap_or_default() }
    }

    /// Writes both to the DOZD folder, each to its own file.
    pub fn save(&self) {
        for track in Track::ALL {
            self.get(track).save(track);
        }
    }
}

/// One progression: credits banked from runs and what they bought: ranks in
/// every class's tree, and guns that have a price. Kept in the DOZD folder
/// between launches.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Progress {
    /// Credits banked and not yet spent.
    pub credits: u64,
    ranks: SkillRanks,
    /// The guns with a price bought for good, in the order they were bought.
    /// Solo only: multiplayer buys come with a server's `receipts`.
    guns: Vec<GunKind>,
    /// Multiplayer only: servers' receipts for the guns bought on them.
    receipts: Vec<Receipt>,
}

impl Progress {
    pub fn rank(&self, path: SkillPath) -> u8 {
        self.ranks.rank(path)
    }

    /// The ranks bought in `class`'s tree, as its loadout carries them.
    pub fn for_class(&self, class: PirateClass) -> SkillRanks {
        self.ranks.clone().sanitized(class)
    }

    /// Credits to buy `path`'s next rank, or `None` if it's maxed.
    pub fn next_cost(&self, path: SkillPath) -> Option<u32> {
        path.cost(self.rank(path) + 1)
    }

    /// Spends credits on `path`'s next rank.
    pub fn buy(&mut self, path: SkillPath) -> Result<u8, BuyError> {
        let cost = self.next_cost(path).ok_or(BuyError::Maxed)?;
        if self.credits < cost as u64 {
            return Err(BuyError::Short((cost as u64 - self.credits) as u32));
        }
        self.credits -= cost as u64;
        let rank = self.rank(path) + 1;
        self.ranks.set(path, rank);
        Ok(rank)
    }

    /// Whether a pirate playing this progression can carry `gun`: every gun
    /// without a price, and those bought.
    pub fn owns(&self, gun: GunKind) -> bool {
        gun.price().is_none() || self.guns.contains(&gun)
    }

    /// Spends credits on `gun`, for good. `Maxed` if there's nothing to buy:
    /// it's free, or already bought.
    pub fn buy_gun(&mut self, gun: GunKind) -> Result<(), BuyError> {
        let price = gun.price().filter(|_| !self.owns(gun)).ok_or(BuyError::Maxed)?;
        if self.credits < price as u64 {
            return Err(BuyError::Short((price as u64 - self.credits) as u32));
        }
        self.credits -= price as u64;
        self.guns.push(gun);
        Ok(())
    }

    /// The servers' receipts for the guns bought for multiplayer.
    pub fn receipts(&self) -> &[Receipt] {
        &self.receipts
    }

    /// Keeps a server's receipt for a gun bought on it, unless it's kept
    /// already. Returns whether it's new.
    pub fn add_receipt(&mut self, receipt: Receipt) -> bool {
        let new = !self.receipts.contains(&receipt);
        if new {
            self.receipts.push(receipt);
        }
        new
    }

    /// Adds a run's take to the bank.
    pub fn bank(&mut self, credits: u32) {
        self.credits = self.credits.saturating_add(credits as u64);
    }

    /// What `save` wrote for `track`, if there's a readable file.
    fn load(track: Track) -> Option<Self> {
        Self::load_file(track.file())
    }

    /// What's in the DOZD folder's file `name`, if it's readable.
    fn load_file(name: &str) -> Option<Self> {
        config_file(name).and_then(|path| fs::read_to_string(path).ok()).map(|text| Self::parse(&text))
    }

    /// `credits=N`, one `Path=rank` line each, one `gun=Gun` line for each
    /// gun bought solo and one `receipt=...` line for each receipt kept (see
    /// `Receipt::to_text`); unknown or unreadable lines, guns without a price
    /// and repeats are skipped.
    fn parse(text: &str) -> Self {
        let mut progress = Self::default();
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let (key, value) = (key.trim(), value.trim());
            if key == "receipt" {
                if let Some(receipt) = Receipt::parse(value) {
                    progress.add_receipt(receipt);
                }
            } else if key == "credits" {
                progress.credits = value.parse().unwrap_or(0);
            } else if key == "gun" {
                let gun = GunKind::ALL.into_iter().find(|g| format!("{g:?}").eq_ignore_ascii_case(value));
                if let Some(gun) = gun.filter(|&g| !progress.owns(g)) {
                    progress.guns.push(gun);
                }
            } else if let (Some(path), Ok(rank)) = (SkillPath::parse(key), value.parse::<u8>()) {
                progress.ranks.set(path, rank);
            }
        }
        progress
    }

    fn to_text(&self) -> String {
        let mut text = format!("credits={}\n", self.credits);
        for (path, rank) in self.ranks.iter() {
            text.push_str(&format!("{path:?}={rank}\n"));
        }
        for gun in &self.guns {
            text.push_str(&format!("gun={gun:?}\n"));
        }
        for receipt in &self.receipts {
            text.push_str(&format!("receipt={}\n", receipt.to_text()));
        }
        text
    }

    /// Writes it to `track`'s file in the DOZD folder. Failing to is logged,
    /// not fatal.
    fn save(&self, track: Track) {
        let Some(path) = config_file(track.file()) else { return };
        if let Err(error) = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(&path, self.to_text())) {
            warn!("couldn't save progress to {}: {error}", path.display());
        }
    }
}

/// Whether a pirate in a session of `track` may carry `gun`: any gun without
/// a price; solo, one `progress` bought; in multiplayer, one the session's
/// server accepts (`accepted`), from the receipts it was shown.
pub fn carries(track: Track, progress: &Progress, accepted: &AcceptedGuns, gun: GunKind) -> bool {
    match track {
        _ if gun.price().is_none() => true,
        Track::Solo => progress.owns(gun),
        Track::Multiplayer => accepted.0.contains(&gun),
    }
}

/// Loads this machine's `Progression`, banks each run's payout into the
/// progression of the session it was played in, saves it when it changes,
/// and keeps the local loadout carrying the ranks of its class, and only the
/// guns it owns, from the progression the session plays with. Part of the
/// view: headless runs keep no progress.
pub struct ProgressPlugin;

impl Plugin for ProgressPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Progression::load())
            .init_resource::<Banked>()
            .add_systems(OnEnter(GameState::Playing), |mut banked: ResMut<Banked>| banked.0 = false)
            .add_systems(Update, bank_payout.run_if(in_state(GameState::Over)))
            .add_systems(Update, save_progress)
            // Before the state changes: a session's mode is set the frame
            // before its run starts, and its pirate must spawn with its ranks.
            .add_systems(PreUpdate, sync_loadout_skills);
    }
}

/// Whether this run's payout has gone into the bank yet.
#[derive(Resource, Default)]
struct Banked(bool);

/// Banks what this machine's pirate takes home, once the host has settled the
/// run (and, on a client, once the settled payout has arrived).
fn bank_payout(
    mode: Res<NetMode>,
    mut banked: ResMut<Banked>,
    mut progression: ResMut<Progression>,
    local: Query<&Player, With<LocalPlayer>>,
) {
    if banked.0 {
        return;
    }
    let Ok(player) = local.single() else { return };
    if player.payout > 0 {
        let track = Track::of(&mode);
        let progress = progression.get_mut(track);
        progress.bank(player.payout);
        banked.0 = true;
        info!("banked {} cr, {} in the {} bank", player.payout, progress.credits, track.name().to_lowercase());
    }
}

/// Writes the progressions out whenever they change after loading.
fn save_progress(progression: Res<Progression>) {
    if progression.is_changed() && !progression.is_added() {
        progression.save();
    }
}

/// Keeps the local loadout's ranks those bought for its class, in the
/// progression of the session it's played in (solo out of a session), and
/// its guns only those it `carries` there. A loadout left with no gun gets the
/// blaster pistol. Guns set aside for a session that doesn't let them be
/// carried (`benched`) come back, slots allowing, once it does: a gun bought
/// solo sits out multiplayer sessions, not the solo raids after them, and a
/// joiner's bought gun waits for the host to accept its receipt.
fn sync_loadout_skills(
    mode: Res<NetMode>,
    progression: Res<Progression>,
    accepted: Option<Res<AcceptedGuns>>,
    mut loadout: ResMut<LocalLoadout>,
    mut benched: Local<Vec<GunKind>>,
) {
    let accepted_changed = accepted.as_ref().is_some_and(|a| a.is_changed());
    if !mode.is_changed() && !progression.is_changed() && !loadout.is_changed() && !accepted_changed {
        return;
    }
    let track = Track::of(&mode);
    let progress = progression.get(track);
    let accepted = accepted.as_deref().cloned().unwrap_or_default();
    let carried = |gun: GunKind| carries(track, progress, &accepted, gun);
    let ranks = progress.for_class(loadout.0.class);
    if loadout.0.skills != ranks {
        loadout.0.skills = ranks;
    }
    if loadout.0.guns.iter().any(|&gun| !carried(gun)) {
        let guns = &mut loadout.0.guns;
        for &gun in guns.iter().filter(|&&gun| !carried(gun)) {
            if !benched.contains(&gun) {
                benched.push(gun);
            }
        }
        guns.retain(|&gun| carried(gun));
        if guns.is_empty() {
            guns.push(GunKind::BlasterPistol);
        }
    }
    let back: Vec<GunKind> = benched.iter().copied().filter(|&gun| carried(gun)).collect();
    for gun in back {
        benched.retain(|&g| g != gun);
        if !loadout.0.guns.contains(&gun) && !loadout.0.is_full() {
            loadout.0.guns.push(gun);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::PirateStatus;
    use std::net::{Ipv4Addr, SocketAddr};

    /// Banking and loadout syncing on their own, without the plugin, which
    /// would load and save the real progress files.
    fn app(mode: NetMode) -> App {
        let mut app = App::new();
        let mut progression = Progression::default();
        progression.get_mut(Track::Solo).ranks.set(SkillPath::Reflect, 2);
        progression.get_mut(Track::Multiplayer).ranks.set(SkillPath::Bastion, 5);
        app.insert_resource(mode)
            .insert_resource(progression)
            .insert_resource(LocalLoadout(crate::class::Loadout::new(PirateClass::Bulwark)))
            .init_resource::<AcceptedGuns>()
            .init_resource::<Banked>()
            .add_systems(Update, (sync_loadout_skills, bank_payout));
        app
    }

    fn joined() -> NetMode {
        NetMode::Join { addr: SocketAddr::from((Ipv4Addr::LOCALHOST, 5000)), code: "ABCDEFGH".into() }
    }

    fn pirate(payout: u32) -> (Player, LocalPlayer) {
        let player = Player {
            owner: 0,
            class: PirateClass::Bulwark,
            passive: crate::abilities::Passive::Rally,
            active: Some(Active::RiotShield),
            slot: 0,
            credits: payout,
            items: 0,
            status: PirateStatus::Extracted,
            left_early: false,
            payout,
            deck: 0,
            name: String::new(),
        };
        (player, LocalPlayer)
    }

    #[test]
    fn a_session_plays_with_its_own_progressions_ranks() {
        let mut solo = app(NetMode::Solo);
        solo.update();
        let ranks = &solo.world().resource::<LocalLoadout>().0.skills;
        assert_eq!((ranks.rank(SkillPath::Reflect), ranks.rank(SkillPath::Bastion)), (2, 0));

        // Hosting or joining swaps in the multiplayer ranks, and leaving
        // swaps the solo ones back.
        solo.insert_resource(joined());
        solo.update();
        let ranks = &solo.world().resource::<LocalLoadout>().0.skills;
        assert_eq!((ranks.rank(SkillPath::Reflect), ranks.rank(SkillPath::Bastion)), (0, 5));
        solo.insert_resource(NetMode::Solo);
        solo.update();
        assert_eq!(solo.world().resource::<LocalLoadout>().0.skills.rank(SkillPath::Reflect), 2);
    }

    #[test]
    fn a_run_banks_into_its_own_progression_only() {
        for (mode, track, other) in [(NetMode::Solo, Track::Solo, Track::Multiplayer), (joined(), Track::Multiplayer, Track::Solo)] {
            let mut app = app(mode);
            app.world_mut().spawn(pirate(900));
            app.update();
            app.update();
            let progression = app.world().resource::<Progression>();
            assert_eq!(progression.get(track).credits, 900, "banked once, into {track:?}");
            assert_eq!(progression.get(other).credits, 0, "{other:?} untouched");
        }
    }

    #[test]
    fn every_path_has_its_ranks_and_rising_costs() {
        assert_eq!(SkillPath::Reflect.max_rank(), 6);
        assert_eq!(SkillPath::Siphon.max_rank(), 6);
        assert_eq!(SkillPath::Bastion.max_rank(), 11);
        assert_eq!(SkillPath::WideNet.max_rank(), 10);
        assert_eq!(SkillPath::DeepFreeze.max_rank(), 10);
        assert_eq!(SkillPath::FocusLens.max_rank(), 10);
        assert_eq!(SkillPath::Feedback.max_rank(), 6);
        assert_eq!(SkillPath::HotSwap.max_rank(), 8);
        assert_eq!(SkillPath::Deadbolt.max_rank(), 10);
        for path in SkillPath::ALL {
            assert_eq!(path.cost(0), None);
            assert_eq!(path.cost(path.max_rank() + 1), None);
            // After the unlock, each upgrade costs more than the last.
            let costs: Vec<u32> = (2..=path.max_rank()).filter_map(|r| path.cost(r)).collect();
            assert!(costs.windows(2).all(|w| w[0] < w[1]), "{path:?}: {costs:?}");
        }
    }

    #[test]
    fn each_rank_improves_on_the_last() {
        for rank in 1..SkillPath::Reflect.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::Reflect, r).reflect().unwrap();
            assert!(at(rank + 1).damage > at(rank).damage && at(rank + 1).miss < at(rank).miss);
        }
        for rank in 1..SkillPath::Siphon.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::Siphon, r).siphon().unwrap();
            assert!(at(rank + 1) > at(rank));
        }
        for rank in 1..SkillPath::Bastion.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::Bastion, r).bastion().unwrap();
            let (a, b) = (at(rank), at(rank + 1));
            assert!(b.life > a.life && b.strength > a.strength && b.cooldown < a.cooldown && b.radius > a.radius);
        }
        for rank in 0..SkillPath::WideNet.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::WideNet, r).hack_radius();
            assert!(at(rank + 1) > at(rank));
        }
        for rank in 0..SkillPath::DeepFreeze.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::DeepFreeze, r).blackout();
            assert!(at(rank + 1).life > at(rank).life && at(rank + 1).dps > at(rank).dps);
        }
        for rank in 0..SkillPath::FocusLens.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::FocusLens, r).laser();
            assert!(at(rank + 1).life > at(rank).life && at(rank + 1).kick < at(rank).kick);
        }
        for rank in 1..SkillPath::Feedback.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::Feedback, r).feedback().unwrap();
            assert!(at(rank + 1).extend > at(rank).extend && at(rank + 1).refund > at(rank).refund);
        }
        for rank in 1..SkillPath::HotSwap.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::HotSwap, r).hot_swap().unwrap();
            assert!(at(rank + 1) > at(rank));
        }
        for rank in 0..SkillPath::Deadbolt.max_rank() {
            let at = |r| SkillRanks::default().with(SkillPath::Deadbolt, r).override_life();
            assert!(at(rank + 1) > at(rank));
        }
        let top = SkillRanks::default().with(SkillPath::FocusLens, 10).laser();
        assert!(top.kick > 0.0, "a lens steadies the beam, never stills it");
        let none = SkillRanks::default();
        assert!(none.reflect().is_none() && none.siphon().is_none() && none.bastion().is_none());
        assert!(none.feedback().is_none() && none.hot_swap().is_none());
        assert_eq!(none.laser(), LaserStats { life: LASER_LIFE, kick: 1.0 });
        assert_eq!((none.hack_radius(), none.blackout()), (HACK_RADIUS, BlackoutStats { life: BLACKOUT_LIFE, dps: 0.0 }));
        assert_eq!(none.override_life(), OVERRIDE_LIFE);
    }

    #[test]
    fn every_rank_of_a_path_describes_the_same_numbers() {
        for path in SkillPath::ALL {
            // Paths that only improve an ability describe it as it comes, too.
            let first = if path.unlocks() { 1 } else { 0 };
            assert_eq!(path.describe(0).is_empty(), path.unlocks(), "{path:?}");
            let shape = |rank| path.describe_parts(rank).iter().map(|p| p.stat).collect::<Vec<_>>();
            for rank in first..=path.max_rank() {
                let stats = shape(rank).iter().filter(|s| **s).count();
                assert!(stats > 0, "{path:?} {rank}");
                // Deep freeze's burn only joins from its first rank.
                if rank > 1 || path != SkillPath::DeepFreeze {
                    assert_eq!(shape(rank), shape(path.max_rank()), "{path:?} {rank}");
                }
            }
        }
    }

    #[test]
    fn buying_spends_credits_rank_by_rank() {
        let mut progress = Progress { credits: 1600, ..default() };
        assert_eq!(progress.buy(SkillPath::Reflect), Ok(1));
        assert_eq!(progress.credits, 100);
        assert_eq!(progress.buy(SkillPath::Reflect), Err(BuyError::Short(1900)));
        assert_eq!(progress.rank(SkillPath::Reflect), 1, "a failed buy changes nothing");
        progress.credits = 1_000_000;
        while progress.buy(SkillPath::Reflect).is_ok() {}
        assert_eq!(progress.rank(SkillPath::Reflect), 6);
        assert_eq!(progress.buy(SkillPath::Reflect), Err(BuyError::Maxed));
    }

    #[test]
    fn progress_survives_a_save_and_load() {
        let mut progress = Progress { credits: 99_999, ..default() };
        progress.buy(SkillPath::Bastion).unwrap();
        progress.buy(SkillPath::Bastion).unwrap();
        progress.buy(SkillPath::Siphon).unwrap();
        assert_eq!(Progress::parse(&progress.to_text()), progress);
        assert_ne!(Track::Solo.file(), Track::Multiplayer.file(), "kept apart");
        // Junk and ranks past the last are shrugged off.
        let odd = Progress::parse("credits=12\nReflect=99\nnonsense\nWhatever=3\n");
        assert_eq!((odd.credits, odd.rank(SkillPath::Reflect)), (12, 6));
    }

    #[test]
    fn buying_a_gun_spends_credits_once() {
        let price = GunKind::Annihilator.price().expect("it has a price");
        let mut progress = Progress { credits: price as u64 - 1, ..default() };
        assert!(!progress.owns(GunKind::Annihilator));
        assert!(progress.owns(GunKind::BlasterPistol), "free guns are owned from the start");
        assert_eq!(progress.buy_gun(GunKind::Annihilator), Err(BuyError::Short(1)));
        assert!(!progress.owns(GunKind::Annihilator), "a failed buy changes nothing");
        progress.credits += 101;
        assert_eq!(progress.buy_gun(GunKind::Annihilator), Ok(()));
        assert_eq!(progress.credits, 100);
        assert!(progress.owns(GunKind::Annihilator));
        assert_eq!(progress.buy_gun(GunKind::Annihilator), Err(BuyError::Maxed), "already owned");
        assert_eq!(progress.buy_gun(GunKind::PulseRifle), Err(BuyError::Maxed), "free");
        assert_eq!(progress.credits, 100);
    }

    #[test]
    fn bought_guns_survive_a_save_and_load() {
        let mut progress = Progress { credits: 99_999, ..default() };
        progress.buy(SkillPath::Reflect).unwrap();
        progress.buy_gun(GunKind::Annihilator).unwrap();
        let text = progress.to_text();
        assert_eq!(text.matches("gun=Annihilator").count(), 1, "{text}");
        assert_eq!(Progress::parse(&text), progress);
        // Junk, free guns and repeats are shrugged off.
        let odd = Progress::parse("credits=5\ngun=Nonsense\ngun=\ngun=BlasterPistol\ngun=annihilator\ngun=Annihilator\n");
        assert_eq!(odd.credits, 5);
        assert_eq!(odd.guns, vec![GunKind::Annihilator]);
        assert!(!Progress::parse("credits=5\ngun=Nonsense\n").owns(GunKind::Annihilator));
    }

    #[test]
    fn a_loadout_only_carries_guns_its_progression_owns() {
        let carrying = |app: &mut App, guns: &[GunKind]| {
            app.world_mut().resource_mut::<LocalLoadout>().0.guns = guns.to_vec();
            app.update();
            app.world().resource::<LocalLoadout>().0.guns.clone()
        };
        let mut app = app(NetMode::Solo);
        app.insert_resource(AcceptedGuns(vec![GunKind::Annihilator]));
        let mixed = [GunKind::Annihilator, GunKind::PulseRifle];
        assert_eq!(carrying(&mut app, &mixed), vec![GunKind::PulseRifle], "solo hasn't bought it");
        assert_eq!(carrying(&mut app, &[GunKind::Annihilator]), vec![GunKind::BlasterPistol], "never empty-handed");

        app.insert_resource(joined());
        assert_eq!(carrying(&mut app, &mixed), mixed.to_vec(), "the session's server accepts it");
        // Leaving the session for solo drops it again.
        app.insert_resource(NetMode::Solo);
        app.update();
        assert_eq!(app.world().resource::<LocalLoadout>().0.guns, vec![GunKind::PulseRifle]);
        // With nothing to strip, the loadout isn't touched.
        let tick = app.world().resource_ref::<LocalLoadout>().last_changed();
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Solo).credits += 1;
        app.update();
        assert_eq!(app.world().resource_ref::<LocalLoadout>().last_changed(), tick);
    }

    #[test]
    fn a_gun_sat_out_of_a_session_comes_back_after_it() {
        let mut app = app(NetMode::Solo);
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Solo).guns.push(GunKind::Annihilator);
        let carried = [GunKind::PulseRifle, GunKind::Annihilator];
        app.world_mut().resource_mut::<LocalLoadout>().0.guns = carried.to_vec();
        app.update();
        let guns = |app: &App| app.world().resource::<LocalLoadout>().0.guns.clone();
        assert_eq!(guns(&app), carried.to_vec(), "solo bought it");
        app.insert_resource(joined());
        app.update();
        assert_eq!(guns(&app), vec![GunKind::PulseRifle], "multiplayer hasn't");
        app.insert_resource(NetMode::Solo);
        app.update();
        assert_eq!(guns(&app), carried.to_vec(), "back for the solo raids after");
    }

    #[test]
    fn receipts_survive_a_save_and_load() {
        use crate::trust::Identity;
        let (server, player) = (Identity::ephemeral(), Identity::ephemeral().public());
        let receipt = Receipt::issue(&server, player, GunKind::Annihilator);
        let mut progress = Progress { credits: 7, ..default() };
        assert!(progress.add_receipt(receipt.clone()));
        assert!(!progress.add_receipt(receipt.clone()), "kept once");
        let text = progress.to_text();
        assert_eq!(text.matches("receipt=").count(), 1, "{text}");
        let back = Progress::parse(&text);
        assert_eq!(back, progress);
        assert!(back.receipts()[0].is_valid());
        assert!(!back.owns(GunKind::Annihilator), "a receipt is no solo purchase");

        // Repeats and unreadable lines are shrugged off.
        let whole = receipt.to_text();
        let (line, cut) = (format!("receipt={whole}\n"), &whole[..100]);
        let odd = Progress::parse(&format!("credits=1\n{line}{line}receipt={cut}\nreceipt=\nreceipt=a:b:c:d\n"));
        assert_eq!(odd.receipts(), [receipt]);
    }

    #[test]
    fn a_multiplayer_loadout_follows_what_the_server_accepts() {
        let guns = |app: &App| app.world().resource::<LocalLoadout>().0.guns.clone();
        let mut app = app(joined());
        // Bought solo: it counts for nothing in a session.
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Solo).guns.push(GunKind::Annihilator);
        let carried = [GunKind::PulseRifle, GunKind::Annihilator];
        app.world_mut().resource_mut::<LocalLoadout>().0.guns = carried.to_vec();
        app.update();
        assert_eq!(guns(&app), vec![GunKind::PulseRifle], "benched until the server accepts it");

        app.insert_resource(AcceptedGuns(vec![GunKind::Annihilator]));
        app.update();
        assert_eq!(guns(&app), carried.to_vec(), "back once accepted");

        app.insert_resource(AcceptedGuns::default());
        app.update();
        assert_eq!(guns(&app), vec![GunKind::PulseRifle], "and out again if it no longer is");
    }

    #[test]
    fn ranks_from_elsewhere_are_cut_to_the_class() {
        let ranks = SkillRanks(BTreeMap::from([(SkillPath::Reflect, 200), (SkillPath::Bastion, 3)]));
        assert_eq!(ranks.clone().sanitized(PirateClass::Gunner), SkillRanks::default());
        let kept = ranks.sanitized(PirateClass::Bulwark);
        assert_eq!((kept.rank(SkillPath::Reflect), kept.rank(SkillPath::Bastion)), (6, 3));
    }
}
