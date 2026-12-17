//! Survival: a run on one deck against rounds of guards that grow every time,
//! instead of a heist. Chosen in the menu for a solo run, or by the host in the
//! crew lobby. Lucky boxes on the deck sell a roll, out of the haul, for a
//! boosted gun or a perk that lasts the run or the round. Each pirate who
//! survives three rounds in a row (and every three after) gets credits, is
//! patched up and has every gun refilled.
//!
//! Host only, like the rest of the rules: the view draws it all from the
//! replicated `SurvivalStatus`, `Survivor` and `LuckyBox` (see
//! `survival_view.rs`).

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::class::Ability;
use crate::combat::{FxKind, Health, fx};
use crate::enemies::{Enemy, roll_reinforcement, spawn_enemy};
use crate::guns::{Arsenal, GunKind};
use crate::mission::{Alarm, Banner, MAX_ALARM, entry_points};
use crate::net::{NetMode, authority};
use crate::perks::{self, PerkKind, Perks};
use crate::player::{Dash, PirateStatus, Player, crew_spot};
use crate::room::RoomGrid;
use crate::{GameState, Level, Rng};

/// What the host's next run is: a heist, or survival. Host only (and solo);
/// joiners read it from `MissionStatus::mode`. Set by the menu before a solo
/// run starts, and by the host in the lobby.
#[derive(Resource, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum RunMode {
    #[default]
    Heist,
    Survival,
}

impl RunMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Heist => "HEIST",
            Self::Survival => "SURVIVAL",
        }
    }

    /// The other mode, for a toggle.
    pub fn next(self) -> Self {
        match self {
            Self::Heist => Self::Survival,
            Self::Survival => Self::Heist,
        }
    }
}

/// Whether the host's run is a heist: a run condition for the heist's own
/// systems (the alarm climbing, waves, the lift, the pads).
pub fn heist_run(mode: Res<RunMode>) -> bool {
    *mode == RunMode::Heist
}

/// Whether the host's run is survival: a run condition for this file's systems.
pub fn survival_run(mode: Res<RunMode>) -> bool {
    *mode == RunMode::Survival
}

/// Rounds in a row a pirate has to survive for each streak reward.
pub const STREAK_LENGTH: u8 = 3;
/// What a lucky box roll costs, out of the roller's haul.
pub const LUCKY_PRICE: u32 = 750;
/// The lucky boxes' glow, prompts and prize reveal.
pub const LUCKY_COLOR: Color = Color::srgb(0.35, 1.0, 0.75);
/// Lucky boxes on a survival deck (fewer if it has fewer loot tiles).
pub const LUCKY_BOXES: usize = 2;
/// Seconds a lucky box rolls before its prize comes out.
pub const LUCKY_ROLL: f32 = 1.5;
/// Seconds after its prize comes out before a lucky box can be rolled again.
pub const LUCKY_COOLDOWN: f32 = 8.0;
/// Seconds a gun from a lucky box waits over it for whoever paid to take it
/// with E, into the slot in their hand, before it's gone. Inside
/// `LUCKY_COOLDOWN`, so it's always gone by the time the box is ready.
pub const LUCKY_OFFER: f32 = 6.0;
/// Chance a lucky box's prize is a gun; otherwise it's a perk.
const GUN_ODDS: f32 = 0.6;
/// How likely the Annihilator is among a lucky box's guns, against 1 for
/// each of the others: it's the one worth paying for again.
const ANNIHILATOR_WEIGHT: f32 = 0.35;
/// Seconds before the first round, to find the lucky boxes and dig in.
pub const FIRST_BREAK: f32 = 10.0;
/// Seconds between one round being survived and the next.
pub const BREAK: f32 = 15.0;
/// Credits each streak reward adds to a pirate's haul.
pub const STREAK_CREDITS: u32 = 500;
/// Share of their hull a fallen pirate gets back up with at a round's end.
pub const REVIVE_HULL: f32 = 0.5;
/// Seconds a pirate back up can't be hurt, to get their bearings.
const REVIVE_GRACE: f32 = 2.0;
/// Seconds between the handfuls of guards a round sends in.
const SPAWN_GAP: f32 = 1.5;
/// Guards of a round alive at once for a solo pirate, before it holds back
/// the rest; each crewmate allows `CREW_ALIVE` more.
const MAX_ALIVE: usize = 10;
const CREW_ALIVE: usize = 4;
/// What each round adds to the threat reinforcements are picked for, in
/// alarm levels: later rounds send heavier guards.
const ROUND_THREAT: f32 = 0.35;
/// How many times the guards a surge round sends (every other round).
pub const SURGE: f32 = 1.5;
/// Seconds the banner announcing a round stays up.
pub const ROUND_BANNER: f32 = 3.0;
/// The round banners' colour.
const ROUND_COLOR: Color = Color::srgb(1.0, 0.55, 0.35);
/// The streak reward's popup and banner colour.
const STREAK_COLOR: Color = Color::srgb(1.0, 0.85, 0.3);

/// Guards round `round` (1 for the first) sends against a crew of `crew`
/// (everyone who set out, fallen or not): 4 + 2 per round for a solo
/// pirate, half as many again for each crewmate, and `SURGE` times that on
/// every other round (`surge_round`).
pub fn round_size(round: u16, crew: usize) -> usize {
    let solo = 4 + 2 * round as usize;
    let size = solo * (crew.max(1) + 1) / 2;
    if surge_round(round) { (size as f32 * SURGE).round() as usize } else { size }
}

/// Whether `round` is a surge, sending `SURGE` times the guards: every other
/// one, from round 2.
pub fn surge_round(round: u16) -> bool {
    round > 0 && round.is_multiple_of(2)
}

/// Guards of a round alive at once, for a crew of `crew`.
fn max_alive(crew: usize) -> usize {
    MAX_ALIVE + CREW_ALIVE * crew.saturating_sub(1)
}

/// Guards sent in at a time: a few, more for a bigger crew.
fn spawn_batch(crew: usize) -> usize {
    2 + crew / 2
}

/// The alarm level round `round`'s guards are picked for.
fn round_threat(round: u16) -> f32 {
    (ROUND_THREAT * round as f32).min(MAX_ALARM)
}

/// A pirate's streak after surviving one more round. It never overflows:
/// at the top it steps back by `STREAK_LENGTH`, so it still pays in turn.
pub fn next_streak(streak: u8) -> u8 {
    streak.checked_add(1).unwrap_or(u8::MAX - STREAK_LENGTH + 1)
}

/// Whether surviving a round with this streak pays the streak reward.
pub fn streak_pays(streak: u8) -> bool {
    streak > 0 && streak.is_multiple_of(STREAK_LENGTH)
}

/// Whether `prize` would do nothing for a pirate who has `perks` and
/// `arsenal`: it's theirs for the run already.
fn wasted(prize: LuckyPrize, perks: &Perks, arsenal: &Arsenal) -> bool {
    match prize {
        LuckyPrize::Gun(kind) => arsenal.boost_wasted(kind),
        LuckyPrize::Perk(PerkKind::Overdrive) => arsenal.all_endless(),
        // The ones for the round also do their usual one-off when they're had,
        // so they're worth having again.
        LuckyPrize::Perk(kind) => kind.duration().is_some() && perks.lasting(kind),
    }
}

