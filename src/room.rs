use std::time::SystemTime;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy_replicon::prelude::*;

use crate::boss::{KeeperKind, spawn_keeper};
use crate::breach::{spawn_breach, spawn_open_gate};
use crate::challenge::Challenge;
use crate::combat::{Health, Noise};
use crate::deckgen::{self, Layout, Structure};
use crate::enemies::{Enemy, EnemyKind, spawn_enemy};
use crate::kiosk::{Blockade, BlockadeKind, spawn_blocker, spawn_tank, spawn_vending};
use crate::loot::{LootKind, spawn_loot};
use crate::mission::MissionStatus;
use crate::net::{NetMode, authority};
use crate::perks::{PerkKind, spawn_pickup};
use crate::player::{OFF_DECK, PirateStatus, Player, crew_spot, spawn_crew};
use crate::survival::{LUCKY_BOXES, RunMode, spawn_lucky_box};
use crate::vault::spawn_vault;
use crate::{GameState, Level};

pub const TILE: f32 = 16.0;
/// Decks per heist; each holds a vault, and only the last has no lift down.
pub const DECKS: u8 = 3;
/// Room a hacked guard riding down with the crew needs: the biggest guard's.
const CARRIED_HALF: f32 = 6.0;

// Layouts come from `deckgen`. Legend:
// '#' wall   'D' door   '.' floor   ',' grate   '=' hazard (escape pad)   'v' vent
// 'L' lift down   'u' lift shaft the crew arrived by   'V' vault (2x2, one per deck)
// 'G' vault gate (2 tiles, the only way into the vault room; open once its keeper is down)
// 'K' a set piece's footprint, solid (`Layout::structures` says which and where)
// loot: c chip, i ingot, x crystal, r relic, p plasma, w crate
// guards: d sentry drone, s stalker, h warden, b brute, g herald, z conductor
// perks: 1 overdrive, 2 nano patch, 3 shock field, 4 cloak, 5 recharge, 6 resupply
// fixtures (bought with the haul): m vending machine, a anti-matter container
// Blockades take no tile of their own: `Layout::blockades` lists the doorways.

pub struct RoomPlugin;

impl Plugin for RoomPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FlowField>()
            .init_resource::<CrewPaths>()
            .init_resource::<Heist>()
            .init_resource::<BuiltDeck>()
            .add_systems(
                OnEnter(GameState::Playing),
                (clear_level, new_heist.run_if(authority), sync_deck, spawn_crew.run_if(authority)).chain(),
            )
            .add_systems(
                Update,
                (
                    sync_deck.run_if(in_state(GameState::Playing).or_else(in_state(GameState::Over))),
                    (update_flow_field, update_crew_paths)
                        .run_if(in_state(GameState::Playing))
                        .run_if(authority),
                )
                    .chain(),
            );
    }
}

pub struct RoomViewPlugin;

impl Plugin for RoomViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_starfield).add_systems(Update, bake_deck).add_observer(draw_deck);
    }
}

/// Host only: the heist being played and how deep the crew is. Clients read the
/// same numbers from `MissionStatus`.
#[derive(Resource, Default)]
pub struct Heist {
    pub seed: u32,
    pub deck: u8,
}

/// Host only: if present, the next run plays this layout instead of a random one.
#[derive(Resource)]
pub struct NextSeed(pub u32);

/// A deck's collision grid is in place; the view draws its tiles.
#[derive(Event)]
struct DeckBuilt;

/// The `(seed, deck)` whose tiles this machine has built.
#[derive(Resource, Default)]
struct BuiltDeck(Option<(u32, u8)>);

#[derive(Resource)]
pub struct RoomGrid {
    tiles: Vec<Vec<char>>,
    /// World position of the centre of tile (0, 0).
    origin: Vec2,
    /// Where reinforcements enter: vents and the tile inside each door.
    pub spawn_points: Vec<Vec2>,
    /// Where the crew starts.
    pub crew_spawn: Vec2,
    /// Centre of the deck's vault.
    pub vault: Option<Vec2>,
    /// The vault room's gate.
    pub gate: GateSpot,
    /// The vault room's floor, in world space.
    pub vault_room: Rect,
    /// Gate tiles let things through (see `breach.rs`, which keeps this in step).
    gate_open: bool,
    /// The deck's blockades, across doorways where corridors meet rooms.
    pub blockades: Vec<BlockadeSpot>,
    /// The set pieces standing in the deck's rooms, over their 'K' tiles.
    pub structures: Vec<Structure>,
    /// Host only: tiles a raised blockade bars to the station's guards, one
    /// flag per tile, row by row (see `kiosk.rs`, which keeps this in step).
    barred: Vec<bool>,
    /// The same tiles, in order, to tell when they change.
    barred_tiles: Vec<(usize, usize)>,
    /// Goes up each time the barred tiles change, so the guards' paths are
    /// worked out again.
    bars: u32,
}

/// Who is getting about the deck: a blockade only stops the station's guards.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Walker {
    /// The crew, hacked guards, and anything else a blockade lets through.
    #[default]
    Crew,
    /// The station's guards, whom a raised blockade keeps out.
    Guard,
}

/// Where a blockade stands, in world space and on the grid, and which kind.
#[derive(Clone, Copy, Debug)]
pub struct BlockadeSpot {
    pub kind: BlockadeKind,
    /// The middle of its two tiles.
    pub centre: Vec2,
    /// Its two tiles share a column: it runs up and down, in a room's left
    /// or right wall.
    pub vertical: bool,
    pub tiles: [(usize, usize); 2],
}

/// Where the vault room's gate is, and what's around it, in world space.
#[derive(Clone, Copy, Debug)]
pub struct GateSpot {
    /// Centre of the two gate tiles.
    pub centre: Vec2,
    /// The gate runs up and down, in the room's left or right wall.
    pub vertical: bool,
    /// Corridor floor just outside, level with `centre`.
    pub outside: Vec2,
    /// Vault room floor just inside, level with `centre`.
    pub inside: Vec2,
    /// Where the keeper waits, across the vault from the gate.
    pub keeper: Vec2,
}

impl RoomGrid {
    /// Whether `p` is on the vault room's floor.
    pub fn in_vault_room(&self, p: Vec2) -> bool {
        self.vault_room.contains(p)
    }

    fn cols(&self) -> usize {
        self.tiles[0].len()
    }

    fn rows(&self) -> usize {
        self.tiles.len()
    }

    /// Whether any of the eight surrounding tiles is floor, the gate included.
    fn touches_floor(&self, col: usize, row: usize) -> bool {
        (row.saturating_sub(1)..=(row + 1).min(self.rows() - 1)).any(|r| {
            (col.saturating_sub(1)..=(col + 1).min(self.cols() - 1)).any(|c| self.is_floor(c, r))
        })
    }

    pub fn tile_center(&self, col: usize, row: usize) -> Vec2 {
        self.origin + Vec2::new(col as f32 * TILE, -(row as f32) * TILE)
    }

    pub fn tile_of(&self, p: Vec2) -> Option<(usize, usize)> {
        let col = ((p.x - self.origin.x) / TILE + 0.5).floor();
        let row = ((self.origin.y - p.y) / TILE + 0.5).floor();
        if col < 0.0 || row < 0.0 || col as usize >= self.cols() || row as usize >= self.rows() {
            return None;
        }
        Some((col as usize, row as usize))
    }

    fn is_open(&self, col: usize, row: usize) -> bool {
        match self.tiles[row][col] {
            'G' => self.gate_open,
            ch => deckgen::is_open(ch),
        }
    }

