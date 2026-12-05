//! Procedural deck layouts: rooms joined by corridors, with loot and guards that
//! get richer and nastier the deeper the crew goes. The vault room is sealed off
//! behind a single gate ('G'), the only way in. Vending machines ('m') and
//! anti-matter containers ('a') go in last, from a stream of their own, so the
//! rest of a deck is the same with or without them; then the doorways that get
//! a blockade, barriers first and then acid sprayers, from another stream,
//! without changing a tile. Deterministic integer maths only, so every machine
//! builds the same deck from `(seed, deck)`.

use std::cmp::Reverse;
use std::collections::VecDeque;

use crate::kiosk::BlockadeKind;

pub const COLS: usize = 64;
pub const ROWS: usize = 44;
/// Guards never start closer than this many tiles to the crew's arrival point.
const GUARD_CLEARANCE: usize = 12;

/// A generated deck in the room legend (see `room.rs`).
pub struct Layout {
    pub tiles: Vec<Vec<char>>,
    /// Tile where the crew arrives.
    pub spawn: (usize, usize),
    /// Top-left tile of the 2x2 vault. Every deck has one.
    pub vault: Option<(usize, usize)>,
    /// The vault room's two gate tiles, side by side in its wall.
    pub gate: [(usize, usize); 2],
    /// The vault room's floor: top-left tile, then width and height in tiles.
    pub vault_room: (usize, usize, usize, usize),
    /// Corridor floor just outside `gate[0]`.
    pub gate_outside: (usize, usize),
    /// Vault room floor just inside `gate[0]`.
    pub gate_inside: (usize, usize),
    /// Where the vault's keeper waits: across the vault from the gate, so the
    /// crew is let in at a distance from it.
    pub keeper: (usize, usize),
    /// Doorways that get a blockade, and which kind: each the two open tiles
    /// side by side in a room's wall where a corridor meets it (see
    /// `doorways`). The tiles stay as they are; a barrier only bars them while
    /// it's raised, and an acid sprayer never does.
    pub blockades: Vec<(BlockadeKind, [(usize, usize); 2])>,
}

/// xorshift; `Rng` in main uses floats, which we avoid here.
struct Gen(u32);

impl Gen {
    /// `attempt` > 0 rerolls a deck whose first try came out broken.
    fn new(seed: u32, deck: u8, attempt: u32) -> Self {
        let seed = seed ^ attempt.wrapping_mul(0x85EB_CA6B);
        let mut rng = Self((seed ^ (deck as u32 + 1).wrapping_mul(0x9E37_79B9)).max(1));
        for _ in 0..8 {
            rng.next();
        }
        rng
    }

    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// Uniform in `lo..=hi`.
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.next() as usize % (hi - lo + 1)
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.next() % 100 < percent
    }

    fn pick(&mut self, weighted: &[(char, u32)]) -> char {
        let total: u32 = weighted.iter().map(|&(_, w)| w).sum();
        let mut roll = self.next() % total;
        for &(item, weight) in weighted {
            if roll < weight {
                return item;
            }
            roll -= weight;
        }
        weighted[0].0
    }
}

/// A room's floor, not counting its walls.
#[derive(Clone, Copy)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Rect {
    fn center(&self) -> (usize, usize) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    /// The room grown by `by` tiles on every side.
    fn grown(&self, by: usize) -> Rect {
        Rect { x: self.x - by, y: self.y - by, w: self.w + 2 * by, h: self.h + 2 * by }
    }

    fn contains(&self, (x, y): (usize, usize)) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    fn near(&self, other: &Rect, margin: usize) -> bool {
        self.x < other.x + other.w + margin
            && other.x < self.x + self.w + margin
            && self.y < other.y + other.h + margin
            && other.y < self.y + self.h + margin
    }
}

fn loot_table(deck: u8) -> &'static [(char, u32)] {
    match deck {
        0 => &[('c', 4), ('p', 3), ('i', 2), ('x', 1)],
        1 => &[('p', 2), ('i', 3), ('x', 3), ('w', 2)],
        _ => &[('i', 1), ('x', 3), ('w', 3), ('r', 1)],
    }
}

/// Drones thin out and wardens, brutes, heralds and conductors take over the
/// deeper you go. Tanks turn up from the second deck on, rarer than brutes.
fn guard_table(deck: u8) -> [(char, u32); 7] {
    let deck = deck as u32;
    [
        ('d', 5u32.saturating_sub(deck).max(1)),
        ('s', 3 + deck.min(1)),
        ('h', 1 + 3 * deck / 2),
        ('b', 1 + deck),
        ('g', 1 + deck),
        ('z', 1 + deck),
        ('t', deck.min(1) + deck / 2),
    ]
}

/// A room's outline, cut before the corridors are dug so they still reach it.
/// Every outline keeps the middle open, where the arrival, lift and pad go.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    /// The full rectangle.
    Plain,
    /// One corner walled off, for an L.
    Notched,
    /// All four corners walled off, for a plus.
    Cross,
}

/// Every deck's vault room: an arena to fight the keeper in around the vault.
/// Even sides, so the 2x2 vault sits dead centre.
const VAULT_ROOM: (usize, usize) = (24, 16);

/// Rooms every deck needs: the vault, the arrival, the lift and the pad.
const MIN_ROOMS: usize = 4;

/// Perk pickups: restores and ammo are common, the tactical ones rarer.
const PERK_TABLE: &[(char, u32)] = &[('1', 3), ('2', 3), ('3', 2), ('4', 2), ('5', 2), ('6', 3)];

/// Mixed into the seed for the fixtures' own stream.
const FIXTURE_SALT: u32 = 0x6B43_A9B5;
/// Mixed into the seed for the blockades' own stream.
const BLOCKADE_SALT: u32 = 0x2C1B_3C6D;