/// A lucky box's prize, from `rng` and leaving out whatever's `wasted` on the
/// payer: a gun `GUN_ODDS` of the time, any of them but the Annihilator alike,
/// otherwise any perk alike.
pub fn roll_prize(rng: &mut Rng, wasted: impl Fn(LuckyPrize) -> bool) -> LuckyPrize {
    if rng.unit() < GUN_ODDS {
        let weight = |kind: GunKind| match kind {
            _ if wasted(LuckyPrize::Gun(kind)) => 0.0,
            GunKind::Annihilator => ANNIHILATOR_WEIGHT,
            _ => 1.0,
        };
        let total: f32 = GunKind::ALL.into_iter().map(weight).sum();
        let mut pick = rng.unit() * total;
        for kind in GunKind::ALL {
            if pick < weight(kind) {
                return LuckyPrize::Gun(kind);
            }
            pick -= weight(kind);
        }
        LuckyPrize::Gun(GunKind::ALL[GunKind::ALL.len() - 1])
    } else {
        // Never empty: the ones for the round are always in it.
        let perks: Vec<PerkKind> = PerkKind::LASTING.into_iter().filter(|&kind| !wasted(LuckyPrize::Perk(kind))).collect();
        let i = (rng.unit() * perks.len() as f32) as usize;
        LuckyPrize::Perk(perks[i.min(perks.len() - 1)])
    }
}

/// Gives a pirate a lucky box's prize: the gun boosted (see
/// `Arsenal::grant_boosted`), or the perk for the run or the round (see
/// `perks::grant_lasting`).
pub fn grant_prize(prize: LuckyPrize, perks: &mut Perks, health: &mut Health, dash: &mut Dash, arsenal: &mut Arsenal, ability: &mut Ability) {
    match prize {
        LuckyPrize::Gun(kind) => {
            arsenal.grant_boosted(kind);
        }
        // Infinite ammo for the run, in the gun in hand only.
        LuckyPrize::Perk(PerkKind::Overdrive) => arsenal.make_endless_in_hand(),
        LuckyPrize::Perk(kind) => perks::grant_lasting(kind, perks, health, dash, arsenal, ability),
    }
}

/// The survival run as the HUD shows it, on one replicated entity the host
/// spawns at the start of a survival run.
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
pub struct SurvivalStatus {
    /// The round being fought, or coming up during a break: 1 for the first.
    pub round: u16,
    /// Guards are coming (`true`), or the crew has a break before `round`.
    pub fighting: bool,
    /// While fighting: guards of this round still to beat, spawned or not.
    pub left: u16,
    /// During a break: whole seconds until `round` starts.
    pub break_left: u32,
    /// The most rounds survived so far this run.
    pub survived: u16,
}

/// A pirate's survival record, replicated on their pirate in a survival run.
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Survivor {
    /// Rounds survived in a row without falling. Every `STREAK_LENGTH` of
    /// them pays out; falling starts it again from 0.
    pub streak: u8,
}

/// What a lucky box hands out.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LuckyPrize {
    /// A boosted ("MK II") version of this gun.
    Gun(GunKind),
    /// This perk, lasting the rest of the run, or only the round if it's
    /// usually over at once (see `perks::grant_lasting`).
    Perk(PerkKind),
}

impl LuckyPrize {
    /// The prize in words, e.g. "PULSE RIFLE MK II", "OVERDRIVE FOR THE RUN"
    /// or "NANO PATCH FOR THE ROUND".
    pub fn name(self) -> String {
        match self {
            Self::Gun(kind) => kind.boosted_name(),
            Self::Perk(kind) if kind.duration().is_some() => format!("{} FOR THE RUN", kind.name()),
            Self::Perk(kind) => format!("{} FOR THE ROUND", kind.name()),
        }
    }

    /// Whether it goes into one gun slot, so it waits over the box for whoever
    /// paid to pick the slot with E: a gun, or Overdrive, whose infinite ammo
    /// for the run is for one gun only.
    pub fn takes_a_slot(self) -> bool {
        matches!(self, Self::Gun(_) | Self::Perk(PerkKind::Overdrive))
    }

    /// Exactly what it does for whoever gets it, to show under its name: each
    /// thing it changes, what that was, and the change. A gun's are its stats
    /// against the plain gun's (see `GunKind::boost_changes`), e.g.
    /// ("DAMAGE", "14", "+7"); a perk's, how long it lasted against the rest
    /// of the run, or for an instant one, what it did against what it does now.
    pub fn changes(self) -> Vec<(&'static str, String, String)> {
        match self {
            Self::Gun(kind) => kind.boost_changes(),
            // One gun's ammo for the run, where it was every gun's for a while.
            Self::Perk(PerkKind::Overdrive) => {
                let secs = PerkKind::Overdrive.duration().unwrap_or_default();
                vec![("INFINITE AMMO", format!("{secs:.0}s"), "the whole run, in one gun".into())]
            }
            Self::Perk(kind) => match kind.duration() {
                Some(secs) => vec![("LASTS", format!("{secs:.0}s"), "the whole run".into())],
                None => vec![("EFFECT", "once".into(), format!("{} this round", kind.lasting_effect()))],
            },
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::Gun(kind) => kind.stats().color,
            Self::Perk(kind) => kind.color(),
        }
    }
}

/// A lucky box, standing on the deck in a survival run.
#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
pub struct LuckyBox {
    /// Someone paid and it's rolling: the prize comes out when it stops.
    pub rolling: bool,
    /// Whole seconds until it can be rolled again, rounded up; 0 when ready.
    pub cooldown: u32,
    /// What it last gave out, shown over it until it's ready again. A gun
    /// waiting to be taken (`offer`) shows only while it waits.
    pub prize: Option<LuckyPrize>,
    /// A gun prize waits over the box for `taker` to take it with E, into
    /// the slot in their hand: whole seconds left, rounded up, before it's
    /// gone. 0 when there's none waiting.
    pub offer: u32,
    /// Who the waiting gun is for (`Player::owner`): whoever paid.
    pub taker: Option<u64>,
}

impl LuckyBox {
    pub fn ready(&self) -> bool {
        !self.rolling && self.cooldown == 0 && self.offer == 0
    }

    /// The prize waiting over the box for `owner` to take into a slot (see
    /// `LuckyPrize::takes_a_slot`), if there is one.
    pub fn waiting_for(&self, owner: u64) -> Option<LuckyPrize> {
        self.prize.filter(|_| self.offer > 0 && self.taker == Some(owner))
    }

    /// The waiting prize is taken or gone.
    pub fn clear_offer(&mut self) {
        self.offer = 0;
        self.taker = None;
        self.prize = None;
    }
}

/// Host only: a rolling lucky box's exact seconds left, and who paid
/// (`Player::owner`), who gets the prize.
#[derive(Component, Debug)]
pub struct LuckyRoll {
    pub left: f32,
    pub payer: u64,
}

/// Host only: the exact seconds a lucky box has left before it's ready;
/// `LuckyBox::cooldown` only carries them rounded up.
#[derive(Component, Debug)]
struct LuckyRest(f32);

/// Host only: the exact seconds a gun waiting over a lucky box has left;
/// `LuckyBox::offer` only carries them rounded up. Taking it removes this.
#[derive(Component, Debug)]
pub struct LuckyOffer(pub f32);

/// Host only: a lucky box at `pos`.
pub fn spawn_lucky_box(commands: &mut Commands, pos: Vec2) {
    commands.spawn((Level, Replicated, LuckyBox::default(), Transform::from_translation(pos.extend(3.0))));
}

/// Host only: where the survival run's rounds are. `SurvivalStatus` carries
/// what the crew sees of it.
#[derive(Resource, Clone, Debug)]
struct Rounds {
    /// The round being fought, or coming up: 1 for the first.
    round: u16,
    fighting: bool,
    /// Guards of this round not yet sent in.
    to_spawn: usize,
    /// Seconds until the next handful is sent in.
    spawn_timer: f32,
    /// During a break: seconds until `round` starts.
    break_left: f32,
    /// Rounds survived so far.
    survived: u16,
}

impl Default for Rounds {
    fn default() -> Self {
        Self { round: 1, fighting: false, to_spawn: 0, spawn_timer: 0.0, break_left: FIRST_BREAK, survived: 0 }
    }
}

pub struct SurvivalPlugin;

