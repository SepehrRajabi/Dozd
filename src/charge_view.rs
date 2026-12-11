//! How a Tank's grenades and mines look (see `ordnance.rs`). A grenade
//! tumbles through the air and a mine sails flat; once down, each pops onto
//! the floor with its fuse light blinking faster as the fuse runs out, over a
//! faint ring showing how far its blast reaches, which brightens over the last
//! second so pirates can see where to get out of. An armed mine also shows the
//! small ring that sets it off. A turned Tank's charges glow the hack colour.
//! Everything hangs off children, so the replicated `Transform` is never
//! touched.

use bevy::prelude::*;

use crate::class::HACK_COLOR;
use crate::ordnance::{CHARGE_COLOR, Charge, ChargeKind, MINE_ARM, MINE_TRIGGER};
use crate::ring_view::AuraRing;

/// A charge rides at z 15, over everyone, like the crew's grenades, and the
/// host drops it to the floor once it lands (`CHARGE_FLOOR_Z`). Its ring and
/// shadow belong on the floor, down with the fixtures (3), under guards (8)
/// and pirates (10): this z in the world, whatever z the charge is at.
const FLOOR_Z: f32 = 2.5;
/// Where the charge itself sits in the world once it lands, so whoever walks
/// up to it is drawn over it.
const LANDED_Z: f32 = 4.0;
/// Radians a second a grenade tumbles in flight, as the crew's do.
const TUMBLE: f32 = 12.0;
/// Seconds the landing pop takes to settle, and how big it starts.
const POP_LIFE: f32 = 0.2;
const POP_SCALE: f32 = 1.4;
/// Seconds between fuse blinks with the whole fuse left, and with none.
const BLINK_SLOW: f32 = 0.6;
const BLINK_FAST: f32 = 0.08;
/// Seconds of fuse left when the blast ring starts to brighten.
const WARN: f32 = 1.0;
/// Seconds the trigger ring takes to flash in once a mine arms.
const RING_GROW: f32 = 0.25;

pub struct ChargeViewPlugin;

impl Plugin for ChargeViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(dress_charge).add_systems(Update, draw_charges);
    }
}

/// A charge's fuse and flight as this client saw them: for the tumble, the
/// pop, the blink and the rings.
#[derive(Component, Default)]
struct ChargeClock {
    /// Seconds since it was lobbed.
    age: f32,
    /// Seconds since it landed.
    landed_for: f32,
    /// The fuse the host last sent, and the seconds left counted down from it
    /// here, so the blink speeds up smoothly between its 0.1 s steps.
    seen: f32,
    left: f32,
    /// How far through the current blink, 0..1.
    blink: f32,
}

impl ChargeClock {
    /// A mine that's been down long enough for stepping up to it to set it off.
    fn armed(&self, charge: &Charge) -> bool {
        charge.kind == ChargeKind::Mine && charge.landed && self.landed_for >= MINE_ARM
    }
}

/// The grenade or mine itself.
#[derive(Component)]
struct ChargeBody;

/// The fuse light over its lens.
#[derive(Component)]
struct ChargeLight;

/// Its shadow, once it's down.
#[derive(Component)]
struct ChargeShadow;

/// The ring on the floor showing how far its blast reaches, once it's down.
#[derive(Component)]
struct BlastRing;

/// The small ring round an armed mine showing `MINE_TRIGGER`.
#[derive(Component)]
struct TriggerRing;

fn dress_charge(add: On<Add<Charge>>, mut commands: Commands, assets: Res<AssetServer>, charges: Query<&Charge>) {
    let Ok(charge) = charges.get(add.entity) else { return };
    let (body, shadow) = match charge.kind {
        ChargeKind::Grenade => ("sprites/fx/tank_grenade.png", Vec3::new(0.6, 0.6, 1.0)),
        ChargeKind::Mine => ("sprites/fx/tank_mine.png", Vec3::new(0.9, 0.7, 1.0)),
    };
    commands.entity(add.entity).insert((ChargeClock::default(), Visibility::default())).with_children(|parent| {
        parent.spawn((
            BlastRing,
            AuraRing::new(charge.kind.radius(), 0.06),
            Transform::default(),
            Visibility::Hidden,
        ));
        if charge.kind == ChargeKind::Mine {
            parent.spawn((
                TriggerRing,
                AuraRing::new(MINE_TRIGGER, 0.1),
                Transform::default(),
                Visibility::Hidden,
            ));
        }
        // The shadow sprite's blob sits 6 pixels under its middle; this puts
        // it under the charge's foot.
        parent.spawn((
            ChargeShadow,
            Visibility::Hidden,
            Sprite::from_image(assets.load("sprites/shadow.png")),
            Transform::from_xyz(0.0, 6.0 * shadow.y - 3.0, 0.0).with_scale(shadow),
        ));
        parent.spawn((ChargeBody, Sprite::from_image(assets.load(body)), Transform::default()));
        parent.spawn((
            ChargeLight,
            Sprite { image: assets.load("sprites/fx/charge_light.png"), color: Color::NONE, ..default() },
            Transform::from_xyz(0.0, 0.0, 0.1),
        ));
    });
}