    /// `is_open`, for `walker`: a guard can't get into a barred tile.
    fn is_open_for(&self, walker: Walker, col: usize, row: usize) -> bool {
        self.is_open(col, row) && !(walker == Walker::Guard && self.is_barred(col, row))
    }

    /// Whether a raised blockade bars this tile to the station's guards.
    pub fn is_barred(&self, col: usize, row: usize) -> bool {
        self.barred.get(row * self.cols() + col).copied().unwrap_or(false)
    }

    /// Whether `p` is on a tile a raised blockade bars.
    pub fn barred_at(&self, p: Vec2) -> bool {
        self.tile_of(p).is_some_and(|(c, r)| self.is_barred(c, r))
    }

    /// Bars exactly `tiles` to the station's guards, lifting any others.
    /// Changes nothing, `bars` included, if they're barred already.
    pub fn set_barred(&mut self, tiles: impl IntoIterator<Item = (usize, usize)>) {
        let mut tiles: Vec<(usize, usize)> = tiles.into_iter().filter(|&(c, r)| c < self.cols() && r < self.rows()).collect();
        tiles.sort_unstable();
        tiles.dedup();
        if tiles == self.barred_tiles {
            return;
        }
        let cols = self.cols();
        self.barred.clear();
        self.barred.resize(cols * self.rows(), false);
        for &(c, r) in &tiles {
            self.barred[r * cols + c] = true;
        }
        self.barred_tiles = tiles;
        self.bars = self.bars.wrapping_add(1);
    }

    /// The tiles raised blockades bar, in order.
    pub fn barred_tiles(&self) -> &[(usize, usize)] {
        &self.barred_tiles
    }

    /// Floor as drawn: like `is_open`, but the gate always counts.
    fn is_floor(&self, col: usize, row: usize) -> bool {
        deckgen::is_open(self.tiles[row][col])
    }

    pub fn gate_open(&self) -> bool {
        self.gate_open
    }

    /// Opens or shuts the vault gate's tiles.
    pub fn set_gate_open(&mut self, open: bool) {
        self.gate_open = open;
    }

    pub fn tile_at(&self, p: Vec2) -> Option<char> {
        self.tile_of(p).map(|(c, r)| self.tiles[r][c])
    }

    pub fn is_solid_at(&self, p: Vec2) -> bool {
        self.tile_of(p).is_none_or(|(c, r)| !self.is_open(c, r))
    }

    /// True if an axis-aligned box centred at `center` overlaps any solid tile.
    pub fn collides(&self, center: Vec2, half: Vec2) -> bool {
        self.collides_as(Walker::Crew, center, half)
    }

    /// `collides`, for `walker`: to a guard, barred tiles are solid too.
    pub fn collides_as(&self, walker: Walker, center: Vec2, half: Vec2) -> bool {
        corners(half).any(|o| {
            let p = center + o;
            self.is_solid_at(p) || (walker == Walker::Guard && self.barred_at(p))
        })
    }

    /// Whether a box `half` across can walk straight from `from` to `to`
    /// without touching a barred tile. Walls aren't its business: that's
    /// `line_of_sight`.
    pub fn unbarred_walk(&self, from: Vec2, to: Vec2, half: Vec2) -> bool {
        if self.barred_tiles.is_empty() {
            return true;
        }
        let steps = (from.distance(to) / 4.0).ceil().max(1.0) as u32;
        (0..=steps).all(|i| {
            let p = from.lerp(to, i as f32 / steps as f32);
            corners(half).all(|o| !self.barred_at(p + o))
        })
    }

    pub fn line_of_sight(&self, from: Vec2, to: Vec2) -> bool {
        let steps = (from.distance(to) / 4.0).ceil().max(1.0) as u32;
        (1..steps).all(|i| !self.is_solid_at(from.lerp(to, i as f32 / steps as f32)))
    }

    /// Moves a box by `delta`, resolving each axis separately so it slides along walls.
    pub fn slide(&self, pos: Vec2, delta: Vec2, half: Vec2) -> Vec2 {
        self.slide_as(Walker::Crew, pos, delta, half)
    }

    /// `slide`, for `walker`: a guard slides along a raised blockade as along
    /// a wall.
    pub fn slide_as(&self, walker: Walker, pos: Vec2, delta: Vec2, half: Vec2) -> Vec2 {
        let mut pos = pos;
        for step in [Vec2::new(delta.x, 0.0), Vec2::new(0.0, delta.y)] {
            if !self.collides_as(walker, pos + step, half) {
                pos += step;
            }
        }
        pos
    }

    /// Open 8-way neighbours for `walker`; diagonals are only allowed when
    /// both sides are open, so paths never clip wall corners.
    fn neighbors(&self, col: usize, row: usize, walker: Walker) -> impl Iterator<Item = (usize, usize, u16)> + '_ {
        const DIRS: [(i32, i32, u16); 8] = [
            (1, 0, 10),
            (-1, 0, 10),
            (0, 1, 10),
            (0, -1, 10),
            (1, 1, 14),
            (1, -1, 14),
            (-1, 1, 14),
            (-1, -1, 14),
        ];
        DIRS.into_iter().filter_map(move |(dc, dr, cost)| {
            let c = col as i32 + dc;
            let r = row as i32 + dr;
            if c < 0 || r < 0 || c as usize >= self.cols() || r as usize >= self.rows() {
                return None;
            }
            let (c, r) = (c as usize, r as usize);
            let diagonal_ok = dc == 0
                || dr == 0
                || (self.is_open_for(walker, (col as i32 + dc) as usize, row) && self.is_open_for(walker, col, (row as i32 + dr) as usize));
            (self.is_open_for(walker, c, r) && diagonal_ok).then_some((c, r, cost))
        })
    }
}

/// A box's four corners, from its centre.
fn corners(half: Vec2) -> impl Iterator<Item = Vec2> {
    [Vec2::new(-half.x, -half.y), Vec2::new(half.x, -half.y), Vec2::new(-half.x, half.y), Vec2::new(half.x, half.y)].into_iter()
}

/// Path distance from every tile to the nearest living pirate, so any number of
/// enemies can navigate around walls with one pass per crew move. The
/// resource is the station's guards' (`Walker::Guard`), so it goes round
/// raised blockades; one from `toward` is the crew's, and goes through them.
#[derive(Resource, Default)]
pub struct FlowField {
    /// Path cost from each tile, row by row, to the nearest target
    /// (`u16::MAX` where none can be reached).
    dist: Vec<u16>,
    cols: usize,
    targets: Vec<(usize, usize)>,
    /// Whether the vault gate was open when this was worked out.
    gate_open: bool,
    /// Whose paths these are.
    walker: Walker,
    /// `RoomGrid::bars` when this was worked out.
    bars: u32,
}

/// One more than the dearest step between tiles (a diagonal, 14): enough
/// buckets in `FlowField::rebuild`'s ring that a step never lands back in the
/// bucket being worked through.
const RING: usize = 15;

impl FlowField {
    /// Direction toward the next tile on the shortest path, or `None` if already
    /// in the target tile or unreachable.
    pub fn step(&self, grid: &RoomGrid, from: Vec2) -> Option<Vec2> {
        let (col, row) = grid.tile_of(from)?;
        let here = *self.dist.get(row * self.cols + col)?;
        if here == 0 || here == u16::MAX {
            return None;
        }
        let (c, r, _) = grid
            .neighbors(col, row, self.walker)
            .min_by_key(|&(c, r, _)| self.dist[r * self.cols + c])?;
        (grid.tile_center(c, r) - from).try_normalize()
    }