impl Plugin for SurvivalPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RunMode>()
            .init_resource::<Rounds>()
            .add_observer(add_survivor)
            .add_systems(OnEnter(GameState::Playing), (|mut rounds: ResMut<Rounds>| *rounds = Rounds::default()).run_if(authority))
            .add_systems(OnEnter(GameState::Lobby), clear_status.run_if(authority))
            .add_systems(
                Update,
                (run_rounds, roll_lucky_boxes, publish_status)
                    .chain()
                    .run_if(in_state(GameState::Playing))
                    .run_if(authority)
                    .run_if(survival_run),
            );
    }
}

/// Every pirate in a survival run keeps a `Survivor` record, those dealt in
/// mid-run too. Host only; it replicates from there.
fn add_survivor(add: On<Add<Player>>, mut commands: Commands, mode: Res<NetMode>, run_mode: Res<RunMode>) {
    if mode.is_authority() && *run_mode == RunMode::Survival {
        commands.entity(add.entity).insert(Survivor::default());
    }
}

/// Back in the lobby the last run's status goes, so no HUD shows it there.
/// (A new run's start clears it with the rest of the `Level`.)
fn clear_status(mut commands: Commands, status: Query<Entity, With<SurvivalStatus>>) {
    for entity in &status {
        commands.entity(entity).despawn();
    }
}

/// The station's guards still standing: hacked ones fight for the crew.
fn station_guards<'a>(guards: impl IntoIterator<Item = (&'a Enemy, &'a Health)>) -> usize {
    guards.into_iter().filter(|(enemy, health)| !enemy.is_hacked() && !health.is_dead()).count()
}

/// Runs the rounds: a break, then the round's guards sent in a handful at a
/// time from the deck's entry points clear of the crew (never more than
/// `max_alive` of them up at once), all hunting. Once every one has been sent
/// in and none of the station's is left standing, the round is survived:
/// each pirate up adds to their streak, and every `STREAK_LENGTH` in a row
/// pays `STREAK_CREDITS`, a patch-up and a resupply; the fallen lose their
/// streak and get back up (see `revive`). Then a `BREAK` before the next.
/// The station stays in lockdown throughout. A wiped crew ends the run as in
/// a heist (`check_crew_wiped`).
fn run_rounds(
    mut commands: Commands,
    time: Res<Time>,
    grid: Option<Res<RoomGrid>>,
    mut rng: ResMut<Rng>,
    mut rounds: ResMut<Rounds>,
    mut alarm: ResMut<Alarm>,
    mut banner: ResMut<Banner>,
    mut players: Query<(&mut Player, &mut Health, &mut Transform, &mut Arsenal, &mut Dash, Option<&mut Survivor>, Option<&mut Perks>)>,
    guards: Query<(&Enemy, &Health), Without<Player>>,
) {
    alarm.hold_lockdown();
    let Some(grid) = grid else { return };
    let dt = time.delta_secs();
    let up = |player: &Player, health: &Health| player.status == PirateStatus::Active && !health.is_dead();
    // Everyone who set out, fallen or not, as with the heist's waves.
    let crew = players.iter().count();

    if !rounds.fighting {
        rounds.break_left -= dt;
        if rounds.break_left > 0.0 {
            return;
        }
        rounds.fighting = true;
        rounds.to_spawn = round_size(rounds.round, crew);
        rounds.spawn_timer = 0.0;
        let surge = if surge_round(rounds.round) { "SURGE  -  " } else { "" };
        banner.show(format!("ROUND {}  -  {surge}{} guards inbound", rounds.round, rounds.to_spawn), ROUND_COLOR, ROUND_BANNER);
    }

    let standing = station_guards(guards.iter());
    if rounds.to_spawn > 0 {
        rounds.spawn_timer -= dt;
        if rounds.spawn_timer > 0.0 {
            return;
        }
        rounds.spawn_timer = SPAWN_GAP;
        let count = spawn_batch(crew).min(max_alive(crew).saturating_sub(standing)).min(rounds.to_spawn);
        let living: Vec<Vec2> = players.iter().filter(|(p, h, ..)| up(p, h)).map(|(_, _, t, ..)| t.translation.truncate()).collect();
        let points = entry_points(&grid, &living);
        if points.is_empty() {
            return;
        }
        let threat = round_threat(rounds.round);
        for i in 0..count {
            let point = points[(i + (rng.unit() * points.len() as f32) as usize) % points.len()];
            let pos = point + Vec2::new(rng.signed(), rng.signed()) * 3.0;
            spawn_enemy(&mut commands, roll_reinforcement(&mut rng, threat), pos, true);
            fx(&mut commands, FxKind::Burst, pos, 0.0, Color::srgb(1.0, 0.3, 0.2));
        }
        rounds.to_spawn -= count;
        // The last of them land with these commands: the round can't be over
        // before next frame.
        return;
    }
    // A crew all down is wiped, not through the round.
    if standing > 0 || !players.iter().any(|(p, h, ..)| up(p, h)) {
        return;
    }

    let round = rounds.round;
    rounds.survived = round;
    rounds.round += 1;
    rounds.fighting = false;
    rounds.break_left = BREAK;
    let (mut crew, mut paid, mut revived) = (0, 0, 0);
    let mut living: Vec<Vec2> = players.iter().filter(|(p, h, ..)| up(p, h)).map(|(_, _, t, ..)| t.translation.truncate()).collect();
    for (mut player, mut health, mut transform, mut arsenal, mut dash, survivor, perks) in &mut players {
        // Lucky perks that last the round are done with, fallen or not.
        if let Some(mut perks) = perks.filter(|p| p.any_for_the_round()) {
            perks.end_round();
        }
        let Some(mut survivor) = survivor else { continue };
        if player.status != PirateStatus::Active {
            continue;
        }
        crew += 1;
        let pos = transform.translation.truncate();
        if health.is_dead() {
            revived += 1;
            survivor.set_if_neq(Survivor { streak: 0 });
            let spot = revive_spot(&grid, &living);
            revive(&mut health, &mut dash, &mut transform, spot);
            living.push(spot);
            continue;
        }
        survivor.streak = next_streak(survivor.streak);
        if streak_pays(survivor.streak) {
            paid += 1;
            player.credits += STREAK_CREDITS;
            health.current = health.max;
            health.shield = health.max_shield;
            arsenal.resupply();
            fx(&mut commands, FxKind::Popup(STREAK_CREDITS), pos, 0.0, STREAK_COLOR);
        }
    }
    banner.show(survived_text(round, crew, paid, revived), if paid > 0 { STREAK_COLOR } else { ROUND_COLOR }, 4.0);
}

/// The banner for a round survived, the same for everyone: how many of the
/// `crew` had a streak `paid`, and whether any were `revived`.
fn survived_text(round: u16, crew: usize, paid: usize, revived: usize) -> String {
    let mut text = format!("ROUND {round} SURVIVED  -  ");
    if paid > 0 {
        let who = if paid < crew { format!("{paid} of {crew} pirates held ") } else { String::new() };
        text += &format!("{who}{STREAK_LENGTH} in a row: +{STREAK_CREDITS} cr, patched up, ammo refilled\n");
    }
    if revived > 0 {
        text += "The fallen are back up. ";
    }
    text + &format!("Next round in {BREAK:.0}s")
}

/// Where a fallen pirate gets back up: on open floor beside a crewmate who's
/// up (at `living`), or where the crew arrived if nobody is.
fn revive_spot(grid: &RoomGrid, living: &[Vec2]) -> Vec2 {
    let Some(&mate) = living.first() else { return grid.crew_spawn };
    (1..9)
        .map(|i| crew_spot(mate, i))
        .find(|&p| !grid.collides(p, Vec2::splat(6.0)) && grid.line_of_sight(mate, p))
        .unwrap_or(mate)
}

