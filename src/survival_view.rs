//! How survival looks: the lucky boxes, the round and streak HUD (see
//! `survival.rs` for the rules).
//!
//! A lucky box hangs everything off children, so the replicated `Transform` is
//! never touched, and sits at z 3 like the other fixtures. Its icon and the
//! prize's name float over pirates (10), so they can be read from beside it.

use bevy::prelude::*;
use bevy::sprite::Anchor;

use crate::combat::Health;
use crate::guns::GunKind;
use crate::hud::{self, HudSlot, Meter};
use crate::net::LocalPlayer;
use crate::perks::PerkKind;
use crate::survival::{LUCKY_COLOR, LuckyBox, LuckyPrize, STREAK_LENGTH, SurvivalStatus, Survivor, surge_round};
use crate::PIXEL_SCALE;

/// The 20-pixel box, lifted so its foot meets the tile's bottom edge.
const BOX_BODY: Vec3 = Vec3::new(0.0, 2.0, 0.0);
/// Where the icon floats, clear of the lid, and how far it bobs.
const ICON_AT: Vec3 = Vec3::new(0.0, 22.0, 7.5);
const ICON_BOB: f32 = 1.0;
/// The seconds left over a box whose prize was lost.
const NAME_AT: Vec3 = Vec3::new(0.0, 33.0, 7.6);
/// The foot of the prize's name and what it changes, just over the icon: the
/// lines stack up from here.
const PRIZE_AT: Vec3 = Vec3::new(0.0, 30.0, 7.6);
/// What a prize's stats were before, in the line under its name.
const WAS_COLOR: Color = Color::srgb(0.78, 0.82, 0.9);
/// Seconds between faces while it rolls: quick at first, slowing as the roll
/// runs out over about `ROLL_SLOWS` (the host's roll is about that long).
const FLICK_FAST: f32 = 0.06;
const FLICK_SLOW: f32 = 0.16;
const ROLL_SLOWS: f32 = 1.5;
/// Seconds the prize takes to settle from popping out bigger, and how much
/// bigger it starts.
const REVEAL: f32 = 0.3;
const REVEAL_POP: f32 = 0.7;
/// The round panel's accent while guards are coming.
const FIGHT_COLOR: Color = Color::srgb(1.0, 0.5, 0.35);

pub struct SurvivalViewPlugin;

impl Plugin for SurvivalViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LuckyFaces>()
            .add_observer(dress_lucky_box)
            // After every module's `Startup` HUD pieces, so it sits under the
            // deck and alarm panel in the status slot.
            .add_systems(PostStartup, spawn_survival_hud)
            .add_systems(Update, (draw_lucky_boxes, update_survival_hud));
    }
}

/// Every gun's and perk's icon, with its colour, for a rolling box to flick
/// through.
#[derive(Resource)]
struct LuckyFaces(Vec<(Handle<Image>, Color)>);

impl FromWorld for LuckyFaces {
    fn from_world(world: &mut World) -> Self {
        let assets = world.resource::<AssetServer>();
        let guns = GunKind::ALL.iter().map(|g| (assets.load(g.stats().sprite), g.stats().color));
        // Only what it can give: no Cloak (see `PerkKind::LASTING`).
        let perks = PerkKind::LASTING.iter().map(|p| (assets.load(p.sprite()), p.color()));
        // Gun, perk, gun, ...: so the flicker reads as either.
        let (guns, perks): (Vec<_>, Vec<_>) = (guns.collect(), perks.collect());
        let mut faces = Vec::new();
        for i in 0..guns.len().max(perks.len()) {
            faces.extend(guns.get(i).cloned());
            faces.extend(perks.get(i).cloned());
        }
        Self(faces)
    }
}

/// The icon a prize shows over its box.
fn prize_sprite(prize: LuckyPrize) -> &'static str {
    match prize {
        LuckyPrize::Gun(kind) => kind.stats().sprite,
        LuckyPrize::Perk(kind) => kind.sprite(),
    }
}

/// How a box has looked lately, as this client saw it: for the flicker and
/// the reveal.
#[derive(Component, Default)]
struct LuckyClock {
    rolling: bool,
    rolling_for: f32,
    /// The face showing while it rolls, and seconds until the next.
    face: usize,
    flick: f32,
    /// Seconds since the prize came out.
    revealed_for: f32,
}