    /// The crew's paths to the nearest of `targets` (tiles), over the whole
    /// deck, through blockades raised or not.
    pub fn toward(grid: &RoomGrid, targets: Vec<(usize, usize)>) -> Self {
        Self::toward_as(grid, targets, Walker::Crew)
    }

    /// `walker`'s paths to the nearest of `targets` (tiles), over the whole deck.
    pub fn toward_as(grid: &RoomGrid, targets: Vec<(usize, usize)>, walker: Walker) -> Self {
        let mut field = Self { walker, ..default() };
        field.rebuild(grid, targets);
        field
    }

    /// Works the paths out afresh for `targets`, in this field's own memory.
    ///
    /// Dijkstra's shortest paths, with the queue a ring of buckets, one per
    /// path cost (Dial's algorithm): steps cost only 10 or 14, so the next
    /// tile to settle is always in the bucket for the cost being worked on.
    /// The same distances as a heap would give, for a good deal less work.
    fn rebuild(&mut self, grid: &RoomGrid, targets: Vec<(usize, usize)>) {
        let cols = grid.cols();
        self.cols = cols;
        self.dist.clear();
        self.dist.resize(cols * grid.rows(), u16::MAX);
        let mut ring: [Vec<(usize, usize)>; RING] = Default::default();
        let mut pending = 0;
        for &(col, row) in &targets {
            self.dist[row * cols + col] = 0;
            ring[0].push((col, row));
            pending += 1;
        }
        let mut cost = 0;
        while pending > 0 {
            let mut bucket = std::mem::take(&mut ring[cost % RING]);
            pending -= bucket.len();
            for &(col, row) in &bucket {
                // Already settled at a lower cost: this entry is out of date.
                if usize::from(self.dist[row * cols + col]) != cost {
                    continue;
                }
                for (c, r, step) in grid.neighbors(col, row, self.walker) {
                    let next = cost + usize::from(step);
                    let slot = &mut self.dist[r * cols + c];
                    if next < usize::from(*slot) {
                        *slot = next as u16;
                        ring[next % RING].push((c, r));
                        pending += 1;
                    }
                }
            }
            // Nothing lands back in this bucket, so its memory goes back for reuse.
            bucket.clear();
            ring[cost % RING] = bucket;
            cost += 1;
        }
        self.targets = targets;
        self.gate_open = grid.gate_open;
        self.bars = grid.bars;
    }
}

/// The crew's own paths to the nearest pirate who's up, through raised
/// blockades: how hacked guards, who walk through them, find their way back
/// to the crew when it's out of sight.
#[derive(Resource)]
pub struct CrewPaths(pub FlowField);

impl Default for CrewPaths {
    fn default() -> Self {
        Self(FlowField { walker: Walker::Crew, ..default() })
    }
}

/// The tiles of the pirates who are up, in order: what paths to the crew lead to.
fn crew_tiles(grid: &RoomGrid, players: &Query<(&Transform, &Health, &Player)>) -> Vec<(usize, usize)> {
    let mut targets: Vec<(usize, usize)> = players
        .iter()
        .filter(|(_, health, player)| !health.is_dead() && player.status == PirateStatus::Active)
        .filter_map(|(t, ..)| grid.tile_of(t.translation.truncate()))
        .collect();
    targets.sort_unstable();
    targets.dedup();
    targets
}

/// Keeps the crew's paths to itself up to date: when the crew moves to other
/// tiles or the gate opens or shuts. Blockades don't come into it. Only while
/// there's a hacked guard to use them: nobody else does.
fn update_crew_paths(
    grid: Res<RoomGrid>,
    mut paths: ResMut<CrewPaths>,
    players: Query<(&Transform, &Health, &Player)>,
    guards: Query<(&Enemy, &Health)>,
) {
    if !guards.iter().any(|(enemy, health)| enemy.is_hacked() && !health.is_dead()) {
        return;
    }
    let targets = crew_tiles(&grid, &players);
    let field = &mut paths.0;
    if field.targets != targets || field.gate_open != grid.gate_open {
        field.rebuild(&grid, targets);
    }
}

/// Keeps the station's guards' paths to the crew up to date: when the crew
/// moves to other tiles, the gate opens or shuts, or a blockade goes up or
/// drops.
fn update_flow_field(
    grid: Res<RoomGrid>,
    mut field: ResMut<FlowField>,
    players: Query<(&Transform, &Health, &Player)>,
) {
    let targets = crew_tiles(&grid, &players);
    let stale = field.walker != Walker::Guard || field.gate_open != grid.gate_open || field.bars != grid.bars;
    if field.targets != targets || stale {
        field.walker = Walker::Guard;
        field.rebuild(&grid, targets);
    }
}

fn clear_level(mut commands: Commands, level: Query<Entity, With<Level>>, mut built: ResMut<BuiltDeck>) {
    built.0 = None;
    // `try_`: a shot or effect may already be going this frame on its own.
    for entity in &level {
        commands.entity(entity).try_despawn();
    }
}

fn new_heist(mut heist: ResMut<Heist>, next: Option<Res<NextSeed>>) {
    let seed = next.map_or_else(
        || {
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos()
                | 1
        },
        |next| next.0,
    );
    *heist = Heist { seed, deck: 0 };
}

/// Builds the current deck whenever it changes: at the start of a run and each
/// time the lift goes down. Runs on every machine; only `(seed, deck)` is shared.
fn sync_deck(
    mut commands: Commands,
    mode: Res<NetMode>,
    run_mode: Res<RunMode>,
    heist: Res<Heist>,
    status: Option<Single<&MissionStatus>>,
    mut built: ResMut<BuiltDeck>,
    mut field: ResMut<FlowField>,
    mut crew_paths: ResMut<CrewPaths>,
    mut noise: ResMut<Noise>,
    stale: Query<Entity, (With<Level>, Without<Player>, Without<Remote>, Without<Challenge>)>,
    mut crew: Query<(&Player, &Health, &mut Transform)>,
    mut hacked: Query<(&mut Enemy, &Health, &mut Transform), Without<Player>>,
) {
    let target = if mode.is_authority() {
        (heist.seed, heist.deck)
    } else {
        let Some(status) = status else { return };
        (status.seed, status.deck)
    };
    if built.0 == Some(target) {
        return;
    }
    built.0 = Some(target);

    // The old deck's tiles, guards, loot and effects. Challenges outlive the
    // deck: the host resolves deck-span ones itself. Guards a Hacker turned
    // ride down with the crew.
    let rides = |entity| hacked.get(entity).is_ok_and(|(enemy, health, _)| enemy.is_hacked() && !health.is_dead());
    // `try_`: a shot or effect may already be going this frame on its own.
    for entity in stale.iter().filter(|e| !rides(*e)) {
        commands.entity(entity).try_despawn();
    }
    *field = FlowField::default();
    *crew_paths = CrewPaths::default();
    noise.0.clear();

    let grid = build_grid(deckgen::generate(target.0, target.1, DECKS));
    // `breach.rs` opens the gate once the deck's `Breach` says so.
    if mode.is_authority() {
        match *run_mode {
            RunMode::Heist => populate(&mut commands, &grid, target.0, target.1),
            RunMode::Survival => populate_survival(&mut commands, &grid, target.1),
        }
        let mut spot = 0;
        for (player, health, mut transform) in &mut crew {
            let pos = if player.deck == target.1 && player.status == PirateStatus::Active && !health.is_dead() {
                spot += 1;
                crew_spot(grid.crew_spawn, spot - 1)
            } else {
                // Left on an upper deck: out of reach of this deck's bullets.
                OFF_DECK
            };
            transform.translation = pos.extend(transform.translation.z);
        }
        land_hacked(&grid, &mut hacked);
    }
    commands.insert_resource(grid);
    commands.trigger(DeckBuilt);
}

