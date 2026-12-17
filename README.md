# DOZD

![DOZD](docs/preview/logo.png)

A co-op space-pirate heist game. Loot a station three decks deep, crack each
deck's vault, ride the lift down to richer ones, and get out on a hazard pad
before security overwhelms you.

## Decks

Each deck down is harder than the last: more rooms, more guards in each, and
nastier ones, and once the alarm is up, reinforcements come faster, in bigger
waves, and with more of the heavy guards. LAN games always have
reinforcements; in a solo raid they can be turned off under **SETTINGS**.

Every deck is laid out fresh from the run's seed. Decks are big, with roomy
rooms of many kinds: plain, L-shaped or cross-shaped rooms, long galleries and
great halls, some kept bare and others split by a bulkhead down the middle.
Most are fitted out with set pieces: cargo containers lying or standing in a
bay, stacked crates and tanks in storage, a reactor ringed by control desks
and machinery, or rows of server racks. Each takes up a block of tiles and
stops movement and shots just as a wall does, so they make cover for the crew
and the guards alike.

![Set pieces on each deck](docs/preview/structures.png)

Every deck's main room holds a vault, and the deeper it is, the richer:

| Deck | Vault | Bars | Each | Total |
| --- | --- | --- | --- | --- |
| 1 | Silver | 24 | 150 cr | 3,600 cr |
| 2 | Gold | 32 | 310 cr | 9,920 cr |
| 3 | Platinum | 40 | 560 cr | 22,400 cr |

Each vault room is a big armoured strongroom sealed off from the rest of the
deck behind a gate, and a boss waits inside. Step up to the gate and you call the crew
in: every living crewmate on the deck has to press Y to join you (N turns it
down, and the call lapses after 20 s). Once all have said yes, the whole crew
is let in together and the gate locks behind you until the boss is down. You
can't see the boss from outside its room.

Four kinds of boss take turns down the decks, so a heist meets three of them:

- **Vault Keeper:** fights with two floating hands. Each hand either sweeps a
  laser across where you stand, after a warning line shows where it'll burn, or
  gathers a nova orb in its palm and hurls it, arcing at whoever it passes and
  bursting on impact. Enraged, both hands attack at once and faster, lasers
  sweep wider and novas come in threes.
- **Vault Stalker:** a hulking stalker. Every 1-2 s it crouches and fans out
  its possible lunges evenly all around it, like the spokes of a wheel: four
  or five of them (five or six enraged), one always aimed at a pirate. Each
  spoke shows as a corridor exactly as wide as the lunge hits, with a fuse
  burning along it that reaches the far end the moment it goes. About half a
  second before it goes (a third enraged) it picks one, nearly always whichever
  passes closest to a pirate right then: that spoke turns white-hot and the
  rest fade. Then it lunges along it, hitting hard and
  throwing pirates aside, and half the time (three in four enraged) it
  crouches and fans out again from where it landed for a second lunge. Now and
  then it rampages instead: it rears up, then dashes wall to wall across the
  room four times (six enraged), bracing at the wall between dashes with the
  next lane showing. Each dash heads close to a pirate, and once in a while
  goes any way at all. A dash does massive damage. It stands spent for a moment
  after either attack. Stand between the spokes, or at least off the white
  one, and out of the lane.

- **Vault Brute:** a beefy, armoured brute with plenty of health.
  It only fights up close: it plods after you, raises its fists over a spot
  just in front of it, then slams it, hitting everyone in the circle hard.
  Every 12 s (9 s enraged, and once as it enrages) it roars and calls in
  guards to fight for it, a mix of every kind, all enraged as if by a Herald's war cry, more the bigger the crew and
  more again enraged; their spots glow while it roars. It keeps calling them
  in whether or not you've dealt with the last lot, so don't let them pile up.
  Each time it's worn down past three quarters, half and a quarter of its
  health, it hardens for 4 s: a steel shell clamps over it, nothing hurts it,
  and it slowly heals while its guards fight on. Plates round the shell count
  down the time left. Summoned guards drop
  ammo but never credits, and they all fall with the Brute, except any a Hacker turned: those fight on, still enraged.
