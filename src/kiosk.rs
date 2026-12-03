//! Deck fixtures the crew spends their haul on. A vending machine holds every
//! perk: a pirate beside a ready one browses them with the gun-cycling input
//! (wheel or bumpers) and buys the one picked with E, out of their haul. Then
//! it restocks for a while, for the whole crew. An anti-matter container,
//! armed with credits from the haul, primes for a moment and then goes off the
//! moment a guard comes close, blasting everything around it. A blockade,
//! across a doorway where a corridor meets a room, is raised for a while with
//! credits from the haul (or for free by a Hacker's override): until it drops,
//! no guard of the station's gets through, while pirates, hacked guards and
//! every shot pass as if it weren't there.
//!
//! Host only, like loot: the view draws them from the replicated components
//! (see `kiosk_view.rs`).

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::class::Ability;
use crate::combat::{AntimatterBurst, Blastable, CrewHit, FxKind, Health, Noise, Team, blast, fx};
use crate::enemies::Enemy;
use crate::guns::Arsenal;
use crate::loot::{self, LootKind};
use crate::net::authority;
use crate::perks::{self, PerkKind, Perks};
use crate::player::{Controls, Dash, PirateStatus, Player};
use crate::room::{RoomGrid, TILE, Walker};
use crate::{GameState, Level};

/// A pirate this close to a fixture's centre can use it with E.
pub const KIOSK_REACH: f32 = 18.0;
/// Seconds a vending machine restocks after a sale, for the whole crew.
pub const VEND_COOLDOWN: f32 = 45.0;
/// Seconds after arming before a container can go off, to get clear.
pub const TANK_PRIME: f32 = 1.5;
/// A guard this close to a primed container sets it off.
pub const TANK_TRIGGER: f32 = 40.0;
/// How far the blast reaches.
pub const TANK_RADIUS: f32 = 88.0;
/// Damage at the blast's centre, halving toward its edge.
pub const TANK_DAMAGE: f32 = 420.0;
pub const TANK_KNOCKBACK: f32 = 520.0;
/// What arming a container costs on the top deck, before `deck_scale`.
pub const TANK_PRICE: u32 = 500;
/// The "-N cr" goes up over the fixture, clear of a perk's name over the buyer.
const SPEND_RISE: Vec2 = Vec2::new(0.0, 14.0);
/// The anti-matter's glow, its blast and its prompts.
pub const ANTIMATTER_COLOR: Color = Color::srgb(0.85, 0.35, 1.0);
/// How close an Annihilator round must come to a container still full of
/// anti-matter to burst on it.
pub const TANK_HIT: f32 = 7.0;

/// Seconds a blockade the crew pays for holds.
pub const BLOCKADE_LIFE: f32 = 12.0;
/// What raising a blockade costs on the top deck, before `deck_scale`.
pub const BLOCKADE_PRICE: u32 = 300;
/// A blockade's field, its prompts, and a Hacker's override.
pub const BLOCKADE_COLOR: Color = Color::srgb(1.0, 0.72, 0.25);
/// How far from the Hacker an override reaches a blockade.
pub const OVERRIDE_RANGE: f32 = 220.0;
/// How close to the crosshair a blockade must be for an override to pick it.
pub const OVERRIDE_AIM: f32 = 48.0;

/// Prices climb the deeper the deck: x1, x1.5, x2.
pub fn deck_scale(price: u32, deck: u8) -> u32 {
    price * (2 + deck.min(2) as u32) / 2
}

/// What `kind` costs from a vending machine on `deck`.
pub fn perk_price(kind: PerkKind, deck: u8) -> u32 {
    let base = match kind {
        PerkKind::Resupply => 400,
        PerkKind::Recharge => 500,
        PerkKind::NanoPatch => 600,
        PerkKind::Overdrive | PerkKind::ShockField => 700,
        PerkKind::Cloak => 800,
    };
    deck_scale(base, deck)
}

/// A vending machine, standing on a deck tile ('m'). It holds every perk;
/// each pirate picks which to buy (`VendPick`).
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct VendingMachine {
    /// Whole seconds until it sells again, rounded up; 0 when it's ready.
    /// Replicated in whole seconds so it changes once a second, not every frame.
    pub restock: u32,
    pub deck: u8,
}

impl VendingMachine {
    pub fn new(deck: u8) -> Self {
        Self { restock: 0, deck }
    }

    pub fn ready(&self) -> bool {
        self.restock == 0
    }

    /// What `kind` costs from this machine.
    pub fn price(&self, kind: PerkKind) -> u32 {
        perk_price(kind, self.deck)
    }
}

/// The perk a pirate has picked on vending machines' menus, as an index into
/// `PerkKind::ALL`. On the pirate, written by the host, kept from one machine
/// to the next. A pirate without one has the first perk picked.
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct VendPick(pub u8);

impl VendPick {
    pub fn kind(self) -> PerkKind {
        PerkKind::ALL[self.0 as usize % PerkKind::ALL.len()]
    }

    /// The pick `by` places along the menu, wrapping round at either end.
    pub fn step(self, by: i8) -> Self {
        let len = PerkKind::ALL.len() as i32;
        Self((self.0 as i32 + by as i32).rem_euclid(len) as u8)
    }
}