/// Sets the guards fighting for the crew down on open floor around where the
/// crew lands, in rings past them, each in sight of the crew's spot.
fn land_hacked(grid: &RoomGrid, guards: &mut Query<(&mut Enemy, &Health, &mut Transform), Without<Player>>) {
    let centre = grid.crew_spawn;
    let mut spots = (0..4).flat_map(|ring| {
        let radius = TILE * (1.5 + ring as f32);
        let count = 8 + 4 * ring;
        (0..count).map(move |i| centre + Vec2::from_angle(std::f32::consts::TAU * (i as f32 + 0.5) / count as f32) * radius)
    });
    for (mut enemy, health, mut transform) in guards.iter_mut() {
        if !enemy.is_hacked() || health.is_dead() {
            continue;
        }
        let pos = spots
            .by_ref()
            .find(|p| !grid.collides(*p, Vec2::splat(CARRIED_HALF)) && grid.line_of_sight(centre, *p))
            .unwrap_or(centre);
        enemy.arrive(pos);
        transform.translation = pos.extend(transform.translation.z);
    }
}

/// The collision grid for a layout.
fn build_grid(layout: Layout) -> RoomGrid {
    let rows = layout.tiles.len();
    let cols = layout.tiles[0].len();
    let origin = Vec2::new(-(cols as f32 - 1.0) * TILE / 2.0, (rows as f32 - 1.0) * TILE / 2.0);
    let at = |(col, row): (usize, usize)| origin + Vec2::new(col as f32 * TILE, -(row as f32) * TILE);
    // The gate's spots sit beside its first tile; shift them half a tile along it.
    let along = (at(layout.gate[1]) - at(layout.gate[0])) / 2.0;
    let gate = GateSpot {
        centre: at(layout.gate[0]) + along,
        vertical: layout.gate[0].0 == layout.gate[1].0,
        outside: at(layout.gate_outside) + along,
        inside: at(layout.gate_inside) + along,
        keeper: at(layout.keeper) + along,
    };
    let mut grid = RoomGrid {
        tiles: layout.tiles,
        origin,
        spawn_points: Vec::new(),
        crew_spawn: Vec2::ZERO,
        vault: None,
        gate,
        vault_room: {
            let (x, y, w, h) = layout.vault_room;
            // Out to the tile edges, not just their centres.
            let half = Vec2::splat(TILE / 2.0);
            Rect::from_corners(at((x, y + h - 1)) - half, at((x + w - 1, y)) + half)
        },
        gate_open: false,
        blockades: Vec::new(),
        structures: layout.structures.clone(),
        barred: vec![false; rows * cols],
        barred_tiles: Vec::new(),
        bars: 0,
    };
    grid.blockades = layout
        .blockades
        .iter()
        .map(|&(kind, [a, b])| BlockadeSpot { kind, centre: (at(a) + at(b)) / 2.0, vertical: a.0 == b.0, tiles: [a, b] })
        .collect();
    grid.crew_spawn = grid.tile_center(layout.spawn.0, layout.spawn.1);
    // The vault is 2x2 tiles from its top-left one.
    grid.vault = layout
        .vault
        .map(|(col, row)| grid.tile_center(col, row) + Vec2::new(TILE, -TILE) / 2.0);

    for row in 0..rows {
        for col in 0..cols {
            let pos = grid.tile_center(col, row);
            match grid.tiles[row][col] {
                'v' => grid.spawn_points.push(pos),
                'D' => {
                    let inside = grid
                        .neighbors(col, row, Walker::Crew)
                        .next()
                        .map(|(c, r, _)| grid.tile_center(c, r));
                    grid.spawn_points.extend(inside);
                }
                _ => {}
            }
        }
    }
    grid
}

/// Each deck has its own set of station tiles (`sprites/tiles/deck_N`).
const DECK_LOOKS: u8 = 3;
// How often each look turns up; keep these in step with tools/gen_assets.py.
const FLOOR_WEIGHTS: [u32; 6] = [34, 14, 14, 10, 22, 6];
/// The plate with loading-bay paint: a floor's accent.
const FLOOR_ACCENT: usize = 5;
const GRATE_WEIGHTS: [u32; 4] = [35, 30, 10, 25];
const FACE_WEIGHTS: [u32; 9] = [26, 18, 14, 8, 6, 10, 8, 6, 4];
/// Wall faces that light the floor below them: the lamp and the terminal.
const LIT_FACES: [(usize, &str); 2] = [(3, "spill_lamp"), (4, "spill_screen")];
const DECALS: [&str; 10] = ["oil", "scorch", "debris", "scuffs", "cable", "coolant", "arrow", "drain", "rust", "dent"];
/// Decal odds per deck: the engine works are the rusty, scorched one.
const DECAL_WEIGHTS: [[u32; 10]; 3] = [
    [14, 6, 14, 22, 8, 6, 8, 10, 2, 10],
    [16, 12, 14, 18, 8, 4, 4, 8, 14, 10],
    [10, 4, 10, 22, 6, 10, 10, 12, 2, 8],
];
/// Percent of plain floor tiles with a decal on them.
const DECAL_CHANCE: u32 = 11;
/// Set pieces with a light of their own (`structure_<name>_glow`); keep in
/// step with tools/gen_assets.py.
const LIT_STRUCTURES: [&str; 3] = ["reactor", "servers", "console"];

// The vault room is fitted out as a strongroom (`sprites/tiles/deck_N/vault_*`):
// armour plate inside a band of grating, a seal round the vault, conduits out
// to the walls. Keep these in step with tools/gen_assets.py.
/// Tiles of grating left round the strongroom's armour plate.
const STRONGROOM_BAND: f32 = 2.0;
/// Armour plates: plain, barred across, barred down, and lit (the corners').
const STRONGROOM_PLATES: usize = 4;
const LIT_PLATE: usize = 3;
/// Strongroom wall faces: armour, a light strip, a grille, a pilaster.
const STRONGROOM_FACES: usize = 4;
const STRIP_FACE: usize = 1;
const GRILLE_FACE: usize = 2;
const PILASTER_FACE: usize = 3;
/// How far from the vault's centre the seal's outer ring runs.
const SEAL_RING: f32 = 88.0;

/// One image laid on the deck's picture: what a sprite of it at `centre`,
/// tinted `tint`, would draw.
struct Stamp {
    image: Handle<Image>,
    centre: Vec2,
    tint: Color,
}

/// The deck's tiles and what's drawn over them, bottom first, waiting for
/// their images to load so `bake_deck` can flatten them into one picture.
#[derive(Component)]
struct DeckStamps(Vec<Stamp>);