- **Vault Prism:** a floating crystal with the most health of all, which
  shifts between phases. Exposed, it can be hurt by anything. Under its amber
  **aegis** it negates all damage. Behind its **mirror** shards it sends every
  bullet, grenade and nova orb back at the crew, though arcs, lasers, mines and
  blows still hurt it. It cycles exposed, aegis, exposed, mirror; enraged it
  goes in and out of both at once, with shorter exposed windows. The phase
  about to come flickers in just before it shifts, so stop shooting in time. It
  blinks anywhere in its room in a split second, its landing spot showing a
  moment before, and lashes the nearest pirates with arcs like a weaker Arc
  Coil.

A boss has a lot of health, more for a bigger crew, and enrages below half
health. Each one further down has more health and hits harder, and the last
deck's is deliberately overtuned. A raised riot shield blocks all of their
attacks, lasers, orbs, arcs, blasts and slams alike (a blast in front of its holder never reaches round it), and stops a lunge dead,
staggering the stalker; it ends a rampage too. Hacks, Blackout and shock fields don't touch them, but a Hacker's jamming does: a jammed boss's hits may whiff.
When a boss falls it drops a bounty, some ammo and a Nano Patch, and the gate
opens for good.

Only then can the vault be looted. Stand at it and hold E to pull bars out one at a time, about one every 1.2 s.
Every pirate at the vault pulls on their own, so a full crew empties it far
faster than one pirate. Firing, using your ability (a laser or riot shield
held out included) or stepping away starts the bar you're pulling over; a
sentry you dropped first keeps shooting for you. The first bar out breaches the vault: the station goes into lockdown and
sends a wave straight away, and every bar after raises the alarm a little.

The lift down only goes once the whole crew still in the heist is aboard.

### Guards

| Guard | Health | Speed | Decks | What it does |
| --- | --- | --- | --- | --- |
| Sentry Drone | 35 | 55 | All | Hovers at mid range, strafing, and fires three-round bursts |
| Stalker | 70 | 62 | All | Fast alien: winds up, then lunges. Sidestep it |
| Warden | 200 | 26 | All | Slow armoured guard: holds its ground and fires wide spreads |
| Brute | 300 | 20 | All | Plods after you and punches hard up close |
| Herald | 90 | 40 | All | Rallies on sight: a war cry that empowers guards nearby for good, or alone, a frenzy |
| Conductor | 130 | 32 | All | Wades in inside a field of small, constant jolts |
| Tank | 600 | 14 | 2 and 3 | Keeps its distance and shells you with grenades and mines |

The **Tank** is a treaded artillery guard, the toughest and slowest of them,
and too heavy to knock back. It closes in on a pirate further off than 140 px
and backs slowly away from one nearer than 60 px, and from up to 190 px away
it stops, winds up for 0.7 s, and lobs a volley every 4 s or so, taking turns:

- **Grenades:** two, scattered around where you stood. Each sits ticking
  for 2 s, then blows up everything within 40 px (35 damage at the middle,
  halving toward the edge).
- **A mine:** one, right where you stood. It ticks for 4 s, then blows up
  everything within 36 px (45 damage at the middle), but 0.6 s after landing
  it arms, and stepping within 16 px of it sets it off at once.

A landed charge shows a faint ring as wide as its blast, which brightens over
its last second, and its light blinks faster as its fuse runs down; an armed
mine also shows the small ring that sets it off. A Tank a Hacker turns lobs
its charges at the guards instead, in green. Tanks turn up from the second deck
on, rarer than Brutes, and now and then with the reinforcements once the alarm
is up.

### Fixtures

Four kinds of fixture stand around each deck, never in or at the vault room,
and vending machines and anti-matter containers never in the room you arrive
in either. All four are paid for out of the haul you're carrying, so
everything you spend is gone from what you take home.

- **Vending machines:** one per deck, two on the last. Each holds every perk,
  and its screen cycles through them.
  - Stand beside a ready machine and a menu of all six perks opens, with their
    prices.
  - The mouse wheel (LB/RB on a pad) moves the selection instead of switching
    guns. Your choice is remembered from one machine to the next.
  - E (Y on a pad) buys the selected perk, which works exactly like picking it
    up.
  - The machine then restocks for 45 s for the whole crew, with the seconds
    left on its dark screen.

  | Perk | Deck 1 | Deck 2 | Deck 3 |
  | --- | --- | --- | --- |
  | Resupply | 400 cr | 600 cr | 800 cr |
  | Recharge | 500 cr | 750 cr | 1,000 cr |
  | Nano Patch | 600 cr | 900 cr | 1,200 cr |
  | Overdrive, Shock Field | 700 cr | 1,050 cr | 1,400 cr |
  | Cloak | 800 cr | 1,200 cr | 1,600 cr |

