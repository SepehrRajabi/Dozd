//! `dozd headless`: the game with no window, renderer, input or assets. Time
//! advances a fixed step per frame and frames run back to back, so heists play
//! out far faster than real time. Each run is reproducible from its seed.
//!
//! The pirates are driven by simple built-in bots; this is where a scripted
//! player or a trained policy would plug in.

use std::time::{Duration, Instant, SystemTime};

use bevy::app::AppExit;
use bevy::ecs::schedule::SingleThreadedExecutor;
use bevy::log::{DEFAULT_FILTER, Level, LogPlugin};
use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;

use crate::abilities::{Active, Passive};
use crate::boss::{
    BRUTE_SLAM_RADIUS, BruteLook, BruteState, Keeper, KeeperBeam, KeeperHand, KeeperKind, PRISM_ARC_RANGE, PrismLook, PrismPhase, spawn_keeper,
};
use crate::breach::{Breach, BreachState, GATE_REACH};
use crate::challenge::{ChallengeLog, Rewards};
use crate::class::{Loadout, Loadouts, PirateClass};
use crate::combat::{CrewHit, Health, Team};
use crate::deckgen::{COLS, ROWS};
use crate::enemies::{AiState, Enemy, EnemyLook};
use crate::guns::{Arsenal, GunKind};
use crate::kiosk::KIOSK_REACH;
use crate::mission::{Alarm, Fate, Settlement};
use crate::net::{HOST_ID, NetMode, PlayerInput, StartSession};
use crate::player::{Controls, CrewSize, PirateStatus, Player};
use crate::skills::{SkillPath, SkillRanks};
use crate::room::{DECKS, FlowField, Heist, NextSeed, RoomGrid, TILE};
use crate::survival::{LUCKY_PRICE, LuckyBox, RunMode, SurvivalStatus};
use crate::vault::{VAULT_REACH, Vault};
use crate::{GamePlugins, GameState, Rng};

const USAGE: &str = "usage: dozd headless [--seed N] [--runs N] [--mode heist|survival] [--crew 1-8] [--class gunner|engineer|bulwark|hacker|doctor|mixed] \
                      [--passive NAME] [--active NAME] [--skill PATH=RANK]... [--gun NAME]... [--bot random|idle] [--boss hands|stalker|brute|prism|mixed] [--time SECS] [--hz N] [--csv] [--quiet] [--trace]";
// Column docs: tools/README.md. Keep these headers in sync with that table.
const CSV_HEADER: &str = "class,run,seed,ending,extracted,left_early,dead,still_in,deck,decks,credits,payout,\
                          pool,bonus,bars_silver,bars_gold,bars_platinum,kills,alarm,seconds,pirates,\
                          ch_offered,ch_completed,ch_failed,reward_secs,pirate_kills,\
                          breaches,keepers,keeper_secs,keeper_deaths,\
                          breaches_hands,breaches_stalker,breaches_brute,breaches_prism,\
                          keepers_hands,keepers_stalker,keepers_brute,keepers_prism,\
                          keeper_secs_hands,keeper_secs_stalker,keeper_secs_brute,keeper_secs_prism,\
                          keeper_deaths_hands,keeper_deaths_stalker,keeper_deaths_brute,keeper_deaths_prism";
/// Short names of `KeeperKind::ALL`, in order, for the per-kind columns and
/// `--boss`. Keep in sync with `KeeperKind::ALL` and the CSV header.
const KIND_NAMES: [&str; KINDS] = ["hands", "stalker", "brute", "prism"];
const KINDS: usize = KeeperKind::ALL.len();
/// Per-tick rows: one per pirate and one per enemy, every tick. `kind` tells
/// you which columns apply — `ai_state` is enemy-only, `move_x..dash` are
/// pirate-only, blank on the other kind.
const TRACE_HEADER: &str =
    "tick,run,seed,kind,entity,x,y,team,health,max_health,ai_state,move_x,move_y,aim_x,aim_y,fire,dash";
/// Bots only fight enemies this close.
const ENGAGE: f32 = 140.0;
/// Bots work a deck's vault for at most this many seconds after its gate
/// opens, so a crew pinned down beside it still moves on.
const LOOT_TIME: f32 = 80.0;
/// This long after the gate opens (or after arriving, on a deck whose gate they
/// never got through), bots give up on the lift and make for the pad.
const DECK_TIME: f32 = 200.0;
/// After this long on a deck without getting through the vault's gate, bots
/// leave its vault be and move on.
const BREACH_TIME: f32 = 120.0;
/// Locked in with the keeper, bots circle it about this far out.
const KEEPER_RANGE: f32 = 110.0;
/// A bot this close to a keeper's laser line steps out of it.
const BEAM_CLEAR: f32 = 22.0;
/// After this long without the keeper losing health, bots take it their guns
/// are dry and keep switching until one bites (the pistol never runs out).
const STALL_TIME: f32 = 2.5;
/// Fighting the Vault Brute, bots keep about this far from it, out of its reach.
const BRUTE_RANGE: f32 = 136.0;
/// Closer than this to a Vault Brute, bots back straight off rather than circle.
const BRUTE_TOO_CLOSE: f32 = 86.0;
/// A bot this much past `BRUTE_SLAM_RADIUS` from a raised slam's spot still
/// steps further away.
const SLAM_CLEAR: f32 = 20.0;
/// Fighting the Vault Brute, bots shoot a guard this close before the brute.
const GUARD_THREAT: f32 = 110.0;
/// Fighting the Vault Brute, bots edge away from guards this close.
const GUARD_SPACE: f32 = 45.0;
/// Fighting the Vault Prism, bots keep about this far from it while it's
/// guarded, just out of its arcs, and close in to `PRISM_PUNISH` while it's
/// exposed, taking its arcs to get every gun in range.
const PRISM_RANGE: f32 = PRISM_ARC_RANGE + 25.0;
const PRISM_PUNISH: f32 = 70.0;
/// A bot this much past `PRISM_ARC_RANGE` from a Vault Prism gathering an arc
/// still steps further away.
const ARC_CLEAR: f32 = 15.0;
/// Fighting the Vault Prism while it's guarded, bots only shoot guards at
/// least this far from it, so a miss doesn't fly on into it.
const PRISM_SHADOW: f32 = 40.0;
/// Bots edge away from crewmates this close, so one arc doesn't catch them all.
const CREW_SPACE: f32 = 40.0;
/// Below this share of health a bot makes for the pad for good.
const HURT: f32 = 0.3;
/// The crew taking the last pad out gather within this distance of it before
/// stepping on, so nobody still on the way gets counted as staying behind.
const PAD_GATHER: f32 = 72.0;
/// Chance per bot, in a crew of two or more, to leave early by the pad of one
/// of the upper decks once its vault is done.
const LEAVE_EARLY: f32 = 0.15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BotKind {
    /// Stands still. Guards stay idle, so runs only end on the time limit.
    Idle,
    /// Makes for each deck's vault gate and breaches it with the crew, circles
    /// and shoots the keeper inside, dodging its lasers, then works the vault
    /// (until it's empty or `LOOT_TIME` runs out), then rides the lift down together, or takes the pad on the last deck or when
    /// badly hurt; a few leave early by a pad. Shoots whatever is close and
    /// wanders a little on the way. For smoke tests and benchmarks, not a real
    /// player.
    Random,
}

