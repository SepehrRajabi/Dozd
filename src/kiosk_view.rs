//! How vending machines, anti-matter containers and doorway blockers, barriers
//! and acid sprayers, look (see `kiosk.rs`). Everything hangs off children, so
//! the replicated `Transform` is never touched. Fixtures sit at z 3, under loot (5), guards (8) and
//! pirates (10).

use bevy::prelude::*;

use crate::abilities::Active;
use crate::class::Ability;
use crate::combat::Health;
use crate::kiosk::{
    self, ACID_COLOR, ANTIMATTER_COLOR, AntimatterTank, BLOCKADE_COLOR, Blockade, BlockadeKind, TANK_TRIGGER, TankState,
    VendPick, VendingMachine,
};
use crate::loot::{self, LootKind};
use crate::net::LocalPlayer;
use crate::perks::PerkKind;
use crate::player::{LocalAim, PirateStatus, Player};
use crate::ring_view::AuraRing;
use crate::room::TILE;
use crate::survival::LuckyBox;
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

/// An emitter post's sprite. One stands on the wall at each end of its
/// doorway, its inner edge on the doorway's edge, so its lens lines up with
/// the field.
const POST_SIZE: Vec2 = Vec2::new(10.0, 12.0);
/// The seconds left raised show just off the field, on the floor beside it.
const BLOCKADE_COUNTDOWN_OFF: f32 = 10.0;
/// Seconds between blinks in a raised blockade's last `BLOCKADE_WARN`
/// seconds, and how long each stays lit.
const BLOCKADE_WARN: u32 = 2;
const DROP_BLINK: f32 = 0.3;
const DROP_ON: f32 = 0.18;
/// Seconds between the field's crackle shifting.
const SHIMMER: f32 = 0.09;
/// The frames of an acid sprayer's spray, played in turn so the droplets
/// stream out of the nozzles, and the seconds each shows.
const SPRAY_FRAMES: usize = 4;
const SPRAY_FRAME: f32 = 0.07;
/// How far past the edge of its spray a sprayer's seconds left show.
const ACID_COUNTDOWN_PAST: f32 = 4.0;

pub struct KioskViewPlugin;