/// The one of `fixtures` (each with where it stands) a pirate at `pos` would
/// use with E: the nearest within `KIOSK_REACH`. Leave out anything that can't
/// be used any more, like a spent container. The host and the HUD both go by
/// this, so the prompt always names what E does.
pub fn nearest_fixture<T>(pos: Vec2, fixtures: impl IntoIterator<Item = (T, Vec2)>) -> Option<T> {
    fixtures
        .into_iter()
        .map(|(fixture, at)| (fixture, at.distance(pos)))
        .filter(|(_, d)| *d <= KIOSK_REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(fixture, _)| fixture)
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum TankState {
    /// Sitting there; anyone can pay to arm it.
    Idle,
    /// Armed by `owner` (`Player::owner`); goes off once `prime` has run out
    /// and a guard is within `TANK_TRIGGER`. `prime` counts down in steps of
    /// 0.1s, so it isn't replicated every frame.
    Armed { prime: f32, owner: u64 },
    /// Gone off: an empty, scorched shell.
    Spent,
}

/// An anti-matter container, standing on a deck tile ('a').
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct AntimatterTank {
    pub state: TankState,
    /// What arming it costs.
    pub price: u32,
}

impl AntimatterTank {
    pub fn new(deck: u8) -> Self {
        Self { state: TankState::Idle, price: deck_scale(TANK_PRICE, deck) }
    }

    /// Armed, primed and waiting for a guard.
    pub fn primed(&self) -> bool {
        matches!(self.state, TankState::Armed { prime, .. } if prime <= 0.0)
    }
}

/// A blockade across a doorway two tiles wide, where a corridor meets a room
/// (see `RoomGrid::blockades`). Its `Transform` is the middle of its two
/// tiles, which lie half a tile either side of it along the doorway.
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Blockade {
    /// Its tiles run up and down, across a doorway in a room's left or right
    /// wall, rather than side to side.
    pub vertical: bool,
    /// Whole seconds it stays raised, rounded up; 0 while it's down.
    /// Replicated in whole seconds so it changes once a second, not every frame.
    pub up: u32,
    /// What raising it costs.
    pub price: u32,
}

impl Blockade {
    pub fn new(vertical: bool, deck: u8) -> Self {
        Self { vertical, up: 0, price: deck_scale(BLOCKADE_PRICE, deck) }
    }

    pub fn raised(&self) -> bool {
        self.up > 0
    }

    /// The way along its doorway, from one of its tiles to the other.
    pub fn along(&self) -> Vec2 {
        if self.vertical { Vec2::Y } else { Vec2::X }
    }

    /// The way through its doorway, from one side to the other.
    pub fn across(&self) -> Vec2 {
        if self.vertical { Vec2::X } else { Vec2::Y }
    }

    /// The centres of its two tiles, for one standing at `at`.
    pub fn tiles(&self, at: Vec2) -> [Vec2; 2] {
        let half = self.along() * TILE / 2.0;
        [at - half, at + half]
    }
}

/// Host only: raises a blockade (`entity`) for `secs`. One already up stays
/// up for whichever is longer, what it had left or `secs`. Free: whoever
/// raises it pays first, if anyone does.
pub fn raise(commands: &mut Commands, entity: Entity, blockade: &mut Blockade, secs: f32) {
    let up = blockade.up.max(secs.ceil() as u32);
    if blockade.up != up {
        blockade.up = up;
    }
    commands.entity(entity).entry::<Raised>().and_modify(move |mut left| left.0 = left.0.max(secs)).or_insert(Raised(secs));
}

/// The one of `blockades` (each with where it stands) a Hacker at `pos`
/// aiming at `aim` would raise with an override: the nearest the crosshair
/// within `OVERRIDE_AIM`, of those within `OVERRIDE_RANGE` of the Hacker.
/// The host and the view both go by this.
pub fn override_target<T>(pos: Vec2, aim: Vec2, blockades: impl IntoIterator<Item = (T, Vec2)>) -> Option<T> {
    blockades
        .into_iter()
        .filter(|(_, at)| at.distance(pos) <= OVERRIDE_RANGE)
        .map(|(blockade, at)| (blockade, at.distance(aim)))
        .filter(|(_, d)| *d <= OVERRIDE_AIM)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(blockade, _)| blockade)
}

/// Host only: a blockade, down, across the doorway centred on `pos`.
pub fn spawn_blockade(commands: &mut Commands, pos: Vec2, vertical: bool, deck: u8) {
    commands.spawn((Level, Replicated, Blockade::new(vertical, deck), Transform::from_translation(pos.extend(3.0))));
}

/// Host only: a vending machine at `pos`.
pub fn spawn_vending(commands: &mut Commands, pos: Vec2, deck: u8) {
    commands.spawn((Level, Replicated, VendingMachine::new(deck), Transform::from_translation(pos.extend(3.0))));
}

/// Host only: an anti-matter container at `pos`.
pub fn spawn_tank(commands: &mut Commands, pos: Vec2, deck: u8) {
    commands.spawn((Level, Replicated, AntimatterTank::new(deck), Transform::from_translation(pos.extend(3.0))));
}

pub struct KioskPlugin;

impl Plugin for KioskPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TakenLoot>()
            .add_observer(note_taken_loot)
            .add_systems(First, |mut taken: ResMut<TakenLoot>| taken.0.clear())
            .add_systems(
                Update,
                (
                    browse_machines.before(crate::guns::switch_gun),
                    use_fixtures,
                    hold_blockades,
                    restock_machines,
                    prime_tanks,
                    catch_bursts,
                    detonate_tanks,
                )
                    .chain()
                    .run_if(in_state(GameState::Playing))
                    .run_if(authority),
            );
    }
}

/// Host only: the exact seconds a vending machine has left restocking;
/// `VendingMachine::restock` only carries them rounded up.
#[derive(Component)]
struct Restocking(f32);

/// Host only: the exact seconds an armed container has left priming;
/// `TankState::Armed` only carries them in steps of 0.1s.
#[derive(Component)]
struct Priming(f32);

/// Host only: the exact seconds a raised blockade has left; `Blockade::up`
/// only carries them rounded up.
#[derive(Component)]
struct Raised(f32);

/// Host only: caught in another container's blast, so it goes off next, set
/// off by the same pirate (`Player::owner`).
#[derive(Component, PartialEq, Debug)]
struct Caught(u64);

/// Host only: where loot was taken this frame. Taking it may have gone before
/// or after `use_fixtures`; either way the press was the loot's.
#[derive(Resource, Default)]
struct TakenLoot(Vec<Vec2>);

fn note_taken_loot(remove: On<Remove<LootKind>>, loot: Query<&Transform>, mut taken: ResMut<TakenLoot>) {
    if let Ok(transform) = loot.get(remove.entity) {
        taken.0.push(transform.translation.truncate());
    }
}

/// A fixture in reach of a pirate.
#[derive(Clone, Copy)]
enum Fixture {
    Vending(Entity),
    Tank(Entity),
    Blockade(Entity),
}

/// What a pirate at `pos` would use with E, and where it stands: nothing while
/// loot is in reach (`loot`, including any taken this frame), as the press is
/// the loot's; otherwise the nearest machine, unspent container or blockade
/// (raised or not, as a restocking machine still counts).
fn fixture_in_use<'a>(
    pos: Vec2,
    mut loot: impl Iterator<Item = Vec2>,
    machines: impl Iterator<Item = (Entity, Vec2)>,
    tanks: impl Iterator<Item = (Entity, &'a AntimatterTank, Vec2)>,
    blockades: impl Iterator<Item = (Entity, Vec2)>,
) -> Option<(Fixture, Vec2)> {
    if loot.any(|at| at.distance(pos) <= loot::PICKUP_RADIUS) {
        return None;
    }
    let machines = machines.map(|(e, at)| ((Fixture::Vending(e), at), at));
    // A spent shell is just scenery: it never takes a press from what's behind it.
    let tanks = tanks.filter(|(_, tank, _)| tank.state != TankState::Spent).map(|(e, _, at)| ((Fixture::Tank(e), at), at));
    let blockades = blockades.map(|(e, at)| ((Fixture::Blockade(e), at), at));
    nearest_fixture(pos, machines.chain(tanks).chain(blockades))
}

/// Where each of `loot` stands, and where loot was taken this frame.
fn loot_spots<'a>(
    loot: &'a Query<&Transform, (With<LootKind>, Without<Player>)>,
    taken: &'a TakenLoot,
) -> impl Iterator<Item = Vec2> + 'a {
    loot.iter().map(|t| t.translation.truncate()).chain(taken.0.iter().copied())
}