/// Lays out the tiles for the deck just built. It never changes once built
/// (the gate's doors are drawn from the `Breach`), so rather than a sprite per
/// tile and overlay, `bake_deck` paints it all into one picture. It carries
/// `Level`, so the next deck's `sync_deck` clears it.
fn draw_deck(_: On<DeckBuilt>, mut commands: Commands, assets: Res<AssetServer>, grid: Res<RoomGrid>, built: Res<BuiltDeck>) {
    let deck = built.0.map_or(0, |(_, deck)| deck).min(DECK_LOOKS - 1) as usize;
    let tile = |name: &str| assets.load(format!("sprites/tiles/deck_{deck}/{name}.png"));
    let shared = |name: &str| assets.load(format!("sprites/tiles/{name}.png"));
    // A 2x2 panel's four quarters, in the order `panel` picks them.
    let panels = |kind: &str, looks: usize| -> Vec<[Handle<Image>; 4]> {
        (0..looks).map(|i| std::array::from_fn(|q| tile(&format!("{kind}_{i}_{q}")))).collect()
    };
    let floors = panels("floor", FLOOR_WEIGHTS.len());
    let grates = panels("grate", GRATE_WEIGHTS.len());
    let hull: [Handle<Image>; 4] = std::array::from_fn(|q| tile(&format!("hull_{q}")));
    let faces: Vec<Handle<Image>> = (0..FACE_WEIGHTS.len()).map(|i| tile(&format!("wall_face_{i}"))).collect();
    let caps: Vec<Handle<Image>> = (0..16).map(|i| tile(&format!("wall_cap_{i}"))).collect();
    let lift: Vec<Handle<Image>> = (0..4).map(|i| tile(&format!("lift_{i}"))).collect();
    let (hazard, door, vent) = (tile("hazard"), tile("door"), tile("vent"));
    let door_glow = tile("spill_door");
    let lit_faces = LIT_FACES.map(|(face, glow)| (face, tile(glow)));
    let shades = [shared("shade_n"), shared("shade_w"), shared("shade_e")];
    let lips = ["n", "e", "s", "w"].map(|side| shared(&format!("lip_{side}")));
    let decals = DECALS.map(|name| shared(&format!("decal_{name}")));
    let plates = panels("vault_plate", STRONGROOM_PLATES);
    let vault_faces: Vec<Handle<Image>> = (0..STRONGROOM_FACES).map(|i| tile(&format!("vault_face_{i}"))).collect();
    let vault_spill = tile("spill_vault");
    let trims = ["n", "e", "w"].map(|side| tile(&format!("vault_trim_{side}")));

    // The strongroom: the vault room's floor, its armour plate (the field)
    // inside the band of grating, and the field's top-left tile.
    let room = grid.vault_room;
    let field = room.inflate(-STRONGROOM_BAND * TILE);
    let corner_tile = |rect: Rect| grid.tile_of(Vec2::new(rect.min.x, rect.max.y) + Vec2::new(TILE, -TILE) / 2.0).unwrap_or_default();
    let (room_col, room_width) = (corner_tile(room).0, (room.width() / TILE).round() as usize);
    let field_corner = corner_tile(field);
    let field_panels = ((field.width() / (2.0 * TILE)).round() as usize, (field.height() / (2.0 * TILE)).round() as usize);
    let in_room = |col: usize, row: usize| room.contains(grid.tile_center(col, row));
    let in_field = |col: usize, row: usize| field.contains(grid.tile_center(col, row));

    // Off the edge of the deck counts as solid; the gate, open or shut, as floor
    // (its doors are drawn from the `Breach`).
    let open = |col: isize, row: isize| {
        col >= 0 && row >= 0 && (col as usize) < grid.cols() && (row as usize) < grid.rows() && grid.is_floor(col as usize, row as usize)
    };
    // Grating and the escape pad's paint are set into the plate floor around
    // them, as the strongroom's band of grating is round its armour.
    let inset = |col: usize, row: usize| match grid.tiles[row][col] {
        _ if in_field(col, row) => 0,
        ',' | 'G' => 1,
        '=' => 2,
        _ => 0,
    };
    // Each layer is painted whole before the next, as sprites a layer apart
    // would draw: tiles, then decals, lips, fittings, wall shade and lamp light.
    let [mut tiles, mut decal_layer, mut lip_layer, mut fittings, mut shade_layer, mut glow_layer] = std::array::from_fn(|_| Vec::new());
    let stamp = |image: &Handle<Image>, centre: Vec2| Stamp { image: image.clone(), centre, tint: Color::WHITE };
    for row in 0..grid.rows() {
        for col in 0..grid.cols() {
            let (c, r) = (col as isize, row as isize);
            let ch = grid.tiles[row][col];
            let pos = grid.tile_center(col, row);
            let quarter = 2 * (row % 2) + col % 2;
            let image = match ch {
                // Solid rock with no floor next to it is the hull between rooms.
                '#' if !grid.touches_floor(col, row) => &hull[quarter],
                // The strongroom's walls are armoured, and fitted out to a plan.
                '#' if open(c, r + 1) && in_room(col, row + 1) => {
                    let face = strongroom_face(col - room_col, room_width);
                    if face == STRIP_FACE {
                        glow_layer.push(stamp(&vault_spill, pos - Vec2::new(0.0, TILE * 1.5)));
                    }
                    &vault_faces[face]
                }
                // Floor below: the wall's front face shows, and a lamp in it
                // lights the floor.
                '#' if open(c, r + 1) => {
                    let face = variant(col, row, 3, &FACE_WEIGHTS);
                    if let Some((_, glow)) = lit_faces.iter().find(|(lit, _)| *lit == face) {
                        glow_layer.push(stamp(glow, pos - Vec2::new(0.0, TILE * 1.5)));
                    }
                    &faces[face]
                }
                '#' => {
                    let mask = open(c, r - 1) as usize
                        | (open(c + 1, r) as usize) << 1
                        | (open(c, r + 1) as usize) << 2
                        | (open(c - 1, r) as usize) << 3;
                    // Running lights along the strongroom's side and far walls.
                    let trim = match mask {
                        1 if in_room(col, row - 1) => Some(&trims[0]),
                        2 if in_room(col + 1, row) => Some(&trims[1]),
                        8 if in_room(col - 1, row) => Some(&trims[2]),
                        _ => None,
                    };
                    decal_layer.extend(trim.map(|trim| stamp(trim, pos)));
                    &caps[mask]
                }
                'D' => {
                    glow_layer.push(stamp(&door_glow, pos - Vec2::new(0.0, TILE * 1.5)));
                    &door
                }
                ',' | 'V' if in_field(col, row) => {
                    let (fc, fr) = (col - field_corner.0, row - field_corner.1);
                    &plates[strongroom_plate(fc / 2, fr / 2, field_panels)][2 * (fr % 2) + fc % 2]
                }
                ',' | 'G' => &grates[panel(col, row, 2, &GRATE_WEIGHTS, None)][quarter],
                '=' => &hazard,
                'v' => &vent,
                // A lift is one 2x2 platform; each tile shows its quarter.
                'L' | 'u' => {
                    let same = |c: isize, r: isize| open(c, r) && grid.tiles[r as usize][c as usize] == ch;
                    &lift[2 * same(c, r - 1) as usize + same(c - 1, r) as usize]
                }
                _ => &floors[panel(col, row, 1, &FLOOR_WEIGHTS, Some(FLOOR_ACCENT))][quarter],
            };
            tiles.push(Stamp {
                // The shaft the crew rode in on is dimmed: it doesn't go anywhere.
                tint: if ch == 'u' { Color::srgb(0.45, 0.45, 0.5) } else { Color::WHITE },
                ..stamp(image, pos)
            });

            if ch == '.' && hash(col, row, 4) % 100 < DECAL_CHANCE {
                decal_layer.push(stamp(&decals[variant(col, row, 5, &DECAL_WEIGHTS[deck])], pos));
            }
            if inset(col, row) > 0 {
                for (lip, (dc, dr)) in lips.iter().zip([(0, -1), (1, 0), (0, 1), (-1, 0)]) {
                    if open(c + dc, r + dr) && inset((c + dc) as usize, (r + dr) as usize) != inset(col, row) {
                        lip_layer.push(stamp(lip, pos));
                    }
                }
            }
            // Walls shade the floor beside them.
            if grid.is_floor(col, row) {
                for (shade, (dc, dr)) in shades.iter().zip([(0, -1), (-1, 0), (1, 0)]) {
                    if !open(c + dc, r + dr) {
                        shade_layer.push(stamp(shade, pos));
                    }
                }
            }
        }
    }
    // The rooms' set pieces: each one picture over its footprint, its shadow
    // on the floor under it and, if it's lit, its light over everything.
    for structure in &grid.structures {
        let (name, (w, h)) = (structure.kind.name(), structure.kind.size());
        let (col, row) = structure.at;
        let centre = grid.tile_center(col, row) + Vec2::new((w - 1) as f32 * TILE / 2.0, -((h - 1) as f32) * TILE / 2.0);
        decal_layer.push(stamp(&shared(&format!("structure_{name}_shadow")), centre));
        fittings.push(stamp(&tile(&format!("structure_{name}")), centre));
        if LIT_STRUCTURES.contains(&name) {
            glow_layer.push(stamp(&tile(&format!("structure_{name}_glow")), centre));
        }
    }
    dress_strongroom(&grid, &tile, &mut decal_layer, &mut fittings, &mut glow_layer);
    let stamps = [tiles, decal_layer, lip_layer, fittings, shade_layer, glow_layer].into_iter().flatten().collect();
    commands.spawn((Level, DeckStamps(stamps)));
}