impl Plugin for KioskViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(dress_vending)
            .add_observer(dress_tank)
            .add_observer(dress_blockade)
            .add_systems(Update, (draw_vending, draw_tanks, draw_blockades, draw_sprays));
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
    blockades: &Query<&Transform, With<Blockade>>,
    lucky: &Query<&Transform, With<LuckyBox>>,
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
    let blockades = blockades.iter().map(|t| (None, t.translation.truncate()));
    let lucky = lucky.iter().map(|t| (None, t.translation.truncate()));
    let machine = kiosk::nearest_fixture(pos, machines.chain(tanks).chain(blockades).chain(lucky)).flatten()?;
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
    blockades: Query<&Transform, With<Blockade>>,
    lucky: Query<&Transform, With<LuckyBox>>,
    mut icons: Query<(&ChildOf, &mut VendIcon, &mut Sprite, &mut Visibility), Without<VendScreen>>,
    mut screens: Query<(&ChildOf, &mut Sprite), With<VendScreen>>,
    mut countdowns: Query<(&ChildOf, &mut Text2d, &mut Visibility), (With<VendCountdown>, Without<VendIcon>)>,
) {
    let t = time.elapsed_secs();
    let browsed = browsed(player, &loot, &machines, &tanks, &blockades, &lucky);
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

/// An emitter post, or an acid sprayer's nozzle, on the wall at one end of a
/// blocker's doorway.
#[derive(Component)]
struct BlockadePost;

/// The light in a post's lens, or in a sprayer's tank and nozzle, over it:
/// dim while it's down.
#[derive(Component)]
struct BlockadeLens;

/// The field across the doorway, shown while it's raised.
#[derive(Component)]
struct BlockadeField;

/// Seconds it stays raised, or keeps spraying, beside the field or spray.
#[derive(Component)]
struct BlockadeCountdown;

/// An acid sprayer's spray, filling its `spray_zone` while it runs, with the
/// frames it plays.
#[derive(Component)]
struct AcidSpray([Handle<Image>; SPRAY_FRAMES]);

/// The acid pooled on the floor under a running sprayer's spray.
#[derive(Component)]
struct AcidPuddle;

fn dress_blockade(add: On<Add<Blockade>>, mut commands: Commands, assets: Res<AssetServer>, blockades: Query<&Blockade>) {
    let Ok(blockade) = blockades.get(add.entity) else { return };
    let blockade = *blockade;
    let along = blockade.along();
    // From the middle of the doorway out past its end, to the middle of a post.
    let out = TILE + (along * POST_SIZE / 2.0).length();
    let v = if blockade.vertical { "_v" } else { "" };
    let (post, lens, off) = match blockade.kind {
        BlockadeKind::Barrier => ("blockade_post", "blockade_lens", BLOCKADE_COUNTDOWN_OFF),
        // Clear of the spray, so it can be read through it.
        BlockadeKind::Acid => {
            let edge = blockade.spray_zone(Vec2::ZERO).half_size().dot(blockade.across());
            ("acid_post", "acid_glow", edge + ACID_COUNTDOWN_PAST)
        }
    };
    let beside = along.perp() * -off;
    commands.entity(add.entity).insert(Visibility::default()).with_children(|parent| {
        match blockade.kind {
            BlockadeKind::Barrier => {
                parent.spawn((
                    BlockadeField,
                    Visibility::Hidden,
                    Sprite { image: assets.load(format!("sprites/kiosk/blockade_field{v}.png")), color: Color::NONE, ..default() },
                    Transform::from_xyz(0.0, 0.0, 0.1),
                ));
            }
            BlockadeKind::Acid => {
                // Drawn over exactly the ground the host burns.
                let size = blockade.spray_zone(Vec2::ZERO).size();
                parent.spawn((
                    AcidPuddle,
                    Visibility::Hidden,
                    Sprite { image: assets.load(format!("sprites/kiosk/acid_puddle{v}.png")), color: Color::NONE, ..default() },
                    Transform::from_xyz(0.0, 0.0, 0.05),
                ));
                let frames: [Handle<Image>; SPRAY_FRAMES] =
                    std::array::from_fn(|i| assets.load(format!("sprites/kiosk/acid_spray{v}_{i}.png")));
                parent.spawn((
                    Visibility::Hidden,
                    Sprite { image: frames[0].clone(), color: Color::NONE, custom_size: Some(size), ..default() },
                    AcidSpray(frames),
                    Transform::from_xyz(0.0, 0.0, 0.15),
                ));
            }
        }
        for side in [-1.0, 1.0] {
            let at = (along * out * side).extend(0.2);
            let image = assets.load(format!("sprites/kiosk/{post}.png"));
            parent.spawn((BlockadePost, Sprite::from_image(image), Transform::from_translation(at)));
            parent.spawn((
                BlockadeLens,
                Sprite { image: assets.load(format!("sprites/kiosk/{lens}.png")), color: Color::NONE, ..default() },
                Transform::from_translation(at + Vec3::Z * 0.1),
            ));
        }
        parent.spawn((
            BlockadeCountdown,
            Visibility::Hidden,
            Text2d::new(""),
            TextFont::from_font_size(5.0 * PIXEL_SCALE),
            TextColor(blockade.color().with_alpha(0.8)),
            Transform::from_translation(beside.extend(0.4)).with_scale(Vec3::splat(1.0 / PIXEL_SCALE)),
        ));
    });
}

/// The blocker, of either kind, a Hacker's override would raise or start were
/// the local pirate to press Q now, by the host's rule
/// (`kiosk::override_target`): only while they're a Hacker in play with
/// OVERRIDE ready.
fn override_aimed(
    player: Option<Single<(&Player, &Health, &Ability, &Transform), With<LocalPlayer>>>,
    aim: &LocalAim,
    blockades: &Query<(Entity, &Blockade, &Transform)>,
) -> Option<Entity> {
    let (player, health, ability, transform) = *player?;
    let ready = player.active == Some(Active::Override) && ability.cooldown <= 0.0;
    if !ready || health.is_dead() || player.status != PirateStatus::Active {
        return None;
    }
    let spots = blockades.iter().map(|(e, _, t)| (e, t.translation.truncate()));
    kiosk::override_target(transform.translation.truncate(), aim.target, spots)
}

/// Down, a blocker is just its two posts with their lenses dim (an acid
/// sprayer's are nozzles under tanks of acid). Raised, the lenses burn and a
/// barrier's field crackles across the doorway, with the seconds left beside
/// it, blinking out over its last `BLOCKADE_WARN`; a sprayer's spray is
/// `draw_sprays`'. The one the local Hacker's override would start has its
/// posts lit up and the field it would throw drawn faintly, so they can see
/// what Q will do.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn draw_blockades(
    time: Res<Time>,
    aim: Res<LocalAim>,
    player: Option<Single<(&Player, &Health, &Ability, &Transform), With<LocalPlayer>>>,
    blockades: Query<(Entity, &Blockade, &Transform)>,
    mut posts: Query<(&ChildOf, &mut Sprite), (With<BlockadePost>, Without<BlockadeLens>, Without<BlockadeField>)>,
    mut lenses: Query<(&ChildOf, &mut Sprite), (With<BlockadeLens>, Without<BlockadePost>, Without<BlockadeField>)>,
    mut fields: Query<(&ChildOf, &mut Sprite, &mut Visibility), (With<BlockadeField>, Without<BlockadePost>, Without<BlockadeLens>)>,
    mut countdowns: Query<(&ChildOf, &mut Text2d, &mut Visibility), (With<BlockadeCountdown>, Without<BlockadeField>)>,
) {
    let t = time.elapsed_secs();
    let aimed = override_aimed(player, &aim, &blockades);
    // Lit, or between blinks as it's about to drop.
    let lit = |b: &Blockade| b.raised() && (b.up > BLOCKADE_WARN || t % DROP_BLINK < DROP_ON);
    for (parent, mut sprite) in &mut posts {
        let Ok((entity, blockade, _)) = blockades.get(parent.parent()) else { continue };
        let shade = if blockade.raised() || aimed == Some(entity) { Color::WHITE } else { Color::srgb(0.75, 0.75, 0.8) };
        if sprite.color != shade {
            sprite.color = shade;
        }
    }
    for (parent, mut sprite) in &mut lenses {
        let Ok((entity, blockade, _)) = blockades.get(parent.parent()) else { continue };
        let aimed = aimed == Some(entity);
        let color = blockade.color();
        sprite.color = match (lit(blockade), aimed) {
            (true, _) => {
                let heat = if aimed { 0.55 } else { 0.25 };
                color.mix(&Color::WHITE, heat + 0.15 * (t * 7.0).sin())
            }
            (false, true) => color.mix(&Color::WHITE, 0.3).with_alpha(0.65 + 0.3 * (t * 8.0).sin()),
            (false, false) if blockade.raised() => color.with_alpha(0.4),
            (false, false) => color.with_alpha(0.22),
        };
    }
    for (parent, mut sprite, mut visibility) in &mut fields {
        let Ok((entity, blockade, transform)) = blockades.get(parent.parent()) else { continue };
        let ghost = !blockade.raised() && aimed == Some(entity);
        let shown = lit(blockade) || ghost;
        visibility.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
        if !shown {
            continue;
        }
        sprite.color = if ghost {
            BLOCKADE_COLOR.with_alpha(0.16 + 0.06 * (t * 6.0).sin())
        } else {
            BLOCKADE_COLOR.mix(&Color::WHITE, 0.15 + 0.1 * (t * 9.0).sin()).with_alpha(0.75 + 0.15 * (t * 5.0).sin())
        };
        // The crackle shifts as the sprite flips about, staggered by where it
        // stands so blockades in view don't shift together.
        let at = transform.translation.truncate();
        let step = (t / SHIMMER + at.x * 0.37 + at.y * 0.11).rem_euclid(4.0) as u32;
        sprite.flip_x = step & 1 == 1;
        sprite.flip_y = step & 2 == 2;
    }
    for (parent, mut text, mut visibility) in &mut countdowns {
        let Ok((_, blockade, _)) = blockades.get(parent.parent()) else { continue };
        visibility.set_if_neq(if blockade.raised() { Visibility::Inherited } else { Visibility::Hidden });
        if blockade.raised() {
            let left = format!("{}s", blockade.up);
            if text.0 != left {
                text.0 = left;
            }
        }
    }
}