/// Brings a fallen pirate back up at `at`, with `REVIVE_HULL` of their hull,
/// no shield (it comes back by itself), a ready dash, and a moment no hit
/// lands. Everything else that stops for the fallen (moving, guns, the
/// ability, perks, guards' targeting) goes by `Health::is_dead`, so it all
/// picks up again from here.
fn revive(health: &mut Health, dash: &mut Dash, transform: &mut Transform, at: Vec2) {
    health.current = health.max * REVIVE_HULL;
    health.shield = 0.0;
    health.invulnerable = REVIVE_GRACE;
    dash.cooldown = 0.0;
    transform.translation.x = at.x;
    transform.translation.y = at.y;
}

/// Rolls the lucky boxes someone paid for: once `LUCKY_ROLL` is up, the
/// prize comes out (`roll_prize`). A perk goes to the payer at once if
/// they're still up; a gun waits over the box `LUCKY_OFFER` for them to
/// take it with E (see `kiosk.rs`), then it's gone. Either is lost if the
/// payer is down. The box rests `LUCKY_COOLDOWN`, counted down a whole
/// second at a time for the crew to see, showing the prize until it's
/// ready, or a gun until it's taken or gone.
#[allow(clippy::type_complexity)]
fn roll_lucky_boxes(
    mut commands: Commands,
    time: Res<Time>,
    mut rng: ResMut<Rng>,
    mut boxes: Query<(Entity, &mut LuckyBox, &Transform, Option<&mut LuckyRoll>, Option<&mut LuckyRest>, Option<&mut LuckyOffer>)>,
    mut players: Query<(&Player, &Transform, &mut Perks, &mut Health, &mut Dash, &mut Arsenal, &mut Ability), Without<LuckyBox>>,
) {
    let dt = time.delta_secs();
    for (entity, mut lucky, transform, roll, rest, offer) in &mut boxes {
        if let Some(mut offer) = offer {
            offer.0 -= dt;
            let secs = if offer.0 > 0.0 { offer.0.ceil() as u32 } else { 0 };
            if secs == 0 {
                // Not taken: it's gone.
                let color = lucky.prize.map_or(LUCKY_COLOR, LuckyPrize::color);
                lucky.clear_offer();
                commands.entity(entity).remove::<LuckyOffer>();
                fx(&mut commands, FxKind::Spark, transform.translation.truncate(), 0.0, color);
            } else if lucky.offer != secs {
                lucky.offer = secs;
            }
        }
        if let Some(mut rest) = rest {
            rest.0 -= dt;
            let secs = if rest.0 > 0.0 { rest.0.ceil() as u32 } else { 0 };
            if lucky.cooldown != secs {
                lucky.cooldown = secs;
            }
            if secs == 0 {
                lucky.prize = None;
                commands.entity(entity).remove::<LuckyRest>();
            }
            continue;
        }
        let Some(mut roll) = roll else { continue };
        roll.left -= dt;
        if roll.left > 0.0 {
            continue;
        }
        let payer = players
            .iter_mut()
            .find(|(player, _, _, health, ..)| player.owner == roll.payer && player.status == PirateStatus::Active && !health.is_dead());
        let prize = roll_prize(&mut rng, |prize| payer.as_ref().is_some_and(|(_, _, perks, _, _, arsenal, _)| wasted(prize, perks, arsenal)));
        lucky.rolling = false;
        lucky.prize = Some(prize);
        lucky.cooldown = LUCKY_COOLDOWN.ceil() as u32;
        commands.entity(entity).remove::<LuckyRoll>().insert(LuckyRest(LUCKY_COOLDOWN));
        let at = transform.translation.truncate();
        let Some((_, transform, mut perks, mut health, mut dash, mut arsenal, mut ability)) = payer else {
            // Nobody to give it to: it fizzles on the box.
            fx(&mut commands, FxKind::Spark, at, 0.0, prize.color());
            continue;
        };
        if prize.takes_a_slot() {
            // Waits for them to pick the slot it goes in.
            lucky.offer = LUCKY_OFFER.ceil() as u32;
            lucky.taker = Some(roll.payer);
            commands.entity(entity).insert(LuckyOffer(LUCKY_OFFER));
            fx(&mut commands, FxKind::Burst, at, 0.0, LUCKY_COLOR);
            continue;
        }
        grant_prize(prize, &mut perks, &mut health, &mut dash, &mut arsenal, &mut ability);
        let pos = transform.translation.truncate();
        let kind = match prize {
            LuckyPrize::Perk(kind) => FxKind::Perk(kind),
            LuckyPrize::Gun(_) => FxKind::Burst,
        };
        fx(&mut commands, kind, pos, 0.0, prize.color());
        fx(&mut commands, FxKind::Burst, at, 0.0, LUCKY_COLOR);
    }
}