/// How lit a charge's fuse light is, 0..1: a steady glow in the air, dark
/// while a mine arms, then blinking faster as the fuse runs out.
fn fuse_light(charge: &Charge, clock: &ChargeClock) -> f32 {
    if !charge.landed {
        0.6
    } else if charge.kind == ChargeKind::Mine && !clock.armed(charge) {
        0.0
    } else if clock.blink < 0.5 {
        1.0
    } else {
        0.15
    }
}

#[allow(clippy::type_complexity)]
fn draw_charges(
    time: Res<Time>,
    mut charges: Query<(&Charge, &mut ChargeClock, &Transform)>,
    mut bodies: Query<(&ChildOf, &mut Transform, &mut Sprite), (With<ChargeBody>, Without<ChargeLight>, Without<Charge>)>,
    mut lights: Query<(&ChildOf, &mut Transform, &mut Sprite), (With<ChargeLight>, Without<ChargeBody>, Without<Charge>)>,
    mut shadows: Query<
        (&ChildOf, &mut Transform, &mut Visibility),
        (With<ChargeShadow>, Without<ChargeBody>, Without<ChargeLight>, Without<Charge>),
    >,
    mut blasts: Query<
        (&ChildOf, &mut Transform, &mut AuraRing, &mut Visibility),
        (With<BlastRing>, Without<ChargeShadow>, Without<ChargeBody>, Without<ChargeLight>, Without<Charge>),
    >,
    mut triggers: Query<
        (&ChildOf, &mut Transform, &mut AuraRing, &mut Visibility),
        (With<TriggerRing>, Without<ChargeShadow>, Without<BlastRing>, Without<ChargeBody>, Without<ChargeLight>, Without<Charge>),
    >,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    for (charge, mut clock, _) in &mut charges {
        clock.age += dt;
        if charge.fuse != clock.seen {
            clock.seen = charge.fuse;
            clock.left = charge.fuse;
        } else if charge.landed {
            clock.left = (clock.left - dt).max(0.0);
        }
        if charge.landed {
            clock.landed_for += dt;
            let gap = BLINK_FAST + (BLINK_SLOW - BLINK_FAST) * (clock.left / charge.kind.fuse()).clamp(0.0, 1.0);
            clock.blink = (clock.blink + dt / gap).fract();
        }
    }
    let color = |charge: &Charge| if charge.hacked { HACK_COLOR } else { CHARGE_COLOR };
    // Where the charge and its light sit: tumbling in the air, then dropped to
    // the floor with a pop. The z is an offset from the charge's own, which
    // the host moves down when it lands.
    let pose = |charge: &Charge, clock: &ChargeClock, at: f32| {
        if !charge.landed {
            let spin = if charge.kind == ChargeKind::Grenade { clock.age * TUMBLE } else { 0.0 };
            return (0.0, Quat::from_rotation_z(spin), 1.0);
        }
        let pop = (clock.landed_for / POP_LIFE).min(1.0);
        (LANDED_Z - at, Quat::IDENTITY, 1.0 + (POP_SCALE - 1.0) * (1.0 - pop) * (1.0 - pop))
    };
    // Lifts something `above` the floor by this much from the charge's z.
    let floor = |at: f32, above: f32| FLOOR_Z + above - at;
    for (parent, mut transform, mut sprite) in &mut bodies {
        let Ok((charge, clock, at)) = charges.get(parent.parent()) else { continue };
        let (z, rotation, scale) = pose(charge, clock, at.translation.z);
        transform.translation.z = z;
        transform.rotation = rotation;
        transform.scale = Vec3::splat(scale);
        // A mine sits dark while it arms, brightening as it nears live.
        let arming = match charge.kind {
            ChargeKind::Mine if charge.landed => (1.0 - clock.landed_for / MINE_ARM).clamp(0.0, 1.0),
            _ => 0.0,
        };
        sprite.color = Color::WHITE.mix(&Color::srgb(0.5, 0.5, 0.55), arming);
    }
    for (parent, mut transform, mut sprite) in &mut lights {
        let Ok((charge, clock, at)) = charges.get(parent.parent()) else { continue };
        let (z, rotation, scale) = pose(charge, clock, at.translation.z);
        transform.translation.z = z + 0.1;
        transform.rotation = rotation;
        transform.scale = Vec3::splat(scale);
        let light = fuse_light(charge, clock);
        // Runs hot toward white when lit.
        sprite.color = color(charge).mix(&Color::WHITE, 0.35 * light).with_alpha(light);
    }
    for (parent, mut transform, mut visibility) in &mut shadows {
        let Ok((charge, _, at)) = charges.get(parent.parent()) else { continue };
        transform.translation.z = floor(at.translation.z, 0.1);
        visibility.set_if_neq(if charge.landed { Visibility::Inherited } else { Visibility::Hidden });
    }
    for (parent, mut transform, mut ring, mut visibility) in &mut blasts {
        let Ok((charge, clock, at)) = charges.get(parent.parent()) else { continue };
        transform.translation.z = floor(at.translation.z, 0.0);
        visibility.set_if_neq(if charge.landed { Visibility::Inherited } else { Visibility::Hidden });
        if !charge.landed {
            continue;
        }
        // Faint while it ticks; over its last second it brightens and throbs.
        let warn = (1.0 - clock.left / WARN).clamp(0.0, 1.0);
        let throb = (t * 14.0).sin();
        ring.color = color(charge).with_alpha(0.14 + 0.03 * (t * 3.0).sin() + warn * (0.4 + 0.1 * throb));
        ring.fill = 0.06 + 0.14 * warn;
    }
    for (parent, mut transform, mut ring, mut visibility) in &mut triggers {
        let Ok((charge, clock, at)) = charges.get(parent.parent()) else { continue };
        transform.translation.z = floor(at.translation.z, 0.05);
        let armed = clock.armed(charge);
        visibility.set_if_neq(if armed { Visibility::Inherited } else { Visibility::Hidden });
        if !armed {
            continue;
        }
        // Flashes in as it goes live, then breathes.
        let flash = 1.0 - ((clock.landed_for - MINE_ARM) / RING_GROW).min(1.0);
        ring.color = color(charge).with_alpha(0.3 + 0.06 * (t * 5.0).sin() + 0.5 * flash);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ordnance::{CHARGE_AIR_Z, CHARGE_FLOOR_Z};

    /// Where each part of the charge is drawn in the world: its own z plus
    /// the charge's.
    fn world_z<T: Component>(app: &mut App, charge: Entity) -> Vec<f32> {
        let at = app.world().get::<Transform>(charge).unwrap().translation.z;
        let mut parts = app.world_mut().query_filtered::<(&ChildOf, &Transform), With<T>>();
        parts.iter(app.world()).filter(|(parent, _)| parent.parent() == charge).map(|(_, t)| at + t.translation.z).collect()
    }

    /// The host drops a charge from the air to the floor as it lands: once
    /// down, the charge, its shadow and its rings are drawn just over the
    /// floor tiles (0), under guards and pirates, not left under the floor.
    #[test]
    fn a_landed_charge_sits_on_the_floor() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .add_plugins(ChargeViewPlugin);
        let flying = Charge { kind: ChargeKind::Mine, hacked: false, landed: false, fuse: ChargeKind::Mine.fuse() };
        let charge = app.world_mut().spawn((flying, Transform::from_xyz(0.0, 0.0, CHARGE_AIR_Z))).id();
        app.update();
        assert_eq!(world_z::<ChargeBody>(&mut app, charge), vec![CHARGE_AIR_Z], "in the air, over everyone");

        app.world_mut().get_mut::<Charge>(charge).unwrap().landed = true;
        app.world_mut().get_mut::<Transform>(charge).unwrap().translation.z = CHARGE_FLOOR_Z;
        app.update();
        assert_eq!(world_z::<ChargeBody>(&mut app, charge), vec![LANDED_Z]);
        for z in world_z::<ChargeShadow>(&mut app, charge)
            .into_iter()
            .chain(world_z::<BlastRing>(&mut app, charge))
            .chain(world_z::<TriggerRing>(&mut app, charge))
        {
            assert!(z > 0.0 && z < LANDED_Z, "on the floor, under the charge: {z}");
        }
    }
}
