use bevy::prelude::*;
use bevy_replicon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::combat::{FxKind, Health, fx};
use crate::mission::Alarm;
use crate::net::{LocalPlayer, authority};
use crate::player::{Controls, PirateStatus, Player};
use crate::hud::{self, HudSlot};
use crate::kiosk::{self, ANTIMATTER_COLOR, AntimatterTank, Blockade, BlockadeKind, TankState, VendPick, VendingMachine};
use crate::perks::PerkKind;
use crate::guns::Arsenal;
use crate::survival::{LUCKY_COLOR, LUCKY_PRICE, LuckyBox, LuckyPrize};
use crate::vault::{VAULT_REACH, Vault};
use crate::{GameState, Level};

/// Loot this close can be taken; it comes before any deck fixture in reach.
pub const PICKUP_RADIUS: f32 = 14.0;
/// The prompt's colour when the haul won't cover a fixture's price.
const SHORT_COLOR: Color = Color::srgb(1.0, 0.4, 0.35);

pub struct LootPlugin;

impl Plugin for LootPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            pick_up_loot.run_if(in_state(GameState::Playing)).run_if(authority),
        );
    }
}

pub struct LootViewPlugin;

impl Plugin for LootViewPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(dress_loot)
            .add_systems(Startup, spawn_hud)
            .add_systems(Update, (bob_loot, update_hud, update_shop));
    }
}

#[derive(Component, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LootKind {
    CreditChip,
    GoldIngot,
    DataCrystal,
    AlienRelic,
    PlasmaCell,
    WeaponCrate,
}

impl LootKind {
    pub fn from_char(c: char) -> Option<Self> {
        Some(match c {
            'c' => Self::CreditChip,
            'i' => Self::GoldIngot,
            'x' => Self::DataCrystal,
            'r' => Self::AlienRelic,
            'p' => Self::PlasmaCell,
            'w' => Self::WeaponCrate,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::CreditChip => "Credit Chip",
            Self::GoldIngot => "Gold Ingot",
            Self::DataCrystal => "Data Crystal",
            Self::AlienRelic => "Alien Relic",
            Self::PlasmaCell => "Plasma Cell",
            Self::WeaponCrate => "Weapon Crate",
        }
    }

    pub fn value(self) -> u32 {
        match self {
            Self::CreditChip => 100,
            Self::PlasmaCell => 250,
            Self::GoldIngot => 400,
            Self::DataCrystal => 650,
            Self::WeaponCrate => 800,
            Self::AlienRelic => 1500,
        }
    }

    fn sprite(self) -> &'static str {
        match self {
            Self::CreditChip => "sprites/loot/credit_chip.png",
            Self::GoldIngot => "sprites/loot/gold_ingot.png",
            Self::DataCrystal => "sprites/loot/data_crystal.png",
            Self::AlienRelic => "sprites/loot/alien_relic.png",
            Self::PlasmaCell => "sprites/loot/plasma_cell.png",
            Self::WeaponCrate => "sprites/loot/weapon_crate.png",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::CreditChip => Color::srgb(0.45, 0.65, 1.0),
            Self::GoldIngot => Color::srgb(1.0, 0.84, 0.3),
            Self::DataCrystal => Color::srgb(0.5, 0.92, 1.0),
            Self::AlienRelic => Color::srgb(0.75, 0.45, 1.0),
            Self::PlasmaCell => Color::srgb(0.45, 1.0, 0.5),
            Self::WeaponCrate => Color::srgb(0.7, 0.8, 0.45),
        }
    }
}

#[derive(Component)]
struct LootSprite {
    phase: f32,
}

#[derive(Component)]
struct HaulText;

#[derive(Component)]
struct PromptText;

#[derive(Component)]
struct PromptPanel;

#[derive(Component)]
struct ItemsText;

pub fn spawn_loot(commands: &mut Commands, kind: LootKind, pos: Vec2) {
    commands.spawn((Level, Replicated, kind, Transform::from_translation(pos.extend(5.0))));
}