/// Copies the rounds into the replicated `SurvivalStatus`, spawning it at
/// the start of the run. Whole seconds only, and only when it changes. It
/// stays on the results screen, for the rounds survived.
fn publish_status(
    mut commands: Commands,
    rounds: Res<Rounds>,
    guards: Query<(&Enemy, &Health)>,
    mut status: Query<&mut SurvivalStatus>,
) {
    let next = SurvivalStatus {
        round: rounds.round,
        fighting: rounds.fighting,
        left: if rounds.fighting { (rounds.to_spawn + station_guards(guards.iter())) as u16 } else { 0 },
        break_left: if rounds.fighting { 0 } else { rounds.break_left.max(0.0).ceil() as u32 },
        survived: rounds.survived,
    };
    if status.is_empty() {
        commands.spawn((Level, Replicated, next));
    } else if let Ok(mut status) = status.single_mut() {
        status.set_if_neq(next);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::GamePlugins;
    use crate::boss::Keeper;
    use crate::breach::Breach;
    use crate::class::{Loadout, Loadouts, PirateClass};
    use crate::deckgen::{COLS, ROWS};
    use crate::kiosk::KIOSK_REACH;
    use crate::loot::LootKind;
    use crate::net::{HOST_ID, StartSession};
    use crate::perks::PerkPickup;
    use crate::player::{Controls, CrewSize};
    use crate::room::{Heist, NextSeed};
    use crate::vault::Vault;

    const DT: f32 = 1.0 / 60.0;

    /// A solo survival run (or a crew's, all on this machine) on seed 7, every
    /// pirate warded so the rounds can't end it, with the first break held off.
    struct Run {
        app: App,
    }

    impl Run {
        fn new(crew: u8) -> Self {
            let mut app = App::new();
            let loadouts = (0..crew as u64).map(|i| (HOST_ID + i, Loadout::new(PirateClass::Gunner)));
            app.add_plugins((MinimalPlugins, StatesPlugin))
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(DT)))
                .add_plugins(GamePlugins)
                .insert_resource(CrewSize(crew))
                .insert_resource(Loadouts(loadouts.collect()))
                .insert_resource(NextSeed(7))
                .insert_resource(Rng::new(7))
                .insert_resource(RunMode::Survival);
            app.finish();
            app.world_mut().trigger(StartSession(NetMode::Solo));
            for _ in 0..5 {
                app.update();
            }
            assert_eq!(state(&app), GameState::Playing);
            let mut run = Self { app };
            for pirate in run.pirates() {
                run.app.world_mut().get_mut::<Health>(pirate).unwrap().warded = 10_000.0;
            }
            run.rounds().break_left = 10_000.0;
            run
        }

        fn rounds(&mut self) -> Mut<'_, Rounds> {
            self.app.world_mut().resource_mut::<Rounds>()
        }

        fn pirates(&mut self) -> Vec<Entity> {
            let mut query = self.app.world_mut().query::<(Entity, &Player)>();
            let mut pirates: Vec<_> = query.iter(self.app.world()).map(|(e, p)| (p.owner, e)).collect();
            pirates.sort();
            pirates.into_iter().map(|(_, e)| e).collect()
        }

        fn count<T: Component>(&mut self) -> usize {
            self.app.world_mut().query_filtered::<(), With<T>>().iter(self.app.world()).count()
        }

        fn guards(&mut self) -> Vec<Entity> {
            self.app.world_mut().query_filtered::<Entity, With<Enemy>>().iter(self.app.world()).collect()
        }

        fn status(&mut self) -> SurvivalStatus {
            *self.app.world_mut().query::<&SurvivalStatus>().single(self.app.world()).unwrap()
        }

        fn streak(&self, pirate: Entity) -> u8 {
            self.app.world().get::<Survivor>(pirate).unwrap().streak
        }

        fn pos(&self, entity: Entity) -> Vec2 {
            self.app.world().get::<Transform>(entity).unwrap().translation.truncate()
        }

        fn put(&mut self, entity: Entity, at: Vec2) {
            let mut transform = self.app.world_mut().get_mut::<Transform>(entity).unwrap();
            transform.translation.x = at.x;
            transform.translation.y = at.y;
        }

        fn fell(&mut self, pirate: Entity) {
            let mut health = self.app.world_mut().get_mut::<Health>(pirate).unwrap();
            health.warded = 0.0;
            health.current = 0.0;
        }

        /// Sends the station's guards away and has the round's last one sent
        /// in already: the round ends next frame, if anyone's up.
        fn clear_round(&mut self) {
            for guard in self.guards() {
                self.app.world_mut().despawn(guard);
            }
            let mut rounds = self.rounds();
            rounds.fighting = true;
            rounds.to_spawn = 0;
            rounds.break_left = 10_000.0;
            self.app.update();
            // Held off again, for the next.
            self.rounds().break_left = 10_000.0;
        }

        fn lucky_box(&mut self, at: Vec2) -> Entity {
            spawn_lucky_box(&mut self.app.world_mut().commands(), at);
            self.app.world_mut().flush();
            let mut boxes = self.app.world_mut().query::<(Entity, &Transform)>();
            boxes
                .iter(self.app.world())
                .find(|(e, t)| t.translation.truncate() == at && self.app.world().get::<LuckyBox>(*e).is_some())
                .map(|(e, _)| e)
                .expect("just spawned")
        }

        fn lucky(&self, entity: Entity) -> LuckyBox {
            *self.app.world().get::<LuckyBox>(entity).unwrap()
        }

        fn press(&mut self, pirate: Entity) {
            self.app.world_mut().get_mut::<Controls>(pirate).unwrap().interact = true;
            self.app.update();
        }

        fn credits(&self, pirate: Entity) -> u32 {
            self.app.world().get::<Player>(pirate).unwrap().credits
        }

        fn set_credits(&mut self, pirate: Entity, credits: u32) {
            self.app.world_mut().get_mut::<Player>(pirate).unwrap().credits = credits;
        }

        /// Whether `pirate` has had `prize`: the gun boosted, or the perk for the run.
        fn has_prize(&self, pirate: Entity, prize: LuckyPrize) -> bool {
            match prize {
                LuckyPrize::Gun(kind) => self.app.world().get::<Arsenal>(pirate).unwrap().carried().any(|g| g.kind == kind && g.boosted),
                LuckyPrize::Perk(PerkKind::Overdrive) => self.app.world().get::<Arsenal>(pirate).unwrap().carried().any(|g| g.endless),
                LuckyPrize::Perk(kind) => self.app.world().get::<Perks>(pirate).unwrap().lasting(kind),
            }
        }

        fn run(&mut self, secs: f32) {
            for _ in 0..(secs / DT).round() as usize {
                self.app.update();
            }
        }
    }

    fn state(app: &App) -> GameState {
        *app.world().resource::<State<GameState>>().get()
    }

    #[test]
    fn rounds_grow_with_the_round_and_the_crew() {
        assert_eq!(
            (1..=4).map(|n| round_size(n, 1)).collect::<Vec<_>>(),
            [6, 12, 10, 18],
            "4 + 2 a round, solo, and half as many again every other round",
        );
        assert_eq!((1..=5).filter(|&n| surge_round(n)).collect::<Vec<_>>(), [2, 4]);
        assert_eq!(round_size(1, 0), round_size(1, 1), "never smaller than a solo run's");
        for round in 1..20 {
            let solo = round_size(round, 1) as f32;
            for crew in 2..=5 {
                let extra = round_size(round, crew) as f32 / solo - 1.0;
                assert!((extra - 0.5 * (crew - 1) as f32).abs() < 0.1, "round {round}, crew {crew}: +{extra}");
            }
        }
        assert!(round_threat(100) <= MAX_ALARM);
        assert!(max_alive(4) > max_alive(1));
    }

    #[test]
    fn every_third_round_in_a_row_pays() {
        let mut streak = 0;
        let paid: Vec<u8> = (0..10)
            .filter_map(|_| {
                streak = next_streak(streak);
                streak_pays(streak).then_some(streak)
            })
            .collect();
        assert_eq!(paid, [3, 6, 9]);
        assert!(!streak_pays(0));
        // At the top it still pays one round in three.
        let mut streak = u8::MAX - 1;
        let paid = (0..9)
            .filter(|_| {
                streak = next_streak(streak);
                streak_pays(streak)
            })
            .count();
        assert_eq!(paid, 3);
    }

    #[test]
    fn prizes_are_mostly_guns_with_the_annihilator_rarer() {
        let mut rng = Rng::new(3);
        let prizes: Vec<_> = (0..20_000).map(|_| roll_prize(&mut rng, |_| false)).collect();
        let guns = |kind| prizes.iter().filter(|p| **p == LuckyPrize::Gun(kind)).count();
        let gun_share = prizes.iter().filter(|p| matches!(p, LuckyPrize::Gun(_))).count() as f32 / prizes.len() as f32;
        assert!((gun_share - GUN_ODDS).abs() < 0.02, "guns {gun_share}");
        for kind in GunKind::ALL {
            assert!(guns(kind) > 0, "{kind:?} never comes up");
        }
        assert!(guns(GunKind::Annihilator) * 2 < guns(GunKind::PulseRifle));
        for kind in PerkKind::LASTING {
            let share = prizes.iter().filter(|p| **p == LuckyPrize::Perk(kind)).count() as f32 / prizes.len() as f32;
            assert!((share - (1.0 - GUN_ODDS) / PerkKind::LASTING.len() as f32).abs() < 0.015, "{kind:?} {share}");
        }
        assert!(!prizes.contains(&LuckyPrize::Perk(PerkKind::Cloak)), "a cloak can't last the run");
        // The same rolls from the same seed.
        let mut again = Rng::new(3);
        assert!(prizes.iter().take(50).all(|&p| p == roll_prize(&mut again, |_| false)));
    }

    /// Nobody pays for what they have for the run already: a Shock Field, an
    /// endless gun when they all are, or a MK II with nothing to refill.
    #[test]
    fn a_roll_leaves_out_what_would_do_nothing() {
        let shock = LuckyPrize::Perk(PerkKind::ShockField);
        let overdrive = LuckyPrize::Perk(PerkKind::Overdrive);
        let mut perks = Perks::default();
        let mut arsenal = Arsenal::new(&[GunKind::BlasterPistol, GunKind::PulseRifle]);
        let rolls = |perks: &Perks, arsenal: &Arsenal| -> Vec<LuckyPrize> {
            let mut rng = Rng::new(5);
            (0..5_000).map(|_| roll_prize(&mut rng, |prize| wasted(prize, perks, arsenal))).collect()
        };
        let all = rolls(&perks, &arsenal);
        for prize in GunKind::ALL.map(LuckyPrize::Gun).into_iter().chain(PerkKind::LASTING.map(LuckyPrize::Perk)) {
            assert!(all.contains(&prize), "{prize:?} left out");
        }

        let (mut health, mut dash, mut ability) = (Health::new(100.0, 0.0), Dash::default(), Ability::default());
        for kind in PerkKind::LASTING.into_iter().filter(|&k| k != PerkKind::Overdrive) {
            perks::grant_lasting(kind, &mut perks, &mut health, &mut dash, &mut arsenal, &mut ability);
        }
        arsenal.grant_boosted(GunKind::BlasterPistol);
        arsenal.grant_boosted(GunKind::PulseRifle);
        arsenal.make_endless_in_hand();
        let left = rolls(&perks, &arsenal);
        assert!(!left.contains(&shock));
        assert!(!left.contains(&LuckyPrize::Gun(GunKind::BlasterPistol)), "nothing to refill");
        assert!(left.contains(&LuckyPrize::Gun(GunKind::PulseRifle)), "its spare rounds are worth it");
        assert!(left.contains(&LuckyPrize::Perk(PerkKind::NanoPatch)), "patches them up again");
        assert!(left.contains(&overdrive), "for the other gun");
        arsenal.select(1);
        arsenal.make_endless_in_hand();
        assert!(!rolls(&perks, &arsenal).contains(&overdrive));
    }

    #[test]
    fn a_prize_says_how_long_it_lasts() {
        assert_eq!(LuckyPrize::Perk(PerkKind::ShockField).name(), "SHOCK FIELD FOR THE RUN");
        for kind in [PerkKind::NanoPatch, PerkKind::Recharge, PerkKind::Resupply] {
            assert_eq!(LuckyPrize::Perk(kind).name(), format!("{} FOR THE ROUND", kind.name()));
        }
    }

    #[test]
    fn the_survived_banner_says_only_what_happened() {
        assert_eq!(survived_text(1, 1, 0, 0), "ROUND 1 SURVIVED  -  Next round in 15s");
        assert_eq!(survived_text(2, 2, 0, 1), "ROUND 2 SURVIVED  -  The fallen are back up. Next round in 15s");
        let reward = "3 in a row: +500 cr, patched up, ammo refilled";
        assert_eq!(survived_text(3, 2, 2, 0), format!("ROUND 3 SURVIVED  -  {reward}\nNext round in 15s"));
        assert_eq!(
            survived_text(3, 2, 1, 1),
            format!("ROUND 3 SURVIVED  -  1 of 2 pirates held {reward}\nThe fallen are back up. Next round in 15s")
        );
    }

    /// A Gunner's challenge is offered once round 1's banner has had its time,
    /// not over the top of it.
    #[test]
    fn the_first_challenge_waits_for_the_round_banner() {
        let mut run = Run::new(1);
        run.rounds().break_left = FIRST_BREAK;
        run.run(FIRST_BREAK + ROUND_BANNER - 0.5);
        assert!(run.rounds().fighting);
        assert_eq!(run.count::<crate::challenge::Challenge>(), 0);
        run.run(1.0);
        assert_eq!(run.count::<crate::challenge::Challenge>(), 1);
    }

    /// A survival deck has its fixtures and lucky boxes and none of the heist:
    /// no loot, guards, perks, vault or keeper, and its gate stands open, on
    /// every machine's grid. Every pirate is a `Survivor`, and the station is
    /// in lockdown.
    #[test]
    fn the_survival_deck_has_lucky_boxes_and_no_heist() {
        let mut run = Run::new(2);
        assert_eq!(run.count::<LuckyBox>(), LUCKY_BOXES);
        assert_eq!(run.count::<crate::kiosk::VendingMachine>(), 1, "one vending machine");
        assert_eq!(run.count::<LootKind>(), 0);
        assert_eq!(run.count::<Enemy>(), 0);
        assert_eq!(run.count::<PerkPickup>(), 0);
        assert_eq!(run.count::<Vault>(), 0);
        let gates: Vec<Breach> = run.app.world_mut().query::<&Breach>().iter(run.app.world()).cloned().collect();
        assert!(gates.len() == 1 && gates[0].is_open(), "one gate, open from the start");
        assert!(run.app.world().resource::<crate::room::RoomGrid>().gate_open());
        assert_eq!(run.count::<Keeper>(), 0);
        assert!(run.count::<crate::kiosk::Blockade>() > 0, "blockades and acid sprayers stay");
        assert_eq!(run.count::<Survivor>(), 2);
        assert_eq!(app_alarm(&run.app), 2.0);
        let status = run.status();
        assert_eq!((status.round, status.fighting, status.survived), (1, false, 0));

        // Spread apart, on loot tiles out of the vault room, the same every time.
        let grid = run.app.world().resource::<RoomGrid>();
        let spots = crate::room::lucky_spots(grid, LUCKY_BOXES);
        assert_eq!(spots, crate::room::lucky_spots(grid, LUCKY_BOXES));
        for (i, a) in spots.iter().enumerate() {
            assert!(LootKind::from_char(grid.tile_at(*a).unwrap()).is_some());
            assert!(!grid.in_vault_room(*a));
            for b in &spots[i + 1..] {
                assert!(a.distance(*b) > 4.0 * crate::room::TILE, "boxes bunched up");
            }
        }
    }

    fn app_alarm(app: &App) -> f32 {
        app.world().resource::<Alarm>().level
    }

    /// Survival has no lift ride, no pads and no climbing alarm.
    #[test]
    fn the_heists_systems_idle_in_survival() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let grid = run.app.world().resource::<RoomGrid>();
        let find = |tile: char| {
            (0..ROWS)
                .flat_map(|r| (0..COLS).map(move |c| (c, r)))
                .map(|(c, r)| grid.tile_center(c, r))
                .find(|&p| grid.tile_at(p) == Some(tile))
                .unwrap()
        };
        let (lift, pad) = (find('L'), find('='));
        run.put(pirate, lift + Vec2::new(0.0, 4.0));
        run.run(8.0);
        assert_eq!(run.app.world().resource::<Heist>().deck, 0, "no ride down");
        run.put(pirate, pad + Vec2::new(0.0, 4.0));
        run.run(17.0);
        assert_eq!(state(&run.app), GameState::Playing, "no way out");
        assert_eq!(run.app.world().get::<Player>(pirate).unwrap().status, PirateStatus::Active);
        assert_eq!(app_alarm(&run.app), 2.0, "held in lockdown");
        assert_eq!(run.count::<Enemy>(), 0, "no waves, only rounds");
    }

    /// A round sends in all its guards, hunting, a few at a time, and is
    /// survived once they're all beaten; then a break before the next.
    #[test]
    fn a_round_sends_its_guards_and_ends_once_theyre_beaten() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        run.rounds().break_left = 0.0;
        run.app.update();
        assert!(run.rounds().fighting);
        let size = round_size(1, 1);
        assert_eq!(run.status().left as usize, size);
        assert!(run.guards().len() < size, "trickled in, not all at once");
        run.run(SPAWN_GAP * size as f32);
        assert_eq!(run.guards().len(), size);
        assert_eq!(run.rounds().to_spawn, 0);
        // Sent in hunting: none idles at its post.
        let idle = run.app.world_mut().query::<&crate::enemies::EnemyLook>().iter(run.app.world()).any(|l| l.state == crate::enemies::AiState::Idle);
        assert!(!idle);
        run.app.update();
        assert!(run.rounds().fighting, "not over with guards standing");

        for guard in run.guards() {
            run.app.world_mut().get_mut::<Health>(guard).unwrap().current = 0.0;
        }
        run.run(0.1);
        let status = run.status();
        assert_eq!((status.round, status.fighting, status.survived), (2, false, 1));
        assert_eq!(status.break_left, BREAK.ceil() as u32);
        assert_eq!(run.streak(pirate), 1);
    }

    /// Hacked guards fight for the crew: they don't hold a round up.
    #[test]
    fn hacked_guards_dont_hold_a_round_up() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let at = run.pos(pirate) + Vec2::new(40.0, 0.0);
        let guard = spawn_enemy(&mut run.app.world_mut().commands(), crate::enemies::EnemyKind::Stalker, at, true);
        run.app.world_mut().flush();
        let mut rounds = run.rounds();
        rounds.fighting = true;
        rounds.to_spawn = 0;
        run.app.update();
        assert!(run.rounds().fighting);
        run.app.world_mut().get_mut::<Enemy>(guard).unwrap().hack();
        run.app.update();
        assert_eq!(run.status().survived, 1);
    }

    /// Every third round in a row pays credits, a patch-up and a resupply;
    /// a pirate who fell loses their streak and is back up at the round's end,
    /// beside a crewmate.
    #[test]
    fn streaks_pay_and_the_fallen_get_back_up() {
        let mut run = Run::new(2);
        let [a, b] = run.pirates()[..] else { panic!("two pirates") };
        run.fell(b);
        run.clear_round();
        assert_eq!((run.streak(a), run.streak(b)), (1, 0));
        let health = run.app.world().get::<Health>(b).unwrap().clone();
        assert!(!health.is_dead(), "back up");
        assert_eq!(health.current, health.max * REVIVE_HULL);
        assert!(health.invulnerable > 0.0);
        assert!(run.pos(b).distance(run.pos(a)) < 3.0 * crate::room::TILE, "beside their crewmate");
        assert_eq!(state(&run.app), GameState::Playing);

        run.clear_round();
        assert_eq!((run.streak(a), run.streak(b)), (2, 1));
        // Worn down before the third.
        let before = run.credits(a);
        {
            let mut health = run.app.world_mut().get_mut::<Health>(a).unwrap();
            health.current = 20.0;
            health.shield = 0.0;
        }
        run.clear_round();
        assert_eq!((run.streak(a), run.streak(b)), (3, 2));
        assert_eq!(run.credits(a), before + STREAK_CREDITS);
        assert_eq!(run.credits(b), 0, "two in a row pays nothing yet");
        let health = run.app.world().get::<Health>(a).unwrap().clone();
        assert_eq!((health.current, health.shield), (health.max, health.max_shield), "patched up");
        // Every gun packed with as many spare rounds as it carries, where it
        // started with only half.
        for gun in run.app.world().get::<Arsenal>(a).unwrap().carried() {
            assert_eq!(gun.spare, stats_cap(gun.kind), "{:?} resupplied", gun.kind);
            assert_eq!(gun.ammo, gun.magazine);
        }

        // Falling again starts it over.
        run.fell(a);
        run.clear_round();
        assert_eq!((run.streak(a), run.streak(b)), (0, 3));
        assert!(!run.app.world().get::<Health>(a).unwrap().is_dead());
    }

    fn stats_cap(kind: GunKind) -> Option<u32> {
        Arsenal::new(&[kind]).carried().next().unwrap().spare.map(|s| s * 2)
    }

    /// A solo pirate falling ends the run before any round's end could revive them.
    #[test]
    fn a_solo_fall_ends_the_run() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        run.fell(pirate);
        run.clear_round();
        run.app.update();
        assert_eq!(state(&run.app), GameState::Over);
        assert_eq!(run.status().survived, 0, "the status stays for the results");
    }

    /// Paying a ready box takes the price and sets it rolling; the prize comes
    /// out to the payer once it stops, and the box rests before it's ready again.
    #[test]
    fn a_lucky_box_rolls_a_prize_for_whoever_paid() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let at = run.pos(pirate);
        let lucky = run.lucky_box(at);
        run.set_credits(pirate, 2_000);
        run.press(pirate);
        assert_eq!(run.credits(pirate), 2_000 - LUCKY_PRICE);
        let state = run.lucky(lucky);
        assert!(state.rolling && !state.ready() && state.prize.is_none());

        // Pressing again while it rolls buys nothing.
        run.press(pirate);
        assert_eq!(run.credits(pirate), 2_000 - LUCKY_PRICE);

        run.run(LUCKY_ROLL + 0.1);
        let state = run.lucky(lucky);
        assert!(!state.rolling);
        assert_eq!(state.cooldown, LUCKY_COOLDOWN.ceil() as u32);
        let prize = state.prize.expect("a prize");
        if prize.takes_a_slot() {
            // A gun or Overdrive waits to be taken.
            assert!(!run.has_prize(pirate, prize) && state.offer > 0);
            run.press(pirate);
        }
        assert!(run.has_prize(pirate, prize), "{prize:?} not granted");
        run.press(pirate);
        assert_eq!(run.credits(pirate), 2_000 - LUCKY_PRICE, "resting: nothing to buy");

        run.run(LUCKY_COOLDOWN);
        let state = run.lucky(lucky);
        assert!(state.ready());
        assert_eq!(state.prize, None);
        run.press(pirate);
        assert_eq!(run.credits(pirate), 2_000 - 2 * LUCKY_PRICE, "ready again");
    }

    /// Puts `kind` over `lucky`, waiting for `pirate` as if they'd just
    /// rolled it.
    fn offer(run: &mut Run, lucky: Entity, pirate: Entity, kind: GunKind) {
        let owner = run.app.world().get::<Player>(pirate).unwrap().owner;
        let cooldown = LUCKY_COOLDOWN.ceil() as u32;
        let offer = LUCKY_OFFER.ceil() as u32;
        let waiting = LuckyBox { prize: Some(LuckyPrize::Gun(kind)), cooldown, offer, taker: Some(owner), ..default() };
        run.app.world_mut().entity_mut(lucky).insert((waiting, LuckyRest(LUCKY_COOLDOWN), LuckyOffer(LUCKY_OFFER)));
    }

    /// A gun they don't carry yet, for a prize.
    fn new_gun(run: &Run, pirate: Entity) -> GunKind {
        let arsenal = run.app.world().get::<Arsenal>(pirate).unwrap();
        GunKind::ALL.into_iter().find(|&kind| !arsenal.carried().any(|g| g.kind == kind)).unwrap()
    }

    /// A gun from a lucky box isn't handed over: whoever paid takes it with
    /// E, and it goes into the slot in their hand, MK II.
    #[test]
    fn a_lucky_gun_goes_into_the_slot_in_hand_when_taken() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let lucky = run.lucky_box(run.pos(pirate));
        let kind = new_gun(&run, pirate);
        offer(&mut run, lucky, pirate, kind);
        run.run(1.0);
        assert!(!run.has_prize(pirate, LuckyPrize::Gun(kind)), "not until it's taken");
        let (slot, count) = {
            let arsenal = run.app.world().get::<Arsenal>(pirate).unwrap();
            (arsenal.current(), arsenal.carried().count())
        };
        run.press(pirate);
        let arsenal = run.app.world().get::<Arsenal>(pirate).unwrap();
        let held = arsenal.in_hand();
        assert!(held.kind == kind && held.boosted, "into the hand");
        assert_eq!((arsenal.current(), arsenal.carried().count()), (slot, count), "in place of the gun in hand");
        let state = run.lucky(lucky);
        assert!(state.offer == 0 && state.prize.is_none() && !state.ready(), "gone, and the box still rests");
    }

    /// A lucky perk that's usually over at once lasts only the round it was
    /// taken in; a timed one, the run.
    #[test]
    fn lucky_one_off_perks_end_with_the_round() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        // A round on, with guards still to come.
        let mut rounds = run.rounds();
        rounds.fighting = true;
        rounds.to_spawn = 1;
        rounds.spawn_timer = 10_000.0;
        for kind in [PerkKind::NanoPatch, PerkKind::ShockField] {
            let world = run.app.world_mut();
            let mut query = world.query::<(&mut Perks, &mut Health, &mut Dash, &mut Arsenal, &mut Ability)>();
            let (mut perks, mut health, mut dash, mut arsenal, mut ability) = query.get_mut(world, pirate).unwrap();
            grant_prize(LuckyPrize::Perk(kind), &mut perks, &mut health, &mut dash, &mut arsenal, &mut ability);
        }
        run.run(5.0);
        assert!(run.has_prize(pirate, LuckyPrize::Perk(PerkKind::NanoPatch)), "through the round");
        run.clear_round();
        assert_eq!(run.status().survived, 1);
        let perks = run.app.world().get::<Perks>(pirate).unwrap();
        assert!(!perks.has(PerkKind::NanoPatch), "over with the round");
        assert!(perks.lasting(PerkKind::ShockField), "the timed one lasts the run");
    }

    /// A lucky box's Overdrive waits like a gun, and taken, gives only the
    /// gun in hand infinite ammo, for good; the rest use ammo as ever.
    #[test]
    fn a_lucky_overdrive_goes_on_the_gun_in_hand_only() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let lucky = run.lucky_box(run.pos(pirate));
        offer(&mut run, lucky, pirate, GunKind::BlasterPistol);
        let overdrive = LuckyPrize::Perk(PerkKind::Overdrive);
        run.app.world_mut().get_mut::<LuckyBox>(lucky).unwrap().prize = Some(overdrive);
        run.run(1.0);
        assert!(!run.has_prize(pirate, overdrive), "not until it's taken");
        run.press(pirate);
        let arsenal = run.app.world().get::<Arsenal>(pirate).unwrap();
        let endless: Vec<bool> = arsenal.carried().map(|g| g.endless).collect();
        assert!(arsenal.in_hand().endless, "the gun in hand");
        assert_eq!(endless.iter().filter(|&&e| e).count(), 1, "and no other: {endless:?}");
        let perks = run.app.world().get::<Perks>(pirate).unwrap();
        assert!(!perks.has(PerkKind::Overdrive), "not the every-gun perk");
        assert!(run.lucky(lucky).prize.is_none());
        // Firing uses none of it.
        for _ in 0..30 {
            let mut controls = run.app.world_mut().get_mut::<Controls>(pirate).unwrap();
            controls.fire = true;
            controls.fire_pressed = true;
            run.app.update();
        }
        let arsenal = run.app.world().get::<Arsenal>(pirate).unwrap();
        assert!(arsenal.shots() > 0, "it fired");
        assert_eq!(arsenal.in_hand().ammo, arsenal.in_hand().magazine, "and used no ammo");
        run.run(60.0);
        assert!(run.has_prize(pirate, overdrive), "for good");
    }

    /// Left over the box, a gun is gone after `LUCKY_OFFER`; nobody else can
    /// take it meanwhile.
    #[test]
    fn a_lucky_gun_nobody_takes_is_gone() {
        let mut run = Run::new(2);
        let [payer, other] = run.pirates()[..] else { panic!() };
        let lucky = run.lucky_box(run.pos(payer));
        let kind = new_gun(&run, payer);
        offer(&mut run, lucky, payer, kind);
        let at = run.pos(lucky);
        run.put(other, at);
        run.press(other);
        assert!(!run.has_prize(other, LuckyPrize::Gun(kind)), "not theirs to take");
        assert_eq!(run.lucky(lucky).prize, Some(LuckyPrize::Gun(kind)), "still waiting");

        let far = run.pos(payer) + Vec2::new(200.0, 0.0);
        run.put(other, far);
        run.run(LUCKY_OFFER);
        let state = run.lucky(lucky);
        assert!(state.offer == 0 && state.prize.is_none(), "gone");
        run.press(payer);
        assert!(!run.has_prize(payer, LuckyPrize::Gun(kind)), "too late");
        run.run(LUCKY_COOLDOWN - LUCKY_OFFER);
        assert!(run.lucky(lucky).ready());
    }

    #[test]
    fn a_lucky_box_takes_nothing_from_a_short_haul() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let lucky = run.lucky_box(run.pos(pirate));
        run.set_credits(pirate, LUCKY_PRICE - 1);
        run.press(pirate);
        assert_eq!(run.credits(pirate), LUCKY_PRICE - 1);
        assert!(run.lucky(lucky).ready());
    }

    /// A lucky box out of reach, or behind a nearer fixture, isn't the one E uses.
    #[test]
    fn a_lucky_box_out_of_reach_isnt_used() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let lucky = run.lucky_box(run.pos(pirate) + Vec2::new(KIOSK_REACH + 4.0, 0.0));
        run.set_credits(pirate, 2_000);
        run.press(pirate);
        assert!(run.lucky(lucky).ready());
        assert_eq!(run.credits(pirate), 2_000);
    }

    /// A payer who falls while it rolls loses the prize; it still comes out.
    #[test]
    fn a_prize_is_lost_if_the_payer_fell() {
        let mut run = Run::new(2);
        let [payer, _] = run.pirates()[..] else { panic!("two pirates") };
        let lucky = run.lucky_box(run.pos(payer));
        run.set_credits(payer, 2_000);
        run.press(payer);
        assert_eq!(run.credits(payer), 2_000 - LUCKY_PRICE);
        run.fell(payer);
        run.run(LUCKY_ROLL + 0.1);
        let prize = run.lucky(lucky).prize.expect("it still comes out");
        assert!(!run.has_prize(payer, prize));
        let perks = run.app.world().get::<Perks>(payer).unwrap();
        assert!(perks.0.is_empty());
        assert!(run.app.world().get::<Arsenal>(payer).unwrap().carried().all(|g| !g.boosted));
    }

    /// Survival only: a heist's pirates keep no `Survivor` and there's no status.
    #[test]
    fn a_heist_has_no_survival() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(DT)))
            .add_plugins(GamePlugins)
            .insert_resource(Loadouts([(HOST_ID, Loadout::new(PirateClass::Gunner))].into_iter().collect()))
            .insert_resource(NextSeed(7))
            .insert_resource(Rng::new(7));
        app.finish();
        app.world_mut().trigger(StartSession(NetMode::Solo));
        for _ in 0..30 {
            app.update();
        }
        assert_eq!(state(&app), GameState::Playing);
        let world = app.world_mut();
        assert_eq!(world.query::<&Survivor>().iter(world).count(), 0);
        assert_eq!(world.query::<&SurvivalStatus>().iter(world).count(), 0);
        assert_eq!(world.query::<&LuckyBox>().iter(world).count(), 0);
        assert!(world.query::<&LootKind>().iter(world).count() > 0);
        assert_eq!(world.resource::<Alarm>().level, 0.0);
    }

    /// A Recharge for the run makes the ability's cooldown tick twice as fast.
    #[test]
    fn a_lasting_recharge_doubles_the_cooldowns_pace() {
        let mut run = Run::new(1);
        let pirate = run.pirates()[0];
        let cooldown_after = |run: &mut Run, lasting: bool| {
            let world = run.app.world_mut();
            let mut perks = Perks::default();
            if lasting {
                let (mut health, mut dash, mut arsenal, mut ability) = (Health::new(100.0, 0.0), Dash::default(), Arsenal::new(&[]), Ability::default());
                perks::grant_lasting(PerkKind::Recharge, &mut perks, &mut health, &mut dash, &mut arsenal, &mut ability);
            }
            world.entity_mut(pirate).insert(perks);
            world.get_mut::<Ability>(pirate).unwrap().cooldown = 10.0;
            run.run(1.0);
            run.app.world().get::<Ability>(pirate).unwrap().cooldown
        };
        let plain = cooldown_after(&mut run, false);
        let quick = cooldown_after(&mut run, true);
        assert!((plain - 9.0).abs() < 0.05, "plain {plain}");
        assert!((quick - 8.0).abs() < 0.05, "lasting {quick}");
    }
}