/// At a ready vending machine, the gun-cycling input steps a pirate's pick
/// along its menu instead of switching guns. Anywhere else it's left to switch
/// them.
#[allow(clippy::type_complexity)]
fn browse_machines(
    mut commands: Commands,
    taken: Res<TakenLoot>,
    mut players: Query<(Entity, &Player, &Health, &Transform, &mut Controls, Option<&mut VendPick>)>,
    loot: Query<&Transform, (With<LootKind>, Without<Player>)>,
    machines: Query<(Entity, &VendingMachine, &Transform), Without<Player>>,
    tanks: Query<(Entity, &AntimatterTank, &Transform), (Without<Player>, Without<VendingMachine>)>,
    blockades: Query<(Entity, &Transform), (With<Blockade>, Without<Player>)>,
) {
    for (entity, player, health, transform, mut controls, pick) in &mut players {
        if controls.cycle == 0 || health.is_dead() || player.status != PirateStatus::Active {
            continue;
        }
        let pos = transform.translation.truncate();
        let machine_spots = machines.iter().map(|(e, _, t)| (e, t.translation.truncate()));
        let tank_spots = tanks.iter().map(|(e, tank, t)| (e, tank, t.translation.truncate()));
        let blockade_spots = blockades.iter().map(|(e, t)| (e, t.translation.truncate()));
        let Some((Fixture::Vending(machine), _)) = fixture_in_use(pos, loot_spots(&loot, &taken), machine_spots, tank_spots, blockade_spots) else {
            continue;
        };
        if !machines.get(machine).is_ok_and(|(_, machine, _)| machine.ready()) {
            continue;
        }
        match pick {
            Some(mut pick) => *pick = pick.step(controls.cycle),
            None => {
                commands.entity(entity).insert(VendPick::default().step(controls.cycle));
            }
        }
        controls.cycle = 0;
    }
}

type Buyer = (
    &'static mut Player,
    &'static Controls,
    &'static Transform,
    &'static mut Perks,
    &'static mut Health,
    &'static mut Dash,
    &'static mut Arsenal,
    &'static mut Ability,
    Option<&'static VendPick>,
);

/// A pirate pressing E uses the fixture in reach (`fixture_in_use`): buys the
/// perk they picked from a ready machine, arms an idle container, or raises a
/// blockade that's down, if their haul covers it. Anything else, nothing
/// happens.
#[allow(clippy::type_complexity)]
fn use_fixtures(
    mut commands: Commands,
    taken: Res<TakenLoot>,
    mut players: Query<Buyer>,
    loot: Query<&Transform, (With<LootKind>, Without<Player>)>,
    mut machines: Query<(Entity, &mut VendingMachine, &Transform), Without<Player>>,
    mut tanks: Query<(Entity, &mut AntimatterTank, &Transform), (Without<Player>, Without<VendingMachine>)>,
    mut blockades: Query<(Entity, &mut Blockade, &Transform), Without<Player>>,
) {
    for (mut player, controls, transform, mut perks, mut health, mut dash, mut arsenal, mut ability, pick) in &mut players {
        if !controls.interact || health.is_dead() || player.status != PirateStatus::Active {
            continue;
        }
        let pos = transform.translation.truncate();
        let machine_spots = machines.iter().map(|(e, _, t)| (e, t.translation.truncate()));
        let tank_spots = tanks.iter().map(|(e, tank, t)| (e, tank, t.translation.truncate()));
        let blockade_spots = blockades.iter().map(|(e, _, t)| (e, t.translation.truncate()));
        let Some((fixture, at)) = fixture_in_use(pos, loot_spots(&loot, &taken), machine_spots, tank_spots, blockade_spots) else {
            continue;
        };

        match fixture {
            Fixture::Vending(entity) => {
                let Ok((_, mut machine, _)) = machines.get_mut(entity) else { continue };
                let kind = pick.copied().unwrap_or_default().kind();
                let price = machine.price(kind);
                if !machine.ready() || player.credits < price {
                    continue;
                }
                player.credits -= price;
                perks::grant(kind, &mut perks, &mut health, &mut dash, &mut arsenal, &mut ability);
                // Shut at once, so nobody else buys from it this frame.
                machine.restock = VEND_COOLDOWN.ceil() as u32;
                commands.entity(entity).insert(Restocking(VEND_COOLDOWN));
                fx(&mut commands, FxKind::Perk(kind), pos, 0.0, kind.color());
                fx(&mut commands, FxKind::Spend(price), at + SPEND_RISE, 0.0, kind.color());
            }
            Fixture::Tank(entity) => {
                let Ok((_, mut tank, _)) = tanks.get_mut(entity) else { continue };
                if tank.state != TankState::Idle || player.credits < tank.price {
                    continue;
                }
                player.credits -= tank.price;
                tank.state = TankState::Armed { prime: TANK_PRIME, owner: player.owner };
                commands.entity(entity).insert(Priming(TANK_PRIME));
                fx(&mut commands, FxKind::Spend(tank.price), at + SPEND_RISE, 0.0, ANTIMATTER_COLOR);
            }
            Fixture::Blockade(entity) => {
                let Ok((_, mut blockade, _)) = blockades.get_mut(entity) else { continue };
                // Raised already, it's up at once for everyone: nobody pays twice.
                if blockade.raised() || player.credits < blockade.price {
                    continue;
                }
                player.credits -= blockade.price;
                raise(&mut commands, entity, &mut blockade, BLOCKADE_LIFE);
                fx(&mut commands, FxKind::Spend(blockade.price), at + SPEND_RISE, 0.0, BLOCKADE_COLOR);
            }
        }
    }
}

/// Counts raised blockades down, a whole second at a time for the crew to
/// see, until they drop; keeps the tiles they bar in step on the grid; and
/// shoves any of the station's guards caught in a doorway as its blockade
/// goes up out to whichever side they're mostly on (if it's clear; if
/// neither is, they're left be).
#[allow(clippy::type_complexity)]
fn hold_blockades(
    mut commands: Commands,
    time: Res<Time>,
    grid: Option<ResMut<RoomGrid>>,
    mut blockades: Query<(Entity, &mut Blockade, &Transform, Option<&mut Raised>)>,
    mut guards: Query<(&Enemy, &Health, &mut Transform), Without<Blockade>>,
) {
    let dt = time.delta_secs();
    for (entity, mut blockade, _, left) in &mut blockades {
        let Some(mut left) = left else { continue };
        left.0 -= dt;
        let secs = if left.0 > 0.0 { left.0.ceil() as u32 } else { 0 };
        if blockade.up != secs {
            blockade.up = secs;
        }
        if secs == 0 {
            commands.entity(entity).remove::<Raised>();
        }
    }

    let Some(mut grid) = grid else { return };
    let raised: Vec<(Blockade, [(usize, usize); 2])> = blockades
        .iter()
        .filter(|(_, blockade, ..)| blockade.raised())
        .filter_map(|(_, blockade, transform, _)| {
            let at = transform.translation.truncate();
            // The deck's own spot for it, or wherever it's been put.
            let spot = grid.blockades.iter().find(|spot| spot.centre.distance(at) < 1.0).map(|spot| spot.tiles);
            let [a, b] = blockade.tiles(at);
            Some((*blockade, spot.or(Some([grid.tile_of(a)?, grid.tile_of(b)?]))?))
        })
        .collect();
    let mut barred: Vec<(usize, usize)> = raised.iter().flat_map(|(_, tiles)| *tiles).collect();
    barred.sort_unstable();
    barred.dedup();
    // Read first: only touch the grid when the tiles change.
    if grid.barred_tiles() != barred.as_slice() {
        grid.set_barred(barred);
    }

    for (blockade, tiles) in &raised {
        let centre = (grid.tile_center(tiles[0].0, tiles[0].1) + grid.tile_center(tiles[1].0, tiles[1].1)) / 2.0;
        let across = blockade.across();
        for (enemy, health, mut transform) in &mut guards {
            if enemy.is_hacked() || health.is_dead() {
                continue;
            }
            let pos = transform.translation.truncate();
            let half = Vec2::splat(enemy.kind().half());
            let corners = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0)];
            let caught = corners.iter().any(|&c| grid.tile_of(pos + c * half).is_some_and(|t| tiles.contains(&t)));
            if !caught {
                continue;
            }
            // Just clear of the doorway, level with where it stood along it.
            let off = (pos - centre).dot(across);
            let side = if off < 0.0 { -1.0 } else { 1.0 };
            let clear = TILE / 2.0 + half.x + 0.5;
            let to_side = |side: f32| pos + across * (side * clear - off);
            let spot = [side, -side].into_iter().map(to_side).find(|&p| !grid.collides_as(Walker::Guard, p, half));
            if let Some(spot) = spot {
                transform.translation.x = spot.x;
                transform.translation.y = spot.y;
            }
        }
    }
}

