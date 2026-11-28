//! How a Bulwark's skills look, on every machine alike, from what's
//! replicated: the bastion bubble a raised riot shield throws round the crew
//! nearby (`Health::bubble`), and the shield crackling while its charge
//! siphon drinks a Conductor's field (`RiotShield::siphoning`).

use bevy::prelude::*;

use crate::Rng;
use crate::class::{RIOT_COLOR, RiotShield};
use crate::combat::Health;
use crate::enemies::ARC_COLOR;
use crate::player::Player;
use crate::ring_view::AuraRing;

/// The bubble's radius: a little wider than a pirate, and than a Doctor's ward.
const BUBBLE_RADIUS: f32 = 14.0;
/// Over the pirate's body, and their ward bubble.
const BUBBLE_Z: f32 = 0.6;
/// The bubble's line and the glow inside it, fresh and nearly worn through.
const BUBBLE_LINE: (f32, f32) = (0.35, 0.85);
const BUBBLE_FILL: (f32, f32) = (0.1, 0.3);
/// Seconds before it times out that it starts to flicker.
const BUBBLE_FLICKER: f32 = 0.75;
/// Seconds a soaked hit lights the bubble up, and a pop flashes white.
const BUBBLE_HIT: f32 = 0.12;
const BUBBLE_POP: f32 = 0.22;
/// A bubble that ends with more time than this left was popped, not timed out.
const POPPED_WITH: f32 = 0.2;

/// The siphon's glow: how wide each stroke is, and how bright it pulses.
const SIPHON_WIDTH: f32 = 7.0;
const SIPHON_GLOW: (f32, f32) = (0.18, 0.4);
/// Sparks crawling the shield while it drinks, and how long each lasts.
const SIPHON_SPARKS: usize = 3;
const SPARK_LIFE: (f32, f32) = (0.04, 0.12);
/// How far off the shield's curve a spark can land.
const SPARK_SCATTER: f32 = 3.0;

pub struct BubbleViewPlugin;

impl Plugin for BubbleViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(dress_bubble)
            .add_observer(dress_siphon)
            .add_systems(Update, (draw_bubbles, draw_siphons));
    }
}

/// The ring around a pirate that their bastion bubble shows in, hidden while
/// they have none.
#[derive(Component, Default)]
struct BastionBubble {
    /// What the bubble held last frame, to light it up on a soaked hit.
    was: f32,
    /// Seconds it had left last frame, to tell a pop from a timeout.
    was_left: f32,
    /// Seconds left on the light from the last soaked hit.
    hit: f32,
    /// Seconds left on the flash of a pop.
    pop: f32,
}

/// The glow over a riot shield while it siphons, and its sparks.
#[derive(Component)]
struct SiphonGlow;

#[derive(Component)]
struct SiphonStroke;

/// A spark on a siphoning shield, and when it jumps next.
#[derive(Component, Default)]
struct SiphonSpark {
    left: f32,
}

fn dress_bubble(add: On<Add<Player>>, mut commands: Commands) {
    commands.entity(add.entity).with_child((
        BastionBubble::default(),
        AuraRing::new(BUBBLE_RADIUS, BUBBLE_FILL.0),
        Transform::from_xyz(0.0, 0.0, BUBBLE_Z),
        Visibility::Hidden,
    ));
}

/// The shield's curve where its parts are drawn: in its own frame, which
/// turns with the Bulwark's aim.
fn shield_curve(shield: &RiotShield) -> Vec<Vec2> {
    RiotShield { facing: Vec2::X, ..shield.clone() }.outline(Vec2::ZERO).to_vec()
}

fn dress_siphon(add: On<Add<RiotShield>>, mut commands: Commands, shields: Query<&RiotShield>) {
    let Ok(shield) = shields.get(add.entity) else { return };
    let curve = shield_curve(shield);
    commands.entity(add.entity).with_children(|parent| {
        parent
            .spawn((SiphonGlow, Transform::default(), Visibility::Hidden))
            .with_children(|glow| {
                // Under the shield's own glow, wider than it.
                for pair in curve.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    glow.spawn((
                        SiphonStroke,
                        Sprite::from_color(ARC_COLOR, Vec2::new(a.distance(b) + 1.0, SIPHON_WIDTH)),
                        Transform::from_translation(((a + b) / 2.0).extend(-0.05))
                            .with_rotation(Quat::from_rotation_z((b - a).to_angle())),
                    ));
                }
                for _ in 0..SIPHON_SPARKS {
                    glow.spawn((
                        SiphonSpark::default(),
                        Sprite::from_color(Color::WHITE, Vec2::new(3.0, 1.0)),
                        Transform::from_xyz(0.0, 0.0, 0.2),
                        Visibility::Hidden,
                    ));
                }
            });
    });
}