fn dress_loot(
    add: On<Add<LootKind>>,
    mut commands: Commands,
    assets: Res<AssetServer>,
    loot: Query<(&LootKind, &Transform)>,
) {
    let Ok((kind, transform)) = loot.get(add.entity) else { return };
    let pos = transform.translation.truncate();
    commands.entity(add.entity).insert(Visibility::default()).with_children(|parent| {
        parent.spawn((
            Sprite::from_image(assets.load("sprites/shadow.png")),
            Transform::from_xyz(0.0, -1.0, -0.1),
        ));
        parent.spawn((
            LootSprite { phase: pos.x * 0.37 + pos.y * 0.11 },
            Sprite::from_image(assets.load(kind.sprite())),
        ));
    });
}

fn bob_loot(time: Res<Time>, mut sprites: Query<(&LootSprite, &mut Transform)>) {
    let t = time.elapsed_secs();
    for (loot, mut transform) in &mut sprites {
        transform.translation.y = ((t * 2.5 + loot.phase).sin() * 1.5 + 1.5).round();
    }
}

fn nearest_loot<'a>(
    player: Vec2,
    loot: impl Iterator<Item = (Entity, &'a LootKind, &'a Transform)>,
) -> Option<(Entity, LootKind, Vec2)> {
    loot.map(|(e, k, t)| (e, *k, t.translation.truncate()))
        .filter(|(_, _, p)| p.distance(player) <= PICKUP_RADIUS)
        .min_by(|a, b| a.2.distance(player).total_cmp(&b.2.distance(player)))
}

fn pick_up_loot(
    mut commands: Commands,
    mut alarm: ResMut<Alarm>,
    mut players: Query<(&mut Player, &Health, &Controls, &Transform)>,
    loot: Query<(Entity, &LootKind, &Transform)>,
) {
    let mut taken = Vec::new();
    for (mut player, health, controls, transform) in &mut players {
        if !controls.interact || health.is_dead() || player.status != PirateStatus::Active {
            continue;
        }
        let available = loot.iter().filter(|(e, _, _)| !taken.contains(e));
        let Some((entity, kind, pos)) = nearest_loot(transform.translation.truncate(), available) else {
            continue;
        };

        taken.push(entity);
        commands.entity(entity).despawn();
        player.credits += kind.value();
        player.items += 1;
        alarm.loot_taken(kind);
        fx(&mut commands, FxKind::Popup(kind.value()), pos, 0.0, kind.color());
    }
}

/// A deck fixture in reach of E.
#[derive(Clone, Copy)]
enum Fixture {
    Vending(VendingMachine),
    Tank(AntimatterTank),
    Blockade(Blockade),
    Lucky(LuckyBox),
}

/// What E uses for a pirate standing somewhere.
enum InReach {
    Loot(LootKind),
    Fixture(Fixture),
}

/// Loose loot in reach comes first, then the fixture the host would pick
/// (`kiosk::nearest_fixture`). A spent container has nothing left to offer,
/// so it never stands in front of anything else; a blocker of either kind,
/// running or not, and a lucky box, rolling or not, always take the press.
fn in_reach(
    pos: Vec2,
    loot: &Query<(Entity, &LootKind, &Transform)>,
    machines: &Query<(&VendingMachine, &Transform)>,
    tanks: &Query<(&AntimatterTank, &Transform)>,
    blockades: &Query<(&Blockade, &Transform)>,
    lucky: &Query<(&LuckyBox, &Transform)>,
) -> Option<InReach> {
    if let Some((_, kind, _)) = nearest_loot(pos, loot.iter()) {
        return Some(InReach::Loot(kind));
    }
    let machines = machines.iter().map(|(m, t)| (Fixture::Vending(*m), t.translation.truncate()));
    let tanks = tanks
        .iter()
        .filter(|(a, _)| a.state != TankState::Spent)
        .map(|(a, t)| (Fixture::Tank(*a), t.translation.truncate()));
    let blockades = blockades.iter().map(|(b, t)| (Fixture::Blockade(*b), t.translation.truncate()));
    let lucky = lucky.iter().map(|(l, t)| (Fixture::Lucky(*l), t.translation.truncate()));
    kiosk::nearest_fixture(pos, machines.chain(tanks).chain(blockades).chain(lucky)).map(InReach::Fixture)
}

