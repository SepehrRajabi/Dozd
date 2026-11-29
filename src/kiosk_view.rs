//! How vending machines and anti-matter containers look (see `kiosk.rs`).
//! Everything hangs off children, so the replicated `Transform` is never
//! touched. Fixtures sit at z 3, under loot (5), guards (8) and pirates (10).

use bevy::prelude::*;

use crate::combat::Health;
use crate::kiosk::{self, ANTIMATTER_COLOR, AntimatterTank, TANK_TRIGGER, TankState, VendPick, VendingMachine};
use crate::loot::{self, LootKind};
use crate::net::LocalPlayer;
use crate::perks::PerkKind;
use crate::player::{PirateStatus, Player};
use crate::ring_view::AuraRing;
use crate::PIXEL_SCALE;

/// The machine stands on its tile with its head over the one behind: its
/// 22-pixel sprite is lifted so its foot meets the tile's bottom edge.
const VEND_BODY: Vec3 = Vec3::new(0.0, 3.0, 0.0);
/// The middle of the machine's glass.
const VEND_SCREEN: Vec3 = Vec3::new(0.0, 4.0, 0.1);
/// A perk badge is 16 pixels; two thirds fits the 12-pixel glass, and lands
/// each of its pixels on exactly two of the screen's.
const ICON_SCALE: f32 = 2.0 / 3.0;
/// The restock countdown shows on the dark glass, out of the way of the
/// popups over the machine and its buyer.
const COUNTDOWN_AT: Vec3 = Vec3::new(0.0, 4.0, 0.3);
const COUNTDOWN_COLOR: Color = Color::srgba(0.85, 0.9, 1.0, 0.75);
/// Seconds each perk shows on a ready machine's glass as it cycles them all.
const VEND_CYCLE: f32 = 1.2;

/// The 20-pixel canister, lifted the same way.
const TANK_BODY: Vec3 = Vec3::new(0.0, 2.0, 0.0);
/// The middle of the core, in the canister's window.
const TANK_CORE_AT: Vec3 = Vec3::new(0.0, 2.0, 0.1);
/// Seconds between blinks while it primes, and how long each stays lit.
const PRIME_BLINK: f32 = 0.16;
const PRIME_ON: f32 = 0.08;
/// Seconds the trigger ring takes to swell out once it's primed.
const RING_GROW: f32 = 0.25;

pub struct KioskViewPlugin;

impl Plugin for KioskViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(dress_vending)
            .add_observer(dress_tank)
            .add_systems(Update, (draw_vending, draw_tanks));
    }
}

/// A perk's badge on the glass, and which perk it shows.
#[derive(Component)]
struct VendIcon(PerkKind);

/// The lit glass behind the badge.
#[derive(Component)]
struct VendScreen;

/// Seconds until it sells again, over its head while it restocks.
#[derive(Component)]
struct VendCountdown;

/// How long a container has been armed, and been primed, as this client saw
/// it: for the blink and the ring.
#[derive(Component, Default)]
struct TankClock {
    armed_for: f32,
    primed_for: f32,
}

/// The canister whole, shown until it goes off.
#[derive(Component)]
struct TankBody;

/// The scorched shell left after.
#[derive(Component)]
struct TankShell;

/// The core in the window, lit over the body.
#[derive(Component)]
struct TankCore;

/// The soft glow round the core.
#[derive(Component)]
struct TankGlow;

/// The ring on the floor showing `TANK_TRIGGER` once it's primed.
#[derive(Component)]
struct TankRing;

fn dress_vending(add: On<Add<VendingMachine>>, mut commands: Commands, assets: Res<AssetServer>) {
    let first = PerkKind::ALL[0];
    commands.entity(add.entity).insert(Visibility::default()).with_children(|parent| {
        parent.spawn((
            Sprite::from_image(assets.load("sprites/shadow.png")),
            Transform::from_xyz(0.0, -1.0, -0.1).with_scale(Vec3::new(1.3, 1.0, 1.0)),
        ));
        parent.spawn((Sprite::from_image(assets.load("sprites/kiosk/vending.png")), Transform::from_translation(VEND_BODY)));
        parent.spawn((
            VendScreen,
            Sprite { image: assets.load("sprites/kiosk/vending_screen.png"), color: Color::NONE, ..default() },
            Transform::from_translation(VEND_SCREEN),
        ));
        parent.spawn((
            VendIcon(first),
            Visibility::Hidden,
            Sprite::from_image(assets.load(first.sprite())),
            Transform::from_translation(VEND_SCREEN + Vec3::Z * 0.1).with_scale(Vec3::splat(ICON_SCALE)),
        ));
        parent.spawn((
            VendCountdown,
            Visibility::Hidden,
            Text2d::new(""),
            TextFont::from_font_size(5.0 * PIXEL_SCALE),
            TextColor(COUNTDOWN_COLOR),
            Transform::from_translation(COUNTDOWN_AT).with_scale(Vec3::splat(1.0 / PIXEL_SCALE)),
        ));
    });
}