#[derive(Resource, Clone, Debug)]
pub struct Config {
    /// Seed of the first run; run `i` plays `seed + i`, so any run can be replayed alone.
    pub seed: u32,
    pub runs: u32,
    /// Heists, or survival runs.
    pub mode: RunMode,
    pub crew: u8,
    /// Every bot's class; `None` alternates through them.
    pub class: Option<PirateClass>,
    /// Abilities for the bots whose class has them; the rest keep their defaults.
    pub passive: Option<Passive>,
    pub active: Option<Active>,
    /// Skill ranks for the bots whose class has those paths, e.g. from
    /// `--skill reflect=6`; nobody has any otherwise.
    pub skills: SkillRanks,
    /// Every bot's guns, e.g. from `--gun annihilator --gun pulserifle`, as
    /// many as its slots hold; empty keeps each class's defaults. Headless
    /// keeps no progress, so any gun can be carried, bought or not.
    pub guns: Vec<GunKind>,
    pub bot: BotKind,
    /// Every deck's vault guardian; `None` lets the kinds take turns as usual.
    pub boss: Option<KeeperKind>,
    /// Game seconds before a run is called off.
    pub time_limit: f32,
    /// Simulation steps per game second.
    pub hz: f32,
    /// Print one CSV row per run to stdout instead of the human-readable line.
    pub csv: bool,
    /// Suppress the status banner, per-run line (unless --csv) and summary.
    pub quiet: bool,
    /// Print one row per pirate/enemy per tick to stdout (see TRACE_HEADER).
    pub trace: bool,
}

impl Config {
    pub fn from_args(args: &[String]) -> Result<Self, String> {
        let mut config = Self {
            seed: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos(),
            runs: 1,
            mode: RunMode::Heist,
            crew: 1,
            class: None,
            passive: None,
            active: None,
            skills: SkillRanks::default(),
            guns: Vec::new(),
            bot: BotKind::Random,
            boss: None,
            time_limit: 600.0,
            hz: 60.0,
            csv: false,
            quiet: false,
            trace: false,
        };
        let mut args = args.iter();
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value\n{USAGE}"));
            let bad = |raw: &str| format!("bad value `{raw}` for {flag}\n{USAGE}");
            match flag.as_str() {
                "--seed" => {
                    let raw = value()?;
                    config.seed = raw.parse().map_err(|_| bad(raw))?;
                }
                "--runs" => {
                    let raw = value()?;
                    config.runs = raw.parse().ok().filter(|&n| n > 0).ok_or_else(|| bad(raw))?;
                }
                "--mode" => {
                    let raw = value()?;
                    config.mode = match raw.as_str() {
                        "heist" => RunMode::Heist,
                        "survival" => RunMode::Survival,
                        _ => return Err(bad(raw)),
                    };
                }
                "--crew" => {
                    let raw = value()?;
                    config.crew = raw.parse().ok().filter(|n| (1..=8).contains(n)).ok_or_else(|| bad(raw))?;
                }
                "--class" => {
                    let raw = value()?;
                    config.class = match raw.as_str() {
                        "mixed" => None,
                        _ => Some(PirateClass::parse(raw).ok_or_else(|| bad(raw))?),
                    };
                }
                "--passive" => {
                    let raw = value()?;
                    config.passive = Some(Passive::parse(raw).ok_or_else(|| bad(raw))?);
                }
                "--active" => {
                    let raw = value()?;
                    config.active = Some(Active::parse(raw).ok_or_else(|| bad(raw))?);
                }
                "--skill" => {
                    let raw = value()?;
                    let (path, rank) = raw.split_once('=').ok_or_else(|| bad(raw))?;
                    let path = SkillPath::parse(path).ok_or_else(|| bad(raw))?;
                    let rank: u8 = rank.parse().ok().filter(|&r| r <= path.max_rank()).ok_or_else(|| bad(raw))?;
                    config.skills.set(path, rank);
                }
                "--gun" => {
                    let raw = value()?;
                    let gun = GunKind::ALL.into_iter().find(|g| format!("{g:?}").eq_ignore_ascii_case(raw.trim()));
                    let gun = gun.ok_or_else(|| bad(raw))?;
                    if !config.guns.contains(&gun) {
                        config.guns.push(gun);
                    }
                }
                "--bot" => {
                    let raw = value()?;
                    config.bot = match raw.as_str() {
                        "random" => BotKind::Random,
                        "idle" => BotKind::Idle,
                        _ => return Err(bad(raw)),
                    };
                }
                "--boss" => {
                    let raw = value()?;
                    config.boss = match raw.as_str() {
                        "mixed" => None,
                        name => {
                            let i = KIND_NAMES.iter().position(|&n| n == name).ok_or_else(|| bad(raw))?;
                            Some(KeeperKind::ALL[i])
                        }
                    };
                }
                "--time" => {
                    let raw = value()?;
                    config.time_limit = raw.parse().ok().filter(|&t: &f32| t > 0.0).ok_or_else(|| bad(raw))?;
                }
                "--hz" => {
                    let raw = value()?;
                    config.hz = raw.parse().ok().filter(|&h: &f32| h >= 10.0).ok_or_else(|| bad(raw))?;
                }
                "--csv" => config.csv = true,
                "--quiet" => config.quiet = true,
                "--trace" => config.trace = true,
                _ => return Err(format!("unknown option `{flag}`\n{USAGE}")),
            }
        }
        Ok(config)
    }

    fn run_seed(&self, run: u32) -> u32 {
        self.seed.wrapping_add(run)
    }

    /// Bot `i`'s class and guns (its class's default loadout, or those asked
    /// for), with the abilities asked for where its class has them.
    fn loadouts(&self) -> Loadouts {
        let class = |i: usize| self.class.unwrap_or(PirateClass::ALL[i % PirateClass::ALL.len()]);
        let loadout = |i: usize| {
            let mut loadout = Loadout::new(class(i));
            if let Some(passive) = self.passive.filter(|p| p.class() == loadout.class) {
                loadout.passive = passive;
            }
            if let Some(active) = self.active.filter(|a| a.class() == loadout.class) {
                loadout.set_active(active);
            }
            loadout.skills = self.skills.clone().sanitized(loadout.class);
            if !self.guns.is_empty() {
                loadout.guns = self.guns.clone();
                loadout.guns.truncate(loadout.slots());
            }
            loadout
        };
        Loadouts((0..self.crew as usize).map(|i| (HOST_ID + i as u64, loadout(i))).collect())
    }
}

