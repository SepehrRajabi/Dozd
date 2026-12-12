//! What a Tank lobs at the crew: grenades and mines on a fuse. Each flies in
//! an arc to where it was aimed, lands, and sits there ticking until its fuse
//! runs out, then blows up everything of the other side around it, like the
//! crew's grenades. A grenade's fuse is short; a mine's is longer, but once
//! armed it goes off early for anyone of the other side who steps up to it.
//!
//! Host only, like the guards: the view draws them from the replicated
//! `Charge` (see `charge_view.rs`).

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::class::{HACK_COLOR, RiotShield};
use crate::combat::{Blastable, CrewHit, FxKind, Health, Hurtbox, Noise, Team, blast, fx, lob_arc, shield_outlines};
use crate::net::authority;
use crate::room::RoomGrid;
use crate::{GameState, Level};

/// Seconds a grenade sits ticking once it lands.
pub const GRENADE_FUSE: f32 = 2.0;
/// How far a grenade's blast reaches, and its damage at the middle, halving
/// toward the edge.
pub const GRENADE_RADIUS: f32 = 40.0;
pub const GRENADE_DAMAGE: f32 = 35.0;
pub const GRENADE_KNOCKBACK: f32 = 200.0;
/// Seconds a mine sits ticking once it lands, if nobody sets it off sooner.
pub const MINE_FUSE: f32 = 4.0;
/// Seconds after landing before stepping up to a mine sets it off.
pub const MINE_ARM: f32 = 0.6;
/// Anyone of the other side this close to an armed mine sets it off.
pub const MINE_TRIGGER: f32 = 16.0;
pub const MINE_RADIUS: f32 = 36.0;
pub const MINE_DAMAGE: f32 = 45.0;
pub const MINE_KNOCKBACK: f32 = 240.0;
/// Seconds a charge is in the air for every 100 pixels it's lobbed.
pub const CHARGE_FLIGHT: f32 = 0.45;
/// A charge's shortest flight, however close it lands.
pub const CHARGE_MIN_FLIGHT: f32 = 0.3;
/// The station's charges, and the glow of their fuses.
pub const CHARGE_COLOR: Color = Color::srgb(1.0, 0.4, 0.2);
/// Where a charge sits in the draw order: up with the grenades in the air,
/// down on the floor, under everyone's feet like a leech mine, once it lands.
pub const CHARGE_AIR_Z: f32 = 15.0;
pub const CHARGE_FLOOR_Z: f32 = 1.5;

pub struct OrdnancePlugin;

impl Plugin for OrdnancePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (fly_charges, tick_charges, blow_charges)
                .chain()
                .run_if(in_state(GameState::Playing))
                .run_if(authority),
        );
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChargeKind {
    Grenade,
    Mine,
}

impl ChargeKind {
    /// Seconds it ticks once it lands.
    pub fn fuse(self) -> f32 {
        match self {
            Self::Grenade => GRENADE_FUSE,
            Self::Mine => MINE_FUSE,
        }
    }

    /// How far its blast reaches.
    pub fn radius(self) -> f32 {
        match self {
            Self::Grenade => GRENADE_RADIUS,
            Self::Mine => MINE_RADIUS,
        }
    }

    /// Its blast's damage at the middle, halving toward the edge.
    pub fn damage(self) -> f32 {
        match self {
            Self::Grenade => GRENADE_DAMAGE,
            Self::Mine => MINE_DAMAGE,
        }
    }

    /// How hard its blast throws whoever it catches.
    pub fn knockback(self) -> f32 {
        match self {
            Self::Grenade => GRENADE_KNOCKBACK,
            Self::Mine => MINE_KNOCKBACK,
        }
    }
}

/// A Tank's grenade or mine, as everyone sees it. Its `Transform` follows it
/// through the air; the host keeps the rest of its flight to itself.
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Charge {
    pub kind: ChargeKind,
    /// Lobbed by a Tank a Hacker turned: it blows up the station's guards,
    /// not the crew.
    pub hacked: bool,
    /// Down and ticking, rather than in the air.
    pub landed: bool,
    /// Seconds left on its fuse, in steps of 0.1 s so it isn't replicated
    /// every frame. The whole fuse until it lands.
    pub fuse: f32,
}