/// What E does at `fixture` with `credits` in the haul and `pick` picked on
/// a vending machine's menu, and in what colour, for the pirate `you` (their
/// `Player::owner` and guns, once they have them).
fn fixture_prompt(fixture: Fixture, credits: u32, pick: PerkKind, you: (u64, Option<&Arsenal>)) -> (String, Color) {
    let (owner, arsenal) = you;
    let slot = arsenal.map_or(0, Arsenal::current);
    match fixture {
        Fixture::Vending(m) if !m.ready() => (format!("Restocking  -  {}s", m.restock), hud::DIM),
        Fixture::Vending(m) if credits < m.price(pick) => {
            (format!("{}  -  need {}", pick.name(), hud::credits(m.price(pick))), SHORT_COLOR)
        }
        Fixture::Vending(m) => (format!("Buy {}  ({})", pick.name(), hud::credits(m.price(pick))), pick.color()),
        Fixture::Tank(a) if a.state != TankState::Idle => ("Armed  -  lure a guard close".into(), ANTIMATTER_COLOR),
        Fixture::Tank(a) if credits < a.price => (format!("Anti-matter  -  need {} cr", a.price), SHORT_COLOR),
        Fixture::Tank(a) => (format!("Arm anti-matter  ({} cr)", a.price), ANTIMATTER_COLOR),
        Fixture::Blockade(b) if b.raised() => {
            let what = match b.kind {
                BlockadeKind::Barrier => "Blockade up",
                BlockadeKind::Acid => "Acid spraying",
            };
            (format!("{what}  -  {}s", b.up), b.color().mix(&hud::DIM, 0.4))
        }
        Fixture::Blockade(b) if credits < b.price => {
            let what = match b.kind {
                BlockadeKind::Barrier => "Blockade",
                BlockadeKind::Acid => "Acid spray",
            };
            (format!("{what}  -  need {} cr", b.price), SHORT_COLOR)
        }
        Fixture::Blockade(b) => {
            let what = match b.kind {
                BlockadeKind::Barrier => "Raise blockade",
                BlockadeKind::Acid => "Start acid spray",
            };
            (format!("{what}  ({} cr)", b.price), b.color())
        }
        Fixture::Lucky(l) if l.rolling => ("Rolling...".into(), LUCKY_COLOR),
        Fixture::Lucky(l) if let Some(prize) = l.waiting_for(owner) => {
            let line = match prize {
                // One already carried is boosted where it is, whatever's in hand.
                LuckyPrize::Gun(kind) if let Some((at, boosted)) = arsenal.and_then(|a| a.slot_of(kind)) => {
                    let what = if boosted { "Refill" } else { "Upgrade to" };
                    format!("{what} {} in slot {}  ({}s)", prize.name(), at + 1, l.offer)
                }
                LuckyPrize::Gun(_) => format!("Take {} into slot {}  ({}s)", prize.name(), slot + 1, l.offer),
                LuckyPrize::Perk(_) => format!("Put {} on slot {}  ({}s)", prize.name(), slot + 1, l.offer),
            };
            (line, prize.color())
        }
        Fixture::Lucky(l) if l.offer > 0 => match l.prize {
            Some(prize) => (format!("{}  -  not yours  ({}s)", prize.name(), l.offer), prize.color().mix(&hud::DIM, 0.3)),
            None => (format!("Lucky box  -  ready in {}s", l.cooldown), hud::DIM),
        },
        Fixture::Lucky(l) if !l.ready() => match l.prize {
            Some(prize) => (format!("{}  -  ready in {}s", prize.name(), l.cooldown), prize.color().mix(&hud::DIM, 0.3)),
            None => (format!("Lucky box  -  ready in {}s", l.cooldown), hud::DIM),
        },
        Fixture::Lucky(_) if credits < LUCKY_PRICE => (format!("Lucky box  -  need {LUCKY_PRICE} cr"), SHORT_COLOR),
        Fixture::Lucky(_) => (format!("Roll the lucky box  ({LUCKY_PRICE} cr)"), LUCKY_COLOR),
    }
}