/// Progress through the batch of runs.
#[derive(Resource, Default)]
struct Batch {
    run: u32,
    ticks: u32,
    kills: u32,
    timed_out: bool,
    started: Option<Instant>,
    total_ticks: u64,
    extracted: u32,
    /// Bars pulled this run from each tier's vault (silver, gold, platinum).
    bars: [u32; 3],
    /// Guards each pirate killed with their own weapons this run (`CrewHit`s
    /// with `killed`), by `Player::owner`.
    pirate_kills: Vec<(u64, u32)>,
    /// Pirate-seconds this run with a challenge's damage reward running.
    reward_secs: f32,
    /// Times this run the crew was let in to a keeper.
    breaches: u32,
    /// Keepers killed this run.
    keepers: u32,
    /// Game seconds this run locked in with a keeper.
    keeper_secs: f32,
    /// Pirates who went down this run while locked in with a keeper.
    keeper_deaths: u32,
    /// The same four, split by the kind of keeper (indexed as `KeeperKind::ALL`).
    kind_breaches: [u32; KINDS],
    kind_keepers: [u32; KINDS],
    kind_secs: [f32; KINDS],
    kind_deaths: [u32; KINDS],
    /// Locked in with a keeper as of the last tick.
    fighting: bool,
    /// The kind of keeper the crew is (or was last) locked in with.
    kind: Option<usize>,
    /// Pirates down as of the last tick.
    down: usize,
    /// Over the whole batch, for the summary.
    total_breaches: u32,
    total_keepers: u32,
    total_kind_breaches: [u32; KINDS],
    total_kind_keepers: [u32; KINDS],
}

/// Where `kind` sits in `KeeperKind::ALL` (and the per-kind columns).
fn kind_index(kind: KeeperKind) -> usize {
    KeeperKind::ALL.iter().position(|&k| k == kind).unwrap_or(0)
}

/// Drives the bots; reseeded every run so a seed replays exactly.
#[derive(Resource, Default)]
struct BotRng(Rng);

#[derive(Component)]
struct Bot {
    heading: Vec2,
    /// Seconds until picking a new heading.
    timer: f32,
    /// Ignoring the goal for this heading, which also shakes loose a stuck bot.
    wander: bool,
    /// The upper deck this bot leaves early on, by the pad, once its vault is done.
    leave_on: Option<u8>,
    /// Badly hurt: making for the pad for good.
    bail: bool,
    /// Which way it circles the keeper: 1 counterclockwise, -1 clockwise.
    orbit: f32,
}

/// A keeper the bots fight from a distance rather than circling close.
#[derive(Clone, Copy)]
struct Kite {
    /// Where it is (or, for a blinking prism, is about to be).
    at: Vec2,
    /// How far out bots circle it.
    range: f32,
    /// Closer than this, bots back straight off rather than circle.
    too_close: f32,
    /// Where a blow is about to land and how far from it bots step away.
    danger: Option<(Vec2, f32)>,
    /// Shooting it now would do nothing or come back, so bots hold fire.
    guarded: bool,
}

/// Paths across the deck being played, rebuilt whenever its grid changes (a new
/// deck, or its vault gate opening).
#[derive(Default)]
struct Nav {
    /// In survival: each lucky box, and paths to it.
    boxes: Vec<(Vec2, FlowField)>,
    /// The heist's `(seed, deck)` these timers are for.
    deck: Option<(u32, u8)>,
    vault: Option<(Vec2, FlowField)>,
    /// Just outside the vault's gate.
    gate: Option<(Vec2, FlowField)>,
    lift: Option<Spot>,
    pad: Option<Spot>,
    /// Game seconds on this deck.
    since: f32,
    /// Game seconds since the vault's gate opened.
    open_for: Option<f32>,
    /// The keeper's health last tick, and seconds since it last went down.
    keeper_hp: Option<f32>,
    stalled: f32,
}

/// An area to stand on (the lift or the pad): paths to its tiles, and its middle.
struct Spot {
    tile: char,
    center: Vec2,
    field: FlowField,
}

impl Spot {
    fn find(grid: &RoomGrid, tile: char) -> Option<Self> {
        let tiles: Vec<_> = (0..ROWS)
            .flat_map(|r| (0..COLS).map(move |c| (c, r)))
            .filter(|&(c, r)| grid.tile_at(grid.tile_center(c, r)) == Some(tile))
            .collect();
        if tiles.is_empty() {
            return None;
        }
        let sum: Vec2 = tiles.iter().map(|&(c, r)| grid.tile_center(c, r)).sum();
        let center = sum / tiles.len() as f32;
        Some(Self { tile, center, field: FlowField::toward(grid, tiles) })
    }

    /// Movement toward the middle of the area; zero once there.
    fn steer(&self, grid: &RoomGrid, pos: Vec2) -> Vec2 {
        // Where the game checks whether a pirate is standing on a tile.
        let feet = pos + Vec2::new(0.0, -4.0);
        let off = self.center - pos;
        if grid.tile_at(feet) != Some(self.tile) {
            self.field.step(grid, pos).unwrap_or(off.normalize_or_zero())
        } else if off.length() > 6.0 {
            off.normalize()
        } else {
            Vec2::ZERO
        }
    }
}