/// The lit seam and question mark, over the body.
#[derive(Component)]
struct LuckyLight;

/// The glow on the floor round the box.
#[derive(Component)]
struct LuckyHalo;

/// The face flicking past while it rolls, then the prize.
#[derive(Component)]
struct LuckyIcon;

/// A soft light behind the icon.
#[derive(Component)]
struct LuckyIconGlow;

/// The seconds left, when the prize was lost and there's none to show.
#[derive(Component)]
struct LuckyLabel;

/// The prize's name and, a line each under it, what it changes: the stat,
/// what it was in a neutral colour, and the change in green (see
/// `LuckyPrize::changes`). Remembers the prize its lines were built for.
#[derive(Component, Default)]
struct LuckyPrizeText(Option<LuckyPrize>);

fn dress_lucky_box(add: On<Add<LuckyBox>>, mut commands: Commands, assets: Res<AssetServer>) {
    let name = (Text2d::new(""), TextFont::from_font_size(5.0 * PIXEL_SCALE), TextColor(LUCKY_COLOR));
    commands.entity(add.entity).insert((LuckyClock::default(), Visibility::default())).with_children(|parent| {
        parent.spawn((
            LuckyHalo,
            Sprite { image: assets.load("sprites/kiosk/lucky_box_glow.png"), color: Color::NONE, ..default() },
            Transform::from_xyz(0.0, 0.0, -0.2),
        ));
        parent.spawn((Sprite::from_image(assets.load("sprites/shadow.png")), Transform::from_xyz(0.0, -1.0, -0.1)));
        parent.spawn((Sprite::from_image(assets.load("sprites/kiosk/lucky_box.png")), Transform::from_translation(BOX_BODY)));
        parent.spawn((
            LuckyLight,
            Sprite { image: assets.load("sprites/kiosk/lucky_box_light.png"), color: Color::NONE, ..default() },
            Transform::from_translation(BOX_BODY + Vec3::Z * 0.1),
        ));
        parent.spawn((
            LuckyIconGlow,
            Visibility::Hidden,
            Sprite { image: assets.load("sprites/kiosk/lucky_box_glow.png"), color: Color::NONE, ..default() },
            Transform::from_translation(ICON_AT - Vec3::Z * 0.1).with_scale(Vec3::splat(0.75)),
        ));
        parent.spawn((LuckyIcon, Visibility::Hidden, Sprite::default(), Transform::from_translation(ICON_AT)));
        parent.spawn((
            LuckyLabel,
            Visibility::Hidden,
            name,
            Transform::from_translation(NAME_AT).with_scale(Vec3::splat(1.0 / PIXEL_SCALE)),
        ));
        parent.spawn((
            LuckyPrizeText::default(),
            Visibility::Hidden,
            Text2d::new(""),
            TextFont::from_font_size(5.0 * PIXEL_SCALE),
            TextColor(LUCKY_COLOR),
            TextLayout::justify(Justify::Center),
            Anchor::BOTTOM_CENTER,
            Transform::from_translation(PRIZE_AT).with_scale(Vec3::splat(1.0 / PIXEL_SCALE)),
        ));
    });
}

/// What a box shows over itself.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Show {
    /// Nothing: it's ready, or cooling down with no prize to show.
    Nothing,
    /// Flicking through every gun and perk.
    Rolling,
    /// What it gave out, until it's ready again.
    Prize(LuckyPrize),
}

fn shown(lucky: &LuckyBox) -> Show {
    match lucky.prize {
        _ if lucky.rolling => Show::Rolling,
        Some(prize) if lucky.cooldown > 0 => Show::Prize(prize),
        _ => Show::Nothing,
    }
}