/// A vending machine's menu, over the E prompt while the local pirate stands
/// at a ready one.
#[derive(Component)]
struct ShopPanel;

/// One perk's row on the menu, or a piece of it.
#[derive(Component, Clone, Copy)]
struct ShopPart(PerkKind, Part);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Row,
    Marker,
    Icon,
    Name,
    Category,
    Price,
}

fn spawn_hud(mut commands: Commands, assets: Res<AssetServer>, slots: Query<(Entity, &HudSlot)>) {
    // Stacked at the right of the card's header: what you're carrying out.
    commands.entity(hud::slot(&slots, HudSlot::Haul)).with_children(|haul| {
        haul.spawn(hud::text("HAUL", 10.0, hud::LABEL));
        // Never wrapped: a big haul squeezes the name beside it instead.
        haul.spawn((HaulText, hud::text("", 16.0, hud::GOLD), TextLayout::no_wrap()));
        haul.spawn((ItemsText, hud::text("", 11.0, hud::DIM), TextLayout::no_wrap()));
    });

    commands.entity(hud::slot(&slots, HudSlot::Prompt)).with_children(|slot| {
        // Small rows, so the menu stays low on the screen, clear of the
        // pirate in the middle. The columns are fixed, so they line up.
        slot.spawn((
            ShopPanel,
            hud::panel(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(6.0)),
                margin: UiRect::bottom(Val::Px(6.0)),
                display: Display::None,
                ..default()
            }),
        ))
        .with_children(|shop| {
            shop.spawn(Node {
                column_gap: Val::Px(10.0),
                align_items: AlignItems::Center,
                margin: UiRect::bottom(Val::Px(3.0)),
                ..default()
            })
            .with_children(|header| {
                header.spawn((hud::text("VENDING", 10.0, hud::LABEL), Node { flex_grow: 1.0, ..default() }));
                header.spawn(hud::key_hint("WHEEL", "choose"));
                header.spawn(hud::key_hint("E", "buy"));
            });
            for kind in PerkKind::ALL {
                shop.spawn((
                    ShopPart(kind, Part::Row),
                    Node {
                        column_gap: Val::Px(5.0),
                        align_items: AlignItems::Center,
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(1.0)),
                        border: UiRect { left: Val::Px(2.0), ..UiRect::all(Val::Px(1.0)) },
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    BorderColor::all(Color::NONE),
                    children![
                        (ShopPart(kind, Part::Marker), hud::text(">", 12.0, Color::NONE)),
                        (
                            ShopPart(kind, Part::Icon),
                            ImageNode::new(assets.load(kind.sprite())),
                            Node {
                                width: Val::Px(16.0),
                                height: Val::Px(16.0),
                                flex_shrink: 0.0,
                                ..default()
                            },
                        ),
                        (
                            ShopPart(kind, Part::Name),
                            hud::text(kind.name(), 12.0, kind.color()),
                            TextLayout::no_wrap(),
                            Node { min_width: Val::Px(82.0), ..default() },
                        ),
                        (
                            ShopPart(kind, Part::Category),
                            hud::text(kind.category(), 10.0, hud::LABEL),
                            TextLayout::no_wrap(),
                            Node { min_width: Val::Px(46.0), ..default() },
                        ),
                        (
                            ShopPart(kind, Part::Price),
                            hud::text("", 12.0, hud::GOLD),
                            TextLayout::new(Justify::Right, LineBreak::NoWrap),
                            Node { min_width: Val::Px(58.0), flex_grow: 1.0, ..default() },
                        ),
                    ],
                ));
            }
        });

        slot.spawn((
            PromptPanel,
            hud::panel(Node {
                column_gap: Val::Px(10.0),
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                display: Display::None,
                ..default()
            }),
            children![hud::key_cap("E"), (PromptText, hud::text("", 17.0, Color::WHITE))],
        ));
    });
}