pub fn run(config: Config) {
    let has_data_output = config.csv || config.trace;
    if config.quiet && !has_data_output {
        eprintln!(
            "warning: --quiet with no other output method (e.g. --csv or --trace) specified; this run will produce no output"
        );
    }
    if config.trace && config.runs > 1 {
        eprintln!(
            "warning: --trace with --runs {} will print a row per pirate/enemy per tick for every run; \
             expect a lot of output (consider --runs 1)",
            config.runs
        );
    }

    let step = Duration::from_secs_f32(1.0 / config.hz);
    // With --csv/--trace, stdout is pure data (for piping/redirecting); status goes to stderr instead.
    let banner = format!(
        "headless: {} {} run(s) from seed {}, crew {} ({}), {:?} bots, {} Hz, limit {}s",
        config.runs,
        config.mode.name().to_lowercase(),
        config.seed,
        config.crew,
        config.class.map_or("mixed", PirateClass::name),
        config.bot,
        config.hz,
        config.time_limit
    );
    if !config.quiet {
        if has_data_output {
            eprintln!("{banner}");
        } else {
            println!("{banner}");
        }
    }
    if config.csv {
        println!("{CSV_HEADER}");
    }
    if config.trace {
        println!("{TRACE_HEADER}");
    }

    let mut app = App::new();
    app.add_plugins((
        // The default runner loops as fast as it can, with no frame pacing.
        MinimalPlugins,
        StatesPlugin,
        LogPlugin {
            level: Level::WARN,
            // Bevy's own filter (which ends in a comma), plus quiet from the systems headless never
            // runs (the menu's, the lobby's): a long batch outlives their change
            // ticks, and Bevy says so for each of them, harmlessly.
            filter: format!("{DEFAULT_FILTER}bevy_ecs::system::system=error"),
            ..default()
        },
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(step))
    .add_plugins(GamePlugins)
    .insert_resource(CrewSize(config.crew))
    .insert_resource(config.loadouts())
    .insert_resource(config.mode)
    .insert_resource(config)
    .init_resource::<Batch>()
    .init_resource::<BotRng>()
    .add_observer(count_kills)
    .add_systems(Startup, start_batch)
    .add_systems(PreUpdate, (force_boss, drive_bots).chain().run_if(in_state(GameState::Playing)))
    .add_systems(Update, (tally_challenges, tally_breaches).run_if(in_state(GameState::Playing)))
    .add_systems(Last, next_run);

    // One small world gains nothing from spreading systems over threads; the
    // hand-off costs more than the work. Run several processes to use more cores.
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
    app.run();
}

fn start_batch(mut commands: Commands, config: Res<Config>, mut batch: ResMut<Batch>) {
    batch.started = Some(Instant::now());
    begin_run(&mut commands, &config, 0);
    commands.trigger(StartSession(NetMode::Solo));
}

/// Seeds everything random before `OnEnter(Playing)` builds the heist.
fn begin_run(commands: &mut Commands, config: &Config, run: u32) {
    let seed = config.run_seed(run);
    commands.insert_resource(NextSeed(seed));
    commands.insert_resource(Rng::new(seed));
    commands.insert_resource(BotRng(Rng::new(seed ^ 0xB07B_07B0)));
}

fn count_kills(remove: On<Remove<Enemy>>, health: Query<&Health>, mut batch: ResMut<Batch>) {
    // Guards also go when a deck or run is cleared; only count the dead ones.
    if health.get(remove.entity).is_ok_and(Health::is_dead) {
        batch.kills += 1;
    }
}

/// Counts each pirate's own kills and the time damage rewards run, for the
/// challenge columns.
fn tally_challenges(time: Res<Time>, mut hits: MessageReader<CrewHit>, mut batch: ResMut<Batch>, players: Query<&Rewards>) {
    for hit in hits.read().filter(|h| h.killed) {
        match batch.pirate_kills.iter_mut().find(|(owner, _)| *owner == hit.owner) {
            Some((_, kills)) => *kills += 1,
            None => batch.pirate_kills.push((hit.owner, 1)),
        }
    }
    let boosted = players.iter().filter(|r| r.damage() > 1.0).count();
    batch.reward_secs += boosted as f32 * time.delta_secs();
}

/// Counts the breaches, keepers killed, time locked in and pirates lost there,
/// for the keeper columns.
fn tally_breaches(
    time: Res<Time>,
    mut batch: ResMut<Batch>,
    breaches: Query<&Breach>,
    players: Query<&Health, With<Player>>,
    keepers: Query<&Keeper>,
) {
    let fighting = breaches.iter().any(|b| b.state == BreachState::Fight);
    let down = players.iter().filter(|h| h.is_dead()).count();
    if fighting && !batch.fighting {
        batch.breaches += 1;
        // One keeper per deck; its body goes once it falls, so remember its kind.
        batch.kind = keepers.iter().next().map(|k| kind_index(k.kind));
        if let Some(k) = batch.kind {
            batch.kind_breaches[k] += 1;
        }
    }
    let kind = batch.kind;
    // The keeper going down is what opens the gate; a wipe leaves it locked.
    if batch.fighting && !fighting && breaches.iter().any(Breach::is_open) {
        batch.keepers += 1;
        if let Some(k) = kind {
            batch.kind_keepers[k] += 1;
        }
    }
    if batch.fighting || fighting {
        let lost = down.saturating_sub(batch.down) as u32;
        batch.keeper_deaths += lost;
        if let Some(k) = kind {
            batch.kind_deaths[k] += lost;
        }
    }
    if fighting {
        batch.keeper_secs += time.delta_secs();
        if let Some(k) = kind {
            batch.kind_secs[k] += time.delta_secs();
        }
    }
    batch.fighting = fighting;
    batch.down = down;
}

/// With `--boss`, swaps each deck's sleeping guardian for one of the kind asked
/// for, at the same spot, before anyone gets near it.
fn force_boss(
    mut commands: Commands,
    config: Res<Config>,
    heist: Res<Heist>,
    keepers: Query<(Entity, &Keeper, &Transform)>,
    hands: Query<Entity, With<KeeperHand>>,
) {
    let Some(kind) = config.boss else { return };
    for (entity, keeper, transform) in &keepers {
        if keeper.kind == kind || keeper.awake {
            continue;
        }
        commands.entity(entity).despawn();
        // Only the vault keeper has hands, and there's one guardian per deck.
        for hand in &hands {
            commands.entity(hand).despawn();
        }
        spawn_keeper(&mut commands, transform.translation.truncate(), heist.deck, kind);
    }
}

fn drive_bots(
    mut commands: Commands,
    time: Res<Time>,
    config: Res<Config>,
    mut batch: ResMut<Batch>,
    mut rng: ResMut<BotRng>,
    mut pirates: Query<(Entity, &Player, &Transform, &Health, &Arsenal, &mut Controls, Option<&mut Bot>)>,
    enemies: Query<(Entity, &Transform, &Health, &Team, &EnemyLook), With<Enemy>>,
    lucky: Query<(&LuckyBox, &Transform)>,
    grid: Option<Res<RoomGrid>>,
    heist: Res<Heist>,
    vaults: Query<&Vault>,
    breaches: Query<&Breach>,
    keepers: Query<(&Transform, &Health, &Keeper, Option<&BruteLook>, Option<&PrismLook>)>,
    beams: Query<&KeeperBeam>,
    mut nav: Local<Nav>,
) {
    for vault in &vaults {
        batch.bars[vault.tier as usize] = vault.total - vault.bars;
    }

    if config.trace {
        for (entity, transform, health, team, look) in &enemies {
            trace_row(TraceRow {
                tick: batch.ticks,
                run: batch.run,
                seed: config.run_seed(batch.run),
                kind: "enemy",
                entity: entity.index().index(),
                pos: transform.translation.truncate(),
                team: *team,
                health,
                ai_state: Some(look.state),
                input: None,
            });
        }
    }

    if config.bot == BotKind::Idle {
        return;
    }
    let Some(grid) = grid else { return };
    let dt = time.delta_secs();
    let breach = breaches.iter().next();
    let toward = |p: Vec2| grid.tile_of(p).map(|tile| (p, FlowField::toward(&grid, vec![tile])));
    let deck = Some((heist.seed, heist.deck));
    let new_deck = nav.deck != deck;
    if new_deck {
        *nav = Nav { deck, ..default() };
    }
    // The gate opening changes the grid too: the vault only becomes reachable then.
    if new_deck || grid.is_changed() {
        nav.vault = grid.vault.and_then(toward);
        nav.lift = Spot::find(&grid, 'L');
        nav.pad = Spot::find(&grid, '=');
        nav.gate = None;
    }
    if new_deck || nav.boxes.len() != lucky.iter().count() {
        nav.boxes = lucky.iter().filter_map(|(_, t)| toward(t.translation.truncate())).collect();
    }
    let survival = config.mode == RunMode::Survival;
    if nav.gate.is_none() {
        nav.gate = breach.and_then(|b| toward(b.outside));
    }
    nav.since += dt;
    // A deck without a gate (or before one is in place) plays as if it were open.
    let state = breach.map_or(BreachState::Open, |b| b.state.clone());
    if state == BreachState::Open {
        nav.open_for = Some(nav.open_for.map_or(0.0, |t| t + dt));
    }
    let fighting = state == BreachState::Fight;
    // Heads for the gate (or waits there for the crew's answer) until they're let in.
    let breaching = matches!(state, BreachState::Sealed | BreachState::Vote { .. }) && nav.since < BREACH_TIME;
    // The whole crew stops looting at once, so they all make for the lift together.
    let looting = vaults.iter().any(|v| v.bars > 0) && nav.open_for.is_some_and(|t| t < LOOT_TIME);
    let give_up_lift = nav.open_for.unwrap_or(nav.since) >= DECK_TIME;
    let keeper = keepers.iter().find(|(_, h, ..)| !h.is_dead());
    // Against the Vault Brute or the Vault Prism, the crew keeps its distance.
    let kite = keeper.and_then(|(t, _, k, brute, prism)| {
        let at = t.translation.truncate();
        match k.kind {
            // Where it is, and where a raised slam will land.
            KeeperKind::Brute => Some(Kite {
                at,
                range: BRUTE_RANGE,
                too_close: BRUTE_TOO_CLOSE,
                danger: brute
                    .filter(|l| matches!(l.state, BruteState::WindUp { .. }))
                    .map(|l| (l.at, BRUTE_SLAM_RADIUS + SLAM_CLEAR)),
                // Hardened, it shrugs off every shot: they go at its guards.
                guarded: brute.is_some_and(|l| l.state == BruteState::Harden),
            }),
            // Where it is (or is blinking to), the reach of an arc it's
            // gathering, and whether shooting it now would do nothing or come
            // back. A coming shift counts too, so shots in flight don't bounce.
            KeeperKind::Prism => prism.map(|l| {
                let at = l.warp.unwrap_or(at);
                let guarded = |p: PrismPhase| p.negates() || p.reflects();
                let guarded = guarded(l.phase) || guarded(l.next);
                Kite {
                    at,
                    range: if guarded { PRISM_RANGE } else { PRISM_PUNISH },
                    too_close: if guarded { PRISM_ARC_RANGE } else { PRISM_PUNISH * 0.6 },
                    danger: (guarded && l.charging).then_some((at, PRISM_ARC_RANGE + ARC_CLEAR)),
                    guarded,
                }
            }),
            _ => None,
        }
    });
    let guards: Vec<Vec2> = enemies
        .iter()
        .filter(|(_, _, h, team, _)| **team == Team::Enemy && !h.is_dead())
        .map(|(_, t, ..)| t.translation.truncate())
        .collect();
    // Guards near the brute or prism are what the crew is shooting, not a sign
    // their guns are dry; nor is a prism nobody is meant to be shooting.
    let busy = kite.is_some_and(|k| k.guarded || guards.iter().any(|g| g.distance(k.at) <= ENGAGE * 2.0));
    let crew: Vec<Vec2> = pirates
        .iter()
        .filter(|(_, player, _, health, ..)| player.status == PirateStatus::Active && !health.is_dead())
        .map(|(_, _, t, ..)| t.translation.truncate())
        .collect();
    if let Some((_, hp, ..)) = keeper {
        nav.stalled = if nav.keeper_hp.is_none_or(|old| hp.current < old) {
            0.0
        } else if busy {
            nav.stalled
        } else {
            nav.stalled + dt
        };
        nav.keeper_hp = Some(hp.current);
    }
    let stalled = fighting && nav.stalled >= STALL_TIME;
    let keeper = keeper.map(|(t, ..)| t.translation.truncate());
    // Whether everyone meaning to leave together is at the pad (or has given up waiting).
    let gathered = give_up_lift
        || nav.pad.as_ref().is_none_or(|pad| {
            pirates.iter().all(|(_, player, transform, health, _, _, bot)| {
                let leaving_alone = bot.is_some_and(|b| b.bail || b.leave_on == Some(heist.deck));
                player.status != PirateStatus::Active
                    || health.is_dead()
                    || leaving_alone
                    || transform.translation.truncate().distance(pad.center) <= PAD_GATHER
            })
        });

    let rng = &mut rng.0;
    for (entity, player, transform, health, arsenal, mut controls, bot) in &mut pirates {
        let Some(mut bot) = bot else {
            // From the run's seed and the pirate's slot alone, so it replays exactly.
            let mut roll = Rng::new(config.run_seed(batch.run) ^ (player.slot as u32 + 1).wrapping_mul(0x5EED_1EAF));
            let leave_on = (config.crew > 1 && roll.unit() < LEAVE_EARLY)
                .then(|| ((roll.unit() * (DECKS - 1) as f32) as u8).min(DECKS - 2));
            let orbit = if player.slot % 2 == 0 { 1.0 } else { -1.0 };
            let bot = Bot { heading: Vec2::ZERO, timer: 0.0, wander: false, leave_on, bail: false, orbit };
            commands.entity(entity).insert(bot);
            continue;
        };
        let pos = transform.translation.truncate();
        let input = 'input: {
            if player.status != PirateStatus::Active || health.is_dead() {
                break 'input PlayerInput { aim: pos, ..default() };
            }
            bot.timer -= dt;
            if bot.timer <= 0.0 {
                bot.timer = 0.4 + rng.unit() * 1.1;
                bot.heading = if rng.unit() < 0.2 {
                    Vec2::ZERO
                } else {
                    Vec2::from_angle(rng.unit() * std::f32::consts::TAU)
                };
                bot.wander = rng.unit() < 0.1;
                if rng.unit() < 0.25 {
                    bot.orbit = -bot.orbit;
                }
            }
            // In survival there's nowhere to bail to.
            bot.bail |= !survival && health.current < health.max * HURT;

            let nearest = guards
                .iter()
                .copied()
                .filter(|e| e.distance(pos) <= ENGAGE)
                .min_by(|a, b| a.distance(pos).total_cmp(&b.distance(pos)));
            // Locked in, the keeper is the target from anywhere in its room.
            let target = if fighting { keeper.or(nearest) } else { nearest };

            if let Some(kite) = kite.filter(|_| fighting) {
                // Kites the brute or prism: circles well out of its reach,
                // backs off when it gets close, steps out of a raised slam or
                // a gathering arc, keeps clear of guards and crewmates, and
                // shoots its guards first when they come near.
                let b = kite.at;
                let out = (pos - b).normalize_or(Vec2::X);
                let dist = pos.distance(b);
                let mut movement = if dist < kite.too_close {
                    out
                } else {
                    let radial = ((kite.range - dist) / 40.0).clamp(-1.0, 1.0);
                    (out * radial + out.perp() * bot.orbit).normalize_or_zero()
                };
                for g in guards.iter().filter(|g| g.distance(pos) < GUARD_SPACE) {
                    movement += (pos - *g).normalize_or_zero() * 0.5;
                }
                if kite.guarded || kite.danger.is_some() {
                    for c in crew.iter().filter(|c| c.distance(pos) < CREW_SPACE) {
                        movement += (pos - *c).normalize_or_zero() * 0.5;
                    }
                }
                let mut dodging = false;
                if let Some((at, _)) = kite.danger.filter(|(at, reach)| at.distance(pos) < *reach) {
                    movement = (pos - at).normalize_or(out);
                    dodging = true;
                }
                let mut movement = movement.normalize_or_zero();
                // Blocked (backed into a wall or corner): slide whichever open
                // way gains the most room from the keeper and its blow.
                if movement != Vec2::ZERO && grid.is_solid_at(pos + movement * TILE) {
                    let room = |d: Vec2| {
                        let to = pos + d * TILE;
                        to.distance(b) + kite.danger.map_or(0.0, |(at, _)| to.distance(at))
                    };
                    let open = (0..16)
                        .map(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0))
                        .filter(|&d| !grid.is_solid_at(pos + d * TILE))
                        .max_by(|&x, &y| room(x).total_cmp(&room(y)));
                    movement = open.unwrap_or(movement);
                    // Circling into a wall: circle the other way from now on.
                    if !dodging && dist >= kite.too_close {
                        bot.orbit = -bot.orbit;
                    }
                }
                dodging |= dist < kite.too_close;
                // While it's guarded (a hardened brute), any guard in reach will do.
                let guard = nearest.filter(|g| kite.guarded || g.distance(pos) <= GUARD_THREAT);
                // A guarded prism or hardened brute isn't shot at all; its guards only well clear of it.
                let guard = guard.filter(|g| !kite.guarded || g.distance(b) >= PRISM_SHADOW);
                let fire = guard.is_some() || !kite.guarded;
                let aim = guard.unwrap_or(b);
                break 'input PlayerInput {
                    movement,
                    aim,
                    fire,
                    fire_pressed: fire,
                    dash: movement != Vec2::ZERO && rng.unit() < if dodging { 0.08 } else { 0.01 },
                    reload: rng.unit() < 0.002,
                    slot: (rng.unit() < if stalled { 0.02 } else { 0.004 }).then(|| (rng.unit() * 4.0) as u8 % 4),
                    cycle: 0,
                    interact: false,
                    interact_held: false,
                    ability: rng.unit() < 0.02,
                    accept: true,
                    decline: false,
                    restart: false,
                };
            }
            if fighting {
                // Circles the keeper at range, stepping out of any laser line.
                let mut movement = keeper.map_or(Vec2::ZERO, |k| {
                    let out = (pos - k).normalize_or(Vec2::X);
                    let radial = ((KEEPER_RANGE - pos.distance(k)) / 40.0).clamp(-1.0, 1.0);
                    (out * radial + out.perp() * bot.orbit).normalize_or_zero()
                });
                let mut dodging = false;
                for beam in &beams {
                    let rel = pos - beam.from;
                    let along = rel.dot(beam.dir);
                    let across = beam.dir.perp().dot(rel);
                    if (0.0..=beam.length + BEAM_CLEAR).contains(&along) && across.abs() < BEAM_CLEAR {
                        movement = beam.dir.perp() * if across < 0.0 { -1.0 } else { 1.0 };
                        dodging |= beam.firing || BEAM_CLEAR - across.abs() > 8.0;
                    }
                }
                // Up against a wall: circle the other way.
                if !dodging && grid.is_solid_at(pos + movement * TILE) {
                    bot.orbit = -bot.orbit;
                }
                let aim = target.unwrap_or(pos + bot.heading * 40.0);
                break 'input PlayerInput {
                    movement,
                    aim,
                    fire: target.is_some(),
                    fire_pressed: target.is_some(),
                    dash: movement != Vec2::ZERO && rng.unit() < if dodging { 0.08 } else { 0.01 },
                    reload: rng.unit() < 0.002,
                    slot: (rng.unit() < if stalled { 0.02 } else { 0.004 }).then(|| (rng.unit() * 4.0) as u8 % 4),
                    cycle: 0,
                    interact: false,
                    interact_held: false,
                    ability: target.is_some() && rng.unit() < 0.02,
                    accept: true,
                    decline: false,
                    restart: false,
                };
            }
            let to_vault = |(v, field): &(Vec2, FlowField)| {
                if v.distance(pos) <= VAULT_REACH * 0.6 {
                    Vec2::ZERO
                } else {
                    field.step(&grid, pos).unwrap_or((*v - pos).normalize_or_zero())
                }
            };
            let pad = nav.pad.as_ref();
            let lift = nav.lift.as_ref().filter(|_| !give_up_lift);
            let to_gate = |(g, field): &(Vec2, FlowField)| {
                if g.distance(pos) <= GATE_REACH * 0.4 {
                    Vec2::ZERO
                } else {
                    field.step(&grid, pos).unwrap_or((*g - pos).normalize_or_zero())
                }
            };
            // In survival: back to a lucky box holding a gun it rolled them,
            // to take it (E is always held), or off to a ready one with the
            // credits for a roll; otherwise the rounds come to them.
            let box_at = |at: Vec2| lucky.iter().find(|(_, t)| t.translation.truncate().distance(at) < 1.0).map(|(b, _)| *b);
            let wanted = |(at, _): &&(Vec2, FlowField)| {
                box_at(*at).is_some_and(|b| b.waiting_for(player.owner).is_some() || (b.ready() && player.credits >= LUCKY_PRICE))
            };
            let lucky_box = nav.boxes.iter().filter(wanted).min_by(|a, b| a.0.distance(pos).total_cmp(&b.0.distance(pos)));
            let goal = if survival {
                lucky_box.map(|(at, field)| {
                    if at.distance(pos) <= KIOSK_REACH * 0.5 { Vec2::ZERO } else { field.step(&grid, pos).unwrap_or((*at - pos).normalize_or_zero()) }
                })
            } else if bot.bail {
                pad.map(|p| p.steer(&grid, pos))
            } else if breaching {
                nav.gate.as_ref().map(to_gate)
            } else if looting {
                nav.vault.as_ref().map(to_vault)
            } else if bot.leave_on == Some(heist.deck) {
                pad.map(|p| p.steer(&grid, pos))
            } else if let Some(lift) = lift {
                Some(lift.steer(&grid, pos))
            } else {
                pad.map(|p| {
                    let step = p.steer(&grid, pos);
                    // Waits at the edge for the rest of the crew.
                    let feet = pos + Vec2::new(0.0, -4.0);
                    let stepping_on = grid.tile_at(feet) != Some('=') && grid.tile_at(feet + step * TILE) == Some('=');
                    if stepping_on && !gathered { Vec2::ZERO } else { step }
                })
            };
            // Fights on the move; only wanders while on the way, never off the lift or pad.
            let movement = match goal {
                Some(step) if step == Vec2::ZERO || !bot.wander || target.is_some() => step,
                _ => bot.heading,
            };
            let aim = target.unwrap_or(pos + bot.heading * 40.0);
            // In survival, a gun in hand with nothing left to load is swapped
            // for the next: there's no getting out to wait for ammo.
            let gun = arsenal.in_hand();
            let dry = survival && gun.ammo == 0 && gun.spare == Some(0);
            let next = (arsenal.current() + 1) % arsenal.carried().count().max(1);
            PlayerInput {
                movement,
                aim,
                fire: target.is_some(),
                fire_pressed: target.is_some(),
                // Never off the lift or pad: dashing standing still goes toward the aim.
                dash: movement != Vec2::ZERO && rng.unit() < 0.01,
                reload: rng.unit() < 0.002,
                slot: if dry { Some(next as u8) } else { (rng.unit() < 0.004).then(|| (rng.unit() * 4.0) as u8 % 4) },
                cycle: 0,
                interact: true,
                interact_held: true,
                // Engineers drop a sentry now and then mid-fight.
                ability: target.is_some() && rng.unit() < 0.01,
                // Always up for breaching the vault with the crew.
                accept: true,
                decline: false,
                restart: false,
            }
        };
        if config.trace {
            trace_row(TraceRow {
                tick: batch.ticks,
                run: batch.run,
                seed: config.run_seed(batch.run),
                kind: "player",
                entity: entity.index().index(),
                pos,
                team: Team::Player,
                health,
                ai_state: None,
                input: Some(&input),
            });
        }
        controls.apply(&input);
    }
}