/// Counts restocking machines down, a whole second at a time for the crew to
/// see, until they sell again.
fn restock_machines(mut commands: Commands, time: Res<Time>, mut machines: Query<(Entity, &mut VendingMachine, &mut Restocking)>) {
    let dt = time.delta_secs();
    for (entity, mut machine, mut left) in &mut machines {
        left.0 -= dt;
        let secs = if left.0 > 0.0 { left.0.ceil() as u32 } else { 0 };
        if machine.restock != secs {
            machine.restock = secs;
        }
        if secs == 0 {
            commands.entity(entity).remove::<Restocking>();
        }
    }
}

/// Counts armed containers' priming down, shown in steps of 0.1s.
fn prime_tanks(mut commands: Commands, time: Res<Time>, mut tanks: Query<(Entity, &mut AntimatterTank, &mut Priming)>) {
    let dt = time.delta_secs();
    for (entity, mut tank, mut left) in &mut tanks {
        let TankState::Armed { prime, owner } = tank.state else {
            commands.entity(entity).remove::<Priming>();
            continue;
        };
        left.0 = (left.0 - dt).max(0.0);
        let shown = (left.0 * 10.0).ceil() / 10.0;
        if shown != prime {
            tank.state = TankState::Armed { prime: shown, owner };
        }
        if left.0 <= 0.0 {
            commands.entity(entity).remove::<Priming>();
        }
    }
}

/// A primed container goes off once a guard comes close, hurting guards (not
/// the crew) all around it like the crew's grenades, and setting off any other
/// container its blast reaches, next frame, armed or not.
#[allow(clippy::type_complexity)]
/// Sets off every container an Annihilator round's blast reaches, armed or
/// not, for the pirate who fired it: they go off next, like those another
/// container's blast reaches. A round a mirror threw back sets none off.
fn catch_bursts(
    mut commands: Commands,
    mut bursts: MessageReader<AntimatterBurst>,
    tanks: Query<(Entity, &AntimatterTank, &Transform), Without<Caught>>,
) {
    for burst in bursts.read() {
        let Some(owner) = burst.owner else { continue };
        for (entity, tank, transform) in &tanks {
            if tank.state != TankState::Spent && transform.translation.truncate().distance(burst.center) <= burst.radius {
                commands.entity(entity).insert(Caught(owner));
            }
        }
    }
}