/// Ready, the seam and question mark pulse softly over a faint glow. Rolling,
/// they flash in the colour of each gun and perk flicking past over the lid,
/// slowing as it runs out; then the prize pops out in its colour with its
/// name over it, and stays until the box is ready again, the box gone dim.
#[allow(clippy::type_complexity)]
fn draw_lucky_boxes(
    time: Res<Time>,
    assets: Res<AssetServer>,
    faces: Res<LuckyFaces>,
    mut boxes: Query<(&LuckyBox, &mut LuckyClock)>,
    mut lights: Query<(&ChildOf, &mut Sprite), (With<LuckyLight>, Without<LuckyHalo>, Without<LuckyIcon>, Without<LuckyIconGlow>)>,
    mut halos: Query<(&ChildOf, &mut Sprite), (With<LuckyHalo>, Without<LuckyIcon>, Without<LuckyIconGlow>)>,
    mut icons: Query<(&ChildOf, &mut Sprite, &mut Transform, &mut Visibility), (With<LuckyIcon>, Without<LuckyIconGlow>)>,
    mut glows: Query<(&ChildOf, &mut Sprite, &mut Visibility), (With<LuckyIconGlow>, Without<LuckyIcon>)>,
    mut labels: Query<
        (&ChildOf, &mut Text2d, &mut TextColor, &mut Visibility),
        (With<LuckyLabel>, Without<LuckyPrizeText>, Without<LuckyIcon>, Without<LuckyIconGlow>),
    >,
    mut prize_texts: Query<
        (Entity, &ChildOf, &mut LuckyPrizeText, &mut Text2d, &mut TextColor, &mut Visibility),
        (Without<LuckyLabel>, Without<LuckyIcon>, Without<LuckyIconGlow>),
    >,
    mut commands: Commands,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();
    let len = faces.0.len().max(1);
    for (lucky, mut clock) in &mut boxes {
        if lucky.rolling {
            if !clock.rolling {
                clock.rolling_for = 0.0;
                clock.flick = 0.0;
            }
            clock.rolling_for += dt;
            clock.flick -= dt;
            if clock.flick <= 0.0 {
                // A step coprime with the faces' count, so it visits them all.
                clock.face = (clock.face + 5) % len;
                let slowing = (clock.rolling_for / ROLL_SLOWS).min(1.0);
                clock.flick = FLICK_FAST + (FLICK_SLOW - FLICK_FAST) * slowing;
            }
        } else if clock.rolling {
            clock.revealed_for = 0.0;
        }
        clock.rolling = lucky.rolling;
        clock.revealed_for += dt;
    }
    // The colour of what's over a box right now, if anything.
    let face_color = |lucky: &LuckyBox, clock: &LuckyClock| match shown(lucky) {
        Show::Rolling => faces.0.get(clock.face).map(|f| f.1),
        Show::Prize(prize) => Some(prize.color()),
        Show::Nothing => None,
    };
    // How bright the prize's reveal still is, 1 as it pops out.
    let flash = |clock: &LuckyClock| (1.0 - clock.revealed_for / REVEAL).max(0.0);

    for (parent, mut sprite) in &mut lights {
        let Ok((lucky, clock)) = boxes.get(parent.parent()) else { continue };
        sprite.color = match (shown(lucky), face_color(lucky, clock)) {
            (Show::Rolling, Some(color)) => {
                let blink = if t % 0.12 < 0.06 { 0.45 } else { 0.15 };
                color.mix(&Color::WHITE, blink)
            }
            (Show::Prize(_), Some(color)) => color.mix(&Color::WHITE, 0.6 * flash(clock)).with_alpha(0.35 + 0.65 * flash(clock)),
            _ if lucky.ready() => LUCKY_COLOR.with_alpha(0.7 + 0.25 * (t * 2.5).sin()),
            _ => LUCKY_COLOR.with_alpha(0.18),
        };
    }
    for (parent, mut sprite) in &mut halos {
        let Ok((lucky, clock)) = boxes.get(parent.parent()) else { continue };
        sprite.color = match (shown(lucky), face_color(lucky, clock)) {
            (Show::Rolling, Some(color)) => color.with_alpha(0.4 + 0.1 * (t * 17.0).sin()),
            (Show::Prize(_), Some(color)) => color.with_alpha(0.15 + 0.4 * flash(clock)),
            _ if lucky.ready() => LUCKY_COLOR.with_alpha(0.16 + 0.06 * (t * 2.5).sin()),
            _ => Color::NONE,
        };
    }
    for (parent, mut sprite, mut transform, mut visibility) in &mut icons {
        let Ok((lucky, clock)) = boxes.get(parent.parent()) else { continue };
        let show = shown(lucky);
        visibility.set_if_neq(if show == Show::Nothing { Visibility::Hidden } else { Visibility::Inherited });
        let (image, pop) = match show {
            Show::Nothing => continue,
            Show::Rolling => (faces.0.get(clock.face).map(|f| f.0.clone()), 0.0),
            Show::Prize(prize) => (Some(assets.load(prize_sprite(prize))), flash(clock)),
        };
        if let Some(image) = image
            && sprite.image != image
        {
            sprite.image = image;
        }
        let bob = (t * 3.0 + clock.face as f32).sin() * ICON_BOB;
        transform.translation = ICON_AT + Vec3::Y * bob.round();
        transform.scale = Vec3::splat(1.0 + REVEAL_POP * pop * pop);
    }
    for (parent, mut sprite, mut visibility) in &mut glows {
        let Ok((lucky, clock)) = boxes.get(parent.parent()) else { continue };
        let color = face_color(lucky, clock);
        visibility.set_if_neq(if color.is_some() { Visibility::Inherited } else { Visibility::Hidden });
        if let Some(color) = color {
            sprite.color = color.with_alpha(0.35 + 0.45 * flash(clock));
        }
    }
    for (parent, mut text, mut tint, mut visibility) in &mut labels {
        let Ok((lucky, _)) = boxes.get(parent.parent()) else { continue };
        let (line, color) = match shown(lucky) {
            // The prize's own text says what it is.
            Show::Prize(_) => (String::new(), LUCKY_COLOR),
            // Paid for, but the prize was lost: just when it's ready again.
            Show::Nothing if lucky.cooldown > 0 => (format!("{}s", lucky.cooldown), LUCKY_COLOR.with_alpha(0.75)),
            _ => (String::new(), LUCKY_COLOR),
        };
        visibility.set_if_neq(if line.is_empty() { Visibility::Hidden } else { Visibility::Inherited });
        if text.0 != line {
            text.0 = line;
        }
        tint.set_if_neq(TextColor(color));
    }
    for (entity, parent, mut built, mut text, mut tint, mut visibility) in &mut prize_texts {
        let Ok((lucky, _)) = boxes.get(parent.parent()) else { continue };
        let Show::Prize(prize) = shown(lucky) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        if built.0 == Some(prize) {
            continue;
        }
        // A new prize: its name, then its lines in place of the last one's.
        built.0 = Some(prize);
        text.0 = prize.name();
        tint.0 = prize.color();
        commands.entity(entity).despawn_related::<Children>().with_children(|spans| {
            for (span, color) in change_spans(prize) {
                spans.spawn((TextSpan::new(span), TextFont::from_font_size(4.0 * PIXEL_SCALE), TextColor(color)));
            }
        });
    }
}