/// What sets the vault room apart as a strongroom, over its plate and walls: a
/// seal set into the floor round the vault, power conduits running from its
/// dais out to every wall but the gate's, paint inside the gate, the vault's
/// name stencilled beside it, and lit beacons in the corners.
fn dress_strongroom(
    grid: &RoomGrid,
    tile: &impl Fn(&str) -> Handle<Image>,
    floor: &mut Vec<Stamp>,
    fittings: &mut Vec<Stamp>,
    glow: &mut Vec<Stamp>,
) {
    let at = |name: &str, centre: Vec2| Stamp { image: tile(name), centre, tint: Color::WHITE };
    let room = grid.vault_room;
    let vault = grid.vault.unwrap_or(room.center());
    // Into the room through the gate.
    let inward = (grid.gate.inside - grid.gate.centre).normalize_or_zero();
    // From the vault to the wall `dir` points at.
    let reach = |dir: Vec2| ((if dir.x + dir.y > 0.0 { room.max } else { room.min }) - vault).dot(dir);

    floor.push(at("vault_seal", vault));
    glow.push(at("vault_glow", vault));

    for dir in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
        if dir.dot(-inward) > 0.5 {
            continue;
        }
        // Lengths a tile long from the dais's edge to a coupling at the wall,
        // with a node where it crosses the seal and where it leaves the plate.
        let reach = reach(dir);
        let lengths = ((reach / TILE) as usize).saturating_sub(1);
        let nearest = |along: f32| ((along - TILE * 1.5) / TILE).round() as usize;
        let nodes = [nearest(SEAL_RING), nearest(reach - (STRONGROOM_BAND + 0.5) * TILE)];
        let length = if dir.x != 0.0 { "conduit_h" } else { "conduit_v" };
        for i in 0..lengths {
            let centre = vault + dir * TILE * (1.5 + i as f32);
            if i + 1 == lengths {
                fittings.push(at("conduit_end", centre));
                glow.push(at("conduit_glow", centre));
                continue;
            }
            fittings.push(at(length, centre));
            if nodes.contains(&i) {
                fittings.push(at("conduit_node", centre));
                glow.push(at("conduit_glow", centre));
            }
        }
    }

    // Paint across the grating inside the gate, and the vault's name and
    // number on the plate to either side of the way in.
    fittings.push(at("vault_threshold", grid.gate.centre + inward * TILE * 1.5));
    let outward = -inward;
    let (along, aside) = if grid.gate.vertical {
        (reach(outward) - (STRONGROOM_BAND + 1.5) * TILE, Vec2::new(0.0, 40.0))
    } else {
        (reach(outward) - (STRONGROOM_BAND + 1.0) * TILE + 2.0, Vec2::new(-72.0, 0.0))
    };
    fittings.push(at("vault_stencil", vault + outward * along + aside));
    fittings.push(at("vault_number", vault + outward * along - aside));

    for corner in [room.min, room.max, Vec2::new(room.min.x, room.max.y), Vec2::new(room.max.x, room.min.y)] {
        let centre = corner + (room.center() - corner).signum() * TILE;
        fittings.push(at("vault_beacon", centre));
        glow.push(at("vault_beacon_glow", centre));
    }
}

/// Which wall face shows `i` tiles along the strongroom's `len`-tile wall,
/// mirrored about its middle so the wall reads as built to a plan: grilles
/// over the conduit, then light strips and pilasters between armour.
fn strongroom_face(i: usize, len: usize) -> usize {
    let from_end = i.min(len - 1 - i);
    match from_end % 4 {
        _ if 2 * (from_end + 1) == len => GRILLE_FACE,
        1 => STRIP_FACE,
        3 => PILASTER_FACE,
        _ => 0,
    }
}

/// Which armour plate covers the strongroom's plate `(col, row)`, of
/// `(across, down)`: lit ones in the corners, then plain ones checkered with
/// ones barred across or down, whichever way points nearer the vault.
fn strongroom_plate(col: usize, row: usize, (across, down): (usize, usize)) -> usize {
    let edge = |i: usize, len: usize| i == 0 || i + 1 == len;
    if edge(col, across) && edge(row, down) {
        LIT_PLATE
    } else if (col + row).is_multiple_of(2) {
        0
    } else if (2 * col + 1).abs_diff(across) * down >= (2 * row + 1).abs_diff(down) * across {
        1
    } else {
        2
    }
}