#[allow(clippy::too_many_arguments)]
fn update_hud(
    player: Option<Single<(&Player, &Transform, Option<&VendPick>, Option<&Arsenal>), With<LocalPlayer>>>,
    loot: Query<(Entity, &LootKind, &Transform)>,
    vaults: Query<(&Vault, &Transform)>,
    machines: Query<(&VendingMachine, &Transform)>,
    tanks: Query<(&AntimatterTank, &Transform)>,
    blockades: Query<(&Blockade, &Transform)>,
    lucky: Query<(&LuckyBox, &Transform)>,
    mut haul_text: Single<&mut Text, (With<HaulText>, Without<ItemsText>, Without<PromptText>)>,
    mut items_text: Single<&mut Text, (With<ItemsText>, Without<PromptText>)>,
    mut panel: Single<&mut Node, With<PromptPanel>>,
    prompt: Single<(&mut Text, &mut TextColor), With<PromptText>>,
) {
    let Some(player) = player else { return };
    let (player, transform, pick, arsenal) = *player;
    let you = (player.owner, arsenal);
    haul_text.set_if_neq(Text(hud::credits(player.credits)));
    let items = if player.items == 1 { "1 item".into() } else { format!("{} items", player.items) };
    items_text.set_if_neq(Text(items));

    // The vault takes a while anyway, so it comes after anything else in reach.
    let pos = transform.translation.truncate();
    let pick = pick.copied().unwrap_or_default().kind();
    let shown = match in_reach(pos, &loot, &machines, &tanks, &blockades, &lucky) {
        Some(InReach::Loot(kind)) => Some((format!("Take {}  ({} cr)", kind.name(), kind.value()), kind.color())),
        Some(InReach::Fixture(fixture)) => Some(fixture_prompt(fixture, player.credits, pick, you)),
        None => vaults
            .iter()
            .find(|(v, t)| v.bars > 0 && t.translation.truncate().distance(pos) <= VAULT_REACH)
            .map(|(v, _)| {
                let left = if v.bars == 1 { "1 bar left".into() } else { format!("{} bars left", v.bars) };
                (format!("Hold to loot the {} vault  ({left})", v.tier.name()), v.tier.color())
            }),
    };
    let display = if shown.is_some() { Display::Flex } else { Display::None };
    if panel.display != display {
        panel.display = display;
    }
    if let Some((line, tint)) = shown {
        let (mut text, mut color) = prompt.into_inner();
        text.set_if_neq(Text(line));
        color.set_if_neq(TextColor(tint));
    }
}