/// One row of `--trace` output: a pirate or enemy's state/action on one tick.
struct TraceRow<'a> {
    tick: u32,
    run: u32,
    seed: u32,
    kind: &'static str,
    entity: u32,
    pos: Vec2,
    team: Team,
    health: &'a Health,
    ai_state: Option<AiState>,
    input: Option<&'a PlayerInput>,
}

fn trace_row(row: TraceRow) {
    let ai_state = row.ai_state.map_or(String::new(), |s| format!("{s:?}"));
    let (move_x, move_y, aim_x, aim_y, fire, dash) = row.input.map_or(
        (String::new(), String::new(), String::new(), String::new(), String::new(), String::new()),
        |i| {
            (
                i.movement.x.to_string(),
                i.movement.y.to_string(),
                i.aim.x.to_string(),
                i.aim.y.to_string(),
                i.fire.to_string(),
                i.dash.to_string(),
            )
        },
    );
    println!(
        "{},{},{},{},{},{},{},{:?},{},{},{ai_state},{move_x},{move_y},{aim_x},{aim_y},{fire},{dash}",
        row.tick,
        row.run + 1,
        row.seed,
        row.kind,
        row.entity,
        row.pos.x,
        row.pos.y,
        row.team,
        row.health.current,
        row.health.max,
    );
}