/// Shows each pirate's bastion bubble while it's up: it thins as it soaks
/// damage, lights up at each hit, flickers before it times out, and flashes
/// white when it pops.
fn draw_bubbles(
    time: Res<Time>,
    players: Query<&Health, With<Player>>,
    mut bubbles: Query<(&ChildOf, &mut BastionBubble, &mut AuraRing, &mut Visibility)>,
) {
    let (t, dt) = (time.elapsed_secs(), time.delta_secs());
    for (parent, mut bubble, mut ring, mut visibility) in &mut bubbles {
        let Ok(health) = players.get(parent.parent()) else { continue };
        let up = health.bubble > 0.0 && !health.is_dead();
        if up && health.bubble < bubble.was {
            bubble.hit = BUBBLE_HIT;
        }
        if !up && bubble.was > 0.0 && bubble.was_left > POPPED_WITH && !health.is_dead() {
            bubble.pop = BUBBLE_POP;
        }
        bubble.was = if up { health.bubble } else { 0.0 };
        bubble.was_left = if up { health.bubble_left } else { 0.0 };
        bubble.hit = (bubble.hit - dt).max(0.0);
        bubble.pop = (bubble.pop - dt).max(0.0);

        let shown = up || bubble.pop > 0.0;
        visibility.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
        if !shown {
            continue;
        }
        if !up {
            // Popped: a white flash fading out.
            let fade = bubble.pop / BUBBLE_POP;
            ring.color = RIOT_COLOR.mix(&Color::WHITE, 0.7).with_alpha(fade);
            ring.fill = BUBBLE_FILL.1 * fade;
            continue;
        }
        // Fainter as it wears through, with a slow shimmer.
        let held = if health.bubble_max > 0.0 { (health.bubble / health.bubble_max).clamp(0.0, 1.0) } else { 1.0 };
        let lerp = |(low, high): (f32, f32)| low + (high - low) * held;
        let mut alpha = lerp(BUBBLE_LINE) * (1.0 + 0.12 * (t * 5.0).sin());
        let mut fill = lerp(BUBBLE_FILL);
        let hit = bubble.hit / BUBBLE_HIT;
        alpha = (alpha + 0.4 * hit).min(1.0);
        fill += 0.15 * hit;
        if health.bubble_left < BUBBLE_FLICKER && (t * 20.0).sin() < 0.0 {
            alpha *= 0.3;
            fill *= 0.3;
        }
        ring.color = RIOT_COLOR.mix(&Color::WHITE, 0.5 * hit).with_alpha(alpha);
        ring.fill = fill;
    }
}

/// While a shield siphons, a glow pulses over it and sparks jump about its
/// curve. Its `Rng` is its own: what's drawn never steers the simulation.
fn draw_siphons(
    time: Res<Time>,
    mut rng: Local<Rng>,
    shields: Query<&RiotShield>,
    mut glows: Query<(&ChildOf, &mut Visibility), With<SiphonGlow>>,
    mut strokes: Query<(&ChildOf, &mut Sprite), (With<SiphonStroke>, Without<SiphonSpark>)>,
    mut sparks: Query<(&ChildOf, &mut SiphonSpark, &mut Transform, &mut Sprite, &mut Visibility), Without<SiphonGlow>>,
) {
    let (t, dt) = (time.elapsed_secs(), time.delta_secs());
    for (parent, mut visibility) in &mut glows {
        let on = shields.get(parent.parent()).is_ok_and(|s| s.siphoning);
        visibility.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
    }
    // Quick and uneven, like the field it drinks from.
    let pulse = 0.5 + 0.5 * (t * 13.0).sin() * (t * 7.3).cos();
    let glow = ARC_COLOR.mix(&RIOT_COLOR, 0.5).with_alpha(SIPHON_GLOW.0 + (SIPHON_GLOW.1 - SIPHON_GLOW.0) * pulse);
    for (parent, mut sprite) in &mut strokes {
        if glows.get(parent.parent()).is_ok_and(|(_, v)| *v != Visibility::Hidden) {
            sprite.color = glow;
        }
    }
    for (parent, mut spark, mut transform, mut sprite, mut visibility) in &mut sparks {
        let Ok((glow_parent, glow_visibility)) = glows.get(parent.parent()) else { continue };
        let Ok(shield) = shields.get(glow_parent.parent()) else { continue };
        if *glow_visibility == Visibility::Hidden {
            continue;
        }
        spark.left -= dt;
        if spark.left > 0.0 {
            continue;
        }
        spark.left = SPARK_LIFE.0 + (SPARK_LIFE.1 - SPARK_LIFE.0) * rng.unit();
        // Now and then it skips a beat, so they don't read as a steady fizz.
        let lit = rng.unit() < 0.75;
        visibility.set_if_neq(if lit { Visibility::Inherited } else { Visibility::Hidden });
        let curve = shield_curve(shield);
        let along = rng.unit() * (curve.len() - 1) as f32;
        let i = (along.floor() as usize).min(curve.len() - 2);
        let at = curve[i].lerp(curve[i + 1], along - i as f32) + Vec2::new(rng.signed(), rng.signed()) * SPARK_SCATTER;
        transform.translation = at.extend(0.2);
        transform.rotation = Quat::from_rotation_z(rng.unit() * std::f32::consts::PI);
        sprite.custom_size = Some(Vec2::new(2.0 + 3.0 * rng.unit(), 1.0));
        sprite.color = Color::WHITE.mix(&ARC_COLOR, 0.4 * rng.unit()).with_alpha(0.7 + 0.3 * rng.unit());
    }
}