/// Once every image a deck's stamps use has loaded, paints them into one
/// picture and shows it in their place: one sprite to draw instead of
/// thousands. Blends as the GPU blends sprites into the screen, in linear light
/// and kept to 8-bit sRGB after each layer, so it looks the same as drawing
/// them one by one, give or take the GPU's rounding.
fn bake_deck(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    decks: Query<(Entity, &DeckStamps)>,
) {
    for (entity, stamps) in &decks {
        // A missing image draws nothing, as a sprite of it would.
        let loading = stamps.0.iter().any(|s| images.get(&s.image).is_none() && !assets.load_state(&s.image).is_failed());
        if loading {
            continue;
        }
        let mut sources: Vec<(AssetId<Image>, Option<Image>)> = Vec::new();
        for stamp in &stamps.0 {
            if sources.iter().all(|(id, _)| *id != stamp.image.id()) {
                let image = images.get(&stamp.image).and_then(|i| i.convert(TextureFormat::Rgba8UnormSrgb));
                sources.push((stamp.image.id(), image));
            }
        }
        let source = |id: AssetId<Image>| sources.iter().find(|(i, _)| *i == id).and_then(|(_, image)| image.as_ref());

        // The picture spans every stamp, a lamp's light past the deck's edge included.
        let corners = stamps.0.iter().filter_map(|s| {
            let half = source(s.image.id())?.size_f32() / 2.0;
            Some((s.centre - half, s.centre + half))
        });
        let (min, max) = corners.fold((Vec2::MAX, Vec2::MIN), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)));
        if min.x > max.x {
            commands.entity(entity).remove::<DeckStamps>();
            continue;
        }
        let size = (max - min).as_uvec2();
        let mut canvas = vec![0u8; (size.x * size.y * 4) as usize];
        let to_linear: [f32; 256] = std::array::from_fn(|v| LinearRgba::from(Srgba::rgb_u8(v as u8, 0, 0)).red);
        for stamp in &stamps.0 {
            let Some(image) = source(stamp.image.id()) else { continue };
            let Some(texels) = image.data.as_ref() else { continue };
            let tint = stamp.tint.to_linear();
            let (w, h) = (image.width(), image.height());
            // Canvas rows run down from its top edge, as the image's do.
            let left = (stamp.centre.x - w as f32 / 2.0 - min.x) as u32;
            let top = (max.y - (stamp.centre.y + h as f32 / 2.0)) as u32;
            for y in 0..h {
                for x in 0..w {
                    let s = ((y * w + x) * 4) as usize;
                    let alpha = texels[s + 3] as f32 / 255.0 * tint.alpha;
                    if alpha <= 0.0 {
                        continue;
                    }
                    let d = (((top + y) * size.x + left + x) * 4) as usize;
                    let under = &canvas[d..d + 4];
                    let mix = |i: usize, tint: f32| to_linear[texels[s + i] as usize] * tint * alpha + to_linear[under[i] as usize] * (1.0 - alpha);
                    let out = LinearRgba::new(mix(0, tint.red), mix(1, tint.green), mix(2, tint.blue), alpha + under[3] as f32 / 255.0 * (1.0 - alpha));
                    canvas[d..d + 4].copy_from_slice(&Srgba::from(out).to_u8_array());
                }
            }
        }

        let picture = Image::new(
            Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
            TextureDimension::D2,
            canvas,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        commands.entity(entity).remove::<DeckStamps>().insert((
            Sprite::from_image(images.add(picture)),
            Transform::from_translation(((min + max) / 2.0).extend(0.0)),
        ));
    }
}

/// A tile's position, scrambled with Murmur3's finaliser so neighbours don't
/// fall into patterns. `salt` keeps different choices about one tile apart.
fn hash(col: usize, row: usize, salt: u32) -> u32 {
    let mut h = (col as u32) | (row as u32) << 16;
    h ^= salt.wrapping_mul(0x9E37_79B9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h
}

/// Picks one of a tile's looks by weight, from its position alone, so every
/// machine draws a deck the same way.
fn variant(col: usize, row: usize, salt: u32, weights: &[u32]) -> usize {
    let mut roll = hash(col, row, salt) % weights.iter().sum::<u32>();
    for (i, &weight) in weights.iter().enumerate() {
        if roll < weight {
            return i;
        }
        roll -= weight;
    }
    0
}

/// Which look the 2x2 panel holding a tile has. Panels near each other mostly
/// match, so an area reads as fitted out alike rather than as patchwork; an
/// `accent` look only turns up here and there, never across a whole area.
fn panel(col: usize, row: usize, salt: u32, weights: &[u32], accent: Option<usize>) -> usize {
    let (pc, pr) = (col / 2, row / 2);
    let area = variant(pc / 3, pr / 3, salt, weights);
    if Some(area) != accent && hash(pc, pr, salt + 1) % 100 < 60 {
        area
    } else {
        variant(pc, pr, salt + 2, weights)
    }
}

/// Places loot, guards, the vault, its gate and its keeper, and the deck's
/// blockades, barriers and acid sprayers alike, down. Host only; everyone else receives them by replication.
fn populate(commands: &mut Commands, grid: &RoomGrid, seed: u32, deck: u8) {
    if let Some(pos) = grid.vault {
        spawn_vault(commands, pos, deck);
    }
    for spot in &grid.blockades {
        spawn_blocker(commands, Blockade::of(spot.kind, spot.vertical, deck), spot.centre);
    }
    spawn_breach(commands, &grid.gate, deck);
    spawn_keeper(commands, grid.gate.keeper, deck, KeeperKind::pick(seed, deck));
    for (row, line) in grid.tiles.iter().enumerate() {
        for (col, &ch) in line.iter().enumerate() {
            let pos = grid.tile_center(col, row);
            if let Some(kind) = LootKind::from_char(ch) {
                spawn_loot(commands, kind, pos);
            } else if let Some(kind) = EnemyKind::from_char(ch) {
                spawn_enemy(commands, kind, pos, false);
            } else if let Some(kind) = PerkKind::from_char(ch) {
                spawn_pickup(commands, kind, pos);
            } else if ch == 'm' {
                spawn_vending(commands, pos, deck);
            } else if ch == 'a' {
                spawn_tank(commands, pos, deck);
            }
        }
    }
}

/// A survival run's deck: its blockades and acid sprayers, one vending
/// machine (see `survival_vending`), its anti-matter containers and
/// `LUCKY_BOXES` lucky boxes (see `lucky_spots`),
/// and nothing else. No loot, guards or perks: the rounds bring the guards.
/// No vault or keeper, and the vault room's gate stands open: the room is
/// just more floor to fight on. Host only.
fn populate_survival(commands: &mut Commands, grid: &RoomGrid, deck: u8) {
    spawn_open_gate(commands, &grid.gate, deck);
    for spot in &grid.blockades {
        spawn_blocker(commands, Blockade::of(spot.kind, spot.vertical, deck), spot.centre);
    }
    for (row, line) in grid.tiles.iter().enumerate() {
        for (col, &ch) in line.iter().enumerate() {
            let pos = grid.tile_center(col, row);
            if ch == 'a' {
                spawn_tank(commands, pos, deck);
            }
        }
    }
    if let Some(pos) = survival_vending(grid) {
        spawn_vending(commands, pos, deck);
    }
    for pos in lucky_spots(grid, LUCKY_BOXES) {
        spawn_lucky_box(commands, pos);
    }
}

/// Where a survival deck's one vending machine stands: the deck's machine
/// nearest where the crew arrives (the first in reading order on a tie), if
/// it has any.
fn survival_vending(grid: &RoomGrid) -> Option<Vec2> {
    let mut best: Option<(Vec2, f32)> = None;
    for (row, line) in grid.tiles.iter().enumerate() {
        for (col, &ch) in line.iter().enumerate() {
            let pos = grid.tile_center(col, row);
            let d = pos.distance(grid.crew_spawn);
            if ch == 'm' && best.is_none_or(|(_, b)| d < b) {
                best = Some((pos, d));
            }
        }
    }
    best.map(|(pos, _)| pos)
}

/// Where a survival deck's `count` lucky boxes stand: on loot tiles outside
/// the vault room, spread apart. Each in turn is the loot tile
/// farthest from the crew's arrival and the boxes already placed (ties to
/// the first in reading order), so the same layout always puts them in the
/// same places. Fewer if there are fewer loot tiles.
pub fn lucky_spots(grid: &RoomGrid, count: usize) -> Vec<Vec2> {
    let mut free: Vec<Vec2> = grid
        .tiles
        .iter()
        .enumerate()
        .flat_map(|(row, line)| line.iter().enumerate().map(move |(col, &ch)| (col, row, ch)))
        .filter(|&(_, _, ch)| LootKind::from_char(ch).is_some())
        .map(|(col, row, _)| grid.tile_center(col, row))
        .filter(|&pos| !grid.in_vault_room(pos))
        .collect();
    let mut placed: Vec<Vec2> = Vec::new();
    while placed.len() < count && !free.is_empty() {
        let gap = |p: Vec2| placed.iter().chain([&grid.crew_spawn]).map(|q| q.distance(p)).fold(f32::INFINITY, f32::min);
        let (best, _) = free
            .iter()
            .enumerate()
            .fold((0, f32::NEG_INFINITY), |(bi, bd), (i, &p)| if gap(p) > bd { (i, gap(p)) } else { (bi, bd) });
        placed.push(free.remove(best));
    }
    placed
}

fn spawn_starfield(mut commands: Commands) {
    commands.spawn_batch(starfield(Vec2::ZERO));
}

/// The same 400 stars every time, centred on `center`.
pub fn starfield(center: Vec2) -> Vec<(Sprite, Transform)> {
    // Small xorshift so the sky is identical every run without pulling in `rand`.
    let mut seed: u32 = 0x9E37_79B9;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };

    (0..400)
        .map(|_| {
            let pos = center + Vec2::new(next() * 1200.0 - 600.0, next() * 800.0 - 400.0);
            let brightness = 0.3 + next() * 0.7;
            let size = if next() > 0.9 { 2.0 } else { 1.0 };
            (
                Sprite::from_color(
                    Color::srgb(brightness * 0.8, brightness * 0.85, brightness),
                    Vec2::splat(size),
                ),
                Transform::from_translation(pos.extend(-10.0)),
            )
        })
        .collect()
}