/// Ends each run (by the rules, or on the time limit), reports it and starts the next.
fn next_run(
    mut commands: Commands,
    config: Res<Config>,
    mut batch: ResMut<Batch>,
    state: Res<State<GameState>>,
    mut next_state: ResMut<NextState<GameState>>,
    alarm: Res<Alarm>,
    settlement: Res<Settlement>,
    challenges: Res<ChallengeLog>,
    players: Query<(&Player, &Health, &Arsenal)>,
    survival: Query<&SurvivalStatus>,
    mut exit: MessageWriter<AppExit>,
) {
    match state.get() {
        GameState::Menu | GameState::Lobby => return,
        GameState::Playing => {
            batch.ticks += 1;
            if batch.ticks as f32 / config.hz >= config.time_limit {
                batch.timed_out = true;
                next_state.set(GameState::Over);
            }
            return;
        }
        GameState::Over => {}
    }

    let (mut extracted, mut left, mut dead, mut active) = (0, 0, 0, 0);
    let (mut haul, mut paid, mut deck) = (0, 0, 0);
    let mut crew: Vec<_> = players.iter().collect();
    crew.sort_by_key(|(p, ..)| p.slot);
    let mut pirates = Vec::new();
    let mut pirate_kills = Vec::new();
    // Lucky boxes' guns carried at the end, in survival.
    let mut boosted = Vec::new();
    for (player, health, arsenal) in crew {
        boosted.extend(arsenal.carried().filter(|g| g.boosted).map(|g| g.name()));
        // Settlement (`Fate`) doesn't tell the dead from those still in when time ran out.
        let fate = match Fate::of(player) {
            Fate::Finished => 'F',
            Fate::LeftEarly => 'E',
            Fate::Lost if health.is_dead() => 'D',
            Fate::Lost => 'I',
        };
        match fate {
            'F' => extracted += 1,
            'E' => left += 1,
            'D' => dead += 1,
            _ => active += 1,
        }
        pirates.push(format!("{fate}{}:{}:{}", player.deck + 1, player.credits, player.payout));
        let own = batch.pirate_kills.iter().find(|(o, _)| *o == player.owner).map_or(0, |(_, k)| *k);
        pirate_kills.push(own.to_string());
        haul += player.credits;
        paid += player.payout;
        deck = deck.max(player.deck);
    }
    let pirates = pirates.join(";");
    let pirate_kills = pirate_kills.join(";");
    let (ch_offered, ch_completed, ch_failed) = (challenges.offered, challenges.completed, challenges.failed);
    let reward_secs = batch.reward_secs;
    let (breaches, keepers, keeper_secs, keeper_deaths) =
        (batch.breaches, batch.keepers, batch.keeper_secs, batch.keeper_deaths);
    let mut outcome = Vec::new();
    for (count, label) in [(extracted, "extracted"), (left, "left early"), (dead, "dead"), (active, "still in")] {
        if count > 0 {
            outcome.push(format!("{count} {label}"));
        }
    }
    let ending = if batch.timed_out { "TIMEOUT" } else { "OVER" };
    // The rounds a survival run got through, and its MK II guns.
    let rounds = survival.iter().next().map_or(String::new(), |s| {
        let guns = if boosted.is_empty() { String::new() } else { format!(" ({})", boosted.join(", ")) };
        format!("rounds {} survived, {} MK II{guns}  ", s.survived, boosted.len())
    });
    let seconds = batch.ticks as f32 / config.hz;
    let [silver, gold, platinum] = batch.bars;
    let join = |values: [String; KINDS]| values.join(",");
    let per_kind = [
        join(batch.kind_breaches.map(|n| n.to_string())),
        join(batch.kind_keepers.map(|n| n.to_string())),
        join(batch.kind_secs.map(|t| format!("{t:.1}"))),
        join(batch.kind_deaths.map(|n| n.to_string())),
    ]
    .join(",");
    if config.csv {
        println!(
            "{},{},{},{ending},{extracted},{left},{dead},{active},{},{DECKS},{haul},{paid},{},{},\
             {silver},{gold},{platinum},{},{:.1},{seconds:.1},{pirates},\
             {ch_offered},{ch_completed},{ch_failed},{reward_secs:.1},{pirate_kills},\
             {breaches},{keepers},{keeper_secs:.1},{keeper_deaths},{per_kind}",
            config.class.map_or("mixed", PirateClass::name),
            batch.run + 1,
            config.run_seed(batch.run),
            deck + 1,
            settlement.pool,
            settlement.bonus,
            batch.kills,
            alarm.level,
        );
    } else if !config.quiet {
        let line = format!(
            "run {:>3}  seed {:>10}  {ending:<7}  {:<34}  deck {}/{DECKS}  bars {silver}/{gold}/{platinum}  \
             carried {haul:>5} cr  paid {paid:>5} cr  kills {:>2} ({pirate_kills})  alarm {:.1}  \
             challenges {ch_completed}/{ch_offered} done, {ch_failed} failed, boost {reward_secs:.0}s  \
             keepers {keepers}/{breaches} in {keeper_secs:.0}s, {keeper_deaths} lost  {rounds}{seconds:>6.1}s",
            batch.run + 1,
            config.run_seed(batch.run),
            outcome.join(", "),
            deck + 1,
            batch.kills,
            alarm.level,
        );
        // --trace already owns stdout as a data stream (no --csv to carry this instead).
        if config.trace {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    }

    batch.total_ticks += batch.ticks as u64;
    batch.extracted += (extracted > 0) as u32;
    batch.bars = [0; 3];
    batch.pirate_kills.clear();
    batch.reward_secs = 0.0;
    batch.total_breaches += breaches;
    batch.total_keepers += keepers;
    for k in 0..KIND_NAMES.len() {
        batch.total_kind_breaches[k] += batch.kind_breaches[k];
        batch.total_kind_keepers[k] += batch.kind_keepers[k];
    }
    batch.kind_breaches = [0; KINDS];
    batch.kind_keepers = [0; KINDS];
    batch.kind_secs = [0.0; KINDS];
    batch.kind_deaths = [0; KINDS];
    batch.kind = None;
    batch.breaches = 0;
    batch.keepers = 0;
    batch.keeper_secs = 0.0;
    batch.keeper_deaths = 0;
    batch.fighting = false;
    batch.down = 0;
    batch.run += 1;
    batch.ticks = 0;
    batch.kills = 0;
    batch.timed_out = false;

    if batch.run < config.runs {
        begin_run(&mut commands, &config, batch.run);
        next_state.set(GameState::Playing);
        return;
    }

    let wall = batch.started.map_or(0.0, |s| s.elapsed().as_secs_f64());
    let game = batch.total_ticks as f64 / config.hz as f64;
    let summary = format!(
        "done: {} run(s), {} with the crew out, {} keeper(s) killed in {} breach(es) ({}); \
         {:.0}s of game in {:.2}s ({:.0}x real time, {:.0} ticks/s)",
        config.runs,
        batch.extracted,
        batch.total_keepers,
        batch.total_breaches,
        KIND_NAMES
            .iter()
            .enumerate()
            .map(|(k, name)| format!("{name} {}/{}", batch.total_kind_keepers[k], batch.total_kind_breaches[k]))
            .collect::<Vec<_>>()
            .join(", "),
        game,
        wall,
        game / wall.max(1e-9),
        batch.total_ticks as f64 / wall.max(1e-9),
    );
    if !config.quiet {
        if config.csv || config.trace {
            eprintln!("{summary}");
        } else {
            println!("{summary}");
        }
    }
    exit.write(AppExit::Success);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[String]) -> Result<Config, String> {
        Config::from_args(args)
    }

    fn args(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn the_mode_option_picks_heist_or_survival() {
        assert_eq!(parse(&[]).unwrap().mode, RunMode::Heist);
        assert_eq!(parse(&args(&["--mode", "survival"])).unwrap().mode, RunMode::Survival);
        assert_eq!(parse(&args(&["--mode", "heist"])).unwrap().mode, RunMode::Heist);
        assert!(parse(&args(&["--mode", "horde"])).is_err());
        assert!(parse(&args(&["--mode"])).is_err());
    }

    #[test]
    fn gun_options_replace_every_bots_guns() {
        let picked = [GunKind::Annihilator, GunKind::PulseRifle];
        let config = parse(&args(&["--crew", "2", "--class", "gunner", "--gun", "Annihilator", "--gun", "pulserifle", "--gun", "annihilator"])).unwrap();
        assert_eq!(config.guns, picked, "case-insensitive, no repeats");
        for loadout in config.loadouts().0.values() {
            assert_eq!(loadout.guns, picked);
        }
        // No more than a bot's slots hold.
        let every: Vec<String> = GunKind::ALL.iter().flat_map(|g| ["--gun".to_string(), format!("{g:?}")]).collect();
        for loadout in parse(&every).unwrap().loadouts().0.values() {
            assert_eq!(loadout.guns.len(), loadout.slots());
        }
        assert!(parse(&args(&["--gun", "peashooter"])).is_err());
        let plain = parse(&[]).unwrap().loadouts();
        assert_eq!(plain.0[&HOST_ID].guns, Loadout::new(PirateClass::ALL[0]).guns, "class defaults without --gun");
    }
}