pub fn generate(seed: u32, deck: u8, decks: u8) -> Layout {
    let Draft { mut layout, attempt, rooms, start } = draft(seed, deck, decks);
    let mut rng = Gen::new(seed ^ FIXTURE_SALT, deck, attempt);
    let fixture_rooms: Vec<Rect> = (1..rooms.len()).filter(|&i| i != start).map(|i| rooms[i]).collect();
    place_fixtures(&mut rng, &mut layout.tiles, &fixture_rooms, deck);
    let mut rng = Gen::new(seed ^ BLOCKADE_SALT, deck, attempt);
    layout.blockades = place_blockades(&mut rng, &layout.tiles, &rooms[1..], deck);
    layout
}

/// A deck with everything but its fixtures, and how it came about.
struct Draft {
    layout: Layout,
    /// The attempt that built it.
    attempt: u32,
    /// Every room, the vault room first.
    rooms: Vec<Rect>,
    /// The arrival room, in `rooms`.
    start: usize,
}

fn draft(seed: u32, deck: u8, decks: u8) -> Draft {
    // A corridor between other rooms can clip the sealed vault room; roll again.
    (0..)
        .find_map(|attempt| try_generate(seed, deck, decks, attempt))
        .expect("some attempt builds a deck")
}

/// One go at a deck; `None` if the vault room's seal cut the rest of it apart.
fn try_generate(seed: u32, deck: u8, decks: u8, attempt: u32) -> Option<Draft> {
    let mut rng = Gen::new(seed, deck, attempt);
    let last = deck + 1 >= decks;
    let mut tiles = vec![vec!['#'; COLS]; ROWS];

    // The vault room goes in first, so it always gets its space.
    let rooms = place_rooms(&mut rng, 7 + deck as usize, Some(VAULT_ROOM));
    let mut shapes = vec![Shape::Plain];
    for room in &rooms[1..] {
        fill(&mut tiles, room.x, room.y, room.w, room.h, '.');
        shapes.push(cut_shape(&mut rng, &mut tiles, room));
    }
    let goal = 0;
    let room = rooms[goal];
    fill(&mut tiles, room.x, room.y, room.w, room.h, ',');
    // The other rooms join up among themselves, steering clear of the vault
    // room, then one corridor runs from its gate to the nearest of them.
    connect(&mut rng, &mut tiles, &rooms[1..], room.grown(2));
    let (gate, gate_outside, gate_inside, keeper) = open_gate(&mut tiles, &rooms);
    if !all_connected(&tiles, rooms[1].center()) {
        return None;
    }

    // Roles: the crew arrives as far from the vault (room 0) as it gets; the
    // lift down is the farthest walk from there, and the escape pad is somewhere
    // in the far half of what's left. The last deck has no lift.
    let farthest_from = |from: (usize, usize), rooms_left: &mut Vec<usize>| {
        let dist = walk_distances(&tiles, from);
        rooms_left.sort_by_key(|&i| {
            let (c, r) = rooms[i].center();
            Reverse(dist[r][c])
        });
    };
    let mut others: Vec<usize> = (1..rooms.len()).collect();
    farthest_from(rooms[goal].center(), &mut others);
    let start = others[0];
    let mut far: Vec<usize> = (1..rooms.len()).filter(|&i| i != start).collect();
    farthest_from(rooms[start].center(), &mut far);
    let lift = (!last).then(|| far.remove(0));
    let spawn = rooms[start].center();
    let pad = far[rng.range(0, far.len() / 2).min(far.len() - 1)];
    let special = |i: usize| i == start || i == goal || i == pad || Some(i) == lift;

    for (i, room) in rooms.iter().enumerate() {
        if !special(i) {
            decorate(&mut rng, &mut tiles, room, shapes[i]);
        }
    }

    let (sx, sy) = spawn;
    if deck > 0 {
        // The lift shaft the crew rode down.
        fill(&mut tiles, sx, sy, 2, 2, 'u');
    }
    let (px, py) = rooms[pad].center();
    fill(&mut tiles, px - 2, py - 1, 4, 3, '=');
    if let Some(lift) = lift {
        let (lx, ly) = rooms[lift].center();
        fill(&mut tiles, lx, ly, 2, 2, 'L');
    }
    let (gx, gy) = vault_tile(&room);
    let vault = Some((gx, gy));
    fill(&mut tiles, gx, gy, 2, 2, 'V');

    // Nothing but the keeper waits in the vault room: no vents, doors, loot or guards.
    for (i, room) in rooms.iter().enumerate() {
        if i == start || i == goal {
            continue;
        }
        place_door(&mut rng, &mut tiles, room);
        place(&mut rng, &mut tiles, room, 'v', None);

        let loot_count = if Some(i) == lift || i == pad {
            rng.range(0, 1)
        } else {
            rng.range(1, 2 + deck.min(1) as usize)
        };
        let depth = deck as usize;
        let mut guard_count = rng.range(depth, 2 + depth);
        if i == pad {
            // Nobody gets a free extraction.
            guard_count = guard_count.max(1) + depth;
        }
        for _ in 0..loot_count {
            let item = rng.pick(loot_table(deck));
            place(&mut rng, &mut tiles, room, item, None);
        }
        for _ in 0..guard_count {
            let guard = rng.pick(&guard_table(deck));
            place(&mut rng, &mut tiles, room, guard, Some(spawn));
        }
    }

    // A couple of perks per deck, never in the arrival room so they're earned,
    // nor the vault room.
    let perk_count = 2 + deck.min(1) as usize;
    for _ in 0..perk_count {
        let room = loop {
            let i = rng.range(1, rooms.len() - 1);
            if i != start {
                break rooms[i];
            }
        };
        let perk = rng.pick(PERK_TABLE);
        place(&mut rng, &mut tiles, &room, perk, None);
    }

    let Rect { x, y, w, h } = rooms[goal];
    let vault_room = (x, y, w, h);
    let layout = Layout { tiles, spawn, vault, gate, vault_room, gate_outside, gate_inside, keeper, blockades: Vec::new() };
    Some(Draft { layout, attempt, rooms, start })
}