/// Host only: the rest of a charge, kept off the wire.
#[derive(Component)]
struct Lobbed {
    /// The lobber's side: its blast hurts the other, and only the other sets
    /// a mine off.
    team: Team,
    from: Vec2,
    to: Vec2,
    age: f32,
    /// Seconds from launch to landing.
    flight: f32,
    /// What its blast's damage is multiplied by: the lobber's war cry, say.
    power: f32,
    /// Seconds since it landed.
    down: f32,
    /// Seconds left on its fuse, exactly; `Charge::fuse` rounds it.
    left: f32,
}

/// Lobs a `kind` of charge for `team` from `from` at `to`, to blow with its
/// damage times `power`. It lands where aimed, or, aimed into a wall, on the
/// last open spot short of it.
pub fn lob(commands: &mut Commands, grid: &RoomGrid, kind: ChargeKind, team: Team, from: Vec2, to: Vec2, power: f32) -> Entity {
    let to = landing(grid, from, to);
    let flight = (CHARGE_FLIGHT * from.distance(to) / 100.0).max(CHARGE_MIN_FLIGHT);
    let charge = Charge { kind, hacked: team == Team::Player, landed: false, fuse: kind.fuse() };
    let lobbed = Lobbed { team, from, to, age: 0.0, flight, power, down: 0.0, left: kind.fuse() };
    commands
        .spawn((Level, Replicated, charge, lobbed, Transform::from_translation(from.extend(CHARGE_AIR_Z))))
        .id()
}

/// Where a charge lobbed from `from` at `to` comes down: `to`, unless that's
/// inside a wall, then the open spot nearest it on the way there.
fn landing(grid: &RoomGrid, from: Vec2, to: Vec2) -> Vec2 {
    if !grid.is_solid_at(to) {
        return to;
    }
    let steps = (from.distance(to) / 2.0).ceil().max(1.0) as usize;
    (0..steps)
        .rev()
        .map(|i| from.lerp(to, i as f32 / steps as f32))
        .find(|p| !grid.is_solid_at(*p))
        .unwrap_or(from)
}

/// Carries charges along their arcs and sets them down where they land.
fn fly_charges(time: Res<Time>, mut charges: Query<(&mut Charge, &mut Lobbed, &mut Transform)>) {
    for (mut charge, mut lobbed, mut transform) in &mut charges {
        if charge.landed {
            continue;
        }
        lobbed.age += time.delta_secs();
        let t = (lobbed.age / lobbed.flight).min(1.0);
        if t < 1.0 {
            transform.translation = lob_arc(lobbed.from, lobbed.to, lobbed.flight, t).extend(CHARGE_AIR_Z);
        } else {
            transform.translation = lobbed.to.extend(CHARGE_FLOOR_Z);
            charge.landed = true;
        }
    }
}

/// Runs down the fuses of charges that have landed, and an armed mine's at
/// once when anyone of the other side steps up to it.
fn tick_charges(
    time: Res<Time>,
    grid: Res<RoomGrid>,
    mut charges: Query<(&mut Charge, &mut Lobbed, &Transform)>,
    targets: Query<(&Team, &Hurtbox, &Transform, &Health), Without<Charge>>,
) {
    let dt = time.delta_secs();
    for (mut charge, mut lobbed, transform) in &mut charges {
        if !charge.landed {
            continue;
        }
        lobbed.down += dt;
        lobbed.left -= dt;
        let pos = transform.translation.truncate();
        let tripped = charge.kind == ChargeKind::Mine
            && lobbed.down >= MINE_ARM
            && targets.iter().any(|(team, hurtbox, t, health)| {
                let at = t.translation.truncate();
                *team != lobbed.team
                    && !health.is_dead()
                    && at.distance(pos) <= MINE_TRIGGER + hurtbox.0
                    && grid.line_of_sight(pos, at)
            });
        if tripped {
            lobbed.left = 0.0;
        }
        let fuse = fuse_step(lobbed.left);
        if charge.fuse != fuse {
            charge.fuse = fuse;
        }
    }
}