/// The vending machine the local pirate is browsing, by the host's rule for
/// what E uses (loot in reach comes first), and the perk they have picked.
fn browsed(
    player: Option<Single<(&Player, &Health, &Transform, Option<&VendPick>), With<LocalPlayer>>>,
    loot: &Query<&Transform, With<LootKind>>,
    machines: &Query<(Entity, &VendingMachine, &Transform)>,
    tanks: &Query<(&AntimatterTank, &Transform)>,
) -> Option<(Entity, PerkKind)> {
    let (player, health, transform, pick) = *player?;
    let pos = transform.translation.truncate();
    // The host only lets a pirate in play browse.
    if health.is_dead() || player.status != PirateStatus::Active {
        return None;
    }
    if loot.iter().any(|t| t.translation.truncate().distance(pos) <= loot::PICKUP_RADIUS) {
        return None;
    }
    let machines = machines.iter().map(|(e, _, t)| (Some(e), t.translation.truncate()));
    let tanks = tanks
        .iter()
        .filter(|(a, _)| a.state != TankState::Spent)
        .map(|(_, t)| (None, t.translation.truncate()));
    let machine = kiosk::nearest_fixture(pos, machines.chain(tanks)).flatten()?;
    Some((machine, pick.copied().unwrap_or_default().kind()))
}

/// The perk on a ready machine's glass: the local pirate's pick while they're
/// at it, else each in turn, `VEND_CYCLE` apiece, to show it holds them all.
/// Staggered by where it stands, so machines in view don't flip together.
fn on_glass(machine: Entity, at: Vec2, browsed: Option<(Entity, PerkKind)>, t: f32) -> PerkKind {
    if let Some((entity, pick)) = browsed
        && entity == machine
    {
        return pick;
    }
    let len = PerkKind::ALL.len();
    let step = (t / VEND_CYCLE + at.x * 0.37 + at.y * 0.11).rem_euclid(len as f32) as usize;
    PerkKind::ALL[step % len]
}

/// Ready, the glass glows the perk's colour round its badge, a little
/// brighter while the local pirate is at it; restocking, it goes dark with
/// the seconds left over its head.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn draw_vending(
    time: Res<Time>,
    assets: Res<AssetServer>,
    player: Option<Single<(&Player, &Health, &Transform, Option<&VendPick>), With<LocalPlayer>>>,
    loot: Query<&Transform, With<LootKind>>,
    machines: Query<(Entity, &VendingMachine, &Transform)>,
    tanks: Query<(&AntimatterTank, &Transform)>,
    mut icons: Query<(&ChildOf, &mut VendIcon, &mut Sprite, &mut Visibility), Without<VendScreen>>,
    mut screens: Query<(&ChildOf, &mut Sprite), With<VendScreen>>,
    mut countdowns: Query<(&ChildOf, &mut Text2d, &mut Visibility), (With<VendCountdown>, Without<VendIcon>)>,
) {
    let t = time.elapsed_secs();
    let browsed = browsed(player, &loot, &machines, &tanks);
    let shown = |entity: Entity, transform: &Transform| on_glass(entity, transform.translation.truncate(), browsed, t);
    for (parent, mut icon, mut sprite, mut visibility) in &mut icons {
        let Ok((_, machine, transform)) = machines.get(parent.parent()) else { continue };
        let kind = shown(parent.parent(), transform);
        if icon.0 != kind {
            icon.0 = kind;
            sprite.image = assets.load(kind.sprite());
        }
        visibility.set_if_neq(if machine.ready() { Visibility::Inherited } else { Visibility::Hidden });
    }
    for (parent, mut sprite) in &mut screens {
        let Ok((_, machine, transform)) = machines.get(parent.parent()) else { continue };
        sprite.color = if machine.ready() {
            let at_it = browsed.is_some_and(|(entity, _)| entity == parent.parent());
            let glow = if at_it { 0.55 } else { 0.4 };
            shown(parent.parent(), transform).color().with_alpha(glow + 0.08 * (t * 3.0).sin())
        } else {
            Color::srgba(0.6, 0.7, 0.8, 0.05)
        };
    }
    for (parent, mut text, mut visibility) in &mut countdowns {
        let Ok((_, machine, _)) = machines.get(parent.parent()) else { continue };
        visibility.set_if_neq(if machine.ready() { Visibility::Hidden } else { Visibility::Inherited });
        if !machine.ready() {
            let left = format!("{}s", machine.restock);
            if text.0 != left {
                text.0 = left;
            }
        }
    }
}