/// A running acid sprayer's spray streams out of both nozzles across its
/// doorway and out over its reach either side, churning and pulsing over the
/// acid pooled under it; over its last `BLOCKADE_WARN` seconds it thins and
/// sputters. Stopped, there's neither, but the one the local Hacker's
/// override would start shows its spray faintly, so they can see what it
/// would burn.
#[allow(clippy::type_complexity)]
fn draw_sprays(
    time: Res<Time>,
    aim: Res<LocalAim>,
    player: Option<Single<(&Player, &Health, &Ability, &Transform), With<LocalPlayer>>>,
    blockades: Query<(Entity, &Blockade, &Transform)>,
    mut sprays: Query<(&ChildOf, &AcidSpray, &mut Sprite, &mut Visibility), Without<AcidPuddle>>,
    mut puddles: Query<(&ChildOf, &mut Sprite, &mut Visibility), With<AcidPuddle>>,
) {
    let t = time.elapsed_secs();
    let aimed = override_aimed(player, &aim, &blockades);
    // How thick the acid comes: full while it runs, thin and sputtering as it
    // runs out.
    let flow = |b: &Blockade| match b.up {
        0 => 0.0,
        up if up > BLOCKADE_WARN => 1.0,
        _ if t % DROP_BLINK < DROP_ON => 0.6,
        _ => 0.2,
    };
    for (parent, spray, mut sprite, mut visibility) in &mut sprays {
        let Ok((entity, blockade, transform)) = blockades.get(parent.parent()) else { continue };
        let ghost = !blockade.raised() && aimed == Some(entity);
        let shown = blockade.raised() || ghost;
        visibility.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
        if !shown {
            continue;
        }
        // Staggered by where it stands, so sprayers in view don't stream in
        // step; mirrored through the doorway every other run of the frames.
        let at = transform.translation.truncate();
        let step = (t / SPRAY_FRAME + at.x * 0.37 + at.y * 0.11).rem_euclid(2.0 * SPRAY_FRAMES as f32) as usize;
        let frame = &spray.0[step % SPRAY_FRAMES];
        if sprite.image != *frame {
            sprite.image = frame.clone();
        }
        let mirrored = step >= SPRAY_FRAMES;
        if blockade.vertical {
            sprite.flip_x = mirrored;
        } else {
            sprite.flip_y = mirrored;
        }
        sprite.color = if ghost {
            ACID_COLOR.with_alpha(0.14 + 0.05 * (t * 6.0).sin())
        } else {
            let flicker = 0.08 * (t * 13.0).sin() * (t * 5.0).sin();
            let alpha = (0.72 + 0.12 * (t * 5.0).sin() + flicker) * flow(blockade);
            ACID_COLOR.mix(&Color::WHITE, 0.1 + 0.08 * (t * 9.0).sin()).with_alpha(alpha)
        };
    }
    for (parent, mut sprite, mut visibility) in &mut puddles {
        let Ok((_, blockade, _)) = blockades.get(parent.parent()) else { continue };
        visibility.set_if_neq(if blockade.raised() { Visibility::Inherited } else { Visibility::Hidden });
        if blockade.raised() {
            let thick = if blockade.up > BLOCKADE_WARN { 1.0 } else { 0.6 };
            sprite.color = ACID_COLOR.mix(&Color::BLACK, 0.45).with_alpha((0.42 + 0.06 * (t * 2.0).sin()) * thick);
        }
    }
}