- **Anti-matter containers:** two on the first deck, one more on each deck
  below. Press E beside one to arm it for 500 cr (750 cr on deck 2, 1,000 cr
  on deck 3).
  - It blinks for 1.5 s while it primes, giving you time to get clear.
  - Once primed, a ring shows how close a guard has to come. A guard inside
    the ring sets it off.
  - The blast reaches 88 px (5.5 tiles), dealing up to 420 damage, half that
    at its edge. That's enough to kill any ordinary guard.
  - It only hurts guards and bosses, and it's loud.
  - Any other container the blast reaches goes off too, armed or not.
  - An Annihilator round bursts on a container it touches, and every container
    its blast reaches goes off, armed or not, free of charge.
  - A spent container stays where it was as a scorched shell.

- **Blockades:** two on the first deck, one more on each deck below, each
  across a doorway two tiles wide where a corridor meets a room, with an
  emitter post on the wall at either end. Press E beside one to raise it for
  300 cr (450 cr on deck 2, 600 cr on deck 3).
  - An amber field crackles across the doorway for 12 s, with the seconds left
    beside it, and blinks over its last 2.
  - While it's up, no guard of the station's gets through the doorway.
    Pirates, hacked guards and every shot, the guards' included, pass as if it
    weren't there, so a guard held back can still shoot through it.
  - E does nothing at a blockade that's already up.
  - A Hacker's override raises one for free (see [Pirates](#pirates)).

- **Acid sprayers:** one on the first deck, one more on each deck below, each
  in a doorway of its own like a blockade, with a nozzle under a tank of acid
  on the wall at either end. Press E beside one to start it for 450 cr
  (675 cr on deck 2, 900 cr on deck 3).
  - Green acid sprays across the doorway and a little way out of it on
    either side for 10 s, with the seconds left beside it, and sputters over
    its last 2.
  - It stops no one. Everyone in the spray burns, guards and pirates alike:
    40 damage a second, and 15 more each time someone steps into it, so even
    a dash through costs something.
  - Guards, hacked ones included, march straight through and take it. The
    crew, on either side, has to take it too to get past, or wait it out.
  - E does nothing at a sprayer that's already running.
  - A Hacker's override starts one for free, too.

If loot is in reach as well, E takes the loot first; otherwise it uses the
nearest fixture.

## Getting out

Every deck has a pad. Hold it for 15 s and the pirates standing on it get out;
everyone else stays in and the heist goes on.

- **Leaving early** while crewmates stay in: you keep exactly what you looted,
  whatever happens to the crew.
- **The crew getting out** (the last pirates still in leave together): they pool
  what they carry, add a bonus of 25% of the pool for every pirate who left
  early, and split it evenly.
- **The crew dying:** everyone still in loses everything. Pirates who left
  early keep theirs.

## Challenges

About 10 s after the crew reaches a deck, the station may set challenges. Each
has a goal, lasts for the whole heist, one deck or a set time, and is for the
whole crew or one class. Completing it earns a reward, for whoever completed
it or for the whole crew. Open challenges and running rewards show under the
top-left panel. Each disappears once it's completed or failed. A streak's
clock starts with its first kill: if it runs out short of the goal, the
challenge fails.

| Challenge | For | Goal | Lasts | Reward |
|---|---|---|---|---|
| Killing Spree | Gunner | Kill 5 guards within 15 s | That deck | +30% damage for 45 s |

New challenges go in `catalog` in `src/challenge.rs`.

## Survival

Instead of a heist, hold one deck against rounds of guards that grow every
time. Pick **SOLO → SURVIVAL** in the main menu, or as the host, switch
**MODE** in the crew lobby before you start; joiners see the host's pick
beside their buttons. A solo run again, or a restart, keeps the mode.

- The deck is the first deck of the run's seed, with its blockades, acid
  sprayers and anti-matter containers, one vending machine (the one nearest
  where you arrive) and two lucky boxes.
  There's no loot, vault, boss or guards on it when you arrive; the vault
  room's gate stands open, so the room is just more floor. The lift and the
  pads do nothing: there's no getting out.