/// A fuse's `left` seconds, up to the next 0.1 s, as it goes to every machine.
fn fuse_step(left: f32) -> f32 {
    (left.max(0.0) * 10.0).ceil() / 10.0
}

/// Blows up every charge whose fuse has run out, hurting everyone of the
/// other side around it, except the crew behind a raised riot shield.
fn blow_charges(
    mut commands: Commands,
    mut noise: ResMut<Noise>,
    charges: Query<(Entity, &Charge, &Lobbed, &Transform)>,
    mut targets: Query<Blastable, Without<Charge>>,
    riot_shields: Query<(&RiotShield, &Transform), (Without<Charge>, Without<Hurtbox>)>,
    mut crew_hits: MessageWriter<CrewHit>,
) {
    let shields = shield_outlines(&riot_shields);
    for (entity, charge, lobbed, transform) in &charges {
        if !charge.landed || lobbed.left > 0.0 {
            continue;
        }
        let center = transform.translation.truncate();
        let kind = charge.kind;
        let damage = kind.damage() * lobbed.power;
        blast(&mut targets, &shields, center, damage, kind.radius(), kind.knockback(), lobbed.team, None, &mut crew_hits);
        noise.0.push(center);
        let color = if charge.hacked { HACK_COLOR } else { CHARGE_COLOR };
        fx(&mut commands, FxKind::Explosion, center, 0.0, color);
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enemies::tests::{Arena, DT};

    /// Seconds as whole frames, and one more.
    fn frames(secs: f32) -> usize {
        (secs / DT) as usize + 1
    }

    fn lob_at(arena: &mut Arena, kind: ChargeKind, team: Team, from: Vec2, to: Vec2) -> Entity {
        let world = arena.app.world_mut();
        let charge = world.resource_scope(|world, grid: Mut<RoomGrid>| lob(&mut world.commands(), &grid, kind, team, from, to, 1.0));
        world.flush();
        charge
    }

    fn charge(arena: &Arena, entity: Entity) -> Option<Charge> {
        arena.app.world().get::<Charge>(entity).copied()
    }

    fn at(arena: &Arena, entity: Entity) -> Vec2 {
        arena.app.world().get::<Transform>(entity).unwrap().translation.truncate()
    }

    /// Runs until `entity` lands.
    fn land(arena: &mut Arena, entity: Entity) {
        for _ in 0..frames(2.0) {
            if charge(arena, entity).unwrap().landed {
                return;
            }
            arena.run(1);
        }
        panic!("never landed");
    }

    #[test]
    fn a_grenade_lands_where_aimed_then_blows_on_its_fuse() {
        let mut arena = Arena::new();
        let centre = arena.centre;
        let (inside, outside) = (arena.inside, arena.outside);
        let to = centre + Vec2::X * 30.0;
        // The thrower's own side, right by where it lands.
        let ally = arena.target(centre + Vec2::X * 20.0);
        let grenade = lob_at(&mut arena, ChargeKind::Grenade, Team::Enemy, centre - Vec2::X * 60.0, to);
        assert_eq!(charge(&arena, grenade).unwrap().fuse, GRENADE_FUSE, "the whole fuse in the air");
        arena.run(frames(CHARGE_MIN_FLIGHT) - 2);
        assert!(!charge(&arena, grenade).unwrap().landed, "still flying");
        assert!(at(&arena, grenade).y > to.y, "up in its arc");
        land(&mut arena, grenade);
        assert_eq!(at(&arena, grenade), to);
        assert_eq!(arena.app.world().get::<Transform>(grenade).unwrap().translation.z, CHARGE_FLOOR_Z);
        arena.run(frames(GRENADE_FUSE / 2.0));
        let fuse = charge(&arena, grenade).unwrap().fuse;
        assert!(fuse < GRENADE_FUSE && fuse > 0.0 && ((fuse * 10.0).round() - fuse * 10.0).abs() < 1e-3, "ticks in tenths: {fuse}");
        arena.run(frames(GRENADE_FUSE / 2.0) - 4);
        assert!(charge(&arena, grenade).is_some() && arena.lost(inside) == 0.0, "not yet");
        arena.run(4);
        assert!(charge(&arena, grenade).is_none(), "gone off");
        assert!(arena.lost(inside) > 0.0, "inside its blast");
        assert_eq!(arena.lost(outside), 0.0, "out of reach");
        assert_eq!(arena.lost(ally), 0.0, "spares its own side");
    }

    #[test]
    fn a_charge_aimed_into_a_wall_lands_short_of_it() {
        let mut arena = Arena::new();
        let centre = arena.centre;
        let grid = arena.app.world().resource::<RoomGrid>();
        let from = centre;
        let wall = (1..100).map(|i| from + Vec2::Y * i as f32 * 4.0).find(|p| grid.is_solid_at(*p)).expect("a wall above");
        let to = wall + Vec2::Y * 4.0;
        let mine = lob_at(&mut arena, ChargeKind::Mine, Team::Enemy, from, to);
        land(&mut arena, mine);
        let down = at(&arena, mine);
        let grid = arena.app.world().resource::<RoomGrid>();
        assert!(!grid.is_solid_at(down) && down.y < wall.y && down.distance(wall) <= 4.01, "{down} by {wall}");
    }

    #[test]
    fn a_mine_waits_out_its_fuse() {
        let mut arena = Arena::new();
        let centre = arena.centre;
        let (inside, outside) = (arena.inside, arena.outside);
        // In its blast, but not close enough to set it off.
        arena.put(inside, centre + Vec2::X * 30.0);
        let mine = lob_at(&mut arena, ChargeKind::Mine, Team::Enemy, centre - Vec2::X * 20.0, centre);
        land(&mut arena, mine);
        arena.run(frames(MINE_FUSE) - 4);
        assert!(charge(&arena, mine).is_some() && arena.lost(inside) == 0.0, "not yet");
        arena.run(4);
        assert!(charge(&arena, mine).is_none());
        assert!(arena.lost(inside) > 0.0);
        assert_eq!(arena.lost(outside), 0.0);
    }

    #[test]
    fn an_armed_mine_goes_off_when_a_pirate_steps_up() {
        let mut arena = Arena::new();
        let centre = arena.centre;
        let inside = arena.inside;
        let mine = lob_at(&mut arena, ChargeKind::Mine, Team::Enemy, centre - Vec2::X * 20.0, centre);
        land(&mut arena, mine);
        arena.put(inside, centre + Vec2::X * 10.0);
        arena.run(frames(MINE_ARM) - 4);
        assert!(charge(&arena, mine).is_some() && arena.lost(inside) == 0.0, "not armed yet");
        arena.run(4);
        assert!(charge(&arena, mine).is_none(), "set off long before its fuse");
        assert!(arena.lost(inside) > 0.0);
    }

    #[test]
    fn its_own_side_never_sets_a_mine_off() {
        let mut arena = Arena::new();
        let centre = arena.centre;
        let mine = lob_at(&mut arena, ChargeKind::Mine, Team::Enemy, centre - Vec2::X * 20.0, centre);
        land(&mut arena, mine);
        arena.target(centre + Vec2::X * 4.0);
        arena.run(frames(MINE_FUSE / 2.0));
        assert!(charge(&arena, mine).is_some());
    }

    #[test]
    fn a_hacked_charge_hurts_the_station_and_not_the_crew() {
        let mut arena = Arena::new();
        let centre = arena.centre;
        let inside = arena.inside;
        let to = centre + Vec2::X * 30.0;
        let warden = arena.target(centre + Vec2::X * 20.0);
        let grenade = lob_at(&mut arena, ChargeKind::Grenade, Team::Player, centre - Vec2::X * 60.0, to);
        assert!(charge(&arena, grenade).unwrap().hacked);
        land(&mut arena, grenade);
        arena.run(frames(GRENADE_FUSE));
        assert!(charge(&arena, grenade).is_none());
        assert!(arena.lost(warden) > 0.0);
        assert_eq!(arena.lost(inside), 0.0);
    }

    #[test]
    fn fuses_go_out_in_tenths() {
        assert_eq!(fuse_step(2.0), 2.0);
        assert_eq!(fuse_step(1.95), 2.0);
        assert_eq!(fuse_step(1.9), 1.9);
        assert_eq!(fuse_step(0.01), 0.1);
        assert_eq!(fuse_step(-0.2), 0.0);
    }
}