/// Vending machines and anti-matter containers, more of them the deeper the
/// deck, scattered over `rooms` (never the arrival or vault room).
fn place_fixtures(rng: &mut Gen, tiles: &mut [Vec<char>], rooms: &[Rect], deck: u8) {
    let deck = deck as usize;
    for (item, count) in [('m', 1 + deck / 2), ('a', 2 + deck)] {
        let mut placed = 0;
        for _ in 0..count * 40 {
            if placed == count {
                break;
            }
            let room = rooms[rng.range(0, rooms.len() - 1)];
            if place(rng, tiles, &room, item, None) {
                placed += 1;
            }
        }
    }
}

/// Up to `2 + deck` of `rooms`' doorways (never the vault room's: pass the
/// rest) for barriers, then up to `1 + deck` of those left for acid sprayers,
/// picked at random, each once. The barriers come first so they're the same
/// as before there were sprayers.
fn place_blockades(rng: &mut Gen, tiles: &[Vec<char>], rooms: &[Rect], deck: u8) -> Vec<(BlockadeKind, [(usize, usize); 2])> {
    let mut doors: Vec<[(usize, usize); 2]> = rooms.iter().flat_map(|room| doorways(tiles, room)).collect();
    let mut placed = Vec::new();
    for (kind, count) in [(BlockadeKind::Barrier, 2 + deck as usize), (BlockadeKind::Acid, 1 + deck as usize)] {
        for _ in 0..count.min(doors.len()) {
            placed.push((kind, doors.swap_remove(rng.range(0, doors.len() - 1))));
        }
    }
    placed
}