- The station is in lockdown from the start, so every guard hunts the crew.
- After a short break, round 1 starts. Each round brings more guards than the
  last, a few at a time, more for a bigger crew and nastier as the rounds go
  on. Every other round (2, 4, 6...) is a surge, with half as many guards
  again. Beat every one of them and the round is survived; a break follows
  before the next. The top of the screen shows the round and the guards left,
  or the seconds to the next one, and warns of a surge coming.
- A pirate who goes down is back in at the end of the round, beside a living
  crewmate, at half hull. Solo, going down ends the run, as does the whole
  crew going down together.
- Survival banks nothing: the run only ends with the crew wiped, and a wipe
  pays nobody.

**Streaks.** Every round you survive without going down adds one to your
streak, shown under the round. Every 3 in a row pays out: 500 cr into your
haul, hull and shield back to full, and every gun refilled. Going down starts
your streak over.

**Lucky boxes.** Press E beside a ready box to roll it for 750 cr out of the
haul. It flicks through every gun and perk for a moment, then hands you one of
them:

- **A gun, MK II** (most of the time; the Annihilator only rarely): it waits
  over the box for 6 s. Switch to the slot you want it in and press E to take
  it; if you carry that gun already, that one is boosted and refilled instead.
  Leave it and it's gone. Only whoever paid can take it. A MK II gun hits 50%
  harder, holds half as many rounds again, reloads a quarter faster and
  carries twice the spare rounds.
- **A perk that lasts:** it never runs out and survives going down.
  Overdrive is for one gun, for the rest of the run: it waits over the box
  like a gun, and the slot you're holding when you press E never uses ammo
  again (the rest use ammo as ever). Shock Field keeps going for the rest of
  the run. The perks that are usually over at once last until the round is
  beaten (or, taken between rounds, the next one): Nano Patch slowly mends
  your hull; Recharge makes your ability cool down twice as fast; Resupply
  tops up your spare rounds every few seconds. The perk list shows RUN or
  ROUND beside each. Cloak is never a prize: the first shot gives it away, so
  it can't last.

A roll never comes up with something that would do nothing for you: a Shock
Field you have already, Overdrive when every gun is endless, or a MK II you
carry that has no spare rounds to refill.

The prize shows over the box until it's ready again, about 8 s later, with
exactly what it changes under its name: each stat as it was, then the change
in green (e.g. "DAMAGE 14 -> +7", "RELOAD 0.9s -> -0.2s", or for a perk
"LASTS 8s -> the whole run"). Go down while it rolls and the prize is lost.