fn detonate_tanks(
    mut commands: Commands,
    mut noise: ResMut<Noise>,
    mut crew_hits: MessageWriter<CrewHit>,
    mut tanks: Query<(Entity, &mut AntimatterTank, &Transform, Option<&Caught>)>,
    mut world: ParamSet<(Query<(&Enemy, &Transform, &Health)>, Query<Blastable>)>,
) {
    let guards: Vec<Vec2> = world
        .p0()
        .iter()
        .filter(|(enemy, _, health)| !enemy.is_hacked() && !health.is_dead())
        .map(|(_, t, _)| t.translation.truncate())
        .collect();
    let mut blasts = Vec::new();
    for (entity, mut tank, transform, caught) in &mut tanks {
        let at = transform.translation.truncate();
        let owner = match (caught, tank.state) {
            (_, TankState::Spent) => continue,
            (Some(caught), _) => caught.0,
            (None, TankState::Armed { owner, .. }) if tank.primed() && guards.iter().any(|g| g.distance(at) <= TANK_TRIGGER) => owner,
            _ => continue,
        };
        tank.state = TankState::Spent;
        commands.entity(entity).remove::<(Priming, Caught)>();
        blasts.push((at, owner));
    }
    if blasts.is_empty() {
        return;
    }
    for &(center, owner) in &blasts {
        blast(&mut world.p1(), &[], center, TANK_DAMAGE, TANK_RADIUS, TANK_KNOCKBACK, Team::Player, Some(owner), &mut crew_hits);
        noise.0.push(center);
        fx(&mut commands, FxKind::Annihilation(TANK_RADIUS), center, 0.0, ANTIMATTER_COLOR);
    }
    for (entity, tank, transform, caught) in &tanks {
        let at = transform.translation.truncate();
        if tank.state == TankState::Spent || caught.is_some() {
            continue;
        }
        if let Some(&(_, owner)) = blasts.iter().find(|(center, _)| center.distance(at) <= TANK_RADIUS) {
            commands.entity(entity).insert(Caught(owner));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::GamePlugins;
    use crate::class::{Loadout, Loadouts, PirateClass};
    use crate::enemies::{EnemyKind, spawn_enemy};
    use crate::loot::spawn_loot;
    use crate::net::{HOST_ID, NetMode, PlayerInput, StartSession};
    use crate::room::{BlockadeSpot, FlowField};
    use crate::perks::PerkPickup;
    use crate::player::CrewSize;
    use crate::room::NextSeed;
    use crate::Rng;
    use crate::combat::{AntimatterShot, spawn_antimatter};

    const DT: f32 = 1.0 / 60.0;

    /// A solo heist for a crew of `crew` with the deck cleared of guards, loot,
    /// perks and fixtures, every pirate on the arrival point (`at`) with
    /// 10,000 credits in their haul.
    struct Deck {
        app: App,
        at: Vec2,
    }

    impl Deck {
        fn new(crew: u8) -> Self {
            let mut app = App::new();
            let loadouts = (0..crew as u64).map(|i| (HOST_ID + i, Loadout::new(PirateClass::Gunner)));
            app.add_plugins((MinimalPlugins, StatesPlugin))
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(DT)))
                .add_plugins(GamePlugins)
                .insert_resource(CrewSize(crew))
                .insert_resource(Loadouts(loadouts.collect()))
                .insert_resource(NextSeed(7))
                .insert_resource(Rng::new(7));
            app.finish();
            app.world_mut().trigger(StartSession(NetMode::Solo));
            for _ in 0..5 {
                app.update();
            }
            assert_eq!(*app.world().resource::<State<GameState>>().get(), GameState::Playing);

            let world = app.world_mut();
            let mut clutter = world.query_filtered::<Entity, Or<(
                With<Enemy>,
                With<LootKind>,
                With<PerkPickup>,
                With<VendingMachine>,
                With<AntimatterTank>,
                With<Blockade>,
            )>>();
            for entity in clutter.iter(world).collect::<Vec<_>>() {
                world.despawn(entity);
            }
            let mut pirates = world.query::<(&mut Player, &Transform)>();
            let at = pirates.iter(world).next().expect("a pirate").1.translation.truncate();
            for (mut player, mut transform) in world.query::<(&mut Player, &mut Transform)>().iter_mut(world) {
                player.credits = 10_000;
                transform.translation.x = at.x;
                transform.translation.y = at.y;
            }
            app.update();
            Self { app, at }
        }

        fn vending(&mut self, at: Vec2) -> Entity {
            self.spawned::<VendingMachine>(|commands| spawn_vending(commands, at, 0))
        }

        fn tank(&mut self, at: Vec2) -> Entity {
            self.spawned::<AntimatterTank>(|commands| spawn_tank(commands, at, 0))
        }

        fn blockade(&mut self, at: Vec2, vertical: bool) -> Entity {
            self.spawned::<Blockade>(|commands| spawn_blockade(commands, at, vertical, 0))
        }

        fn blockade_state(&self, entity: Entity) -> Blockade {
            *self.app.world().get::<Blockade>(entity).unwrap()
        }

        /// One of the deck's doorways whose blockade, raised, seals the
        /// station's guards on one side off from the other, or doesn't, with
        /// its blockade spawned down. Returns the blockade, its spot, and the
        /// way through it, from the side it's sealed off from.
        fn doorway(&mut self, sealing: bool) -> (Entity, BlockadeSpot, Vec2) {
            let spots = self.app.world().resource::<RoomGrid>().blockades.clone();
            let found = spots.iter().find_map(|spot| {
                let mut grid = self.app.world_mut().resource_mut::<RoomGrid>();
                grid.set_barred(spot.tiles);
                let across = Blockade::new(spot.vertical, 0).across();
                let [near, far] = [-1.0, 1.0].map(|side| grid.tile_of(spot.centre + across * side * 2.0 * TILE).unwrap());
                let field = FlowField::toward_as(&grid, vec![far], Walker::Guard);
                let sealed = field.step(&grid, grid.tile_center(near.0, near.1)).is_none();
                grid.set_barred([]);
                (sealed == sealing).then_some((*spot, across))
            });
            let (spot, across) = found.unwrap_or_else(|| panic!("no doorway that seals: {sealing}"));
            let entity = self.blockade(spot.centre, spot.vertical);
            (entity, spot, across)
        }

        /// A guard of `kind`'s, hunting, at `at`.
        fn hunter(&mut self, kind: EnemyKind, at: Vec2) -> Entity {
            let guard = spawn_enemy(&mut self.app.world_mut().commands(), kind, at, true);
            self.app.world_mut().flush();
            guard
        }

        fn put(&mut self, entity: Entity, at: Vec2) {
            let mut transform = self.app.world_mut().get_mut::<Transform>(entity).unwrap();
            transform.translation.x = at.x;
            transform.translation.y = at.y;
        }

        fn pos(&self, entity: Entity) -> Vec2 {
            self.app.world().get::<Transform>(entity).unwrap().translation.truncate()
        }

        /// Whether `guard`'s box overlaps either of `spot`'s tiles.
        fn in_doorway(&self, guard: Entity, spot: &BlockadeSpot) -> bool {
            let grid = self.app.world().resource::<RoomGrid>();
            let half = self.app.world().get::<Enemy>(guard).unwrap().kind().half();
            let pos = self.pos(guard);
            [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0)]
                .into_iter()
                .any(|c| grid.tile_of(pos + c * half).is_some_and(|t| spot.tiles.contains(&t)))
        }

        /// Wards every pirate, so the guards in a test can't hurt them.
        fn ward(&mut self) {
            for pirate in self.pirates() {
                self.app.world_mut().get_mut::<Health>(pirate).unwrap().warded = 1000.0;
            }
        }

        /// The one `T` that `spawn` adds.
        fn spawned<T: Component>(&mut self, spawn: impl FnOnce(&mut Commands)) -> Entity {
            let mut query = self.app.world_mut().query_filtered::<Entity, With<T>>();
            let before: Vec<Entity> = query.iter(self.app.world()).collect();
            spawn(&mut self.app.world_mut().commands());
            self.app.world_mut().flush();
            query.iter(self.app.world()).find(|e| !before.contains(e)).expect("just spawned")
        }

        /// A tough Warden frozen at `at`, to be hurt and hurt nothing back.
        fn guard(&mut self, at: Vec2) -> Entity {
            let guard = spawn_enemy(&mut self.app.world_mut().commands(), EnemyKind::Warden, at, false);
            self.app.world_mut().flush();
            self.app.world_mut().get_mut::<Enemy>(guard).unwrap().stun(1000.0);
            let mut health = self.app.world_mut().get_mut::<Health>(guard).unwrap();
            (health.current, health.max, health.shield) = (100_000.0, 100_000.0, 0.0);
            guard
        }

        fn hurt(&self, entity: Entity) -> bool {
            let health = self.app.world().get::<Health>(entity).unwrap();
            health.current + health.shield < health.max + health.max_shield
        }

        fn pirates(&mut self) -> Vec<Entity> {
            let mut query = self.app.world_mut().query::<(Entity, &Player)>();
            let mut pirates: Vec<_> = query.iter(self.app.world()).map(|(e, p)| (p.owner, e)).collect();
            pirates.sort();
            pirates.into_iter().map(|(_, e)| e).collect()
        }

        fn credits(&self, pirate: Entity) -> u32 {
            self.app.world().get::<Player>(pirate).unwrap().credits
        }

        fn press(&mut self, pirate: Entity) {
            self.app.world_mut().get_mut::<Controls>(pirate).unwrap().interact = true;
        }

        /// Turns the wheel (or taps a bumper) `by` one step.
        fn cycle(&mut self, pirate: Entity, by: i8) {
            self.app.world_mut().get_mut::<Controls>(pirate).unwrap().cycle = by;
        }

        /// What the pirate has picked, the first perk if nothing yet.
        fn pick(&self, pirate: Entity) -> VendPick {
            self.app.world().get::<VendPick>(pirate).copied().unwrap_or_default()
        }

        fn set_pick(&mut self, pirate: Entity, kind: PerkKind) {
            let index = PerkKind::ALL.iter().position(|&k| k == kind).unwrap();
            self.app.world_mut().entity_mut(pirate).insert(VendPick(index as u8));
        }

        /// The pirate's guns, once any switch has settled, to tell whether the
        /// one in hand changed.
        fn arsenal(&mut self, pirate: Entity) -> Vec<u8> {
            self.run(0.3);
            bevy_replicon::postcard::to_extend(self.app.world().get::<Arsenal>(pirate).unwrap(), Vec::new()).unwrap()
        }

        fn has(&self, pirate: Entity, kind: PerkKind) -> bool {
            self.app.world().get::<Perks>(pirate).unwrap().has(kind)
        }

        fn machine(&self, entity: Entity) -> VendingMachine {
            *self.app.world().get::<VendingMachine>(entity).unwrap()
        }

        fn state(&self, entity: Entity) -> TankState {
            self.app.world().get::<AntimatterTank>(entity).unwrap().state
        }

        fn run(&mut self, secs: f32) {
            for _ in 0..(secs / DT).round() as usize {
                self.app.update();
            }
        }
    }

    #[test]
    fn buying_takes_the_haul_and_grants_the_picked_perk_once() {
        let mut deck = Deck::new(2);
        let machine = deck.vending(deck.at + Vec2::X * 10.0);
        let price = perk_price(PerkKind::Cloak, 0);
        let pirates = deck.pirates();
        // Both press in the same frame: only one gets it.
        for &pirate in &pirates {
            deck.set_pick(pirate, PerkKind::Cloak);
            deck.press(pirate);
        }
        deck.app.update();
        let paid: u32 = pirates.iter().map(|&p| 10_000 - deck.credits(p)).sum();
        assert_eq!(paid, price, "one sale");
        let buyer = pirates.iter().copied().find(|&p| deck.credits(p) < 10_000).unwrap();
        assert!(deck.has(buyer, PerkKind::Cloak));
        let other = pirates.iter().copied().find(|&p| p != buyer).unwrap();
        assert!(!deck.has(other, PerkKind::Cloak));
        assert_eq!(deck.machine(machine).restock, VEND_COOLDOWN.ceil() as u32);

        // Restocking, for everyone.
        deck.press(other);
        deck.app.update();
        assert_eq!(deck.credits(other), 10_000);
        // It counts down in whole seconds.
        deck.run(1.0);
        assert_eq!(deck.machine(machine).restock, VEND_COOLDOWN.ceil() as u32 - 1);
    }

    #[test]
    fn cycling_at_a_ready_machine_browses_instead_of_switching_guns() {
        let mut deck = Deck::new(1);
        deck.vending(deck.at + Vec2::X * 10.0);
        let pirate = deck.pirates()[0];
        let guns = deck.arsenal(pirate);
        let last = PerkKind::ALL.len() as u8 - 1;
        // Back from the first wraps round to the last.
        deck.cycle(pirate, -1);
        deck.app.update();
        assert_eq!(deck.pick(pirate), VendPick(last));
        // And on from the last, back to the first.
        deck.cycle(pirate, 1);
        deck.app.update();
        assert_eq!(deck.pick(pirate), VendPick(0));
        deck.cycle(pirate, 1);
        deck.app.update();
        assert_eq!(deck.pick(pirate), VendPick(1));
        assert_eq!(deck.arsenal(pirate), guns, "the same gun in hand");

        let kind = PerkKind::ALL[1];
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 - perk_price(kind, 0));
        assert!(deck.has(pirate, kind));
    }

    #[test]
    fn cycling_elsewhere_switches_guns() {
        let mut deck = Deck::new(1);
        let pirate = deck.pirates()[0];
        let guns = deck.arsenal(pirate);
        deck.cycle(pirate, 1);
        deck.app.update();
        let switched = deck.arsenal(pirate);
        assert_ne!(switched, guns, "switched away from any machine");
        assert!(deck.app.world().get::<VendPick>(pirate).is_none());

        // Loot in reach takes the press, and the wheel too.
        let machine = deck.vending(deck.at + Vec2::X * 10.0);
        spawn_loot(&mut deck.app.world_mut().commands(), LootKind::GoldIngot, deck.at - Vec2::X * 5.0);
        deck.app.world_mut().flush();
        deck.cycle(pirate, -1);
        deck.app.update();
        assert_eq!(deck.arsenal(pirate), guns, "switched back by the loot");
        assert_eq!(deck.pick(pirate), VendPick(0));
        let mut loot = deck.app.world_mut().query_filtered::<Entity, With<LootKind>>();
        for entity in loot.iter(deck.app.world()).collect::<Vec<_>>() {
            deck.app.world_mut().despawn(entity);
        }

        // A restocking machine is just scenery to the wheel.
        deck.press(pirate);
        deck.app.update();
        assert!(!deck.machine(machine).ready());
        let guns = deck.arsenal(pirate);
        deck.cycle(pirate, 1);
        deck.app.update();
        assert_ne!(deck.arsenal(pirate), guns, "switched beside a restocking machine");
        assert_eq!(deck.pick(pirate), VendPick(0));
    }

    #[test]
    fn short_of_the_picked_perk_or_restocking_buys_nothing() {
        let mut deck = Deck::new(1);
        let machine = deck.vending(deck.at + Vec2::X * 10.0);
        let pirate = deck.pirates()[0];
        let (dear, cheap) = (perk_price(PerkKind::Cloak, 0), perk_price(PerkKind::Resupply, 0));
        assert!(cheap < dear);
        deck.set_pick(pirate, PerkKind::Cloak);
        deck.app.world_mut().get_mut::<Player>(pirate).unwrap().credits = dear - 1;
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), dear - 1);
        assert!(deck.machine(machine).ready());
        assert!(!deck.has(pirate, PerkKind::Cloak));

        // A cheaper pick is in reach of the same haul.
        deck.set_pick(pirate, PerkKind::Resupply);
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), dear - 1 - cheap);
        assert!(deck.has(pirate, PerkKind::Resupply));

        // Restocking, however deep the haul.
        deck.app.world_mut().get_mut::<Player>(pirate).unwrap().credits = 10_000;
        deck.run(0.5);
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000);

        // Out of reach does nothing either.
        deck.app.world_mut().get_mut::<Restocking>(machine).unwrap().0 = 0.0;
        deck.app.update();
        assert!(deck.machine(machine).ready());
        let mut transform = deck.app.world_mut().get_mut::<Transform>(machine).unwrap();
        transform.translation.x += KIOSK_REACH;
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000);
    }

    #[test]
    fn a_restocked_machine_sells_again() {
        let mut deck = Deck::new(1);
        let machine = deck.vending(deck.at + Vec2::X * 10.0);
        let pirate = deck.pirates()[0];
        deck.set_pick(pirate, PerkKind::Recharge);
        let price = perk_price(PerkKind::Recharge, 0);
        deck.press(pirate);
        deck.app.update();
        assert!(!deck.machine(machine).ready());
        // Skip most of the wait.
        deck.app.world_mut().get_mut::<Restocking>(machine).unwrap().0 = 1.5;
        deck.run(1.0);
        assert_eq!(deck.machine(machine).restock, 1);
        deck.run(0.6);
        assert_eq!(deck.machine(machine), VendingMachine::new(0));
        assert!(deck.app.world().get::<Restocking>(machine).is_none());

        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 - 2 * price);
    }

    #[test]
    fn the_pick_is_kept_between_machines() {
        let mut deck = Deck::new(1);
        let first = deck.vending(deck.at + Vec2::X * 10.0);
        let pirate = deck.pirates()[0];
        for _ in 0..2 {
            deck.cycle(pirate, 1);
            deck.app.update();
        }
        let kind = PerkKind::ALL[2];
        assert_eq!(deck.pick(pirate).kind(), kind);
        // Walk off (the first machine moves off instead) to another.
        deck.app.world_mut().get_mut::<Transform>(first).unwrap().translation.x += 100.0;
        let second = deck.vending(deck.at - Vec2::X * 10.0);
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 - perk_price(kind, 0));
        assert!(deck.has(pirate, kind));
        assert!(!deck.machine(second).ready() && deck.machine(first).ready());
    }

    #[test]
    fn loot_in_reach_takes_the_press() {
        let mut deck = Deck::new(1);
        let machine = deck.vending(deck.at + Vec2::X * 10.0);
        spawn_loot(&mut deck.app.world_mut().commands(), LootKind::GoldIngot, deck.at);
        deck.app.world_mut().flush();
        let pirate = deck.pirates()[0];
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 + LootKind::GoldIngot.value(), "took the loot");
        assert!(deck.machine(machine).ready(), "and nothing else");
        deck.app.update();
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 + LootKind::GoldIngot.value() - perk_price(PerkKind::ALL[0], 0));
    }

    #[test]
    fn an_armed_container_primes_then_blows_on_a_guard() {
        let mut deck = Deck::new(1);
        let spot = deck.at + Vec2::X * 10.0;
        let tank = deck.tank(spot);
        let pirate = deck.pirates()[0];
        // In the blast, not close enough to set it off.
        let bystander = deck.guard(spot + Vec2::Y * (TANK_TRIGGER + 20.0));
        let far = deck.guard(spot - Vec2::Y * (TANK_RADIUS + 40.0));
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 - deck_scale(TANK_PRICE, 0));
        assert_eq!(deck.state(tank), TankState::Armed { prime: TANK_PRIME, owner: HOST_ID });

        // A guard right by it while it primes changes nothing.
        let close = deck.guard(spot + Vec2::X * 20.0);
        deck.run(TANK_PRIME - 0.2);
        let TankState::Armed { prime, .. } = deck.state(tank) else { panic!("went off priming") };
        assert!((prime - 0.2).abs() < 0.11 && (prime * 10.0).fract().abs() < 1e-3, "prime {prime}");
        assert!(!deck.hurt(close));

        // Primed: it goes off on the guard beside it.
        deck.run(0.25);
        assert_eq!(deck.state(tank), TankState::Spent);
        assert!(deck.hurt(close) && deck.hurt(bystander), "guards in the blast");
        assert!(!deck.hurt(far), "beyond it");
        assert!(!deck.hurt(pirate), "the crew are spared");
    }

    #[test]
    fn a_primed_container_waits_for_a_guard_to_come_close() {
        let mut deck = Deck::new(1);
        let spot = deck.at + Vec2::X * 10.0;
        let tank = deck.tank(spot);
        let pirate = deck.pirates()[0];
        let bystander = deck.guard(spot + Vec2::Y * (TANK_TRIGGER + 20.0));
        deck.press(pirate);
        deck.run(TANK_PRIME + 0.5);
        assert!(deck.app.world().get::<AntimatterTank>(tank).unwrap().primed());
        assert!(!deck.hurt(bystander));
        // Spent, it can't be armed again.
        deck.guard(spot + Vec2::Y * (TANK_TRIGGER - 5.0));
        deck.app.update();
        assert_eq!(deck.state(tank), TankState::Spent);
        assert!(deck.hurt(bystander));
        let before = deck.credits(pirate);
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), before);
    }

    #[test]
    fn blasts_set_off_containers_they_reach() {
        let mut deck = Deck::new(1);
        let spot = deck.at;
        let first = deck.tank(spot);
        let next = deck.tank(spot + Vec2::X * (TANK_RADIUS - 10.0));
        // Only the second one's blast reaches this one.
        let last = deck.tank(spot + Vec2::X * (2.0 * TANK_RADIUS - 20.0));
        let spared = deck.tank(spot - Vec2::X * (TANK_RADIUS + 30.0));
        deck.app.world_mut().get_mut::<AntimatterTank>(first).unwrap().state = TankState::Armed { prime: 0.0, owner: HOST_ID };
        deck.guard(spot + Vec2::Y * 20.0);
        deck.app.update();
        assert_eq!(deck.state(first), TankState::Spent);
        assert_eq!(deck.state(next), TankState::Idle);
        assert_eq!(deck.app.world().get::<Caught>(next), Some(&Caught(HOST_ID)), "set off by the same pirate");
        deck.app.update();
        assert_eq!(deck.state(next), TankState::Spent);
        deck.app.update();
        assert_eq!(deck.state(last), TankState::Spent);
        deck.run(0.5);
        assert_eq!(deck.state(spared), TankState::Idle);
    }

    /// Fires an Annihilator round of the host's (or, thrown back by a mirror,
    /// nobody's) from `from` along +x.
    fn fire_antimatter(deck: &mut Deck, from: Vec2, owner: Option<u64>) {
        let shot = AntimatterShot {
            team: if owner.is_some() { Team::Player } else { Team::Enemy },
            owner,
            velocity: Vec2::X * 150.0,
            remaining: 240.0,
            damage: 170.0,
            radius: 48.0,
            knockback: 0.0,
            color: ANTIMATTER_COLOR,
        };
        spawn_antimatter(&mut deck.app.world_mut().commands(), shot, from);
        deck.app.world_mut().flush();
    }

    #[test]
    fn an_annihilator_round_bursts_on_a_container_and_sets_it_off() {
        let mut deck = Deck::new(1);
        let at = deck.at;
        let spot = at + Vec2::X * 40.0;
        let tank = deck.tank(spot);
        // Out of the round's blast, inside the container's.
        let guard = deck.guard(spot + Vec2::Y * 70.0);
        fire_antimatter(&mut deck, at, Some(HOST_ID));
        deck.run(0.5);
        assert_eq!(deck.state(tank), TankState::Spent, "an idle container, set off for free");
        assert!(deck.hurt(guard), "by the container's blast");
        let mut shots = deck.app.world_mut().query::<&AntimatterShot>();
        assert_eq!(shots.iter(deck.app.world()).count(), 0, "burst on it, not through it");
    }

    #[test]
    fn a_round_thrown_back_by_a_mirror_sets_off_nothing() {
        let mut deck = Deck::new(1);
        let at = deck.at;
        let spot = at + Vec2::X * 40.0;
        let tank = deck.tank(spot);
        fire_antimatter(&mut deck, at, None);
        deck.run(0.5);
        assert_eq!(deck.state(tank), TankState::Idle);
    }

    #[test]
    fn paying_raises_a_blockade_out_of_the_haul() {
        let mut deck = Deck::new(2);
        let blockade = deck.blockade(deck.at + Vec2::X * 10.0, false);
        let price = deck_scale(BLOCKADE_PRICE, 0);
        let pirates = deck.pirates();
        // Both press in the same frame: only one pays.
        for &pirate in &pirates {
            deck.press(pirate);
        }
        deck.app.update();
        let paid: u32 = pirates.iter().map(|&p| 10_000 - deck.credits(p)).sum();
        assert_eq!(paid, price, "one pays");
        assert_eq!(deck.blockade_state(blockade).up, BLOCKADE_LIFE.ceil() as u32);
        let grid = deck.app.world().resource::<RoomGrid>();
        let tiles = deck.blockade_state(blockade).tiles(deck.at + Vec2::X * 10.0).map(|p| grid.tile_of(p).unwrap());
        assert!(tiles.iter().all(|&(c, r)| grid.is_barred(c, r)), "its tiles are barred to guards");
    }

    #[test]
    fn too_little_haul_raises_nothing() {
        let mut deck = Deck::new(1);
        let blockade = deck.blockade(deck.at + Vec2::X * 10.0, true);
        let pirate = deck.pirates()[0];
        let price = deck_scale(BLOCKADE_PRICE, 0);
        deck.app.world_mut().get_mut::<Player>(pirate).unwrap().credits = price - 1;
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), price - 1);
        assert!(!deck.blockade_state(blockade).raised());
        assert!(deck.app.world().resource::<RoomGrid>().barred_tiles().is_empty());
    }

    #[test]
    fn a_raised_blockade_cant_be_bought_again_and_drops_in_time() {
        let mut deck = Deck::new(1);
        let blockade = deck.blockade(deck.at + Vec2::X * 10.0, false);
        let pirate = deck.pirates()[0];
        let price = deck_scale(BLOCKADE_PRICE, 0);
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 - price);

        // Up, it takes nobody's haul.
        deck.run(0.5);
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 - price);
        // It counts down in whole seconds.
        deck.run(0.5);
        assert_eq!(deck.blockade_state(blockade).up, BLOCKADE_LIFE.ceil() as u32 - 1);
        deck.run(BLOCKADE_LIFE - 1.5);
        assert_eq!(deck.blockade_state(blockade).up, 1);
        deck.run(0.5);
        assert_eq!(deck.blockade_state(blockade).up, 0, "dropped");
        assert!(deck.app.world().get::<Raised>(blockade).is_none());
        assert!(deck.app.world().resource::<RoomGrid>().barred_tiles().is_empty(), "the guards' way is open");

        // Down again, it can be bought again.
        deck.press(pirate);
        deck.app.update();
        assert_eq!(deck.credits(pirate), 10_000 - 2 * price);
        assert!(deck.blockade_state(blockade).raised());
    }

    #[test]
    fn raising_one_already_up_keeps_the_longer_time() {
        let mut deck = Deck::new(1);
        let blockade = deck.blockade(deck.at + Vec2::X * 10.0, false);
        let world = deck.app.world_mut();
        let mut commands = world.commands();
        let mut state = Blockade::new(false, 0);
        raise(&mut commands, blockade, &mut state, 5.0);
        raise(&mut commands, blockade, &mut state, 3.0);
        world.flush();
        world.entity_mut(blockade).insert(state);
        assert_eq!(state.up, 5);
        assert_eq!(world.get::<Raised>(blockade).unwrap().0, 5.0, "the longer");
        let mut commands = world.commands();
        raise(&mut commands, blockade, &mut state, 9.0);
        world.flush();
        assert_eq!((state.up, world.get::<Raised>(blockade).unwrap().0), (9, 9.0));
    }

    #[test]
    fn a_station_guard_is_held_by_a_raised_blockade_and_a_pirate_is_not() {
        let mut deck = Deck::new(1);
        deck.ward();
        let (blockade, spot, across) = deck.doorway(true);
        let pirate = deck.pirates()[0];
        // A Stalker on one side, hunting the pirate on the other.
        deck.put(pirate, spot.centre + across * 4.0 * TILE);
        let guard = deck.hunter(EnemyKind::Stalker, spot.centre - across * 2.0 * TILE);
        deck.press_raise(blockade);
        for _ in 0..(3.0 / DT) as usize {
            deck.app.update();
            assert!(!deck.in_doorway(guard, &spot), "into the doorway");
        }
        assert!((deck.pos(guard) - spot.centre).dot(across) < 0.0, "held on its side");
        let world = deck.app.world();
        let (grid, field) = (world.resource::<RoomGrid>(), world.resource::<FlowField>());
        assert!(field.step(grid, deck.pos(guard)).is_none(), "the guards' paths know it's sealed");
        assert!(FlowField::toward(grid, vec![grid.tile_of(deck.pos(pirate)).unwrap()]).step(grid, deck.pos(guard)).is_some(), "the crew's don't");

        // A pirate walks straight through it.
        deck.put(pirate, spot.centre - across * 1.5 * TILE);
        deck.app.world_mut().get_mut::<Controls>(pirate).unwrap().apply(&PlayerInput { movement: across, ..default() });
        deck.run(1.0);
        deck.app.world_mut().get_mut::<Controls>(pirate).unwrap().apply(&PlayerInput::default());
        assert!((deck.pos(pirate) - spot.centre).dot(across) > TILE, "walked through");

        // Down, the guard comes on through.
        deck.app.world_mut().get_mut::<Raised>(blockade).unwrap().0 = 0.0;
        let mut furthest = f32::MIN;
        for _ in 0..(3.0 / DT) as usize {
            deck.app.update();
            furthest = furthest.max((deck.pos(guard) - spot.centre).dot(across));
        }
        assert!(!deck.blockade_state(blockade).raised());
        assert!(furthest > TILE, "came through: {furthest}");
        let world = deck.app.world();
        let (grid, field) = (world.resource::<RoomGrid>(), world.resource::<FlowField>());
        let near = spot.centre - across * 2.0 * TILE;
        assert!(field.step(grid, near).is_some(), "the guards' paths open up again");
    }

    #[test]
    fn a_hacked_guard_walks_through_a_raised_blockade() {
        let mut deck = Deck::new(1);
        deck.ward();
        let (blockade, spot, across) = deck.doorway(true);
        let pirate = deck.pirates()[0];
        deck.put(pirate, spot.centre + across * 5.0 * TILE);
        let guard = deck.hunter(EnemyKind::Stalker, spot.centre - across * 2.0 * TILE);
        deck.app.world_mut().get_mut::<Enemy>(guard).unwrap().hack();
        deck.press_raise(blockade);
        deck.run(3.0);
        assert!(deck.blockade_state(blockade).raised());
        assert!((deck.pos(guard) - spot.centre).dot(across) > TILE, "followed the pirate through");
    }

    #[test]
    fn a_guard_in_the_doorway_is_shoved_out_to_its_side() {
        for side in [-1.0, 1.0] {
            let mut deck = Deck::new(1);
            let (blockade, spot, across) = deck.doorway(true);
            let pirate = deck.pirates()[0];
            deck.put(pirate, spot.centre + across * 6.0 * TILE);
            // Mostly on `side`, and frozen there.
            let guard = deck.guard(spot.centre + across * side * 3.0);
            deck.press_raise(blockade);
            assert!(!deck.in_doorway(guard, &spot), "shoved out");
            let off = (deck.pos(guard) - spot.centre).dot(across);
            assert!(off * side > TILE / 2.0, "to its side: {off}");
            let grid = deck.app.world().resource::<RoomGrid>();
            assert!(!grid.collides(deck.pos(guard), Vec2::splat(EnemyKind::Warden.half())), "never into a wall");
            // A hacked guard is left be.
            let turned = deck.guard(spot.centre);
            deck.app.world_mut().get_mut::<Enemy>(turned).unwrap().hack();
            deck.app.update();
            assert_eq!(deck.pos(turned), spot.centre);
        }
    }

    impl Deck {
        /// Raises `blockade` as a pirate paying for it would, from beside it,
        /// then puts the pirate back where they stood.
        fn press_raise(&mut self, blockade: Entity) {
            let pirate = self.pirates()[0];
            let back = self.pos(pirate);
            let at = self.pos(blockade);
            self.put(pirate, at);
            self.press(pirate);
            self.app.update();
            self.put(pirate, back);
            assert!(self.blockade_state(blockade).raised(), "raised");
        }
    }
}