/// The lines under a prize's name, as runs of text and their colours: each
/// stat and what it was in a neutral colour, then the change in green, e.g.
/// "DAMAGE 14 -> " and "+7".
fn change_spans(prize: LuckyPrize) -> Vec<(String, Color)> {
    prize
        .changes()
        .into_iter()
        .flat_map(|(stat, was, change)| [(format!("\n{stat} {was} -> "), WAS_COLOR), (change, hud::UPGRADE)])
        .collect()
}

/// The round and streak panel, under the deck and alarm while a survival run
/// is on.
#[derive(Component)]
struct SurvivalPanel;

/// The streak's row and the note under it: only with a pirate of your own.
#[derive(Component)]
struct StreakPart;

/// The panel's lines.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum SurvivalText {
    /// "ROUND 3", or "BREAK" between rounds.
    Title,
    /// Guards left, or when the next round comes.
    Detail,
    Streak,
    /// What a streak pays, or what's become of a fallen pirate's.
    Note,
}

/// A pip toward the next streak reward.
#[derive(Component)]
struct StreakPip(u8);

fn spawn_survival_hud(mut commands: Commands, slots: Query<(Entity, &HudSlot)>) {
    commands.entity(hud::slot(&slots, HudSlot::Status)).with_children(|slot| {
        slot.spawn((
            SurvivalPanel,
            hud::panel_accent(
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(4.0),
                    padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                    margin: UiRect::top(Val::Px(6.0)),
                    display: Display::None,
                    ..default()
                },
                FIGHT_COLOR,
            ),
        ))
        .with_children(|panel| {
            panel.spawn(Node { column_gap: Val::Px(12.0), align_items: AlignItems::Center, ..default() }).with_children(|row| {
                row.spawn((SurvivalText::Title, hud::text("", 15.0, hud::TEXT), TextLayout::no_wrap()));
                row.spawn((Node { width: Val::Px(1.0), height: Val::Px(16.0), ..default() }, BackgroundColor(hud::EDGE)));
                row.spawn((SurvivalText::Detail, hud::text("", 13.0, hud::TEXT), TextLayout::no_wrap()));
            });
            panel
                .spawn((StreakPart, Node { column_gap: Val::Px(8.0), align_items: AlignItems::Center, ..default() }))
                .with_children(|row| {
                    row.spawn(hud::text("STREAK", 12.0, hud::LABEL));
                    row.spawn(Node { column_gap: Val::Px(3.0), ..default() }).with_children(|pips| {
                        for i in 0..STREAK_LENGTH {
                            pips.spawn((StreakPip(i), hud::meter(18.0, 9.0, hud::GOLD)));
                        }
                    });
                    row.spawn((SurvivalText::Streak, hud::text("", 15.0, hud::GOLD), TextLayout::no_wrap()));
                });
            panel.spawn((StreakPart, SurvivalText::Note, hud::text("", 11.0, hud::DIM), TextLayout::no_wrap()));
        });
    });
}