Built with Rust and [Bevy](https://bevyengine.org/); LAN multiplayer uses
[bevy_replicon](https://github.com/projectharmonia/bevy_replicon).

> [!IMPORTANT]
> This project has been developed entirely by Claude Opus 5.5 and is a
> prototype. I want to figure out the game itself before starting to write it
> myself.

## Screenshots

| | |
| --- | --- |
| ![Main menu](docs/screenshots/menu.png) | ![Loadout](docs/screenshots/loadout.png) |
| The main menu | Picking a class, abilities and guns: here the Hacker with Blackout |
| ![Crew lobby](docs/screenshots/lobby.png) | ![Perks](docs/screenshots/perks.png) |
| The crew lobby, with the host's room code: one of each class, picked by whoever took it | The perks lying around each deck, under **EXTRAS** |
| ![A raid](docs/screenshots/raid.png) | ![Results](docs/screenshots/results.png) |
| With its guardian down, the Gunner pulls bars out of the silver vault in its strongroom, in lockdown, with guards closing in | The crew made it out together: the pool is split between everyone on the pad |
| ![Breach vote](docs/screenshots/breach.png) | ![Vault Keeper](docs/screenshots/boss_keeper.png) |
| A crewmate calls the crew into the sealed vault: everyone has to press Y | The Vault Keeper sweeping a laser across the crew |
| ![Vault Stalker](docs/screenshots/boss_stalker.png) | ![Vault Stalker picking its route](docs/screenshots/boss_stalker_pick.png) |
| The Vault Stalker winding up: its lunges fanned out evenly around it, one through the crew, each as wide as it hits, a fuse burning down each to when it goes | Just before it goes, the lunge it picked turns white-hot and the rest fade |
| ![Vault Brute](docs/screenshots/boss_brute.png) | ![Vault Brute hardened](docs/screenshots/boss_brute_harden.png) |
| The Vault Brute roaring guards in at the glowing spots | Worn down, the Vault Brute hardens: immune and healing, its plates counting down the time left |
| ![Vault Prism](docs/screenshots/boss_prism.png) | ![Enemies](docs/screenshots/enemies.png) |
| The Vault Prism behind its mirror shards, lashing the crew with arcs | The station's guards and vault bosses, under **EXTRAS** in the main menu |
| ![Conductor](docs/screenshots/conductor.png) | ![Conductor fields](docs/screenshots/conductor_fields.png) |
| A Conductor wading into the crew: every jolt is small, but they keep coming for as long as you stay in the circle | Its field in blue for the station, orange when enraged and green when hacked, zapping guards instead of the crew and refilling the shields of pirates inside it twice as fast |

## Run

```sh
cargo run --release                    # main menu
cargo run --release -- solo            # straight into a solo run
cargo run --release -- host [port]            # host a game (default port 5000); prints its room code
cargo run --release -- join <address> <code>  # join a host, e.g. 192.168.1.20 or host:5000, with its room code
```

Release builds embed all assets, so `target/release/dozd` is a single file you
can hand to friends.

While developing, `cargo run --features dev` links Bevy dynamically so rebuilds
after an edit are much faster. Leave it off for builds you share.

## Builds

`tools/package.sh <platform>` builds a release for that platform and packs it
into `dist/`. It uses the `dist` profile, a release with full
link-time optimisation: about a third smaller and a tenth faster, but slow to
build, so everyday `--release` builds leave it off.

| Platform | Package | Holds |
| --- | --- | --- |
| `windows` | `dozd-<version>-windows-x86_64.zip` | `DOZD.exe` |
| `macos` | `dozd-<version>-macos.zip` | `DOZD.app`, one app for Apple Silicon and Intel, macOS 11+ |
| `linux` | `dozd-<version>-linux-x86_64.tar.gz` | `dozd`, for glibc distros |
| `linux-musl` | `dozd-<version>-linux-musl-x86_64.tar.gz` | `dozd`, for musl distros: Alpine, Void (musl), Chimera |
| `linux-riscv64` | `dozd-<version>-linux-riscv64.tar.gz` | `dozd`, for RISC-V glibc distros (glibc 2.30+) |
| `linux-riscv64-musl` | `dozd-<version>-linux-musl-riscv64.tar.gz` | `dozd`, for RISC-V musl distros |

The macOS app needs both Rust targets (`rustup target add aarch64-apple-darwin
x86_64-apple-darwin`). From a Mac, Windows builds cross-compile with
[cargo-xwin](https://github.com/rust-cross/cargo-xwin):
`CARGO_BUILD="cargo xwin build" tools/package.sh windows`. From a Mac or any
Linux, every Linux build cross-compiles with
[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) and
[Zig](https://ziglang.org): add the target with `rustup target add` (e.g.
`riscv64gc-unknown-linux-musl`), then `CARGO_BUILD="cargo zigbuild"
tools/package.sh linux-riscv64-musl`. Cross-builds link against a stand-in
libudev (`packaging/linux/udev-stub.c`), and load Vulkan or GL and X11 or
Wayland when the game starts. The musl ones link musl dynamically for that
(`.cargo/config.toml`), so they run on musl distros rather than everywhere.
Every Linux build needs `libudev.so.1` for gamepads: nearly every distro has
it, and on Alpine it's `apk add eudev-libs` (or `libudev-zero`).

GitHub Actions builds them all: run **Release** from the Actions tab to get
them as artifacts, or push a version tag (`git tag v0.2.0 && git push origin
v0.2.0`) to also publish them as a GitHub release.

The macOS app isn't notarized, so the first launch is blocked until it's
allowed under System Settings > Privacy & Security > **Open Anyway**, and Windows may warn about an unknown publisher (**More info** >
**Run anyway**). On Windows, the release build has no console, so
`headless` prints nothing there; use a debug build for it.

## Pirates

Pick a class, its abilities and your guns under **LOADOUT** in the main menu
before a raid: the class cards along the top pick the pirate, and the
**ABILITIES**, **GUNS** and **SKILLS** tabs under them hold their abilities,
their guns and their class's skill tree. Each class picks one passive ability,
always on, and one active ability on Q, from the ones it offers; each active's
card lists the skill paths that build on it and how far you've bought them.
Every pirate carries 3 guns, in the order you pick them. Each key is shown
beside what it changes: Q and E (a gamepad's bumpers) either side of the
classes, Shift+TAB and TAB (the triggers) either side of the tabs, LEFT and
RIGHT (the d-pad) on either side of the skill paths, ENTER (A) on the buy
button of the path picked, and ESC on DONE.

Seven guns are there from the start. The eighth, the **Annihilator**, has to
be bought first, for 15,000 cr out of the same banked credits the **SKILLS**
tab spends (the **GUNS** tab shows what you have banked). Until you buy it, its
card stays dimmed with its price; click it to buy it, and it's equipped if you
have a free slot. It fires a slow mote of the anti-matter the containers hold,
two to a magazine, that bursts on the first wall, guard or riot shield it
meets, or at the end of its 240 px range. The blast reaches 48 px, dealing up
to 170 damage, half that at its edge, and it hurts only guards and bosses. It
bursts on an anti-matter container too, setting off every container its blast
reaches. A Bulwark's mirror plate throws it back like any other shot, and a
round thrown back sets off no containers. It's bought for
good, separately in solo and multiplayer, like skill ranks. One bought solo
sits out the multiplayer sessions you host or join and is back in your
loadout for your next solo raid.

In multiplayer, a gun with a price is bought from a server: in a crew lobby,
click its card to buy it out of your multiplayer bank. The host signs a
receipt for it, which you keep, and it's equipped if you have a free slot.
Every machine has its own key (`identity.key` in the DOZD folder, made the
first time the game runs; keep it private). On joining, you prove you hold
yours and show your receipts. The host lets you carry a gun only if it signed
the receipt itself or a server it trusts did. A receipt from any other server
doesn't count there: the gun stays out of your loadout, you're told why, and
its card reads NOT TRUSTED with the price to buy it there too. A loadout
carrying a gun anyway (an older or modified game) has it swapped for the
Blaster Pistol, with a notice saying why. The bank itself is still taken on
your word.

To trust another host's receipts, add their server key to
`trusted-servers.txt` in the DOZD folder, one key a line (`#` starts a
comment), and restart the game. The crew lobby shows the server's key in its
bottom-right corner, and COPY copies it in full. A host's lobby also says how
many other servers it trusts.

Passives show as chips under your bars and on each crewmate's card, alongside
a Doctor's ward.

### Skills

What you take home from each run is banked, and the **SKILLS** tab of the
loadout spends it on your classes' skill trees. A path is bought rank by rank,
and each path builds on one active ability, doing nothing while another is
picked. The Bulwark's three paths all build on the riot shield; each one's
first rank unlocks it and every rank after improves it. The Hacker's three paths
each improve one of their abilities from the first rank, with nothing to
unlock. The Gunner's split between their actives: the laser has the focus
lens, which improves it from the first rank, and the feedback loop, whose first
rank unlocks it; the spare gun has the hot swap, also unlocked by its first
rank:

| Path | Class | Builds on | Ranks | What it does |
| --- | --- | --- | --- | --- |
| Mirror plate | Bulwark | Riot shield | 6 | Shots the shield stops fly back at the station, weaker, and sometimes wide |
| Charge siphon | Bulwark | Riot shield | 6 | Raised inside a Conductor's field, the shield drinks it and runs longer |
| Bastion | Bulwark | Riot shield | 11 | Raising the shield bubbles the crewmates nearby; the bubble soaks up harm until it pops or fades |
| Wide net | Hacker | Hack | 10 | A hack reaches further around the crosshair |
| Deep freeze | Hacker | Blackout | 10 | A blackout freezes longer and burns the frozen guards |
| Deadbolt | Hacker | Override | 10 | An override holds its blockade or acid sprayer longer, 1.2 s a rank, up to 20 s |
| Focus lens | Gunner | Laser | 10 | The laser fires longer, up to 5s, and kicks less, down to 40% |
| Feedback loop | Gunner | Laser | 6 | Every guard the laser kills keeps it firing longer and takes time off its cooldown |
| Hot swap | Gunner | Spare gun | 8 | The guns in the holster reload themselves, at 35% speed up to 120%, and one swapped out mid-reload picks up where it left off |

Each path's panel shows what it does now and what the next rank brings, with
the numbers that rank raises picked out in green.

Solo and multiplayer progress are kept apart: a solo raid banks into your
solo bank and plays with your solo ranks, and a run you host or join banks
into your multiplayer bank and plays with your multiplayer ranks. Neither
spends or unlocks anything in the other. There's nothing to switch: the
**LOADOUT** in the main menu always shows and buys into your solo progress,
and the crew lobby, which has the same class cards and tabs, always shows and
buys into your multiplayer progress, as the label at the right of the tabs
says. They're kept in `progress-solo.txt` and `progress-multiplayer.txt` in
the DOZD folder. Online, the multiplayer ranks
of the class you play go to the host with your loadout.

Online, a crew holds at most one of each class, so up to 5 pirates. Host or
join one under **MULTIPLAYER**. Hosting opens a lobby where everyone picks a
free class, their abilities and their guns, and spends their multiplayer
credits on skills, then the host starts the run;
after each run the crew returns to the lobby. Every time you host you get a
fresh room code, shown with your address: friends need both to join, and the
session is encrypted with it, so strangers who stumble on your port can't get
in or listen in. It's an 8-character code, so treat it as a lock against
passers-by rather than serious security. Click the code, or **COPY** beside it,
to put it on the clipboard, and paste it on the Join screen with Ctrl+V (Cmd+V
on a Mac): the dash fills itself in, so `k7qf29xa` and `K7QF-29XA` are the
same code. The text boxes take the arrow keys, Home and End too.

To play over the internet, put everyone on the same [Tailscale](https://tailscale.com)
tailnet. While Tailscale is up, the host screen and the lobby show the host's
Tailscale address beside the LAN one, and friends on the tailnet join with it
from anywhere.

Esc (twice, mid-run) drops you out of a run without leaving the crew: a joiner
waits in the crew lobby while the others play on, and joins back in for the
next run; the host ending the run takes the whole crew back to the lobby.
From the results screen one press does the same. In the lobby, Esc twice
leaves the crew (for the host, it closes the room for everyone). Someone who
joins mid-run lands in the lobby too: they pick a free class and press
**JOIN RUN** to drop in.

The Host and Join screens also take a display name of up to 12 characters,
remembered for next time. It shows in the lobby, over your pirate, on crew
cards and in the results; leave it blank to go by P1, P2 and so on.

Everyone in a crew has to run the same build. Each build carries a fingerprint
of the code and assets that made it, shown beside the version on the menu and
in the lobby, e.g. `v0.1.0 (b721ab11)`. A host turns away anyone on a different
build, and tells them why.

When a run ends, solo or online, the results screen lists every pirate's
kills, damage done, damage taken and the credits they picked up themselves,
before any split. An Engineer's sentry counts as theirs; hacked guards count
for nobody.

| Class | Passives | Actives (Q) |
| --- | --- | --- |
| Gunner | **Supply:** they and every crewmate, wherever they are, have a 30% chance for a shot not to use up ammo. **Ricochet:** a bullet that hits a guard has a 30% chance to bounce on into the 2 guards nearest it, for 60% of its damage | **Spare gun:** no Q, but carries a 4th gun. **Laser:** fires a beam for 3 s that cuts through every guard in its path until it reaches a wall, killing even the toughest in under a second (25 s cooldown). It kicks, so the beam shakes off your aim, you walk at under half speed and can't fire your guns while it's on, and guards hear it |
| Engineer | **Overclock:** for every crewmate, the Engineer included, wherever they are: abilities and dashes recharge 35% sooner (the riot shield's charge too), shields start refilling 35% sooner after a hit and refill in 35% less time, and the crew's sentries fire 35% faster | **Sentry gun:** drops a gun that shoots guards for 20 s (25 s cooldown). Guards shoot back at it. Q next to it picks it back up, taking time off the cooldown for the time it had left |
| Bulwark | **Rally:** they and every crewmate within reach deal 25% more damage. **Armour:** 80% more shield | **Riot shield:** raises or lowers a shield you carry in front of you, turning as you aim. No shot gets through, from either side, and you can't fire while holding it. It drains while up (10 s from full) and recharges while down (22 s from empty) |
| Hacker | **Jamming:** guards and vault bosses within reach are jammed: 35% of a guard's shots go wide and its blows whiff, and 35% of a boss's hits whiff | **Hack:** Q brings up a small circle around your crosshair, and a left click turns every guard it touches to the crew's side for good (it lights up while your crosshair is within 140 px and in your sight, and only then goes off; walls only shield guards cut off from both you and its middle), so every hack adds to the guards fighting for you (30 s cooldown). Hacked guards stick with the pirate nearest them, fight whatever comes near the crew, vault bosses included, and follow the crew through the vault gate and down the lift to the next deck. An enraged guard stays enraged once hacked. Q again or a right click calls it off. **Blackout:** freezes every guard on the deck for 4 s, even ones arriving during it, cutting off whatever attack they were winding up (40 s cooldown). **Override:** raises the [blockade](#fixtures) or starts the [acid sprayer](#fixtures) nearest your crosshair, whichever kind it is, if it's within 220 px of you, for 8 s without paying for it; its posts light up while it's the one Q would start. One already running stays on for whichever is longer. With no blocker aimed at, nothing happens and it stays ready (30 s cooldown) |
| Doctor | **Field medic:** slowly heals crewmates within reach. **Lifesteal:** they and every crewmate, wherever they are, have a 50% chance for a hit on a guard to heal them half the damage dealt (sentry shots don't count) | **Ward:** wards crewmates nearby and the Doctor against all harm for 4 s (28 s cooldown). **Leech mine:** plants a mine at your feet that arms in 0.8 s and goes off when a guard or awake vault boss comes close, blasting every guard it can see nearby for up to 110 damage (half that to a boss) and healing every pirate in the crew, wherever they are, 40% of the damage it dealt (lifesteal doesn't add to it) (14 s cooldown; up to 3 down at once, a 4th replaces the oldest) |

## Controls

| Key | Gamepad | Action |
| --- | --- | --- |
| WASD / arrows | Left stick | Move |
| Mouse | Right stick | Aim |
| Left click | Right trigger | Fire |
| Space | A (South) | Dash |
| R | X (West) | Reload |
| 1-4 / wheel | Bumpers | Switch gun |
| Q | Left trigger | Class ability (Hack: Q or left trigger to aim, left click or right trigger to hack) |
| Right click | B (East) | Call a hack off |
| E | Y (North) | Take loot or use a fixture; hold at the vault to pull bars |
| Y / N | D-pad up / down | Join / turn down a crewmate's call to breach the vault |
| Enter | Start | Play again (results screen) |
| Esc | Select | Back; twice mid-run to drop out to the crew lobby, twice in the lobby to leave the crew |

In a run, keyboard and mouse and a gamepad work side by side: the crosshair
follows whichever aimed last, and the on-screen key hints switch to the
gamepad's buttons while it's the one in use. The menus and lobby still need
the mouse and keyboard.

## Headless

Runs the game with no window, rendering or input, many times faster than real
time. Bots play the pirates, and every run is reproducible from its seed.

```sh
cargo run --release -- headless --seed 1 --runs 20
```

Options: `--seed N`, `--runs N`, `--crew 1-8`,
`--class gunner|engineer|bulwark|hacker|doctor|mixed` (bots' class; mixed rotates),
`--passive NAME` and `--active NAME` (e.g. `ricochet`, `riotshield`; for the bots whose class has it),
`--skill PATH=RANK`, repeatable (e.g. `--skill reflect=6 --skill bastion=11`; for the bots whose class has the path),
`--gun NAME`, repeatable (e.g. `--gun annihilator --gun pulserifle`; every bot's guns, as many as its slots hold, bought or not), `--bot random|idle`,
`--time SECS` (per-run limit), `--hz N` (steps per game second),
`--mode heist|survival` (see [Survival](#survival)).

## Development

```sh
cargo test
cargo clippy
python3 tools/gen_assets.py   # regenerate the pixel-art sprites in assets/
```

Game rules live in each module's main plugin (`GamePlugins`); sprites, HUD,
menus and input live in its `*ViewPlugin` (`ViewPlugins`), which headless mode
leaves out.