/// Where corridors meet `room`: along each side of its wall ring (corners
/// aside), every run of exactly two open tiles walled at both ends, with open
/// floor on the room's side and the corridor's of both tiles.
fn doorways(tiles: &[Vec<char>], room: &Rect) -> Vec<[(usize, usize); 2]> {
    let ring = room.grown(1);
    let (left, right, top, bottom) = (ring.x, ring.x + ring.w - 1, ring.y, ring.y + ring.h - 1);
    // Each side, corner to corner, and the way out of the room from it.
    let sides: [(Vec<(usize, usize)>, (isize, isize)); 4] = [
        ((left..=right).map(|x| (x, top)).collect(), (0, -1)),
        ((left..=right).map(|x| (x, bottom)).collect(), (0, 1)),
        ((top..=bottom).map(|y| (left, y)).collect(), (-1, 0)),
        ((top..=bottom).map(|y| (right, y)).collect(), (1, 0)),
    ];
    let open = |(x, y): (usize, usize)| is_open(tiles[y][x]);
    let step = |(x, y): (usize, usize), (dx, dy): (isize, isize)| (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
    let mut doors = Vec::new();
    for (line, out) in sides {
        let mut i = 1;
        while i < line.len() - 1 {
            if !open(line[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < line.len() - 1 && open(line[i]) {
                i += 1;
            }
            // `line[start..i]` is a run of open tiles, corners left out.
            let run = &line[start..i];
            let walled = tiles[line[start - 1].1][line[start - 1].0] == '#' && tiles[line[i].1][line[i].0] == '#';
            let through = run.iter().all(|&tile| open(step(tile, out)) && open(step(tile, (-out.0, -out.1))));
            if run.len() == 2 && walled && through {
                doors.push([run[0], run[1]]);
            }
        }
    }
    doors
}

/// Top-left tile of the 2x2 vault, dead centre in the vault room.
fn vault_tile(room: &Rect) -> (usize, usize) {
    (room.x + (room.w - 2) / 2, room.y + (room.h - 2) / 2)
}

/// Seals the vault room (`rooms[0]`) behind a two-tile gate in the wall facing
/// the nearest other room, with a corridor from the gate to it. Returns the
/// gate's tiles, the tiles just outside and inside it, and the keeper's tile.
fn open_gate(
    tiles: &mut [Vec<char>],
    rooms: &[Rect],
) -> ([(usize, usize); 2], (usize, usize), (usize, usize), (usize, usize)) {
    let room = rooms[0];
    let (cx, cy) = room.center();
    let (tx, ty) = rooms[1..]
        .iter()
        .map(Rect::center)
        .min_by_key(|&(x, y)| x.abs_diff(cx) + y.abs_diff(cy))
        .expect("rooms besides the vault's");
    // The gate lines up with the vault: rows `gy..=gy+1` or columns `gx..=gx+1`.
    let (gx, gy) = vault_tile(&room);
    let (right, left) = (room.x + room.w, room.x - 1);
    let (bottom, top) = (room.y + room.h, room.y - 1);
    // Corridors are carved from their top-left tile, two wide, so one that has
    // to end next to the gate on its left or top starts a tile further out.
    let (gate, outside, inside, keeper) = if tx.abs_diff(cx) >= ty.abs_diff(cy) {
        if tx > cx {
            carve(tiles, (right + 1, gy), (tx, gy));
            ([(right, gy), (right, gy + 1)], (right + 1, gy), (right - 1, gy), (room.x + 3, gy))
        } else {
            carve(tiles, (tx, gy), (left - 2, gy));
            ([(left, gy), (left, gy + 1)], (left - 1, gy), (left + 1, gy), (right - 4, gy))
        }
    } else if ty > cy {
        carve(tiles, (gx, bottom + 1), (gx, ty));
        ([(gx, bottom), (gx + 1, bottom)], (gx, bottom + 1), (gx, bottom - 1), (gx, room.y + 2))
    } else {
        carve(tiles, (gx, ty), (gx, top - 2));
        ([(gx, top), (gx + 1, top)], (gx, top - 1), (gx, top + 1), (gx, bottom - 3))
    };
    // Then on to the room itself.
    let turn = if gate[0].0 == gate[1].0 { (tx, gy) } else { (gx, ty) };
    carve(tiles, turn, (tx, ty));

    // Re-wall the ring, whatever corridors dug into it, leaving just the gate.
    let ring = room.grown(1);
    for (y, row) in tiles.iter_mut().enumerate().skip(ring.y).take(ring.h) {
        for (x, tile) in row.iter_mut().enumerate().skip(ring.x).take(ring.w) {
            if !room.contains((x, y)) {
                *tile = if gate.contains(&(x, y)) { 'G' } else { '#' };
            }
        }
    }
    (gate, outside, inside, keeper)
}

/// Every open tile can be walked to from `from`.
fn all_connected(tiles: &[Vec<char>], from: (usize, usize)) -> bool {
    let dist = walk_distances(tiles, from);
    tiles.iter().zip(&dist).all(|(row, d)| row.iter().zip(d).all(|(&ch, &d)| !is_open(ch) || d != u32::MAX))
}

fn fill(tiles: &mut [Vec<char>], x: usize, y: usize, w: usize, h: usize, ch: char) {
    for row in &mut tiles[y..y + h] {
        row[x..x + w].fill(ch);
    }
}

/// Scatters `want` rooms; `first`, if given, is the size of the first one.
fn place_rooms(rng: &mut Gen, want: usize, first: Option<(usize, usize)>) -> Vec<Rect> {
    let mut rooms: Vec<Rect> = Vec::new();
    // Past the usual tries, keep going until there's a room for every role.
    for tries in 0.. {
        if rooms.len() >= want || (tries >= 600 && rooms.len() >= MIN_ROOMS) {
            break;
        }
        let (w, h) = match first {
            Some(size) if rooms.is_empty() => size,
            _ => match rng.range(0, 9) {
                // A long gallery, one way or the other.
                0 => (rng.range(15, 19), rng.range(5, 6)),
                1 => (rng.range(5, 6), rng.range(12, 15)),
                // A great hall.
                2 => (rng.range(14, 16), rng.range(11, 12)),
                _ => (rng.range(7, 13), rng.range(6, 10)),
            },
        };
        let room = Rect {
            x: rng.range(2, COLS - w - 3),
            y: rng.range(2, ROWS - h - 3),
            w,
            h,
        };
        // Thick walls between rooms, so corridors read as corridors.
        if rooms.iter().all(|other| !room.near(other, 3)) {
            rooms.push(room);
        }
    }
    rooms
}

/// Joins every room (minimum spanning tree over room centres), plus a couple of
/// loops so there's more than one way around. Corridors bend whichever way keeps
/// them out of `keep_out`; a loop that can't is left out.
fn connect(rng: &mut Gen, tiles: &mut [Vec<char>], rooms: &[Rect], keep_out: Rect) {
    let gap = |a: usize, b: usize| {
        let (ax, ay) = rooms[a].center();
        let (bx, by) = rooms[b].center();
        ax.abs_diff(bx) + ay.abs_diff(by)
    };

    let mut joined = vec![false; rooms.len()];
    joined[0] = true;
    let mut edges = Vec::new();
    for _ in 1..rooms.len() {
        let (a, b) = (0..rooms.len())
            .filter(|&a| joined[a])
            .flat_map(|a| (0..rooms.len()).filter(|&b| !joined[b]).map(move |b| (a, b)))
            .min_by_key(|&(a, b)| gap(a, b))
            .expect("rooms left to join");
        joined[b] = true;
        edges.push((a, b));
    }
    let tree = edges.len();
    for _ in 0..2 {
        let a = rng.range(0, rooms.len() - 1);
        let b = rng.range(0, rooms.len() - 1);
        if a != b && gap(a, b) < 36 && !edges.contains(&(a, b)) && !edges.contains(&(b, a)) {
            edges.push((a, b));
        }
    }

    for (i, (a, b)) in edges.into_iter().enumerate() {
        let (ax, ay) = rooms[a].center();
        let (bx, by) = rooms[b].center();
        let mut corners = [(bx, ay), (ax, by)];
        if rng.chance(50) {
            corners.swap(0, 1);
        }
        let clear = |&corner: &(usize, usize)| {
            !crosses(&keep_out, (ax, ay), corner) && !crosses(&keep_out, corner, (bx, by))
        };
        // The tree has to be dug regardless; if that breaks the deck, it's rerolled.
        let Some(&corner) = corners.iter().find(|c| clear(c)).or((i < tree).then_some(&corners[0])) else {
            continue;
        };
        carve(tiles, (ax, ay), corner);
        carve(tiles, corner, (bx, by));
    }
}

/// Whether `carve(from, to)` would dig into `rect`.
fn crosses(rect: &Rect, from: (usize, usize), to: (usize, usize)) -> bool {
    let (x0, x1) = (from.0.min(to.0), from.0.max(to.0) + 1);
    let (y0, y1) = (from.1.min(to.1), from.1.max(to.1) + 1);
    x0 < rect.x + rect.w && rect.x <= x1 && y0 < rect.y + rect.h && rect.y <= y1
}

/// A straight, two-tile-wide corridor; only digs through solid rock.
fn carve(tiles: &mut [Vec<char>], from: (usize, usize), to: (usize, usize)) {
    let (x0, x1) = (from.0.min(to.0), from.0.max(to.0));
    let (y0, y1) = (from.1.min(to.1), from.1.max(to.1));
    for row in &mut tiles[y0..=y1 + 1] {
        for tile in &mut row[x0..=x1 + 1] {
            if *tile == '#' {
                *tile = ',';
            }
        }
    }
}

/// Gives a room its outline: most stay plain; a big enough one may lose a
/// corner (an L) or all four (a plus). The corners cut are a third of the
/// room each way, so the middle, where the arrival, lift and pad go, stays open.
fn cut_shape(rng: &mut Gen, tiles: &mut [Vec<char>], room: &Rect) -> Shape {
    if room.w < 9 || room.h < 8 {
        return Shape::Plain;
    }
    let (cw, ch) = (room.w / 3, room.h / 3);
    let corners = [
        (room.x, room.y),
        (room.x + room.w - cw, room.y),
        (room.x, room.y + room.h - ch),
        (room.x + room.w - cw, room.y + room.h - ch),
    ];
    match rng.range(0, 5) {
        0 => {
            let (x, y) = corners[rng.range(0, 3)];
            fill(tiles, x, y, cw, ch, '#');
            Shape::Notched
        }
        1 if room.w >= 10 && room.h >= 9 => {
            for (x, y) in corners {
                fill(tiles, x, y, cw, ch, '#');
            }
            Shape::Cross
        }
        _ => Shape::Plain,
    }
}

/// Lays out a room's insides: grates, pillars, a bulkhead across it, rows of
/// cargo or a hall of columns. Whatever goes in stands at least a tile clear
/// of the walls and of everything else, so the floor never gets cut in two.
/// Walls only go up in plain rooms, and only on bare floor.
fn decorate(rng: &mut Gen, tiles: &mut [Vec<char>], room: &Rect, shape: Shape) {
    let plain = shape == Shape::Plain;
    let Rect { x, y, w, h } = *room;
    match rng.range(0, 6) {
        // Four pillars.
        0 if plain && w >= 10 && h >= 9 => {
            for (px, py) in [(x + 2, y + 2), (x + w - 4, y + 2), (x + 2, y + h - 4), (x + w - 4, y + h - 4)] {
                fill(tiles, px, py, 2, 2, '#');
            }
        }
        // A band of grating across the middle.
        1 => {
            let (_, cy) = room.center();
            paint(tiles, x + 2, cy - 1, w.saturating_sub(4), 3, '.', ',');
        }
        // Grating round the edge.
        2 => {
            paint(tiles, x, y, w, h, '.', ',');
            paint(tiles, x + 1, y + 1, w - 2, h - 2, ',', '.');
        }
        // A bulkhead down the middle the long way, with a way round each end.
        3 if plain && w >= 9 && h >= 8 => {
            if w >= h {
                paint(tiles, x + w / 2, y + 2, 1, h - 4, '.', '#');
            } else {
                paint(tiles, x + 2, y + h / 2, w - 4, 1, '.', '#');
            }
        }
        // Cargo stacked in short rows, staggered, for cover.
        4 if plain && w >= 9 && h >= 7 => {
            for (i, row) in (y + 2..y + h - 2).step_by(3).enumerate() {
                let stagger = if i % 2 == 0 { 0 } else { 2 };
                for col in (x + 2 + stagger..x + w - 4).step_by(5) {
                    paint(tiles, col, row, 3, 1, '.', '#');
                }
            }
        }
        // Columns in a grid down a great hall.
        5 if plain && w >= 14 && h >= 11 => {
            for py in (y + 2..y + h - 3).step_by(4) {
                for px in (x + 3..x + w - 4).step_by(4) {
                    paint(tiles, px, py, 2, 2, '.', '#');
                }
            }
        }
        _ => {}
    }
}

/// Turns every `from` tile in the `w` x `h` block at (`x`, `y`) to `to`.
fn paint(tiles: &mut [Vec<char>], x: usize, y: usize, w: usize, h: usize, from: char, to: char) {
    for row in &mut tiles[y..y + h] {
        for tile in &mut row[x..x + w] {
            if *tile == from {
                *tile = to;
            }
        }
    }
}

/// A sealed bulkhead in the room's top wall that reinforcements can burst from.
fn place_door(rng: &mut Gen, tiles: &mut [Vec<char>], room: &Rect) {
    if !rng.chance(40) {
        return;
    }
    let x = room.x + rng.range(1, room.w - 2);
    let y = room.y - 1;
    let solid = |x: usize, y: usize| tiles[y][x] == '#';
    if solid(x, y) && solid(x - 1, y) && solid(x + 1, y) && solid(x, y - 1) && tiles[y + 1][x] == '.' {
        tiles[y][x] = 'D';
    }
}

/// Puts `item` on a random plain floor tile inside `room`, away from the walls.
/// Guards also keep their distance from `avoid`. False if no spot turned up.
fn place(rng: &mut Gen, tiles: &mut [Vec<char>], room: &Rect, item: char, avoid: Option<(usize, usize)>) -> bool {
    for _ in 0..40 {
        let x = rng.range(room.x + 1, room.x + room.w - 2);
        let y = rng.range(room.y + 1, room.y + room.h - 2);
        if !matches!(tiles[y][x], '.' | ',') {
            continue;
        }
        if let Some((ax, ay)) = avoid {
            let (dx, dy) = (x.abs_diff(ax), y.abs_diff(ay));
            if dx * dx + dy * dy < GUARD_CLEARANCE * GUARD_CLEARANCE {
                continue;
            }
        }
        tiles[y][x] = item;
        return true;
    }
    false
}

/// Whether a tile can be walked on. The vault gate counts as open here; in play
/// `RoomGrid` only lets it be while the gate is.
pub fn is_open(ch: char) -> bool {
    !matches!(ch, '#' | 'D')
}

/// Four-way walking distance from `from` to every tile (`u32::MAX` if unreachable).
fn walk_distances(tiles: &[Vec<char>], from: (usize, usize)) -> Vec<Vec<u32>> {
    walk_distances_by(tiles, from, is_open)
}

/// `walk_distances`, with `open` saying which tiles can be walked.
fn walk_distances_by(tiles: &[Vec<char>], from: (usize, usize), open: impl Fn(char) -> bool) -> Vec<Vec<u32>> {
    let mut dist = vec![vec![u32::MAX; COLS]; ROWS];
    let mut queue = VecDeque::from([from]);
    dist[from.1][from.0] = 0;
    while let Some((x, y)) = queue.pop_front() {
        let d = dist[y][x];
        for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
            if open(tiles[ny][nx]) && dist[ny][nx] == u32::MAX {
                dist[ny][nx] = d + 1;
                queue.push_back((nx, ny));
            }
        }
    }
    dist
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decks_are_connected_and_complete() {
        for seed in 1..300 {
            for deck in 0..3 {
                let layout = generate(seed, deck, 3);
                let tiles = &layout.tiles;
                assert!(tiles.iter().all(|r| r.len() == COLS) && tiles.len() == ROWS);
                // The border stays solid so nothing walks off the map.
                assert!(tiles[0].iter().chain(&tiles[ROWS - 1]).all(|&c| c == '#'));
                assert!(tiles.iter().all(|r| r[0] == '#' && r[COLS - 1] == '#'));

                let dist = walk_distances(tiles, layout.spawn);
                for (y, row) in tiles.iter().enumerate() {
                    for (x, &ch) in row.iter().enumerate() {
                        if is_open(ch) {
                            assert!(dist[y][x] != u32::MAX, "seed {seed} deck {deck}: ({x},{y}) unreachable");
                        }
                    }
                }
                let count = |c: char| tiles.iter().flatten().filter(|&&t| t == c).count();
                assert_eq!(count('='), 12, "seed {seed} deck {deck}: pad");
                assert_eq!(count('L'), if deck < 2 { 4 } else { 0 }, "seed {seed} deck {deck}: lift");
                assert_eq!(count('V'), 4, "seed {seed} deck {deck}: vault");
                if let Some((x, y)) = layout.vault {
                    assert_eq!(tiles[y][x], 'V');
                    assert_eq!(tiles[y + 1][x + 1], 'V');
                }
                let perks = ['1', '2', '3', '4', '5', '6'].into_iter().map(count).sum::<usize>();
                assert!((1..=3).contains(&perks), "seed {seed} deck {deck}: {perks} perks");
            }
        }
    }

    #[test]
    fn every_deck_has_a_vault_and_a_pad() {
        for decks in [1, 2, 3] {
            for seed in 1..500 {
                for deck in 0..decks {
                    let layout = generate(seed, deck, decks);
                    let last = deck + 1 == decks;
                    let tiles = &layout.tiles;
                    let count = |c: char| tiles.iter().flatten().filter(|&&t| t == c).count();
                    let at = |c: char| tiles.iter().flatten().position(|&t| t == c).map(|i| (i % COLS, i / COLS));
                    let (vx, vy) = layout.vault.expect("every deck has a vault");
                    assert_eq!(count('V'), 4, "seed {seed} deck {deck}/{decks}: one 2x2 vault");
                    assert_eq!(tiles[vy][vx], 'V');
                    assert_eq!(count('='), 12, "seed {seed} deck {deck}/{decks}: one pad");
                    assert_eq!(count('L'), if last { 0 } else { 4 }, "seed {seed} deck {deck}/{decks}: lift");
                    // The lift and pad stand apart from the vault and the arrival point.
                    let (sx, sy) = layout.spawn;
                    for c in ['L', '='] {
                        if let Some((x, y)) = at(c) {
                            assert!(x.abs_diff(vx) + y.abs_diff(vy) > 3, "seed {seed} deck {deck}: {c} by the vault");
                            assert!(x.abs_diff(sx) + y.abs_diff(sy) > 3, "seed {seed} deck {deck}: {c} at arrival");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_vault_room_is_sealed_behind_its_gate() {
        let shut = |c: char| c != 'G' && is_open(c);
        for seed in 1..300 {
            for deck in 0..3 {
                let layout = generate(seed, deck, 3);
                let tiles = &layout.tiles;
                let at = |(x, y): (usize, usize)| tiles[y][x];
                assert_eq!(tiles.iter().flatten().filter(|&&t| t == 'G').count(), 2, "seed {seed} deck {deck}: gate");
                let [(ax, ay), (bx, by)] = layout.gate;
                assert!(at((ax, ay)) == 'G' && at((bx, by)) == 'G');
                assert_eq!(ax.abs_diff(bx) + ay.abs_diff(by), 1, "seed {seed} deck {deck}: gate tiles side by side");
                for (name, tile) in [("outside", layout.gate_outside), ("inside", layout.gate_inside), ("keeper", layout.keeper)] {
                    assert!(matches!(at(tile), '.' | ','), "seed {seed} deck {deck}: {name} {tile:?} is {:?}", at(tile));
                }

                // With the gate shut, the deck splits in two: the vault room, and
                // everything else, reachable from the arrival point.
                let outside = walk_distances_by(tiles, layout.spawn, shut);
                let inside = walk_distances_by(tiles, layout.gate_inside, shut);
                for (y, row) in tiles.iter().enumerate() {
                    for (x, &ch) in row.iter().enumerate() {
                        if !shut(ch) {
                            continue;
                        }
                        let (out, inn) = (outside[y][x] != u32::MAX, inside[y][x] != u32::MAX);
                        assert!(out != inn, "seed {seed} deck {deck}: ({x},{y}) out {out} in {inn}");
                        // Only the keeper waits in there.
                        assert!(!inn || matches!(ch, ',' | 'V'), "seed {seed} deck {deck}: {ch:?} in the vault room");
                    }
                }
                let (vx, vy) = layout.vault.expect("a vault");
                let (kx, ky) = layout.keeper;
                assert!(inside[vy][vx] != u32::MAX && inside[ky][kx] != u32::MAX);
                let (ox, oy) = layout.gate_outside;
                assert!(outside[oy][ox] != u32::MAX, "seed {seed} deck {deck}: gate cut off");
                // The keeper waits across the vault from the gate.
                assert!(inside[ky][kx] > inside[vy][vx], "seed {seed} deck {deck}: keeper by the gate");
                // The gate is a ring tile around the vault room, so it doesn't touch any
                // doors or vents.
                for (x, y) in layout.gate {
                    for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                        assert!(!matches!(tiles[ny][nx], 'D' | 'v'), "seed {seed} deck {deck}: by the gate");
                    }
                }
            }
        }
    }

    #[test]
    fn room_layouts_keep_the_floor_whole_and_the_middle_open() {
        let mut shapes = Vec::new();
        for seed in 1..400 {
            let mut rng = Gen::new(seed, 0, 0);
            for (w, h) in [(7, 6), (9, 8), (10, 9), (13, 10), (18, 5), (5, 14), (16, 12)] {
                let room = Rect { x: 3, y: 3, w, h };
                let mut tiles = vec![vec!['#'; COLS]; ROWS];
                fill(&mut tiles, room.x, room.y, w, h, '.');
                let shape = cut_shape(&mut rng, &mut tiles, &room);
                shapes.push(shape);
                // Room for the pad, the widest thing set in a room's middle.
                let (cx, cy) = room.center();
                for (y, row) in tiles.iter().enumerate().take(cy + 2).skip(cy - 1) {
                    for (x, &tile) in row.iter().enumerate().take(cx + 2).skip(cx - 2) {
                        assert_eq!(tile, '.', "seed {seed} {w}x{h} {shape:?}: middle walled at ({x},{y})");
                    }
                }
                decorate(&mut rng, &mut tiles, &room, shape);
                let dist = walk_distances(&tiles, (cx - 2, cy - 1));
                for y in room.y..room.y + h {
                    for x in room.x..room.x + w {
                        assert!(
                            !is_open(tiles[y][x]) || dist[y][x] != u32::MAX,
                            "seed {seed} {w}x{h} {shape:?}: ({x},{y}) cut off"
                        );
                    }
                }
            }
        }
        for shape in [Shape::Plain, Shape::Notched, Shape::Cross] {
            assert!(shapes.contains(&shape), "{shape:?} never comes up");
        }
    }

    #[test]
    fn fixtures_come_in_the_right_numbers_outside_the_arrival_and_vault_rooms() {
        for decks in [1, 3] {
            for seed in 1..400 {
                for deck in 0..decks {
                    let Draft { rooms, start, .. } = draft(seed, deck, decks);
                    let layout = generate(seed, deck, decks);
                    let tiles = &layout.tiles;
                    let count = |c: char| tiles.iter().flatten().filter(|&&t| t == c).count();
                    assert_eq!(count('m'), 1 + deck as usize / 2, "seed {seed} deck {deck}/{decks}: vending machines");
                    assert_eq!(count('a'), 2 + deck as usize, "seed {seed} deck {deck}/{decks}: containers");
                    for (y, row) in tiles.iter().enumerate() {
                        for (x, &ch) in row.iter().enumerate() {
                            if matches!(ch, 'm' | 'a') {
                                assert!(is_open(ch));
                                assert!(!rooms[0].contains((x, y)), "seed {seed} deck {deck}: {ch:?} in the vault room");
                                assert!(!rooms[start].contains((x, y)), "seed {seed} deck {deck}: {ch:?} in the arrival room");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fixtures_leave_the_rest_of_the_deck_as_it_was() {
        for seed in 1..300 {
            for deck in 0..3 {
                let bare = draft(seed, deck, 3).layout;
                let full = generate(seed, deck, 3);
                assert!(bare.tiles.iter().flatten().all(|&c| !matches!(c, 'm' | 'a')), "seed {seed} deck {deck}: no fixtures yet");
                for (y, (was, now)) in bare.tiles.iter().zip(&full.tiles).enumerate() {
                    for (x, (&was, &now)) in was.iter().zip(now).enumerate() {
                        if matches!(now, 'm' | 'a') {
                            assert!(matches!(was, '.' | ','), "seed {seed} deck {deck}: {now:?} on {was:?} at ({x},{y})");
                        } else {
                            assert_eq!(was, now, "seed {seed} deck {deck}: ({x},{y}) changed");
                        }
                    }
                }
                assert_eq!((bare.spawn, bare.vault, bare.gate, bare.keeper), (full.spawn, full.vault, full.gate, full.keeper));
            }
        }
    }

    #[test]
    fn blockades_stand_in_doorways_where_corridors_meet_rooms() {
        let (mut short, mut no_acid) = (0, 0);
        for decks in [1, 3] {
            for seed in 1..400 {
                for deck in 0..decks {
                    let Draft { rooms, .. } = draft(seed, deck, decks);
                    let layout = generate(seed, deck, decks);
                    let tiles = &layout.tiles;
                    let at = |(x, y): (usize, usize)| tiles[y][x];
                    let doors: usize = rooms[1..].iter().map(|room| doorways(tiles, room).len()).sum();
                    let (barriers, sprayers) = (2 + deck as usize, 1 + deck as usize);
                    let want = barriers.min(doors) + sprayers.min(doors.saturating_sub(barriers));
                    assert_eq!(layout.blockades.len(), want, "seed {seed} deck {deck}/{decks}: {doors} doorways");
                    // Barriers first, then sprayers.
                    let kinds: Vec<BlockadeKind> = layout.blockades.iter().map(|&(kind, _)| kind).collect();
                    let first = barriers.min(doors);
                    assert!(kinds[..first].iter().all(|&k| k == BlockadeKind::Barrier), "seed {seed} deck {deck}/{decks}: {kinds:?}");
                    assert!(kinds[first..].iter().all(|&k| k == BlockadeKind::Acid), "seed {seed} deck {deck}/{decks}: {kinds:?}");
                    short += usize::from(doors < barriers);
                    no_acid += usize::from(doors <= barriers);
                    for (i, &(_, [a, b])) in layout.blockades.iter().enumerate() {
                        let msg = format!("seed {seed} deck {deck}/{decks}: blockade {a:?} {b:?}");
                        assert!(!layout.blockades[..i].iter().any(|(_, other)| other.contains(&a) || other.contains(&b)), "{msg} twice");
                        assert!(is_open(at(a)) && is_open(at(b)) && at(a) != 'G' && at(b) != 'G', "{msg} not open");
                        // Side by side, in the wall ring of a room besides the vault's.
                        assert_eq!(a.0.abs_diff(b.0) + a.1.abs_diff(b.1), 1, "{msg} apart");
                        let vertical = a.0 == b.0;
                        let room = rooms[1..]
                            .iter()
                            .find(|room| {
                                // On one of its sides, corners aside.
                                let ring = room.grown(1);
                                if vertical {
                                    (a.0 == ring.x || a.0 == ring.x + ring.w - 1) && a.1.min(b.1) > ring.y && a.1.max(b.1) < ring.y + ring.h - 1
                                } else {
                                    (a.1 == ring.y || a.1 == ring.y + ring.h - 1) && a.0.min(b.0) > ring.x && a.0.max(b.0) < ring.x + ring.w - 1
                                }
                            })
                            .unwrap_or_else(|| panic!("{msg} not in a room's wall"));
                        assert!(!rooms[0].grown(1).contains(a), "{msg} at the vault room");
                        // Walled at both ends along the wall.
                        let (lo, hi) = (if vertical { a.1.min(b.1) } else { a.0.min(b.0) }, if vertical { a.1.max(b.1) } else { a.0.max(b.0) });
                        let ends = if vertical { [(a.0, lo - 1), (a.0, hi + 1)] } else { [(lo - 1, a.1), (hi + 1, a.1)] };
                        assert!(ends.iter().all(|&end| at(end) == '#'), "{msg} not walled at its ends");
                        // Open floor through it, from the room to the corridor.
                        for (x, y) in [a, b] {
                            let across = if vertical { [(x - 1, y), (x + 1, y)] } else { [(x, y - 1), (x, y + 1)] };
                            assert!(across.iter().all(|&t| is_open(at(t))), "{msg}: shut off across ({x},{y})");
                            assert!(across.iter().any(|&t| room.contains(t)), "{msg}: not into the room");
                        }
                    }
                }
            }
        }
        // Most decks have doorways enough.
        assert!(short < 100, "{short} decks short of doorways");
        assert!(no_acid < 200, "{no_acid} decks without a sprayer");
    }

    #[test]
    fn sprayers_leave_the_barriers_as_they_were() {
        for seed in 1..300 {
            for deck in 0..3 {
                let Draft { rooms, attempt, .. } = draft(seed, deck, 3);
                let full = generate(seed, deck, 3);
                // The barriers picked just as they were before there were sprayers.
                let mut rng = Gen::new(seed ^ BLOCKADE_SALT, deck, attempt);
                let mut doors: Vec<[(usize, usize); 2]> = rooms[1..].iter().flat_map(|room| doorways(&full.tiles, room)).collect();
                let want = (2 + deck as usize).min(doors.len());
                let before: Vec<[(usize, usize); 2]> = (0..want).map(|_| doors.swap_remove(rng.range(0, doors.len() - 1))).collect();
                let barriers: Vec<[(usize, usize); 2]> =
                    full.blockades.iter().filter(|(kind, _)| *kind == BlockadeKind::Barrier).map(|&(_, tiles)| tiles).collect();
                assert_eq!(barriers, before, "seed {seed} deck {deck}");
            }
        }
    }

    #[test]
    fn decks_have_more_sprayers_the_deeper_they_go() {
        let sprayers = |deck: u8| -> usize {
            (1..100).map(|seed| generate(seed, deck, 3).blockades.iter().filter(|(kind, _)| *kind == BlockadeKind::Acid).count()).sum()
        };
        let counts = [sprayers(0), sprayers(1), sprayers(2)];
        assert!(counts[0] > 0 && counts[0] < counts[1] && counts[1] < counts[2], "{counts:?}");
    }

    #[test]
    fn blockades_leave_every_tile_as_it_was() {
        for seed in 1..300 {
            for deck in 0..3 {
                // The deck built without them: the draft and its fixtures.
                let Draft { mut layout, attempt, rooms, start } = draft(seed, deck, 3);
                let mut rng = Gen::new(seed ^ FIXTURE_SALT, deck, attempt);
                let rooms: Vec<Rect> = (1..rooms.len()).filter(|&i| i != start).map(|i| rooms[i]).collect();
                place_fixtures(&mut rng, &mut layout.tiles, &rooms, deck);
                let full = generate(seed, deck, 3);
                assert!(layout.blockades.is_empty());
                assert_eq!(layout.tiles, full.tiles, "seed {seed} deck {deck}");
                assert_eq!((layout.spawn, layout.vault, layout.gate, layout.keeper), (full.spawn, full.vault, full.gate, full.keeper));
            }
        }
    }

    #[test]
    fn same_seed_same_blockades() {
        for deck in 0..3 {
            assert_eq!(generate(42, deck, 3).blockades, generate(42, deck, 3).blockades);
        }
        assert!((1..20).any(|seed| generate(seed, 1, 3).blockades != generate(seed + 1, 1, 3).blockades));
    }

    #[test]
    fn tanks_turn_up_only_from_the_second_deck_on() {
        let tanks = |seed: u32, deck: u8| generate(seed, deck, 3).tiles.iter().flatten().filter(|&&t| t == 't').count();
        let mut deeper = [0; 3];
        for seed in 1..200 {
            for (deck, count) in deeper.iter_mut().enumerate() {
                let found = tanks(seed, deck as u8);
                assert_eq!(found, tanks(seed, deck as u8), "seed {seed} deck {deck}: the same every time");
                *count += found;
            }
        }
        assert_eq!(deeper[0], 0, "never on the first deck");
        assert!(deeper[1] > 0 && deeper[2] > deeper[1], "{deeper:?}");
        // Rarer than brutes, deck for deck.
        for deck in 1..3 {
            let table = guard_table(deck);
            let weight = |c: char| table.iter().find(|(k, _)| *k == c).map_or(0, |(_, w)| *w);
            assert!(weight('t') > 0 && weight('t') < weight('b'), "deck {deck}");
        }
    }

    #[test]
    fn same_seed_same_deck() {
        assert_eq!(generate(42, 1, 3).tiles, generate(42, 1, 3).tiles);
        assert_ne!(generate(42, 1, 3).tiles, generate(43, 1, 3).tiles);
        assert_eq!(generate(42, 2, 3).tiles, generate(42, 2, 3).tiles);
        assert_eq!(generate(42, 2, 3).vault, generate(42, 2, 3).vault);
        assert_eq!(generate(42, 2, 3).gate, generate(42, 2, 3).gate);
    }
}