#[cfg(test)]
mod tests {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    use super::*;

    /// The plain Dijkstra over a heap that `FlowField::rebuild` must agree with.
    fn heap_paths(grid: &RoomGrid, targets: &[(usize, usize)], walker: Walker) -> Vec<u16> {
        let cols = grid.cols();
        let mut dist = vec![u16::MAX; cols * grid.rows()];
        let mut queue = BinaryHeap::new();
        for &(col, row) in targets {
            dist[row * cols + col] = 0;
            queue.push(Reverse((0u16, col, row)));
        }
        while let Some(Reverse((d, col, row))) = queue.pop() {
            if d > dist[row * cols + col] {
                continue;
            }
            for (c, r, cost) in grid.neighbors(col, row, walker) {
                let nd = d + cost;
                if nd < dist[r * cols + c] {
                    dist[r * cols + c] = nd;
                    queue.push(Reverse((nd, c, r)));
                }
            }
        }
        dist
    }

    #[test]
    fn flow_fields_find_the_shortest_paths() {
        let mut field = FlowField::default();
        let mut rng = crate::Rng::new(5);
        for seed in 1..=12 {
            for deck in 0..3 {
                let mut grid = build_grid(deckgen::generate(seed, deck, 3));
                for gate in [false, true] {
                    grid.set_gate_open(gate);
                    let open: Vec<(usize, usize)> = (0..grid.rows())
                        .flat_map(|r| (0..grid.cols()).map(move |c| (c, r)))
                        .filter(|&(c, r)| grid.is_open(c, r))
                        .collect();
                    // None, one, or a crew's worth scattered about.
                    for count in [0, 1, 4] {
                        let mut targets: Vec<_> = (0..count).map(|_| open[(rng.unit() * open.len() as f32) as usize % open.len()]).collect();
                        targets.sort_unstable();
                        targets.dedup();
                        field.rebuild(&grid, targets.clone());
                        assert_eq!(field.dist, heap_paths(&grid, &targets, Walker::Crew), "seed {seed} deck {deck} gate {gate} targets {targets:?}");
                    }
                }
            }
        }
    }

    impl FlowField {
        fn dist_at(&self, (col, row): (usize, usize)) -> u16 {
            self.dist[row * self.cols + col]
        }
    }

    /// The floor tiles either side of a blockade, level with its first tile:
    /// one way, then the other.
    fn either_side(spot: &BlockadeSpot) -> [(usize, usize); 2] {
        let (c, r) = spot.tiles[0];
        if spot.vertical { [(c - 1, r), (c + 1, r)] } else { [(c, r - 1), (c, r + 1)] }
    }

    #[test]
    fn decks_have_their_blockades() {
        let grid = build_grid(deckgen::generate(7, 1, 3));
        let count = |kind| grid.blockades.iter().filter(|spot| spot.kind == kind).count();
        assert_eq!((count(BlockadeKind::Barrier), count(BlockadeKind::Acid)), (3, 2));
        for spot in &grid.blockades {
            let [a, b] = spot.tiles;
            assert_eq!(spot.centre, (grid.tile_center(a.0, a.1) + grid.tile_center(b.0, b.1)) / 2.0);
            assert_eq!(spot.vertical, a.0 == b.0);
            for (c, r) in either_side(spot) {
                assert!(grid.is_open(c, r));
            }
        }
    }

    #[test]
    fn barring_tiles_counts_changes_only() {
        let mut grid = build_grid(deckgen::generate(7, 0, 3));
        let tiles = grid.blockades[0].tiles;
        assert_eq!(grid.bars, 0);
        grid.set_barred(tiles);
        assert_eq!(grid.bars, 1);
        assert!(grid.is_barred(tiles[0].0, tiles[0].1) && grid.is_barred(tiles[1].0, tiles[1].1));
        grid.set_barred([tiles[1], tiles[0]]);
        assert_eq!(grid.bars, 1, "the same tiles");
        grid.set_barred([]);
        assert_eq!(grid.bars, 2);
        assert!(!grid.is_barred(tiles[0].0, tiles[0].1));
        assert!(grid.barred_tiles().is_empty());
    }

    #[test]
    fn a_raised_blockade_bars_guards_and_never_the_crew() {
        let (mut detours, mut sealed) = (0, 0);
        for seed in 1..=20 {
            for deck in 0..3 {
                let mut grid = build_grid(deckgen::generate(seed, deck, 3));
                for i in 0..grid.blockades.len() {
                    let spot = grid.blockades[i];
                    let [here, there] = either_side(&spot);
                    let msg = format!("seed {seed} deck {deck} blockade {:?}", spot.tiles);
                    grid.set_barred([]);
                    let open = FlowField::toward_as(&grid, vec![there], Walker::Guard).dist_at(here);
                    grid.set_barred(spot.tiles);
                    // The crew's paths go straight through.
                    let crew = FlowField::toward(&grid, vec![there]);
                    assert_eq!(crew.dist_at(here), open, "{msg}: the crew");
                    assert_eq!(crew.dist, heap_paths(&grid, &[there], Walker::Crew), "{msg}");
                    // The guards' go round, or nowhere.
                    let guards = FlowField::toward_as(&grid, vec![there], Walker::Guard);
                    assert_eq!(guards.dist, heap_paths(&grid, &[there], Walker::Guard), "{msg}");
                    let barred = guards.dist_at(here);
                    assert!(barred > open, "{msg}: {barred} through a raised blockade, {open} without");
                    let from = grid.tile_center(here.0, here.1);
                    if barred == u16::MAX {
                        sealed += 1;
                        assert!(guards.step(&grid, from).is_none(), "{msg}: nowhere to go");
                    } else {
                        detours += 1;
                        let step = guards.step(&grid, from).expect("a way round");
                        let next = grid.tile_of(from + step * TILE).unwrap();
                        assert!(!spot.tiles.contains(&next), "{msg}: stepped into it");
                    }
                    assert!(crew.step(&grid, from).is_some());
                }
            }
        }
        assert!(detours > 0 && sealed > 0, "{detours} detours, {sealed} sealed");
    }
}