/// The round panel's title and detail, e.g. "ROUND 3" and "12 GUARDS LEFT".
fn round_lines(status: &SurvivalStatus) -> (String, String) {
    if status.fighting {
        let guards = if status.left == 1 { "GUARD" } else { "GUARDS" };
        return (format!("ROUND {}", status.round), format!("{} {guards} LEFT", status.left));
    }
    let title = if status.survived == 0 { "GET READY" } else { "BREAK" };
    let surge = if surge_round(status.round) { "SURGE " } else { "" };
    (title.into(), format!("{surge}ROUND {} IN {}s", status.round, status.break_left))
}

/// How many of the `STREAK_LENGTH` pips are lit for a streak: full on the
/// round it pays, so the reward shows as earned, then from one again.
fn streak_pips(streak: u8) -> u8 {
    match streak % STREAK_LENGTH {
        0 if streak > 0 => STREAK_LENGTH,
        part => part,
    }
}

/// The dim line under the streak.
fn streak_note(fallen: bool) -> String {
    if fallen {
        "Down: back in when the round ends, streak lost".into()
    } else {
        format!("{STREAK_LENGTH} in a row: credits, patch-up, ammo")
    }
}

/// Shows the panel while a survival run is on: the round, then the local
/// pirate's streak toward its next reward.
#[allow(clippy::type_complexity)]
fn update_survival_hud(
    statuses: Query<&SurvivalStatus>,
    player: Option<Single<(&Survivor, &Health), With<LocalPlayer>>>,
    panel: Single<(&mut Node, &mut BorderColor), (With<SurvivalPanel>, Without<StreakPart>)>,
    mut parts: Query<&mut Node, (With<StreakPart>, Without<SurvivalPanel>)>,
    mut texts: Query<(&SurvivalText, &mut Text, &mut TextColor)>,
    mut pips: Query<(&StreakPip, &mut Meter)>,
) {
    let (mut node, mut accent) = panel.into_inner();
    let status = statuses.iter().next();
    let display = if status.is_some() { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
    let Some(status) = status else { return };
    accent.set_if_neq(BorderColor { top: if status.fighting { FIGHT_COLOR } else { LUCKY_COLOR }, ..BorderColor::all(hud::EDGE) });

    let survivor = player.as_ref().map(|p| (p.0.streak, p.1.is_dead()));
    let display = if survivor.is_some() { Display::Flex } else { Display::None };
    for mut node in &mut parts {
        if node.display != display {
            node.display = display;
        }
    }
    let (title, detail) = round_lines(status);
    let (streak, fallen) = survivor.unwrap_or_default();
    for (part, mut text, mut color) in &mut texts {
        let (content, tint) = match part {
            SurvivalText::Title => (title.clone(), if status.fighting { hud::TEXT } else { LUCKY_COLOR }),
            SurvivalText::Detail => (detail.clone(), if status.fighting { FIGHT_COLOR } else { hud::TEXT }),
            SurvivalText::Streak => (streak.to_string(), if fallen { hud::DIM } else { hud::GOLD }),
            SurvivalText::Note => (streak_note(fallen), hud::DIM),
        };
        if text.0 != content {
            text.0 = content;
        }
        color.set_if_neq(TextColor(tint));
    }
    let lit = streak_pips(streak);
    for (pip, mut meter) in &mut pips {
        let frac = if pip.0 < lit { 1.0 } else { 0.0 };
        if meter.frac != frac {
            meter.frac = frac;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_round_panel_says_what_is_coming() {
        let first = SurvivalStatus { round: 1, break_left: 10, ..default() };
        assert_eq!(round_lines(&first), ("GET READY".into(), "ROUND 1 IN 10s".into()));
        let fight = SurvivalStatus { round: 3, fighting: true, left: 12, survived: 2, ..default() };
        assert_eq!(round_lines(&fight), ("ROUND 3".into(), "12 GUARDS LEFT".into()));
        let last = SurvivalStatus { left: 1, ..fight };
        assert_eq!(round_lines(&last).1, "1 GUARD LEFT");
        let between = SurvivalStatus { round: 5, fighting: false, break_left: 7, survived: 4, ..default() };
        assert_eq!(round_lines(&between), ("BREAK".into(), "ROUND 5 IN 7s".into()));
        let surge = SurvivalStatus { round: 4, survived: 3, ..between };
        assert_eq!(round_lines(&surge).1, "SURGE ROUND 4 IN 7s", "every other round warns of its surge");
    }

    #[test]
    fn streak_pips_fill_toward_each_reward_and_stay_full_on_it() {
        let lit: Vec<u8> = (0..=7).map(streak_pips).collect();
        assert_eq!(lit, [0, 1, 2, 3, 1, 2, 3, 1]);
    }

    #[test]
    fn a_rolling_box_flicks_and_a_cooling_one_shows_its_prize() {
        let prize = LuckyPrize::Perk(PerkKind::ShockField);
        assert_eq!(shown(&LuckyBox::default()), Show::Nothing);
        assert_eq!(shown(&LuckyBox { rolling: true, prize: Some(prize), ..default() }), Show::Rolling);
        assert_eq!(shown(&LuckyBox { cooldown: 5, prize: Some(prize), ..default() }), Show::Prize(prize));
        // Ready again: the old prize is put away, whether it's cleared or not.
        assert_eq!(shown(&LuckyBox { prize: Some(prize), ..default() }), Show::Nothing);
        assert_eq!(shown(&LuckyBox { cooldown: 5, ..default() }), Show::Nothing);
    }

    /// Under a prize's name, each stat it changes: what it was in a neutral
    /// colour, then the change in green.
    #[test]
    fn a_prize_shows_each_old_stat_then_its_change_in_green() {
        let gun = change_spans(LuckyPrize::Gun(GunKind::BlasterPistol));
        assert_eq!(
            gun,
            [
                ("\nDAMAGE 14 -> ".to_string(), WAS_COLOR),
                ("+7".into(), hud::UPGRADE),
                ("\nMAGAZINE 12 -> ".into(), WAS_COLOR),
                ("+6".into(), hud::UPGRADE),
                ("\nRELOAD 0.9s -> ".into(), WAS_COLOR),
                ("-0.2s".into(), hud::UPGRADE),
            ]
        );
        let perk = change_spans(LuckyPrize::Perk(PerkKind::ShockField));
        assert_eq!(perk, [("\nLASTS 8s -> ".to_string(), WAS_COLOR), ("the whole run".into(), hud::UPGRADE)]);
    }

    #[test]
    fn a_rolling_box_has_every_gun_and_perk_to_flick_through() {
        // The flicker steps by 5, which has to be coprime with the count.
        let faces = GunKind::ALL.len() + PerkKind::LASTING.len();
        assert_eq!(gcd(faces, 5), 1, "{faces} faces");
    }

    fn gcd(a: usize, b: usize) -> usize {
        if b == 0 { a } else { gcd(b, a % b) }
    }
}