fn dress_tank(add: On<Add<AntimatterTank>>, mut commands: Commands, assets: Res<AssetServer>) {
    commands.entity(add.entity).insert((TankClock::default(), Visibility::default())).with_children(|parent| {
        parent.spawn((
            TankRing,
            AuraRing::new(TANK_TRIGGER, 0.06),
            Transform::from_xyz(0.0, 0.0, -0.4),
            Visibility::Hidden,
        ));
        parent.spawn((Sprite::from_image(assets.load("sprites/shadow.png")), Transform::from_xyz(0.0, -1.0, -0.1)));
        parent.spawn((TankBody, Sprite::from_image(assets.load("sprites/kiosk/tank.png")), Transform::from_translation(TANK_BODY)));
        parent.spawn((
            TankShell,
            Visibility::Hidden,
            Sprite::from_image(assets.load("sprites/kiosk/tank_spent.png")),
            Transform::from_translation(TANK_BODY),
        ));
        parent.spawn((
            TankCore,
            Sprite { image: assets.load("sprites/kiosk/tank_core.png"), color: Color::NONE, ..default() },
            Transform::from_translation(TANK_BODY + Vec3::Z * 0.1),
        ));
        parent.spawn((
            TankGlow,
            Sprite { image: assets.load("sprites/kiosk/tank_glow.png"), color: Color::NONE, ..default() },
            Transform::from_translation(TANK_CORE_AT + Vec3::Z * 0.1),
        ));
    });
}

/// How bright a container's core and glow are, 0..1: a slow pulse while it
/// sits idle, a fast blink while it primes, a steady angry glare once primed,
/// and nothing once it's spent.
fn tank_light(tank: &AntimatterTank, clock: &TankClock, t: f32) -> f32 {
    match tank.state {
        TankState::Idle => 0.3 + 0.15 * (t * 1.6).sin(),
        TankState::Armed { .. } if tank.primed() => 0.9 + 0.1 * (t * 23.0).sin() * (t * 7.0).sin(),
        TankState::Armed { .. } => {
            if clock.armed_for % PRIME_BLINK < PRIME_ON { 1.0 } else { 0.15 }
        }
        TankState::Spent => 0.0,
    }
}

fn draw_tanks(
    time: Res<Time>,
    mut tanks: Query<(&AntimatterTank, &mut TankClock)>,
    mut bodies: Query<(&ChildOf, &mut Visibility), (With<TankBody>, Without<TankShell>, Without<TankRing>)>,
    mut shells: Query<(&ChildOf, &mut Visibility), (With<TankShell>, Without<TankBody>, Without<TankRing>)>,
    mut cores: Query<(&ChildOf, &mut Sprite), (With<TankCore>, Without<TankGlow>)>,
    mut glows: Query<(&ChildOf, &mut Sprite), (With<TankGlow>, Without<TankCore>)>,
    mut rings: Query<(&ChildOf, &mut AuraRing, &mut Visibility), (With<TankRing>, Without<TankBody>, Without<TankShell>)>,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    for (tank, mut clock) in &mut tanks {
        match tank.state {
            TankState::Armed { .. } => {
                clock.armed_for += dt;
                if tank.primed() {
                    clock.primed_for += dt;
                }
            }
            _ => *clock = TankClock::default(),
        }
    }
    for (parent, mut visibility) in &mut bodies {
        let Ok((tank, _)) = tanks.get(parent.parent()) else { continue };
        let spent = tank.state == TankState::Spent;
        visibility.set_if_neq(if spent { Visibility::Hidden } else { Visibility::Inherited });
    }
    for (parent, mut visibility) in &mut shells {
        let Ok((tank, _)) = tanks.get(parent.parent()) else { continue };
        let spent = tank.state == TankState::Spent;
        visibility.set_if_neq(if spent { Visibility::Inherited } else { Visibility::Hidden });
    }
    for (parent, mut sprite) in &mut cores {
        let Ok((tank, clock)) = tanks.get(parent.parent()) else { continue };
        let light = tank_light(tank, clock, t);
        // Runs hot toward white as it brightens; dark once spent.
        sprite.color = if tank.state == TankState::Spent {
            Color::NONE
        } else {
            ANTIMATTER_COLOR.mix(&Color::WHITE, 0.35 * light).with_alpha(0.25 + 0.75 * light)
        };
    }
    for (parent, mut sprite) in &mut glows {
        let Ok((tank, clock)) = tanks.get(parent.parent()) else { continue };
        sprite.color = ANTIMATTER_COLOR.with_alpha(0.55 * tank_light(tank, clock, t));
    }
    for (parent, mut ring, mut visibility) in &mut rings {
        let Ok((tank, clock)) = tanks.get(parent.parent()) else { continue };
        let primed = tank.primed();
        visibility.set_if_neq(if primed { Visibility::Inherited } else { Visibility::Hidden });
        if !primed {
            continue;
        }
        // Flashes in as it goes live, then throbs.
        let grow = (clock.primed_for / RING_GROW).min(1.0);
        let flash = 1.0 - grow;
        ring.color = ANTIMATTER_COLOR.with_alpha(0.32 + 0.08 * (t * 6.0).sin() + 0.5 * flash);
    }
}