/// Opens the menu while E would use a ready vending machine and the local
/// pirate is in play to browse it: every perk with
/// its price there, gold if the haul covers it. The picked one is lit in its
/// colour and marked; the rest are dimmed.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn update_shop(
    player: Option<Single<(&Player, &Health, &Transform, Option<&VendPick>), With<LocalPlayer>>>,
    loot: Query<(Entity, &LootKind, &Transform)>,
    machines: Query<(&VendingMachine, &Transform)>,
    tanks: Query<(&AntimatterTank, &Transform)>,
    blockades: Query<(&Blockade, &Transform)>,
    lucky: Query<(&LuckyBox, &Transform)>,
    panel: Single<(&mut Node, &mut BorderColor), (With<ShopPanel>, Without<ShopPart>)>,
    mut parts: Query<(
        &ShopPart,
        Option<&mut BackgroundColor>,
        Option<&mut BorderColor>,
        Option<&mut ImageNode>,
        Option<&mut Text>,
        Option<&mut TextColor>,
    )>,
) {
    let (mut node, mut accent) = panel.into_inner();
    let open = player.as_ref().and_then(|p| {
        let (player, health, transform, pick) = **p;
        // The host only lets a pirate in play browse.
        if health.is_dead() || player.status != PirateStatus::Active {
            return None;
        }
        match in_reach(transform.translation.truncate(), &loot, &machines, &tanks, &blockades, &lucky) {
            Some(InReach::Fixture(Fixture::Vending(m))) if m.ready() => Some((m, player.credits, pick.copied().unwrap_or_default().kind())),
            _ => None,
        }
    });
    let display = if open.is_some() { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
    let Some((machine, credits, pick)) = open else { return };
    accent.set_if_neq(BorderColor { top: pick.color(), ..BorderColor::all(hud::EDGE) });
    for (&ShopPart(kind, part), background, border, image, text, color) in &mut parts {
        let picked = kind == pick;
        let fade = |c: Color| if picked { c } else { c.with_alpha(c.alpha() * 0.4) };
        let price = machine.price(kind);
        let tint = match part {
            Part::Row => {
                if let Some(mut background) = background {
                    background.set_if_neq(BackgroundColor(if picked { kind.color().with_alpha(0.16) } else { Color::NONE }));
                }
                if let Some(mut border) = border {
                    let lit = BorderColor { left: kind.color(), ..BorderColor::all(kind.color().with_alpha(0.35)) };
                    border.set_if_neq(if picked { lit } else { BorderColor::all(Color::NONE) });
                }
                continue;
            }
            Part::Marker => if picked { kind.color() } else { Color::NONE },
            Part::Icon => {
                if let Some(mut image) = image {
                    let shade = fade(Color::WHITE);
                    if image.color != shade {
                        image.color = shade;
                    }
                }
                continue;
            }
            Part::Name => fade(kind.color()),
            Part::Category => fade(hud::LABEL),
            Part::Price => {
                if let Some(mut text) = text {
                    let label = hud::credits(price);
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                fade(if credits >= price { hud::GOLD } else { SHORT_COLOR })
            }
        };
        if let Some(mut color) = color {
            color.set_if_neq(TextColor(tint));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guns::GunKind;

    /// The local pirate in these prompts: who they are, and the slot in hand.
    const OWNER: u64 = 7;
    const YOU: (u64, Option<&Arsenal>) = (OWNER, None);
    use crate::kiosk::ACID_COLOR;

    #[test]
    fn a_blockade_prompt_says_what_e_does() {
        let pick = PerkKind::ALL[0];
        let down = Blockade::new(false, 0);
        assert_eq!(fixture_prompt(Fixture::Blockade(down), 300, pick, YOU).0, "Raise blockade  (300 cr)");
        let (short, tint) = fixture_prompt(Fixture::Blockade(down), 299, pick, YOU);
        assert_eq!((short.as_str(), tint), ("Blockade  -  need 300 cr", SHORT_COLOR));
        // Raised, E does nothing, however much the haul holds.
        let up = Blockade { up: 7, ..down };
        assert_eq!(fixture_prompt(Fixture::Blockade(up), 5000, pick, YOU).0, "Blockade up  -  7s");
    }

    #[test]
    fn an_acid_sprayer_prompt_says_what_e_does() {
        let pick = PerkKind::ALL[0];
        let stopped = Blockade::of(BlockadeKind::Acid, true, 0);
        assert_eq!(
            fixture_prompt(Fixture::Blockade(stopped), 450, pick, YOU),
            ("Start acid spray  (450 cr)".to_string(), ACID_COLOR)
        );
        let (short, tint) = fixture_prompt(Fixture::Blockade(stopped), 449, pick, YOU);
        assert_eq!((short.as_str(), tint), ("Acid spray  -  need 450 cr", SHORT_COLOR));
        // Running, E does nothing, however much the haul holds.
        let running = Blockade { up: 3, ..stopped };
        assert_eq!(fixture_prompt(Fixture::Blockade(running), 5000, pick, YOU).0, "Acid spraying  -  3s");
        // Priced by deck like everything else.
        let deeper = Blockade::of(BlockadeKind::Acid, false, 2);
        assert_eq!(fixture_prompt(Fixture::Blockade(deeper), 0, pick, YOU).0, "Acid spray  -  need 900 cr");
    }

    #[test]
    fn a_lucky_box_prompt_says_what_e_does() {
        let pick = PerkKind::ALL[0];
        let ready = LuckyBox::default();
        assert_eq!(
            fixture_prompt(Fixture::Lucky(ready), LUCKY_PRICE, pick, YOU),
            ("Roll the lucky box  (750 cr)".to_string(), LUCKY_COLOR)
        );
        let (short, tint) = fixture_prompt(Fixture::Lucky(ready), LUCKY_PRICE - 1, pick, YOU);
        assert_eq!((short.as_str(), tint), ("Lucky box  -  need 750 cr", SHORT_COLOR));
        // Rolling or cooling down, E does nothing, however much the haul holds.
        let rolling = LuckyBox { rolling: true, ..ready };
        assert_eq!(fixture_prompt(Fixture::Lucky(rolling), 5000, pick, YOU).0, "Rolling...");
        let prize = crate::survival::LuckyPrize::Perk(PerkKind::ShockField);
        let cooling = LuckyBox { cooldown: 6, prize: Some(prize), ..ready };
        assert_eq!(fixture_prompt(Fixture::Lucky(cooling), 5000, pick, YOU).0, "SHOCK FIELD FOR THE RUN  -  ready in 6s");
        let lost = LuckyBox { prize: None, ..cooling };
        assert_eq!(fixture_prompt(Fixture::Lucky(lost), 5000, pick, YOU).0, "Lucky box  -  ready in 6s");
        // A gun waits for whoever paid to take it into the slot in their hand.
        let gun = crate::survival::LuckyPrize::Gun(GunKind::PulseRifle);
        let mut arsenal = Arsenal::new(&[GunKind::BlasterPistol, GunKind::ScatterCannon]);
        arsenal.select(1);
        let you = (OWNER, Some(&arsenal));
        let waiting = LuckyBox { cooldown: 7, prize: Some(gun), offer: 5, taker: Some(OWNER), ..ready };
        assert_eq!(
            fixture_prompt(Fixture::Lucky(waiting), 0, pick, you),
            ("Take PULSE RIFLE MK II into slot 2  (5s)".to_string(), gun.color())
        );
        let endless = crate::survival::LuckyPrize::Perk(PerkKind::Overdrive);
        let overdrive = LuckyBox { prize: Some(endless), ..waiting };
        assert_eq!(fixture_prompt(Fixture::Lucky(overdrive), 0, pick, you).0, "Put OVERDRIVE FOR THE RUN on slot 2  (5s)");
        let theirs = LuckyBox { taker: Some(OWNER + 1), ..waiting };
        assert_eq!(fixture_prompt(Fixture::Lucky(theirs), 5000, pick, you).0, "PULSE RIFLE MK II  -  not yours  (5s)");
        // One they carry already is boosted where it is, not in the slot in
        // hand; and one that's a MK II already, refilled.
        let mut arsenal = Arsenal::new(&[GunKind::BlasterPistol, GunKind::PulseRifle]);
        let line = |arsenal: &Arsenal| fixture_prompt(Fixture::Lucky(waiting), 0, pick, (OWNER, Some(arsenal))).0;
        assert_eq!(line(&arsenal), "Upgrade to PULSE RIFLE MK II in slot 2  (5s)");
        arsenal.grant_boosted(GunKind::PulseRifle);
        assert_eq!(line(&arsenal), "Refill PULSE RIFLE MK II in slot 2  (5s)");
    }
}
