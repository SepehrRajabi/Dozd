use std::f32::consts::TAU;
use std::net::{IpAddr, SocketAddr};

use bevy::app::AppExit;
use bevy::clipboard::Clipboard;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::Pressed;
use bevy::ui_widgets::{Activate, Button, ScrollArea};
use bevy::window::{CursorOptions, PrimaryWindow};

use crate::abilities::{Active, Passive};
use crate::boss::{KEEPER_COLOR, KeeperKind, PRISM_COLOR};
use crate::class::{LocalLoadout, Loadout, NAME_LEN, PirateClass, clean_name, name_allows};
use crate::guns::GunKind;
use crate::hud::LastDevice;
use crate::crew::Roster;
use crate::enemies::EnemyKind;
use crate::mission::MissionStatus;
use crate::net::{
    BuyGun, CODE_LEN, ChooseLoadout, Connection, DEFAULT_PORT, DropOut, EndSession, HOST_ID, JoinRun, LocalId, NetMode,
    Notice, StartSession, VERSION, local_ip, parse_code, parse_port, resolve, room_code, show_code, tailscale_ip,
};
use crate::loot::LootKind;
use crate::perks::PerkKind;
use crate::player::Player;
use crate::settings::{Settings, read_config, write_config};
use crate::skills::{BuyError, Part, Progress, Progression, SkillPath, Track, carries};
use crate::survival::{LUCKY_COLOR, LUCKY_PRICE, RunMode};
use crate::vault::Vault;
use crate::hud::{self, HudSlot};
use crate::room;
use crate::trust::{self, AcceptedGuns, Identity, ServerKey, TRUSTED_FILE, TrustedServers, fingerprint, key_hex};
use crate::{GameState, PIXEL_SCALE};

const GOLD: Color = Color::srgb(1.0, 0.82, 0.35);
const GOLD_FAINT: Color = Color::srgba(1.0, 0.82, 0.35, 0.3);
const BUTTON: Color = Color::srgb(0.07, 0.08, 0.14);
const BUTTON_HOVER: Color = Color::srgb(0.14, 0.15, 0.25);
const BUTTON_PRESSED: Color = Color::srgb(0.3, 0.24, 0.1);
/// A key cap's face.
const KEY_CAP: Color = Color::srgb(0.12, 0.13, 0.19);
const TEXT: Color = Color::srgb(0.9, 0.92, 1.0);
const DIM: Color = Color::srgba(0.8, 0.85, 1.0, 0.55);
const ERROR: Color = Color::srgb(1.0, 0.45, 0.4);
/// How long the "press ESC again" prompt stays armed.
const LEAVE_WINDOW: f32 = 2.5;
/// Seconds between looking up this machine's addresses, so Tailscale going up
/// or down shows while a menu is open. Each lookup is only a UDP connect, which
/// sends nothing.
const ADDRESS_REFRESH: f32 = 2.0;
/// How long COPY reads COPIED after a click.
const COPIED_TIME: f32 = 1.5;
/// COPY's label once the code is on the clipboard.
const COPIED_COLOR: Color = Color::srgb(0.45, 1.0, 0.55);

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        // Last launch's pick, ready before the first screen is drawn.
        app.insert_resource(LocalLoadout(Loadout::load().unwrap_or_default()))
            .add_sub_state::<MenuScreen>()
            .init_resource::<MenuMemory>()
            .init_resource::<LeavePrompt>()
            .init_resource::<HostAddresses>()
            .init_resource::<CopyFeedback>()
            .init_resource::<LoadoutTab>()
            .init_resource::<TreeFocus>()
            .init_resource::<SkillMessage>()
            .init_resource::<PendingGuns>()
            .add_observer(run_menu_command)
            .add_observer(skill_actions)
            .add_observer(button_actions)
            .add_observer(choice_actions)
            .add_observer(focus_field)
            .add_systems(Startup, spawn_session_hud)
            .add_systems(OnEnter(GameState::Menu), (spawn_backdrop, show_cursor))
            .add_systems(OnExit(GameState::Menu), hide_cursor)
            .add_systems(OnEnter(GameState::Lobby), (lobby_screen, spawn_backdrop, show_cursor))
            .add_systems(OnExit(GameState::Lobby), hide_cursor)
            .add_systems(OnEnter(GameState::Playing), unzoom)
            .add_systems(OnEnter(MenuScreen::Main), main_screen)
            .add_systems(OnEnter(MenuScreen::Solo), solo_screen)
            .add_systems(OnEnter(MenuScreen::Multiplayer), multiplayer_screen)
            .add_systems(OnEnter(MenuScreen::Extras), extras_screen)
            .add_systems(OnEnter(MenuScreen::Enemies), enemies_screen)
            .add_systems(OnEnter(MenuScreen::Host), host_screen)
            .add_systems(OnEnter(MenuScreen::Join), join_screen)
            .add_systems(OnEnter(MenuScreen::Loadout), loadout_screen)
            .add_systems(OnEnter(MenuScreen::Perks), perks_screen)
            .add_systems(OnEnter(MenuScreen::Settings), settings_screen)
            .add_systems(
                Update,
                (
                    edit_fields,
                    draw_fields,
                    update_host_hint,
                    show_solo_hint,
                    back_on_escape,
                    scroll_codex,
                    update_setting_values.run_if(resource_changed::<Settings>),
                )
                    .run_if(in_state(GameState::Menu)),
            )
            .add_systems(
                Update,
                (
                    loadout_keys,
                    show_loadout_tab,
                    draw_skill_tree,
                    draw_ability_paths,
                    style_skill_buttons.after(button_styles),
                    label_skill_keys,
                    show_skill_message,
                    show_track_badge,
                    show_buy_key,
                    show_gun_locks,
                )
                    .chain()
                    .run_if(in_state(MenuScreen::Loadout).or_else(in_state(GameState::Lobby))),
            )
            .add_systems(
                Update,
                (
                    button_styles,
                    update_status,
                    fit_menus,
                    hold_camera,
                    animate_backdrop,
                    fade_backdrop,
                    update_copy_buttons,
                    dress_backdrop_pirate.run_if(resource_changed::<LocalLoadout>),
                    (style_choices, show_ability_choices, update_slot_count).chain(),
                )
                    .run_if(in_state(GameState::Menu).or_else(in_state(GameState::Lobby))),
            )
            .add_systems(
                Update,
                (
                    update_lobby,
                    update_lobby_mode,
                    update_server_key,
                    equip_bought_guns,
                    send_lobby_loadout.run_if(resource_changed::<LocalLoadout>),
                )
                    .chain()
                    .run_if(in_state(GameState::Lobby)),
            )
            .add_systems(
                Update,
                (leave_on_escape, update_session_hud).run_if(not(in_state(GameState::Menu))),
            )
            .add_systems(PreUpdate, refresh_addresses);
    }
}

#[derive(SubStates, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[source(GameState = GameState::Menu)]
enum MenuScreen {
    #[default]
    Main,
    /// A solo raid or survival.
    Solo,
    /// Host or join.
    Multiplayer,
    Host,
    Join,
    /// The pirate's class, abilities and guns, and their class's skill tree.
    Loadout,
    /// Perks and enemies.
    Extras,
    Perks,
    Enemies,
    Settings,
}

impl MenuScreen {
    /// Where BACK leads from here.
    fn parent(self) -> Self {
        match self {
            Self::Host | Self::Join => Self::Multiplayer,
            Self::Perks | Self::Enemies => Self::Extras,
            _ => Self::Main,
        }
    }
}

#[derive(Component, Event, Clone, Copy, PartialEq, Eq, Debug)]
enum MenuCommand {
    /// A solo run of this mode.
    Solo(RunMode),
    OpenSolo,
    OpenMultiplayer,
    OpenHost,
    OpenJoin,
    OpenLoadout,
    /// Opens one of the loadout screen's tabs.
    ShowTab(LoadoutTab),
    /// Buys the next rank of a path.
    BuySkill(SkillPath),
    OpenExtras,
    OpenPerks,
    OpenEnemies,
    OpenSettings,
    Toggle(Setting),
    Quit,
    StartHost,
    Connect,
    Back,
    /// The host sets off from the lobby.
    StartRun,
    /// Back to the main menu from the lobby.
    Leave,
    /// Puts the room code on the clipboard, from the host screen or the lobby.
    CopyCode,
    /// Puts the session's server key on the clipboard, in full, from the lobby.
    CopyKey,
    /// A joiner waiting in the lobby drops into the crew's run.
    JoinRun,
    /// The host switches the next run between a heist and survival.
    ToggleMode,
}

/// What the player typed last time, so hosting or rejoining is one click,
/// even after restarting the game.
#[derive(Resource)]
struct MenuMemory {
    port: String,
    address: String,
    /// The last room code typed in. Only kept until the game closes: a host
    /// gets a new one each time, so an old one would only mislead.
    code: String,
}

impl Default for MenuMemory {
    fn default() -> Self {
        let mut memory = Self { port: DEFAULT_PORT.to_string(), address: String::new(), code: String::new() };
        for (key, value) in read_config(Self::FILE) {
            match key.as_str() {
                "port" if parse_port(&value).is_ok() => memory.port = value,
                "address" => memory.address = value,
                _ => {}
            }
        }
        memory
    }
}

impl MenuMemory {
    const FILE: &str = "multiplayer.txt";

    fn save(&self) {
        write_config(Self::FILE, &[("port", self.port.clone()), ("address", self.address.clone())]);
    }
}

/// What a text field holds, which decides what can be typed into it. Tab
/// steps through a screen's fields in this order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum FieldKind {
    Port,
    Address,
    /// Typed in capitals, however it's keyed, with the dash filled in (see
    /// `dash_code`).
    Code,
    /// Last, so Tab still goes from the address straight to the code.
    Name,
}

impl FieldKind {
    fn allows(self, c: char) -> bool {
        match self {
            Self::Port => c.is_ascii_digit(),
            Self::Address => c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-'),
            // The dash comes by itself, so a typed one would only be in the way.
            Self::Code => c.is_ascii_alphanumeric(),
            Self::Name => name_allows(c),
        }
    }
}

/// A room code's letters with the dash where `show_code` puts it, put in as
/// soon as the first half is typed so it reads like the host's: `K7QF-`, then
/// `K7QF-29XA`.
fn dash_code(letters: &[char]) -> String {
    let half = CODE_LEN / 2;
    let mut code: String = letters.iter().take(half).collect();
    if letters.len() >= half {
        code.push('-');
        code.extend(&letters[half..]);
    }
    code
}

#[derive(Component)]
struct TextField {
    value: String,
    /// The most it holds: characters, or a code's letters.
    max_len: usize,
    kind: FieldKind,
    /// Pressing Enter in the field runs this.
    submit: MenuCommand,
    /// Takes the typing. One field on a screen has it; Tab or a click moves it.
    focused: bool,
    /// Where typing goes, as a byte offset into `value`.
    caret: usize,
}

impl TextField {
    fn new(kind: FieldKind, value: &str, max_len: usize, submit: MenuCommand, focused: bool) -> Self {
        let mut field = Self { value: String::new(), max_len, kind, submit, focused, caret: 0 };
        field.insert(value);
        field
    }

    /// What's edited, one unit at a time, and how many units come before the
    /// caret: a code's letters without the dash, so the dash is never in the
    /// way of the caret or Backspace, or else every character.
    fn units(&self) -> (Vec<char>, usize) {
        let unit = |c: &char| self.kind != FieldKind::Code || *c != '-';
        // A caret off a character boundary (never set so) counts from the end.
        let before = self.value.get(..self.caret).unwrap_or(&self.value);
        (self.value.chars().filter(unit).collect(), before.chars().filter(unit).count())
    }

    /// Writes the units back, with the caret after the first `at` of them.
    fn set_units(&mut self, units: &[char], at: usize) {
        let at = at.min(units.len());
        if self.kind == FieldKind::Code {
            self.value = dash_code(units);
            self.caret = dash_code(&units[..at]).len();
        } else {
            self.value = units.iter().collect();
            self.caret = units[..at].iter().map(|c| c.len_utf8()).sum();
        }
    }

    /// Adds what was typed or pasted at the caret, as far as this field takes it.
    fn insert(&mut self, text: &str) {
        let (mut units, mut at) = self.units();
        for c in text.chars() {
            let c = if self.kind == FieldKind::Code { c.to_ascii_uppercase() } else { c };
            if self.kind.allows(c) && units.len() < self.max_len {
                units.insert(at, c);
                at += 1;
            }
        }
        self.set_units(&units, at);
    }

    /// Backspace: the character before the caret. Right after a code's dash,
    /// the letter before it, and the dash goes with it.
    fn backspace(&mut self) {
        let (mut units, at) = self.units();
        if at > 0 {
            units.remove(at - 1);
            self.set_units(&units, at - 1);
        }
    }

    /// Delete: the character after the caret.
    fn delete(&mut self) {
        let (mut units, at) = self.units();
        if at < units.len() {
            units.remove(at);
            self.set_units(&units, at);
        }
    }

    /// Moves the caret `by` characters, stopping at either end.
    fn step(&mut self, by: isize) {
        let (units, at) = self.units();
        self.set_units(&units, at.saturating_add_signed(by));
    }

    fn home(&mut self) {
        let (units, _) = self.units();
        self.set_units(&units, 0);
    }

    fn end(&mut self) {
        let (units, _) = self.units();
        self.set_units(&units, units.len());
    }

    /// The text either side of the caret, to draw it between them.
    fn split(&self) -> (&str, &str) {
        self.value.split_at_checked(self.caret).unwrap_or((&self.value, ""))
    }
}

/// The text before or after a field's caret.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum FieldText {
    BeforeCaret,
    AfterCaret,
}

/// Blinks on its own, so the text beside it never changes with the blink.
#[derive(Component)]
struct Caret;

/// Shown steadily while the field is empty.
#[derive(Component)]
struct Placeholder;

#[derive(Component)]
struct HostHint;

/// The room code the crew will need, shown on the host screen before hosting
/// starts so it can be passed round early; START HOSTING uses it.
#[derive(Component)]
struct HostCode(String);

/// Under the host's addresses: how a crew far away gets in.
#[derive(Component)]
struct TailscaleNote;

/// The text on a COPY button, which reads COPIED for a moment after a click
/// on it, or on what it copies: the command that copies.
#[derive(Component)]
struct CopyLabel(MenuCommand);

/// This machine's addresses for the crew to join on, looked up afresh every
/// `ADDRESS_REFRESH` seconds while they're on screen.
#[derive(Resource, Default)]
struct HostAddresses {
    lan: Option<IpAddr>,
    /// While Tailscale is up.
    tailscale: Option<IpAddr>,
    /// Seconds to the next lookup.
    next: f32,
}

impl HostAddresses {
    fn line(&self, port: u16) -> String {
        join_addresses(self.lan, self.tailscale, port, "  or over Tailscale  ")
    }
}

/// How the crew reaches this host, each address with `:port` unless the port
/// is the default: the LAN address, and while Tailscale is up the tailnet one
/// after `or`. Just the one when they're the same.
fn join_addresses(lan: Option<IpAddr>, tailscale: Option<IpAddr>, port: u16, or: &str) -> String {
    let at = |ip: IpAddr| if port == DEFAULT_PORT { ip.to_string() } else { SocketAddr::new(ip, port).to_string() };
    match (lan, tailscale) {
        (Some(lan), Some(tailscale)) if lan != tailscale => format!("{}{or}{}", at(lan), at(tailscale)),
        (_, Some(tailscale)) => format!("{}  (Tailscale)", at(tailscale)),
        (Some(lan), None) => at(lan),
        (None, None) => "<your IP>".into(),
    }
}

/// When the last COPY happened, what it copied, and whether the clipboard
/// took it.
#[derive(Resource, Default)]
struct CopyFeedback {
    timer: f32,
    failed: bool,
    /// The command that copied: only its COPY button answers.
    what: Option<MenuCommand>,
}

#[derive(Component)]
struct StatusText;

#[derive(Component)]
struct Backdrop {
    base: Vec3,
    phase: f32,
    /// Loot circles the pirate; everything else just bobs.
    orbit: Option<(Vec2, f32)>,
}

/// A pickable card on the loadout screen; styled by `style_choices`, not `button_styles`.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Class(PirateClass),
    Passive(Passive),
    Active(Active),
    Gun(GunKind),
}

/// Under a class card in the lobby: who has the class, if anyone.
#[derive(Component)]
struct ClassNote(PirateClass);

/// Shows which slot a gun card's gun sits in.
#[derive(Component)]
struct SlotBadge(GunKind);

/// A gun card's picture, dimmed while the gun is locked.
#[derive(Component)]
struct GunArt(GunKind);

/// A gun card's name, dimmed while the gun is locked.
#[derive(Component)]
struct GunName(GunKind);

/// Under a gun card's role: what it costs to buy, shown only while the
/// loadout shown can't carry it (see `show_gun_locks`).
#[derive(Component)]
struct GunPrice(GunKind);

#[derive(Component)]
struct SlotCount;

/// The backdrop pirate and the gun in their hands, dressed as the chosen loadout.
#[derive(Component)]
enum BackdropPirate {
    Body,
    Gun,
}

/// A row on the settings screen; clicking it flips or cycles the value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Setting {
    Reinforcements,
    Vsync,
    RefreshRate,
}

impl Setting {
    fn value(self, settings: &Settings) -> String {
        let on = |b: bool| if b { "ON" } else { "OFF" }.to_string();
        match self {
            Self::Reinforcements => on(settings.reinforcements),
            Self::Vsync => on(settings.vsync),
            Self::RefreshRate => settings.refresh_label(),
        }
    }
}

#[derive(Component)]
struct SettingValue(Setting);

#[derive(Component)]
struct SessionText;

#[derive(Component)]
struct LootLeftText;

#[derive(Component)]
struct LeaveText;

#[derive(Component)]
struct LeavePanel;

#[derive(Resource, Default)]
struct LeavePrompt {
    timer: f32,
}

// ---------------------------------------------------------------------------
// Screens
// ---------------------------------------------------------------------------

/// Full-screen column with the logo on top; each screen fills in the rest.
fn screen_root(commands: &mut Commands, assets: &AssetServer, screen: MenuScreen) -> Entity {
    commands
        .spawn((
            DespawnOnExit(screen),
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::top(Val::Px(56.0)),
                row_gap: Val::Px(14.0),
                ..default()
            },
            children![
                (
                    ImageNode::new(assets.load("sprites/ui/logo.png")),
                    Node {
                        width: Val::Px(38.0 * 10.0),
                        height: Val::Px(14.0 * 10.0),
                        ..default()
                    },
                ),
                (
                    Text::new("SPACE PIRATE SALVAGE"),
                    TextFont::from_font_size(18.0),
                    TextColor(GOLD),
                ),
                (
                    Text::new("Loot together. Leave together. Or don't."),
                    TextFont::from_font_size(15.0),
                    TextColor(DIM),
                    Node {
                        margin: UiRect::bottom(Val::Px(18.0)),
                        ..default()
                    },
                ),
            ],
        ))
        .id()
}

fn button(label: &str, command: MenuCommand) -> impl Bundle {
    (
        Button,
        Hovered::default(),
        command,
        Node {
            width: Val::Px(320.0),
            height: Val::Px(46.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(BUTTON),
        BorderColor::all(GOLD_FAINT),
        children![(Text::new(label), TextFont::from_font_size(20.0), TextColor(TEXT))],
    )
}

fn label(text: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (Text::new(text), TextFont::from_font_size(size), TextColor(color))
}

/// A big room code to read out, which copies itself when clicked, and the
/// small COPY button beside it doing the same.
fn copyable_code(row: &mut ChildSpawnerCommands, code: impl Bundle) {
    copyable(row, code, MenuCommand::CopyCode);
}

/// Something to read out that `copy` puts on the clipboard when it's clicked,
/// and the small COPY button beside it doing the same.
fn copyable(row: &mut ChildSpawnerCommands, shown: impl Bundle, copy: MenuCommand) {
    row.spawn((shown, Button, Hovered::default(), copy));
    row.spawn((
        Button,
        Hovered::default(),
        copy,
        Node {
            padding: UiRect::axes(Val::Px(10.0), Val::Px(3.0)),
            border: UiRect::all(Val::Px(2.0)),
            align_self: AlignSelf::Center,
            ..default()
        },
        BackgroundColor(BUTTON),
        BorderColor::all(GOLD_FAINT),
        children![(CopyLabel(copy), label("COPY", 13.0, TEXT), TextLayout::no_wrap())],
    ));
}

/// A box to type into, `width` wide; clicking it gives it the typing.
fn text_field(
    kind: FieldKind,
    value: &str,
    placeholder: &'static str,
    max_len: usize,
    width: f32,
    focused: bool,
    submit: MenuCommand,
) -> impl Bundle {
    let field = TextField::new(kind, value, max_len, submit, focused);
    let (before, after) = field.split();
    let part = |part: FieldText, text: &str| {
        (part, Text::new(text), TextFont::from_font_size(20.0), TextColor(TEXT), TextLayout::no_wrap())
    };
    let children = children![
        part(FieldText::BeforeCaret, before),
        // Zero wide in the flow, so the letters either side of it stay
        // together; the bar hangs over the gap between them.
        (
            Caret,
            Node { width: Val::Px(0.0), height: Val::Px(22.0), flex_shrink: 0.0, ..default() },
            children![(
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-1.0),
                    width: Val::Px(2.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(GOLD),
            )],
        ),
        part(FieldText::AfterCaret, after),
        // Out of the flow: hidden, it would still crowd what's typed.
        (
            Placeholder,
            Text::new(placeholder),
            TextFont::from_font_size(20.0),
            TextColor(DIM),
            TextLayout::no_wrap(),
            Node { position_type: PositionType::Absolute, left: Val::Px(15.0), ..default() },
        ),
    ];
    (
        field,
        Node {
            width: Val::Px(width),
            height: Val::Px(44.0),
            padding: UiRect::horizontal(Val::Px(12.0)),
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(Color::srgb(0.02, 0.02, 0.05)),
        BorderColor::all(GOLD),
        children,
    )
}

/// A box and the label over it, for laying boxes side by side: both screens
/// with a name box only just fit a 720 px tall window.
fn field_column() -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), ..default() }
}

/// The box for this player's display name, and the label over it.
fn name_field(parent: &mut ChildSpawnerCommands, loadout: &LocalLoadout, submit: MenuCommand) {
    parent.spawn(field_column()).with_children(|name| {
        name.spawn(label("Your name  (optional)", 14.0, DIM));
        name.spawn(text_field(FieldKind::Name, &loadout.0.name, "Mira", NAME_LEN, 200.0, false, submit));
    });
}

/// Where notices show. Wide enough that a long one, like being refused for
/// running another build, wraps to two lines: a third wouldn't leave the main
/// menu any room at 720 px tall.
fn status_line() -> impl Bundle {
    (
        StatusText,
        Text::new(""),
        TextFont::from_font_size(16.0),
        TextColor(ERROR),
        TextLayout::justify(Justify::Center),
        Node {
            max_width: Val::Px(640.0),
            margin: UiRect::top(Val::Px(6.0)),
            ..default()
        },
    )
}

/// Small print in the bottom-left corner, clear of the centred column. Its last
/// line is always the build, so players can compare theirs with a host's.
fn corner_note(text: impl Into<String>) -> impl Bundle {
    (
        label(text, 13.0, DIM),
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(14.0),
            left: Val::Px(18.0),
            ..default()
        },
    )
}

/// Under the solo menu's buttons while a mode is hovered: what that run
/// is. Out of the layout otherwise, so it only takes room while it's read.
#[derive(Component)]
struct SoloHint;

/// What a run of `mode` is, in a line.
fn mode_hint(mode: RunMode) -> String {
    match mode {
        RunMode::Heist => "Crack each deck's vault, ride the lift down, and get out with the haul".into(),
        RunMode::Survival => {
            format!("Hold one deck against ever bigger rounds of guards. Lucky boxes: {LUCKY_PRICE} cr a roll")
        }
    }
}

fn main_screen(mut commands: Commands, assets: Res<AssetServer>, loadout: Res<LocalLoadout>) {
    let root = screen_root(&mut commands, &assets, MenuScreen::Main);
    let loadout_label = format!("LOADOUT: {}", loadout.0.class.name());
    commands.entity(root).with_children(|parent| {
        parent.spawn(button("SOLO", MenuCommand::OpenSolo));
        parent.spawn(button("MULTIPLAYER", MenuCommand::OpenMultiplayer));
        parent.spawn(button(&loadout_label, MenuCommand::OpenLoadout));
        parent.spawn(button("EXTRAS", MenuCommand::OpenExtras));
        parent.spawn(button("SETTINGS", MenuCommand::OpenSettings));
        parent.spawn(button("QUIT", MenuCommand::Quit));
        parent.spawn(status_line());
        // On two lines: as one, it would reach under a long notice.
        parent.spawn(corner_note(format!("LAN co-op for up to {} pirates\n{VERSION}", PirateClass::ALL.len())));
    });
}

fn solo_screen(mut commands: Commands, assets: Res<AssetServer>) {
    let root = screen_root(&mut commands, &assets, MenuScreen::Solo);
    commands.entity(root).with_children(|parent| {
        parent.spawn(label("SOLO", 24.0, GOLD));
        parent.spawn(button("RAID", MenuCommand::Solo(RunMode::Heist)));
        parent.spawn(button("SURVIVAL", MenuCommand::Solo(RunMode::Survival)));
        parent.spawn(button("BACK", MenuCommand::Back));
        parent.spawn((SoloHint, label("", 13.0, DIM), Node { display: Display::None, ..default() }));
    });
}

fn multiplayer_screen(mut commands: Commands, assets: Res<AssetServer>) {
    let root = screen_root(&mut commands, &assets, MenuScreen::Multiplayer);
    commands.entity(root).with_children(|parent| {
        parent.spawn(label("MULTIPLAYER", 24.0, GOLD));
        parent.spawn(button("HOST A CREW", MenuCommand::OpenHost));
        parent.spawn(button("JOIN A CREW", MenuCommand::OpenJoin));
        parent.spawn(button("BACK", MenuCommand::Back));
    });
}

fn extras_screen(mut commands: Commands, assets: Res<AssetServer>) {
    let root = screen_root(&mut commands, &assets, MenuScreen::Extras);
    commands.entity(root).with_children(|parent| {
        parent.spawn(label("EXTRAS", 24.0, GOLD));
        parent.spawn(button("PERKS", MenuCommand::OpenPerks));
        parent.spawn(button("ENEMIES", MenuCommand::OpenEnemies));
        parent.spawn(button("BACK", MenuCommand::Back));
    });
}

fn settings_screen(mut commands: Commands, assets: Res<AssetServer>, settings: Res<Settings>) {
    let root = screen_root(&mut commands, &assets, MenuScreen::Settings);
    let rows = [
        (Setting::Reinforcements, "REINFORCEMENTS", "Guard waves arrive while the alarm is up, in solo raids. Always on in LAN games."),
        (Setting::Vsync, "VSYNC", "Wait for the monitor between frames. Stops tearing."),
        (Setting::RefreshRate, "REFRESH RATE", "Frames per second cap. With vsync on, the monitor's rate is the ceiling."),
    ];
    commands.entity(root).with_children(|parent| {
        for (setting, name, hint) in rows {
            parent.spawn(setting_row(setting, name, &setting.value(&settings)));
            parent.spawn((label(hint, 13.0, DIM), Node { margin: UiRect::bottom(Val::Px(6.0)), ..default() }));
        }
        parent.spawn(button("BACK", MenuCommand::Back));
    });
}

fn setting_row(setting: Setting, name: &str, value: &str) -> impl Bundle {
    (
        Button,
        Hovered::default(),
        MenuCommand::Toggle(setting),
        Node {
            width: Val::Px(440.0),
            height: Val::Px(46.0),
            padding: UiRect::horizontal(Val::Px(18.0)),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(BUTTON),
        BorderColor::all(GOLD_FAINT),
        children![
            (Text::new(name), TextFont::from_font_size(20.0), TextColor(TEXT)),
            (SettingValue(setting), Text::new(value), TextFont::from_font_size(20.0), TextColor(GOLD)),
        ],
    )
}

fn host_screen(mut commands: Commands, assets: Res<AssetServer>, memory: Res<MenuMemory>, loadout: Res<LocalLoadout>) {
    let root = screen_root(&mut commands, &assets, MenuScreen::Host);
    commands.entity(root).with_children(|parent| {
        parent.spawn(label("HOST A CREW", 24.0, GOLD));
        parent
            .spawn(Node { column_gap: Val::Px(16.0), ..default() })
            .with_children(|row| {
                row.spawn(field_column()).with_children(|port| {
                    port.spawn(label("Port", 14.0, DIM));
                    port.spawn(text_field(FieldKind::Port, &memory.port, "5000", 5, 104.0, true, MenuCommand::StartHost));
                });
                name_field(row, &loadout, MenuCommand::StartHost);
            });
        parent.spawn((HostHint, label("", 16.0, TEXT)));
        let code = room_code();
        parent
            .spawn(Node { column_gap: Val::Px(12.0), align_items: AlignItems::Baseline, ..default() })
            .with_children(|row| {
                row.spawn(label("and room code", 16.0, TEXT));
                copyable_code(row, (label(show_code(&code), 30.0, GOLD), HostCode(code)));
            });
        parent.spawn((TailscaleNote, label("", 13.0, DIM)));
        parent.spawn(button("START HOSTING", MenuCommand::StartHost));
        parent.spawn(button("BACK", MenuCommand::Back));
        parent.spawn(status_line());
        parent.spawn(corner_note(VERSION));
    });
}

fn join_screen(mut commands: Commands, assets: Res<AssetServer>, memory: Res<MenuMemory>, loadout: Res<LocalLoadout>) {
    let root = screen_root(&mut commands, &assets, MenuScreen::Join);
    commands.entity(root).with_children(|parent| {
        parent.spawn(label("JOIN A CREW", 24.0, GOLD));
        // Straight to the code when the address is already filled in from last time.
        let code_first = !memory.address.is_empty() && memory.code.is_empty();
        parent
            .spawn(Node { column_gap: Val::Px(16.0), ..default() })
            .with_children(|row| {
                row.spawn(field_column()).with_children(|address| {
                    address.spawn(label("Host address  (ip, ip:port or hostname)", 14.0, DIM));
                    address.spawn(text_field(
                        FieldKind::Address,
                        &memory.address,
                        "192.168.1.23",
                        40,
                        320.0,
                        !code_first,
                        MenuCommand::Connect,
                    ));
                });
                row.spawn(field_column()).with_children(|code| {
                    code.spawn(label("Room code  (from the host)", 14.0, DIM));
                    code.spawn(text_field(
                        FieldKind::Code,
                        &memory.code,
                        "XXXX-XXXX",
                        CODE_LEN,
                        200.0,
                        code_first,
                        MenuCommand::Connect,
                    ));
                });
                name_field(row, &loadout, MenuCommand::Connect);
            });
        parent.spawn(label("TAB switches between the boxes, and Ctrl/Cmd+V pastes", 13.0, DIM));
        parent.spawn(button("CONNECT", MenuCommand::Connect));
        parent.spawn(button("BACK", MenuCommand::Back));
        parent.spawn(status_line());
        parent.spawn(corner_note(VERSION));
    });
}

/// How wide the loadout screen's tab bar and the panels under it run: the
/// width of a row of four gun cards.
const LOADOUT_WIDTH: f32 = 4.0 * 280.0 + 3.0 * 10.0;
/// How tall the panel under the tabs is, whichever tab is open, so switching
/// tabs doesn't shift what's below.
const TAB_PANEL_HEIGHT: f32 = 280.0;
/// Room inside the frame around the open tab's panel.
const TAB_PADDING: f32 = 14.0;

/// The class cards up top pick the pirate, and the tabs under them switch
/// between their abilities, their guns and their class's skill tree.
fn loadout_screen(mut commands: Commands, assets: Res<AssetServer>, mut focus: ResMut<TreeFocus>, mut message: ResMut<SkillMessage>) {
    focus.0 = None;
    message.left = 0.0;
    commands
        .spawn((
            DespawnOnExit(MenuScreen::Loadout),
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::top(Val::Px(28.0)),
                row_gap: Val::Px(12.0),
                ..default()
            },
        ))
        .with_children(|parent| {
            parent.spawn(label("LOADOUT", 28.0, GOLD));
            class_cards(parent, &assets, false);
            tabbed_loadout(parent, &assets);
            parent.spawn((SkillMessageText, label("", 15.0, GOLD), TextLayout::no_wrap(), Node { min_height: Val::Px(18.0), ..default() }));
            parent.spawn(keyed_button("DONE", MenuCommand::Back, "ESC", "B"));
            parent.spawn(status_line());
        });
}

/// The loadout's tabs, ABILITIES, GUNS and SKILLS, on the frame that holds
/// what they open: on the loadout screen and in the crew lobby alike.
fn tabbed_loadout(parent: &mut ChildSpawnerCommands, assets: &AssetServer) {
    // The tabs, sitting on the frame that holds what they open.
    parent.spawn(Node { flex_direction: FlexDirection::Column, ..default() }).with_children(|tabbed| {
        loadout_tabs(tabbed);
        tabbed
            .spawn((
                Node {
                    padding: UiRect::all(Val::Px(TAB_PADDING)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                // Solid, to keep the backdrop out from behind the cards.
                BackgroundColor(Color::srgb(0.03, 0.035, 0.07)),
                BorderColor::all(GOLD_FAINT),
            ))
            .with_children(|frame| {
                // Picking a path: a key cap across each side edge of the
                // frame, beside the paths, shown only under SKILLS.
                for (keys, pad, left) in [("LEFT", "D-LEFT", true), ("RIGHT", "D-RIGHT", false)] {
                    let edge = Val::Px(-24.0);
                    frame
                        .spawn((
                            SkillsOnly,
                            Node {
                                position_type: PositionType::Absolute,
                                left: if left { edge } else { Val::Auto },
                                right: if left { Val::Auto } else { edge },
                                top: Val::Px(0.0),
                                bottom: Val::Px(0.0),
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            // Over the path panels' edges.
                            GlobalZIndex(1),
                        ))
                        .with_child(key_cap(keys, pad));
                }
                let panel = |tab: LoadoutTab| {
                    (
                        TabPanel(tab),
                        Node {
                            width: Val::Px(LOADOUT_WIDTH),
                            height: Val::Px(TAB_PANEL_HEIGHT),
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            row_gap: Val::Px(12.0),
                            ..default()
                        },
                    )
                };
                frame.spawn(panel(LoadoutTab::Abilities)).with_children(ability_columns);
                frame.spawn(panel(LoadoutTab::Guns)).with_children(|guns| gun_cards(guns, assets));
                // `draw_skill_tree` fills it in.
                frame.spawn((
                    SkillTree(None),
                    TabPanel(LoadoutTab::Skills),
                    Node {
                        width: Val::Px(LOADOUT_WIDTH),
                        height: Val::Px(TAB_PANEL_HEIGHT),
                        column_gap: Val::Px(16.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Stretch,
                        ..default()
                    },
                ));
            });
    });
}

/// A card on the loadout screen or in the lobby: a class, an ability or a gun.
fn card(width: f32, height: f32, direction: FlexDirection) -> Node {
    Node {
        width: Val::Px(width),
        height: Val::Px(height),
        flex_direction: direction,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        column_gap: Val::Px(12.0),
        row_gap: Val::Px(2.0),
        border: UiRect::all(Val::Px(2.0)),
        ..default()
    }
}

/// A centred row of cards that wraps, `gap` apart.
fn card_row(gap: f32) -> Node {
    Node {
        column_gap: Val::Px(gap),
        row_gap: Val::Px(gap),
        flex_wrap: FlexWrap::Wrap,
        justify_content: JustifyContent::Center,
        max_width: Val::Px(880.0),
        ..default()
    }
}

/// A card for each class, to pick which one to play.
fn class_cards(parent: &mut ChildSpawnerCommands, assets: &AssetServer, compact: bool) {
    // In the lobby, shorter, to leave room for the crew above: no tagline.
    let (height, art) = if compact { (96.0, 44.0) } else { (140.0, 64.0) };
    // Q and E, which step through them, either side.
    parent.spawn(Node { column_gap: Val::Px(14.0), align_items: AlignItems::Center, ..default() }).with_children(|row| {
        row.spawn(key_cap("Q", "LB"));
        // Wider than the gun rows, so every class fits on one line.
        row.spawn(Node { max_width: Val::Px(1100.0), ..card_row(16.0) }).with_children(|classes| {
            for class in PirateClass::ALL {
                classes
                    .spawn((
                        Button,
                        Hovered::default(),
                        Choice::Class(class),
                        card(196.0, height, FlexDirection::Column),
                        BackgroundColor(BUTTON),
                        BorderColor::all(GOLD_FAINT),
                    ))
                    .with_children(|card| {
                        card.spawn((
                            ImageNode::new(assets.load(class.sprite())),
                            Node {
                                width: Val::Px(art),
                                height: Val::Px(art),
                                ..default()
                            },
                        ));
                        card.spawn(label(class.name(), 20.0, class.color()));
                        if !compact {
                            card.spawn(label(class.perk(), 14.0, TEXT));
                        }
                        card.spawn((ClassNote(class), label("", 12.0, DIM)));
                    });
            }
        });
        row.spawn(key_cap("E", "RB"));
    });
}

/// How many guns are equipped and the credits banked to buy guns with, over
/// a card for each gun.
fn gun_cards(parent: &mut ChildSpawnerCommands, assets: &AssetServer) {
    parent.spawn(Node { column_gap: Val::Px(28.0), align_items: AlignItems::Baseline, ..default() }).with_children(|line| {
        line.spawn((SlotCount, label("", 15.0, DIM)));
        line.spawn(Node { column_gap: Val::Px(8.0), align_items: AlignItems::Baseline, ..default() }).with_children(|bank| {
            bank.spawn((label("BANKED", 13.0, DIM), TextLayout::no_wrap()));
            bank.spawn((BankCredits, label("", 15.0, GOLD), TextLayout::no_wrap()));
        });
    });
    // Four guns to a line.
    parent.spawn(Node { max_width: Val::Px(1160.0), ..card_row(10.0) }).with_children(|guns| {
        for gun in GunKind::ALL {
            let stats = gun.stats();
            guns.spawn((
                Button,
                Hovered::default(),
                Choice::Gun(gun),
                card(280.0, 60.0, FlexDirection::Row),
                BackgroundColor(BUTTON),
                BorderColor::all(GOLD_FAINT),
            ))
            .with_children(|card| {
                card.spawn((
                    GunArt(gun),
                    ImageNode::new(assets.load(stats.sprite)),
                    Node {
                        width: Val::Px(64.0),
                        height: Val::Px(32.0),
                        ..default()
                    },
                ));
                card.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Px(165.0),
                    ..default()
                })
                .with_children(|info| {
                    info.spawn((GunName(gun), label(stats.name, 16.0, TEXT)));
                    info.spawn(label(stats.role, 12.0, DIM));
                    info.spawn((GunPrice(gun), label("", 12.0, GOLD), TextLayout::no_wrap(), Node { display: Display::None, ..default() }));
                });
                card.spawn((
                    SlotBadge(gun),
                    label("", 20.0, GOLD),
                    Node {
                        width: Val::Px(14.0),
                        ..default()
                    },
                ));
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Skills: the chosen class's tree, under its own tab on the loadout screen,
// bought into with the credits banked from runs
// ---------------------------------------------------------------------------

/// A tree's path panel: three to a row, as wide as a codex card.
const PATH_WIDTH: f32 = CARD_WIDTH;
/// A path panel in a tree of only one or two.
const WIDE_PATH_WIDTH: f32 = 520.0;
/// A button that can't be used: a rank short of credits, or the tree's maxed.
const BUTTON_DULL: Color = Color::srgb(0.04, 0.04, 0.07);
/// A chosen card or tab, as the chosen class's card is lit.
const BUTTON_CHOSEN: Color = Color::srgb(0.2, 0.16, 0.07);
/// How long a word after a purchase stays up.
const SKILL_MESSAGE_TIME: f32 = 2.5;

/// A number a rank raises, once it has: bright green, like a pickup.
const UPGRADE: Color = hud::UPGRADE;
/// The note on a path whose ability isn't the one picked.
const NEEDS: Color = Color::srgb(1.0, 0.62, 0.4);

/// Which tab of the loadout screen is open under the class cards. Kept
/// while the game runs, so the screen reopens where it was left.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
enum LoadoutTab {
    /// The picks of passive and active ability.
    #[default]
    Abilities,
    /// The guns.
    Guns,
    /// The chosen class's skill tree.
    Skills,
}

impl LoadoutTab {
    const ALL: [LoadoutTab; 3] = [Self::Abilities, Self::Guns, Self::Skills];

    fn name(self) -> &'static str {
        match self {
            Self::Abilities => "ABILITIES",
            Self::Guns => "GUNS",
            Self::Skills => "SKILLS",
        }
    }

    /// The tab `by` along from this one, round the end and back.
    fn step(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|t| *t == self).unwrap_or(0) as isize;
        Self::ALL[(at + by).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// The path picked with the keys or a gamepad, by place in the tree.
#[derive(Resource, Default)]
struct TreeFocus(Option<usize>);

/// A word on the last purchase, and how long it has left up.
#[derive(Resource, Default)]
struct SkillMessage {
    text: String,
    color: Color,
    left: f32,
}

/// The banked credits, on the SKILLS tab and over the guns.
#[derive(Component)]
struct BankCredits;

/// What a tab opens, shown only while it's open.
#[derive(Component)]
struct TabPanel(LoadoutTab);

/// Holds the skill tree's path panels, shown under the SKILLS tab: rebuilt
/// when the class and active ability it was drawn for (kept here) or the
/// bank changes.
#[derive(Component)]
struct SkillTree(Option<(PirateClass, Option<Active>)>);

/// Under an active ability's card on the ABILITIES tab: the paths that build
/// on it, how far each is bought and what it does there. Filled in by
/// `draw_ability_paths`.
#[derive(Component)]
struct AbilityPaths(Active);

/// A key hint that only means anything under the SKILLS tab.
#[derive(Component)]
struct SkillsOnly;

#[derive(Component)]
struct SkillMessageText;

/// A tab or buy button on the loadout screen, styled by `style_skill_buttons`
/// rather than `button_styles`.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum SkillButton {
    Tab(LoadoutTab),
    Buy(SkillPath),
}

/// The ENTER cap in a path's buy button, shown while that path is picked
/// with the keys.
#[derive(Component)]
struct BuyKey(SkillPath);

/// Shows the ENTER cap on the buy button of the path picked with the keys,
/// and on no other.
fn show_buy_key(focus: Res<TreeFocus>, loadout: Res<LocalLoadout>, mut caps: Query<(&BuyKey, &mut Node)>) {
    let focused = focus.0.and_then(|i| SkillPath::of(loadout.0.class).nth(i));
    for (cap, mut node) in &mut caps {
        let display = if focused == Some(cap.0) { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
}

/// Says which progression, solo or multiplayer, the loadout shown spends and
/// ranks up: the main menu's is always the solo one, the crew lobby's the
/// multiplayer one. There's no switching between them, so there's no
/// mistaking which one a purchase goes to.
#[derive(Component)]
struct TrackBadge;

/// Under the `TrackBadge`: that the other progression is separate.
#[derive(Component)]
struct TrackNote;

/// Fills in the `TrackBadge` and its note for the session the loadout's in.
fn show_track_badge(
    mode: Res<NetMode>,
    mut badge: Query<&mut Text, (With<TrackBadge>, Without<TrackNote>)>,
    mut note: Query<&mut Text, (With<TrackNote>, Without<TrackBadge>)>,
    added: Query<(), Added<TrackBadge>>,
) {
    if !mode.is_changed() && added.is_empty() {
        return;
    }
    let (title, other) = match Track::of(&mode) {
        Track::Solo => ("SOLO PROGRESS", "Kept apart from multiplayer"),
        Track::Multiplayer => ("MULTIPLAYER PROGRESS", "Kept apart from solo"),
    };
    for mut text in &mut badge {
        text.0 = title.into();
    }
    for mut text in &mut note {
        text.0 = other.into();
    }
}

/// A key cap on the loadout screen naming its keys or, while a gamepad is in
/// use, its buttons.
#[derive(Component)]
struct SkillKey {
    keys: &'static str,
    pad: &'static str,
}

/// Credits as `hud::credits` shows them; a bank too big for that reads as its most.
fn bank_credits(credits: u64) -> String {
    hud::credits(u32::try_from(credits).unwrap_or(u32::MAX))
}

/// ABILITIES, GUNS and SKILLS, along the top of the frame that holds what they open,
/// with the word on the last purchase beside them.
fn loadout_tabs(parent: &mut ChildSpawnerCommands) {
    let tab = |which: LoadoutTab| {
        (
            Button,
            Hovered::default(),
            MenuCommand::ShowTab(which),
            SkillButton::Tab(which),
            Node {
                width: Val::Px(220.0),
                height: Val::Px(40.0),
                // Never squeezed by the word on a purchase beside them.
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(12.0),
                // Open at the bottom, onto the line under the tabs.
                border: UiRect { bottom: Val::Px(0.0), ..UiRect::all(Val::Px(2.0)) },
                ..default()
            },
            BackgroundColor(BUTTON),
            BorderColor::all(GOLD_FAINT),
        )
    };
    parent
        .spawn(Node {
            width: Val::Px(LOADOUT_WIDTH + 2.0 * (TAB_PADDING + 2.0)),
            column_gap: Val::Px(6.0),
            align_items: AlignItems::FlexEnd,
            ..default()
        })
        .with_children(|bar| {
            let cap_node = Node { align_self: AlignSelf::Center, ..default() };
            bar.spawn(cap_node.clone()).with_child(key_cap("SHIFT+TAB", "LT"));
            for which in LoadoutTab::ALL {
                bar.spawn(tab(which)).with_children(|tab| {
                    tab.spawn(label(which.name(), 18.0, TEXT));
                    if which == LoadoutTab::Skills {
                        tab.spawn((BankCredits, label("", 14.0, GOLD), TextLayout::no_wrap()));
                    }
                });
            }
            // Which progression this loadout spends and ranks up, at the far end.
            bar.spawn(cap_node).with_child(key_cap("TAB", "RT"));
            // Shaped like a tab, but not one: a label on the frame's corner.
            bar.spawn((
                Node {
                    height: Val::Px(40.0),
                    margin: UiRect::left(Val::Auto),
                    padding: UiRect::horizontal(Val::Px(14.0)),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::FlexEnd,
                    border: UiRect { bottom: Val::Px(0.0), ..UiRect::all(Val::Px(2.0)) },
                    ..default()
                },
                BackgroundColor(Color::srgb(0.03, 0.035, 0.07)),
                BorderColor::all(GOLD_FAINT),
            ))
            .with_children(|badge| {
                badge.spawn((TrackBadge, label("", 15.0, GOLD), TextLayout::no_wrap()));
                badge.spawn((TrackNote, label("", 12.0, DIM), TextLayout::no_wrap()));
            });
        });
}

/// A key cap naming the key that does something, or, while a gamepad is in
/// use, its button: set beside or on what it changes (see `label_skill_keys`).
fn key_cap(keys: &'static str, pad: &'static str) -> impl Bundle {
    (
        Node {
            padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
            border: UiRect { bottom: Val::Px(3.0), ..UiRect::all(Val::Px(1.0)) },
            flex_shrink: 0.0,
            ..default()
        },
        // Solid, as some sit across the frame's edge.
        BackgroundColor(KEY_CAP),
        BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.4)),
        children![(SkillKey { keys, pad }, label(keys, 12.0, TEXT), TextLayout::no_wrap())],
    )
}

/// A button with the key cap that does the same at its left.
fn keyed_button(text: &str, command: MenuCommand, keys: &'static str, pad: &'static str) -> impl Bundle {
    (
        Button,
        Hovered::default(),
        command,
        Node {
            width: Val::Px(320.0),
            height: Val::Px(46.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            column_gap: Val::Px(12.0),
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(BUTTON),
        BorderColor::all(GOLD_FAINT),
        children![key_cap(keys, pad), (Text::new(text), TextFont::from_font_size(20.0), TextColor(TEXT))],
    )
}

/// Shows the open tab's panel and its key hints, and hides the others'. The
/// hints for picking and buying paths only show for a class that has some.
fn show_loadout_tab(
    tab: Res<LoadoutTab>,
    loadout: Res<LocalLoadout>,
    mut panels: Query<(&TabPanel, &mut Node), Without<SkillsOnly>>,
    mut hints: Query<&mut Node, (With<SkillsOnly>, Without<TabPanel>)>,
    added: Query<(), Added<TabPanel>>,
) {
    if !tab.is_changed() && !loadout.is_changed() && added.is_empty() {
        return;
    }
    let shown = |on: bool| if on { Display::Flex } else { Display::None };
    let skills = *tab == LoadoutTab::Skills;
    let paths = SkillPath::of(loadout.0.class).next().is_some();
    let show = |node: &mut Mut<Node>, on: bool| {
        if node.display != shown(on) {
            node.display = shown(on);
        }
    };
    for (panel, mut node) in &mut panels {
        show(&mut node, panel.0 == *tab);
    }
    for mut node in &mut hints {
        show(&mut node, skills && paths);
    }
}

/// Fills the SKILLS tab with the chosen class's tree, a panel to each path,
/// afresh whenever the class, its active ability or the bank changes, and
/// keeps the banked credits on the tab and over the guns up to date.
fn draw_skill_tree(
    mut commands: Commands,
    progression: Res<Progression>,
    mode: Res<NetMode>,
    loadout: Res<LocalLoadout>,
    tree: Single<(Entity, &mut SkillTree)>,
    mut credits: Query<&mut Text, With<BankCredits>>,
) {
    let (entity, mut tree) = tree.into_inner();
    let (class, active) = (loadout.0.class, loadout.0.active);
    if !progression.is_changed() && !mode.is_changed() && tree.0 == Some((class, active)) {
        return;
    }
    let progress = progression.get(Track::of(&mode));
    tree.0 = Some((class, active));
    let content = bank_credits(progress.credits);
    for mut credits in &mut credits {
        if credits.0 != content {
            credits.0 = content.clone();
        }
    }
    commands.entity(entity).despawn_related::<Children>().with_children(|tree| {
        let paths: Vec<SkillPath> = SkillPath::of(class).collect();
        if paths.is_empty() {
            tree.spawn((
                label(format!("No skills for the {} yet", class.name()), 16.0, DIM),
                Node { align_self: AlignSelf::Center, ..default() },
            ));
        }
        // Three to a row fill it; fewer stand wider, centred.
        let width = if paths.len() >= 3 { PATH_WIDTH } else { WIDE_PATH_WIDTH };
        for path in paths {
            let needs = Some(path.active()).filter(|wanted| active != Some(*wanted));
            path_panel(tree, progress, path, class.color(), width, needs);
        }
    });
}

/// One path of a tree: what it does, how far it's bought, what the next rank
/// adds, and the button that buys it. `needs` is the active ability it builds
/// on when that isn't the one picked: the panel says so, and stands back a bit.
fn path_panel(
    tree: &mut ChildSpawnerCommands,
    progress: &Progress,
    path: SkillPath,
    color: Color,
    width: f32,
    needs: Option<Active>,
) {
    let (rank, max) = (progress.rank(path), path.max_rank());
    let cost = progress.next_cost(path);
    let affordable = cost.is_some_and(|c| progress.credits >= c as u64);
    let (background, edge, title) = match needs {
        Some(_) => (BUTTON_DULL, color.with_alpha(0.22), color.with_alpha(0.6)),
        None => (BUTTON, color.with_alpha(0.5), color),
    };
    tree.spawn((
        Node {
            width: Val::Px(width),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(5.0),
            padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(background),
        BorderColor::all(edge),
    ))
    .with_children(|panel| {
        panel
            .spawn(Node { justify_content: JustifyContent::SpaceBetween, align_items: AlignItems::Baseline, ..default() })
            .with_children(|heading| {
                heading.spawn((label(path.name(), 20.0, title), TextLayout::no_wrap()));
                let tint = if rank == max { GOLD } else { TEXT };
                heading.spawn((label(format!("RANK {rank} / {max}"), 14.0, tint), TextLayout::no_wrap()));
            });
        panel.spawn(label(path.blurb(), 14.0, DIM));
        if let Some(active) = needs {
            panel.spawn(label(format!("Needs {} on Q", active.name()), 12.0, NEEDS));
        }
        // A pip a rank, lit for each one bought.
        panel
            .spawn(Node { column_gap: Val::Px(4.0), margin: UiRect::vertical(Val::Px(3.0)), ..default() })
            .with_children(|pips| {
                for i in 0..max {
                    let lit = i < rank;
                    pips.spawn((
                        Node { flex_grow: 1.0, height: Val::Px(8.0), border: UiRect::all(Val::Px(1.0)), ..default() },
                        BackgroundColor(if lit { GOLD } else { Color::srgba(1.0, 1.0, 1.0, 0.05) }),
                        BorderColor::all(if lit { GOLD } else { GOLD_FAINT }),
                    ));
                }
            });
        let effect = |panel: &mut ChildSpawnerCommands, heading: String, body: &dyn Fn(&mut ChildSpawnerCommands)| {
            panel.spawn(Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(1.0), ..default() }).with_children(
                |line| {
                    line.spawn(label(heading, 12.0, DIM));
                    body(line);
                },
            );
        };
        fn plain(text: &'static str) -> impl Fn(&mut ChildSpawnerCommands) {
            move |line| {
                line.spawn(label(text, 15.0, DIM));
            }
        }
        // What it does now: nothing yet for a path that unlocks, the ability
        // as it comes for one that only improves it.
        let now = path.describe_parts(rank);
        match rank {
            0 if path.unlocks() => effect(panel, "NOW".into(), &plain("Locked")),
            0 => effect(panel, "NOW  -  BASE".into(), &|line| stat_line(line, &now, None, 15.0, DIM, TEXT)),
            _ => effect(panel, format!("NOW  -  RANK {rank}"), &|line| stat_line(line, &now, None, 15.0, DIM, TEXT)),
        }
        if rank < max {
            let next = path.describe_parts(rank + 1);
            // Against what it does now, if it does anything yet: an unlock's
            // numbers are all new.
            let before = (!now.is_empty()).then_some(now.as_slice());
            effect(panel, format!("NEXT  -  RANK {}", rank + 1), &|line| {
                stat_line(line, &next, before, 15.0, GOLD, if before.is_some() { TEXT } else { UPGRADE })
            });
        } else {
            effect(panel, "NEXT".into(), &plain("Fully upgraded"));
        }
        let button_node = Node {
            height: Val::Px(40.0),
            flex_shrink: 0.0,
            // Lined up at the bottom of every panel, however tall the text above.
            margin: UiRect::top(Val::Auto),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        };
        match cost {
            Some(cost) => {
                let verb = if rank == 0 && path.unlocks() { "UNLOCK" } else { "UPGRADE" };
                panel.spawn((
                    Button,
                    Hovered::default(),
                    MenuCommand::BuySkill(path),
                    SkillButton::Buy(path),
                    Node { column_gap: Val::Px(12.0), ..button_node },
                    BackgroundColor(BUTTON),
                    BorderColor::all(GOLD_FAINT),
                    children![
                        // Shown on the path picked with the keys (see `show_buy_key`).
                        (BuyKey(path), key_cap("ENTER", "A")),
                        label(format!("{verb}  {}", hud::credits(cost)), 18.0, if affordable { TEXT } else { DIM }),
                    ],
                ));
            }
            None => {
                panel.spawn((
                    button_node,
                    BackgroundColor(BUTTON_DULL),
                    BorderColor::all(GOLD_FAINT),
                    children![label("MAXED", 18.0, GOLD)],
                ));
            }
        }
    });
}

/// A path's effect as one line of text, `size` high, its words in `words`
/// and its numbers picked out in `stats`, a touch bigger. Given `before`, the
/// same path a rank lower, a number that differs from its match there shows
/// in `UPGRADE` with how far it moved, and the rest in `stats`.
fn stat_line(
    parent: &mut ChildSpawnerCommands,
    parts: &[Part],
    before: Option<&[Part]>,
    size: f32,
    words: Color,
    stats: Color,
) {
    let mut was = before.map(|parts| parts.iter().filter(|p| p.stat));
    parent.spawn((Text::default(), TextFont::from_font_size(size), TextColor(words))).with_children(|text| {
        // Bigger rather than bold: the game's font has no bold face.
        let stat_font = TextFont::from_font_size(size + STAT_GROWTH);
        for part in parts {
            if !part.stat {
                text.spawn((TextSpan::new(part.text.clone()), TextFont::from_font_size(size), TextColor(words)));
                continue;
            }
            // A number with nothing to match (deep freeze's burn, joining at
            // its first rank) is as new as one that moved.
            let was = was.as_mut().map(|was| was.next().map(|p| p.text.as_str()));
            let delta = match was {
                Some(Some(old)) if old == part.text => None,
                Some(Some(old)) => Some(stat_delta(old, &part.text)),
                Some(None) => Some(None),
                None => None,
            };
            let tint = if delta.is_some() { UPGRADE } else { stats };
            text.spawn((TextSpan::new(part.text.clone()), stat_font.clone(), TextColor(tint)));
            if let Some(Some(delta)) = delta {
                text.spawn((
                    TextSpan::new(format!(" ({delta})")),
                    TextFont::from_font_size(size - 3.0),
                    TextColor(UPGRADE.with_alpha(0.7)),
                ));
            }
        }
    });
}

/// How much bigger a stat draws than the words around it.
const STAT_GROWTH: f32 = 2.0;

/// How far a stat moved between two ranks' texts, like `+8%` from `38%` to
/// `46%` or `-1s` from `24s` to `23s`, in the newer's decimals and with its
/// unit if that's a short one. `None` if either isn't a plain number.
fn stat_delta(old: &str, new: &str) -> Option<String> {
    // The number in a stat, its decimals, and what follows it.
    fn number(text: &str) -> Option<(f32, usize, &str)> {
        let start = text.find(|c: char| c.is_ascii_digit())?;
        let rest = &text[start..];
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
        let digits = &rest[..end];
        let decimals = digits.split_once('.').map_or(0, |(_, d)| d.len());
        Some((digits.parse().ok()?, decimals, rest[end..].trim()))
    }
    let ((was, _, _), (now, decimals, unit)) = (number(old)?, number(new)?);
    let unit = if matches!(unit, "%" | "s") { unit } else { "" };
    let delta = now - was;
    (delta.abs() > 1e-4).then(|| format!("{delta:+.decimals$}{unit}"))
}

/// The passive and active abilities the chosen class picks from, as two
/// columns of big cards on the ABILITIES tab. Every class's are here, and
/// `show_ability_choices` shows the chosen class's.
fn ability_columns(parent: &mut ChildSpawnerCommands) {
    let ability = |choice: Choice, name: &'static str, details: &'static str, color: Color| {
        (
            Button,
            Hovered::default(),
            choice,
            Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(72.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(4.0),
                padding: UiRect::axes(Val::Px(18.0), Val::Px(10.0)),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(BUTTON),
            BorderColor::all(GOLD_FAINT),
            // The name with what it does beside it, on one line, so a class
            // with three actives still fits their cards and paths in the panel.
            children![(
                Node { column_gap: Val::Px(12.0), align_items: AlignItems::Baseline, ..default() },
                children![label(name, 22.0, color), label(details, 15.0, TEXT)],
            )],
        )
    };
    let column = |row: &mut ChildSpawnerCommands, heading: &str, note: &str, fill: &dyn Fn(&mut ChildSpawnerCommands)| {
        row.spawn(Node {
            width: Val::Px((LOADOUT_WIDTH - ABILITY_GAP) / 2.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(10.0),
            ..default()
        })
        .with_children(|cards| {
            cards
                .spawn(Node { column_gap: Val::Px(10.0), align_items: AlignItems::Baseline, ..default() })
                .with_children(|title| {
                    title.spawn(label(heading, 16.0, GOLD));
                    title.spawn(label(note, 13.0, DIM));
                });
            fill(cards);
        });
    };
    parent
        // The columns' headings line up, and the pair sits in the middle.
        .spawn(Node { width: Val::Percent(100.0), column_gap: Val::Px(ABILITY_GAP), align_items: AlignItems::FlexStart, ..default() })
        .with_children(|row| {
            column(row, "PASSIVE", "always on", &|column| {
                for passive in Passive::ALL {
                    column.spawn(ability(Choice::Passive(passive), passive.name(), passive.details(), passive.class().color()));
                }
            });
            column(row, "ACTIVE", "on Q", &|column| {
                for active in Active::ALL {
                    column
                        .spawn(ability(Choice::Active(active), active.name(), active.details(), active.class().color()))
                        .with_children(|card| {
                            card.spawn((
                                AbilityPaths(active),
                                Node {
                                    flex_direction: FlexDirection::Column,
                                    row_gap: Val::Px(3.0),
                                    margin: UiRect::top(Val::Px(4.0)),
                                    ..default()
                                },
                            ));
                        });
                }
            });
        });
}

/// Between the ABILITIES tab's two columns.
const ABILITY_GAP: f32 = 24.0;

/// Lists under each active ability's card the paths that build on it, their
/// ranks and what they do there, as the bank buys them.
fn draw_ability_paths(
    mut commands: Commands,
    progression: Res<Progression>,
    mode: Res<NetMode>,
    lists: Query<(Entity, &AbilityPaths)>,
    added: Query<(), Added<AbilityPaths>>,
) {
    if !progression.is_changed() && !mode.is_changed() && added.is_empty() {
        return;
    }
    let progress = progression.get(Track::of(&mode));
    for (entity, list) in &lists {
        commands.entity(entity).despawn_related::<Children>().with_children(|rows| {
            for path in SkillPath::ALL.into_iter().filter(|p| p.active() == list.0) {
                let rank = progress.rank(path);
                // Lined up at the top, should a long effect wrap.
                rows.spawn(Node { column_gap: Val::Px(10.0), align_items: AlignItems::FlexStart, ..default() })
                    .with_children(|line| {
                        line.spawn((
                            label(path.name(), 13.0, GOLD),
                            TextLayout::no_wrap(),
                            Node { width: Val::Px(112.0), flex_shrink: 0.0, ..default() },
                        ));
                        line.spawn((
                            label(format!("{rank} / {}", path.max_rank()), 13.0, if rank > 0 { TEXT } else { DIM }),
                            TextLayout::no_wrap(),
                            Node { width: Val::Px(56.0), flex_shrink: 0.0, ..default() },
                        ));
                        let parts = path.describe_parts(rank);
                        if parts.is_empty() {
                            line.spawn(label("Locked", 13.0, DIM));
                        } else {
                            stat_line(line, &parts, None, 13.0, DIM, TEXT);
                        }
                    });
            }
        });
    }
}

/// Switches the loadout screen's tab, or buys a rank, from its buttons and keys.
fn skill_actions(
    command: On<MenuCommand>,
    mode: Res<NetMode>,
    mut progression: ResMut<Progression>,
    mut tab: ResMut<LoadoutTab>,
    mut message: ResMut<SkillMessage>,
) {
    match *command {
        MenuCommand::ShowTab(shown) => {
            tab.set_if_neq(shown);
        }
        MenuCommand::BuySkill(path) => {
            // A failed buy changes nothing, so it mustn't look like it did
            // and set off a save. It spends the bank of the progression shown:
            // solo in the main menu, multiplayer in the crew lobby.
            let bought = progression.bypass_change_detection().get_mut(Track::of(&mode)).buy(path);
            if bought.is_ok() {
                progression.set_changed();
            }
            let (text, color) = match bought {
                Ok(1) if path.unlocks() => (format!("{} unlocked", path.name()), GOLD),
                Ok(rank) => (format!("{} upgraded to rank {rank}", path.name()), GOLD),
                Err(BuyError::Short(short)) => (format!("Need {} more to buy that", hud::credits(short)), ERROR),
                Err(BuyError::Maxed) => (format!("{} is fully upgraded", path.name()), DIM),
            };
            *message = SkillMessage { text, color, left: SKILL_MESSAGE_TIME };
        }
        _ => {}
    }
}

/// Keys and gamepads on the loadout screen: Q and E (or the bumpers) pick the
/// class before or after (in the lobby, past those crewmates took), TAB and
/// Shift+TAB (or the triggers) step through the tabs, and under SKILLS the arrows (or the d-pad) pick a path and Enter (or A) buys
/// its next rank. ESC goes back, as everywhere (see `back_on_escape`).
#[allow(clippy::too_many_arguments)]
fn loadout_keys(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    tab: Res<LoadoutTab>,
    (state, local, roster): (Res<State<GameState>>, Res<LocalId>, Option<Single<&Roster>>),
    mut loadout: ResMut<LocalLoadout>,
    mut notice: ResMut<Notice>,
    mut focus: ResMut<TreeFocus>,
    mut message: ResMut<SkillMessage>,
) {
    let pad = |button: GamepadButton| pads.iter().any(|p| p.just_pressed(button));
    let class_step = if keys.just_pressed(KeyCode::KeyE) || pad(GamepadButton::RightTrigger) {
        1
    } else if keys.just_pressed(KeyCode::KeyQ) || pad(GamepadButton::LeftTrigger) {
        -1
    } else {
        0
    };
    if class_step != 0 {
        // In the lobby, past the classes crewmates have taken.
        let taken = |class: PirateClass| {
            *state.get() == GameState::Lobby && roster.as_deref().is_some_and(|r| taken_by(r, class, local.0).is_some())
        };
        let all = PirateClass::ALL;
        let at = all.iter().position(|c| *c == loadout.0.class).unwrap_or(0) as isize;
        let next = (1..all.len() as isize)
            .map(|step| all[(at + class_step * step).rem_euclid(all.len() as isize) as usize])
            .find(|class| !taken(*class));
        let Some(next) = next else { return };
        loadout.0.set_class(next);
        loadout.0.save();
        notice.0 = None;
        message.left = 0.0;
        // Still on a path, if the new tree has any.
        let paths = SkillPath::of(loadout.0.class).count();
        focus.0 = focus.0.filter(|_| paths > 0).map(|i| i.min(paths - 1));
        return;
    }
    let tab_key = keys.just_pressed(KeyCode::Tab);
    if tab_key || pad(GamepadButton::LeftTrigger2) || pad(GamepadButton::RightTrigger2) {
        let back = (tab_key && keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])) || pad(GamepadButton::LeftTrigger2);
        commands.trigger(MenuCommand::ShowTab(tab.step(if back { -1 } else { 1 })));
        return;
    }

    let paths = SkillPath::of(loadout.0.class).count();
    if *tab != LoadoutTab::Skills || paths == 0 {
        return;
    }
    let path_step = if keys.just_pressed(KeyCode::ArrowRight) || pad(GamepadButton::DPadRight) {
        1
    } else if keys.just_pressed(KeyCode::ArrowLeft) || pad(GamepadButton::DPadLeft) {
        -1
    } else {
        0
    };
    if path_step != 0 {
        focus.0 = Some(match focus.0 {
            // The first press picks the path at that end.
            None if path_step > 0 => 0,
            None => paths - 1,
            Some(i) => i.saturating_add_signed(path_step).min(paths - 1),
        });
    }
    let buy = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) || pad(GamepadButton::South);
    if buy {
        match focus.0.and_then(|i| SkillPath::of(loadout.0.class).nth(i)) {
            Some(path) => commands.trigger(MenuCommand::BuySkill(path)),
            // Nothing picked yet: the first press only picks.
            None => focus.0 = Some(0),
        }
    }
}

/// Where the guns with a price stand for the loadout shown: the progression
/// its session plays with, and in multiplayer what the session's server
/// accepts (see `skills::carries`).
struct Guns<'a> {
    track: Track,
    progress: &'a Progress,
    accepted: &'a AcceptedGuns,
    /// The session's server's key: the host's own, or once its challenge has
    /// arrived, the one it came with (see `shown_server_key`).
    server: Option<trust::Key>,
    /// This machine's key, whose receipts count; `None` counts every one.
    me: Option<trust::Key>,
}

/// Where a multiplayer receipt this machine holds for a gun the session's
/// server doesn't (yet) let it carry stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HeldReceipt {
    /// The server hasn't checked it yet: its challenge hasn't arrived, or the
    /// receipt is its own and its answer hasn't.
    Checking,
    /// From a server this one doesn't trust.
    Elsewhere,
}

impl<'a> Guns<'a> {
    fn new(
        mode: &NetMode,
        progression: &'a Progression,
        accepted: Option<&'a AcceptedGuns>,
        server: Option<&ServerKey>,
        identity: Option<&Identity>,
    ) -> Self {
        static NONE: AcceptedGuns = AcceptedGuns(Vec::new());
        let track = Track::of(mode);
        Self {
            track,
            progress: progression.get(track),
            accepted: accepted.unwrap_or(&NONE),
            server: shown_server_key(mode, identity, server),
            me: identity.map(Identity::public),
        }
    }

    /// Whether the loadout may carry `gun`.
    fn carries(&self, gun: GunKind) -> bool {
        carries(self.track, self.progress, self.accepted, gun)
    }

    /// In multiplayer, a receipt held for `gun` that the session's server
    /// hasn't let it be carried with.
    fn held_receipt(&self, gun: GunKind) -> Option<HeldReceipt> {
        if self.track != Track::Multiplayer || self.carries(gun) {
            return None;
        }
        let mut receipts = self.progress.receipts().iter().filter(|r| r.gun == gun && self.me.is_none_or(|me| r.player == me));
        let first = receipts.next()?;
        let checking = |server: trust::Key| self.server.is_none_or(|s| s == server);
        if checking(first.server) || receipts.any(|r| checking(r.server)) {
            Some(HeldReceipt::Checking)
        } else {
            Some(HeldReceipt::Elsewhere)
        }
    }

    /// What a gun card says it costs: nothing for a gun the loadout can carry,
    /// else its price, and whether the bank covers it. In multiplayer, a gun
    /// bought on a server this one doesn't trust says so, and one whose
    /// receipt is still being checked can't be bought meanwhile.
    fn lock(&self, gun: GunKind) -> Option<(String, bool)> {
        let price = gun.price().filter(|_| !self.carries(gun))?;
        let affordable = self.progress.credits >= price as u64;
        Some(match self.held_receipt(gun) {
            None => (format!("LOCKED - BUY {}", hud::credits(price)), affordable),
            // Kept to the card's column: the word on a click says the rest.
            Some(HeldReceipt::Elsewhere) => (format!("NOT TRUSTED - {}", hud::credits(price)), affordable),
            Some(HeldReceipt::Checking) => ("CHECKING RECEIPT".into(), false),
        })
    }

    /// What clicking `gun`, which the loadout can't carry, does in a
    /// multiplayer session: whether to ask the session's server to sell it
    /// (`BuyGun`), and the word to show. Only once the server has checked
    /// this machine's purchases, while the multiplayer bank covers the price,
    /// and not twice over while the server answers (`pending`).
    fn ask_to_buy(&self, pending: &[GunKind], gun: GunKind) -> (bool, String, Color) {
        let name = gun.stats().name;
        let price = gun.price().unwrap_or_default();
        if self.server.is_none() || self.held_receipt(gun) == Some(HeldReceipt::Checking) {
            (false, "Waiting for the host to check your purchases...".into(), DIM)
        } else if pending.contains(&gun) {
            (false, format!("Buying the {name} from this server..."), GOLD)
        } else if self.progress.credits < price as u64 {
            (false, need_more(gun, (price as u64 - self.progress.credits) as u32), ERROR)
        } else {
            (true, format!("Buying the {name} from this server..."), GOLD)
        }
    }
}

/// Dims the gun cards the loadout shown can't carry and shows their price,
/// in gold while the bank covers it; afresh when the bank, the session or
/// what its server accepts changes, as solo and multiplayer each buy their own.
fn show_gun_locks(
    progression: Res<Progression>,
    mode: Res<NetMode>,
    (accepted, server, identity): (Option<Res<AcceptedGuns>>, Option<Res<ServerKey>>, Option<Res<Identity>>),
    mut art: Query<(&GunArt, &mut ImageNode)>,
    mut names: Query<(&GunName, &mut TextColor), Without<GunPrice>>,
    mut prices: Query<(&GunPrice, &mut Text, &mut TextColor, &mut Node), Without<GunName>>,
    added: Query<(), Added<GunPrice>>,
) {
    let session_changed = accepted.as_ref().is_some_and(|a| a.is_changed()) || server.as_ref().is_some_and(|s| s.is_changed());
    if !progression.is_changed() && !mode.is_changed() && !session_changed && added.is_empty() {
        return;
    }
    let guns = Guns::new(&mode, &progression, accepted.as_deref(), server.as_deref(), identity.as_deref());
    for (art, mut image) in &mut art {
        let alpha = if guns.carries(art.0) { 1.0 } else { 0.35 };
        if image.color.alpha() != alpha {
            image.color = Color::WHITE.with_alpha(alpha);
        }
    }
    for (name, mut color) in &mut names {
        color.set_if_neq(TextColor(if guns.carries(name.0) { TEXT } else { DIM }));
    }
    for (price, mut text, mut color, mut node) in &mut prices {
        let lock = guns.lock(price.0);
        let display = if lock.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        let (content, affordable) = lock.unwrap_or_default();
        if text.0 != content {
            text.0 = content;
        }
        color.set_if_neq(TextColor(if affordable { GOLD } else { DIM }));
    }
}

/// The word on a gun the bank is `short` credits short of.
fn need_more(gun: GunKind, short: u32) -> String {
    format!("Need {} more to buy the {}", hud::credits(short), gun.stats().name)
}

/// Buys `gun` for good, as `buy_gun` on the progression shown went, and
/// equips it if there's a free slot: the word to show on it.
fn gun_bought(bought: Result<(), BuyError>, loadout: &mut Loadout, gun: GunKind) -> (String, Color) {
    let name = gun.stats().name;
    match bought {
        Ok(()) if loadout.guns.contains(&gun) || loadout.toggle(gun) => (format!("{name} bought and equipped"), GOLD),
        Ok(()) => (format!("{name} bought. All {} slots are full: drop a gun to carry it", loadout.slots()), GOLD),
        Err(BuyError::Short(short)) => (need_more(gun, short), ERROR),
        Err(BuyError::Maxed) => (format!("The {name} is already yours"), DIM),
    }
}

/// Guns this machine asked the session's server to sell it, waiting on the
/// answer: each is equipped once the server lets it be carried.
#[derive(Resource, Default)]
struct PendingGuns(Vec<GunKind>);

/// Takes the guns in `pending` that `accepted` now lets the loadout carry,
/// equipping each if there's a free slot: the word on the last.
fn take_bought(pending: &mut Vec<GunKind>, accepted: &AcceptedGuns, loadout: &mut Loadout) -> Option<(String, Color)> {
    let mut word = None;
    for gun in pending.extract_if(.., |gun| accepted.0.contains(gun)) {
        let name = gun.stats().name;
        word = Some(if loadout.guns.contains(&gun) || loadout.toggle(gun) {
            (format!("{name} bought on this server and equipped"), GOLD)
        } else {
            (format!("{name} bought on this server. All {} slots are full: drop a gun to carry it", loadout.slots()), GOLD)
        });
    }
    word
}

/// Equips a gun bought in the lobby once the session's server's receipt for
/// it has come back and it may be carried, and says so.
fn equip_bought_guns(
    accepted: Option<Res<AcceptedGuns>>,
    mut pending: ResMut<PendingGuns>,
    mut loadout: ResMut<LocalLoadout>,
    mut message: ResMut<SkillMessage>,
    mut notice: ResMut<Notice>,
) {
    let Some(accepted) = accepted.filter(|a| a.is_changed()) else { return };
    if pending.0.is_empty() {
        return;
    }
    let mut equipped = loadout.0.clone();
    let Some((text, color)) = take_bought(&mut pending.0, &accepted, &mut equipped) else { return };
    *message = SkillMessage { text, color, left: SKILL_MESSAGE_TIME };
    // Whatever was said about guns this server wouldn't take is settled now.
    notice.0 = None;
    if equipped != loadout.0 {
        loadout.0 = equipped;
        loadout.0.save();
    }
}

/// Lights the open tab, and dims the buy buttons a rank the bank can't
/// cover. The path picked with the keys lights as if hovered.
fn style_skill_buttons(
    progression: Res<Progression>,
    mode: Res<NetMode>,
    loadout: Res<LocalLoadout>,
    tab: Res<LoadoutTab>,
    focus: Res<TreeFocus>,
    mut buttons: Query<(&SkillButton, &Hovered, Has<Pressed>, &mut BackgroundColor, &mut BorderColor)>,
) {
    let focused = focus.0.and_then(|i| SkillPath::of(loadout.0.class).nth(i));
    let progress = progression.get(Track::of(&mode));
    for (button, hovered, pressed, mut background, mut border) in &mut buttons {
        let (bg, edge) = match *button {
            SkillButton::Tab(which) => match (pressed, which == *tab, hovered.get()) {
                (true, _, _) => (BUTTON_PRESSED, GOLD),
                (false, true, _) => (BUTTON_CHOSEN, GOLD),
                (false, false, true) => (BUTTON_HOVER, GOLD_FAINT),
                (false, false, false) => (BUTTON, GOLD_FAINT),
            },
            SkillButton::Buy(path) => {
                let lit = hovered.get() || focused == Some(path);
                let affordable = progress.next_cost(path).is_some_and(|c| progress.credits >= c as u64);
                match (affordable, pressed, lit) {
                    (true, true, _) => (BUTTON_PRESSED, GOLD),
                    (true, false, true) => (BUTTON_HOVER, GOLD),
                    (true, false, false) => (BUTTON, GOLD_FAINT),
                    // Short of credits: it stays dull, and only outlines when picked.
                    (false, _, true) => (BUTTON_DULL, GOLD_FAINT),
                    (false, _, false) => (BUTTON_DULL, Color::NONE),
                }
            }
        };
        background.set_if_neq(BackgroundColor(bg));
        border.set_if_neq(BorderColor::all(edge));
    }
}

/// Names the gamepad's buttons in the loadout screen's hints while one is in use.
fn label_skill_keys(device: Res<LastDevice>, mut caps: Query<(Ref<SkillKey>, &mut Text)>) {
    for (cap, mut text) in &mut caps {
        if device.is_changed() || cap.is_added() {
            let content = if *device == LastDevice::Pad { cap.pad } else { cap.keys };
            if text.0 != content {
                text.0 = content.into();
            }
        }
    }
}

/// Shows the word on the last purchase, fading out over its last second.
fn show_skill_message(
    time: Res<Time>,
    mut message: ResMut<SkillMessage>,
    mut text: Single<(&mut Text, &mut TextColor), With<SkillMessageText>>,
) {
    if message.left > 0.0 {
        message.left = (message.left - time.delta_secs()).max(0.0);
    }
    let (text, color) = &mut *text;
    let content = if message.left > 0.0 { message.text.as_str() } else { "" };
    if text.0 != content {
        text.0 = content.into();
    }
    color.set_if_neq(TextColor(message.color.with_alpha(message.left.min(1.0))));
}

/// One card on the perks or enemies screen.
struct Entry {
    sprite: &'static str,
    /// How big its picture draws: a whole multiple of the sprite's pixels.
    art: Vec2,
    name: &'static str,
    /// A word on what kind of thing it is, beside the name.
    tag: &'static str,
    /// A figure worth knowing: how long a perk lasts, a guard's health.
    note: String,
    details: &'static str,
    color: Color,
}

/// A codex card's width: three a row, or two a row spanning the same.
const CARD_WIDTH: f32 = 372.0;
const WIDE_CARD_WIDTH: f32 = (3.0 * CARD_WIDTH + 16.0) / 2.0;

/// A run of cards on a codex screen, under an optional heading, each
/// `card_width` wide.
struct Section {
    heading: Option<&'static str>,
    entries: Vec<Entry>,
    card_width: f32,
}

/// A vault guardian's colour on its card.
fn boss_color(kind: KeeperKind) -> Color {
    match kind {
        KeeperKind::Hands => KEEPER_COLOR,
        // The orange of the marks it lays on its prey.
        KeeperKind::Stalker => Color::srgb(1.0, 0.4, 0.15),
        KeeperKind::Brute => Color::srgb(0.95, 0.6, 0.2),
        KeeperKind::Prism => PRISM_COLOR,
    }
}

fn perks_screen(mut commands: Commands, assets: Res<AssetServer>) {
    let entries = PerkKind::ALL.map(|perk| Entry {
        sprite: perk.sprite(),
        art: Vec2::splat(64.0),
        name: perk.name(),
        tag: perk.category(),
        note: perk.duration().map_or("INSTANT".into(), |secs| format!("{secs:.0}s")),
        details: perk.details(),
        color: perk.color(),
    });
    codex_screen(
        &mut commands,
        &assets,
        MenuScreen::Perks,
        "PERKS",
        "Found lying around each deck. Walk over one to use it.",
        &[Section { heading: None, entries: entries.into(), card_width: CARD_WIDTH }],
        128.0,
    );
}

fn enemies_screen(mut commands: Commands, assets: Res<AssetServer>) {
    let guards = EnemyKind::ALL.map(|kind| Entry {
        sprite: kind.sprite(),
        // Four times its sprite: the Tank's is 22 by 18, the rest 16 square.
        art: if kind == EnemyKind::Tank { Vec2::new(88.0, 72.0) } else { Vec2::splat(64.0) },
        name: kind.name(),
        tag: kind.role(),
        note: format!("{:.0} HP", kind.health()),
        details: kind.details(),
        color: kind.color(),
    });
    // Their health depends on the vault and the crew, so no figure.
    let bosses = KeeperKind::ALL.map(|kind| Entry {
        sprite: kind.sprite(),
        // Twice its sprite: the prism's is a little bigger than the rest.
        art: Vec2::splat(if kind == KeeperKind::Prism { 88.0 } else { 80.0 }),
        name: kind.name(),
        tag: kind.role(),
        note: String::new(),
        details: kind.details(),
        color: boss_color(kind),
    });
    codex_screen(
        &mut commands,
        &assets,
        MenuScreen::Enemies,
        "ENEMIES",
        "The station's security, and what it throws at you.",
        &[
            Section { heading: None, entries: guards.into(), card_width: CARD_WIDTH },
            // Two a row: their write-ups are long, and wider cards keep them
            // short, so there's less to scroll.
            Section { heading: Some("BOSSES"), entries: bosses.into(), card_width: WIDE_CARD_WIDTH },
        ],
        100.0,
    );
}

/// A codex screen's page of cards.
#[derive(Component)]
struct Codex;

/// Pixels a second a codex screen scrolls with the arrow keys, page keys,
/// d-pad or left stick.
const CODEX_SCROLL: f32 = 600.0;

/// Scrolls a codex screen that runs past the bottom of the window from the
/// keyboard or a gamepad, as the wheel does.
fn scroll_codex(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    mut pages: Query<(&ComputedNode, &mut ScrollPosition), With<Codex>>,
) {
    let mut dir = 0.0;
    if keys.any_pressed([KeyCode::ArrowDown, KeyCode::PageDown]) {
        dir += 1.0;
    }
    if keys.any_pressed([KeyCode::ArrowUp, KeyCode::PageUp]) {
        dir -= 1.0;
    }
    for pad in &pads {
        if pad.pressed(GamepadButton::DPadDown) {
            dir += 1.0;
        }
        if pad.pressed(GamepadButton::DPadUp) {
            dir -= 1.0;
        }
        let stick = pad.left_stick().y;
        if stick.abs() > 0.3 {
            dir -= stick;
        }
    }
    if dir == 0.0 {
        return;
    }
    let step = f32::clamp(dir, -1.0, 1.0) * CODEX_SCROLL * time.delta_secs();
    for (node, mut scroll) in &mut pages {
        let room = ((node.content_size().y - node.size().y) * node.inverse_scale_factor).max(0.0);
        let y = (scroll.y + step).clamp(0.0, room);
        if scroll.y != y {
            scroll.y = y;
        }
    }
}

/// A full-screen grid of cards, each a picture beside its name and what it
/// does, in sections; each card is at least `card_height` tall, more if its
/// text needs it.
fn codex_screen(
    commands: &mut Commands,
    assets: &AssetServer,
    screen: MenuScreen,
    title: &str,
    subtitle: &str,
    sections: &[Section],
    card_height: f32,
) {
    // Every picture gets a column as wide as the biggest, so the text lines up.
    let art = sections.iter().flat_map(|s| &s.entries).map(|e| e.art.x).fold(0.0, f32::max);
    commands
        .spawn((
            DespawnOnExit(screen),
            // Taller than the window, it scrolls: with the wheel, or see `scroll_codex`.
            Codex,
            ScrollArea,
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::vertical(Val::Px(24.0)),
                row_gap: Val::Px(10.0),
                overflow: Overflow::scroll_y(),
                ..default()
            },
        ))
        .with_children(|parent| {
            parent.spawn(label(title, 28.0, GOLD));
            parent.spawn(label(subtitle, 15.0, DIM));
            for section in sections {
                if let Some(heading) = section.heading {
                    parent.spawn(label(heading, 15.0, GOLD));
                }
                parent
                    .spawn(Node {
                        column_gap: Val::Px(16.0),
                        row_gap: Val::Px(16.0),
                        flex_wrap: FlexWrap::Wrap,
                        justify_content: JustifyContent::Center,
                        // Three cards a row, as many as fit a 1280 px wide window.
                        max_width: Val::Px(1180.0),
                        ..default()
                    })
                    .with_children(|grid| {
                        for entry in &section.entries {
                            grid.spawn((
                                Node {
                                    width: Val::Px(section.card_width),
                                    min_height: Val::Px(card_height),
                                    align_items: AlignItems::Center,
                                    column_gap: Val::Px(16.0),
                                    padding: UiRect::axes(Val::Px(14.0), Val::Px(10.0)),
                                    border: UiRect::all(Val::Px(2.0)),
                                    ..default()
                                },
                                BackgroundColor(BUTTON),
                                BorderColor::all(entry.color.with_alpha(0.5)),
                            ))
                            .with_children(|card| {
                                card.spawn(Node {
                                    width: Val::Px(art),
                                    justify_content: JustifyContent::Center,
                                    flex_shrink: 0.0,
                                    ..default()
                                })
                                .with_child((
                                    ImageNode::new(assets.load(entry.sprite)),
                                    Node {
                                        width: Val::Px(entry.art.x),
                                        height: Val::Px(entry.art.y),
                                        flex_shrink: 0.0,
                                        ..default()
                                    },
                                ));
                                card.spawn(Node {
                                    flex_direction: FlexDirection::Column,
                                    row_gap: Val::Px(5.0),
                                    flex_grow: 1.0,
                                    ..default()
                                })
                                .with_children(|info| {
                                    // Names stay whole; the tag drops below one that's too long.
                                    info.spawn(Node {
                                        column_gap: Val::Px(10.0),
                                        row_gap: Val::Px(2.0),
                                        flex_wrap: FlexWrap::Wrap,
                                        align_items: AlignItems::Baseline,
                                        ..default()
                                    })
                                    .with_children(|heading| {
                                        heading.spawn((label(entry.name, 20.0, entry.color), TextLayout::no_wrap()));
                                        heading.spawn((label(entry.tag, 12.0, DIM), TextLayout::no_wrap()));
                                        heading.spawn((label(entry.note.clone(), 14.0, TEXT), TextLayout::no_wrap()));
                                    });
                                    info.spawn(label(entry.details, 14.0, TEXT));
                                });
                            });
                        }
                    });
            }
            parent.spawn(button("BACK", MenuCommand::Back));
        });
}

// ---------------------------------------------------------------------------
// Interaction
// ---------------------------------------------------------------------------

/// Restyles a button only when the pointer comes, goes, presses or lets go,
/// so other systems can tint a button between times.
fn button_styles(
    mut released: RemovedComponents<Pressed>,
    touched: Query<Entity, (Or<(Changed<Hovered>, Added<Pressed>)>, With<Button>, Without<Choice>, Without<SkillButton>)>,
    mut buttons: Query<
        (&Hovered, Has<Pressed>, &mut BackgroundColor, &mut BorderColor),
        (With<Button>, Without<Choice>, Without<SkillButton>),
    >,
) {
    let touched: Vec<Entity> = touched.iter().chain(released.read()).collect();
    for entity in touched {
        let Ok((hovered, pressed, mut background, mut border)) = buttons.get_mut(entity) else { continue };
        let (bg, edge) = match (pressed, hovered.get()) {
            (true, _) => (BUTTON_PRESSED, GOLD),
            (false, true) => (BUTTON_HOVER, GOLD),
            (false, false) => (BUTTON, GOLD_FAINT),
        };
        background.0 = bg;
        *border = BorderColor::all(edge);
    }
}

/// A click on a menu button runs its command.
fn button_actions(activate: On<Activate>, mut commands: Commands, buttons: Query<&MenuCommand>) {
    if let Ok(command) = buttons.get(activate.entity) {
        commands.trigger(*command);
    }
}

/// A press on a text field gives it the typing, with the caret at the end.
fn focus_field(press: On<PointerPress>, mut fields: Query<(Entity, &mut TextField)>) {
    if press.button != PointerButton::Primary || !fields.contains(press.entity) {
        return;
    }
    for (entity, mut field) in &mut fields {
        field.focused = entity == press.entity;
        if field.focused {
            field.end();
        }
    }
}

/// Makes what's in the name box this player's display name, and remembers it
/// for next launch. A name that's already theirs is left alone.
fn take_name(typed: &str, loadout: &mut ResMut<LocalLoadout>) {
    let name = clean_name(typed);
    if loadout.0.name != name {
        loadout.0.name = name;
        loadout.0.save();
    }
}

fn run_menu_command(
    command: On<MenuCommand>,
    mut commands: Commands,
    mode: Res<NetMode>,
    mut memory: ResMut<MenuMemory>,
    mut notice: ResMut<Notice>,
    mut fields: Query<&mut TextField>,
    host_code: Query<&HostCode>,
    // Absent outside the menu, e.g. in the lobby.
    current: Option<Res<State<MenuScreen>>>,
    mut screen: ResMut<NextState<MenuScreen>>,
    mut settings: ResMut<Settings>,
    mut exit: MessageWriter<AppExit>,
    roster: Option<Single<&Roster>>,
    mut next_state: ResMut<NextState<GameState>>,
    mut loadout: ResMut<LocalLoadout>,
    (clipboard, mut copied, status): (Option<ResMut<Clipboard>>, ResMut<CopyFeedback>, Option<Single<&MissionStatus>>),
    (identity, server, mut run_mode): (Option<Res<Identity>>, Option<Res<ServerKey>>, ResMut<RunMode>),
) {
    let joining = matches!(*mode, NetMode::Join { .. });
    let mid_run = status.as_ref().is_some_and(|s| s.phase() != GameState::Lobby);
    let field = |kind: FieldKind| fields.iter().find(|f| f.kind == kind).map(|f| f.value.clone()).unwrap_or_default();

    match *command {
        // Set every time, as the mode outlasts the run it was picked for.
        MenuCommand::Solo(picked) => {
            run_mode.set_if_neq(picked);
            commands.trigger(StartSession(NetMode::Solo));
        }
        MenuCommand::OpenHost => {
            notice.0 = None;
            screen.set(MenuScreen::Host);
        }
        MenuCommand::OpenJoin => {
            notice.0 = None;
            screen.set(MenuScreen::Join);
        }
        MenuCommand::OpenLoadout => {
            notice.0 = None;
            screen.set(MenuScreen::Loadout);
        }
        // The loadout screen's own: see `skill_actions`.
        MenuCommand::ShowTab(_) | MenuCommand::BuySkill(_) => {}
        MenuCommand::OpenSolo => screen.set(MenuScreen::Solo),
        MenuCommand::OpenMultiplayer => screen.set(MenuScreen::Multiplayer),
        MenuCommand::OpenExtras => screen.set(MenuScreen::Extras),
        MenuCommand::OpenPerks => screen.set(MenuScreen::Perks),
        MenuCommand::OpenEnemies => screen.set(MenuScreen::Enemies),
        MenuCommand::OpenSettings => screen.set(MenuScreen::Settings),
        MenuCommand::Toggle(setting) => {
            match setting {
                Setting::Reinforcements => settings.reinforcements = !settings.reinforcements,
                Setting::Vsync => settings.vsync = !settings.vsync,
                Setting::RefreshRate => settings.next_refresh_rate(),
            }
            settings.save();
        }
        MenuCommand::Quit => {
            exit.write(AppExit::Success);
        }
        MenuCommand::StartHost => {
            let port = field(FieldKind::Port);
            memory.port = port.clone();
            take_name(&field(FieldKind::Name), &mut loadout);
            match parse_port(&port) {
                Ok(port) => {
                    memory.save();
                    let code = host_code.iter().next().map_or_else(room_code, |c| c.0.clone());
                    commands.trigger(StartSession(NetMode::Host { port, code }));
                }
                Err(message) => notice.0 = Some(message),
            }
        }
        MenuCommand::Connect if joining => {}
        MenuCommand::Connect => {
            let (address, code) = (field(FieldKind::Address), field(FieldKind::Code));
            memory.address = address.clone();
            memory.code = code.clone();
            // Before the session starts: the host hears it in the first message.
            take_name(&field(FieldKind::Name), &mut loadout);
            // Checked here too, so a bad code sends the typing back to its box.
            match (resolve(&address), parse_code(&code)) {
                (Ok(addr), Ok(code)) => {
                    memory.save();
                    commands.trigger(StartSession(NetMode::Join { addr, code }));
                }
                (Err(message), _) => notice.0 = Some(message),
                (Ok(_), Err(message)) => {
                    notice.0 = Some(message);
                    // Straight back to the box that needs fixing.
                    for mut field in &mut fields {
                        field.focused = field.kind == FieldKind::Code;
                    }
                }
            }
        }
        // Only from a real lobby: never while the crew is still out on a run.
        MenuCommand::StartRun if status.is_some_and(|s| s.phase() != GameState::Lobby) => {}
        MenuCommand::StartRun => match roster.as_deref().and_then(|r| waiting_on(r)) {
            Some(name) => notice.0 = Some(format!("Waiting for {name} to pick a class")),
            None => {
                notice.0 = None;
                next_state.set(GameState::Playing);
            }
        },
        MenuCommand::Leave => commands.trigger(EndSession(None)),
        MenuCommand::JoinRun => commands.trigger(JoinRun),
        // The host's, and only while the crew is in the lobby: the run under
        // way keeps the mode it started with.
        MenuCommand::ToggleMode if !matches!(*mode, NetMode::Host { .. }) => {}
        MenuCommand::ToggleMode if mid_run => {}
        MenuCommand::ToggleMode => *run_mode = run_mode.next(),
        MenuCommand::CopyCode => {
            // The host screen's code before hosting starts, else the session's.
            let code = match (host_code.iter().next(), &*mode) {
                (Some(code), _) => code.0.clone(),
                (None, NetMode::Host { code, .. } | NetMode::Join { code, .. }) => code.clone(),
                (None, NetMode::Solo) => return,
            };
            let done = copy_text(clipboard, &show_code(&code));
            if let Err(error) = &done {
                warn!("Couldn't copy the room code: {error}");
            }
            *copied = CopyFeedback { timer: COPIED_TIME, failed: done.is_err(), what: Some(MenuCommand::CopyCode) };
        }
        MenuCommand::CopyKey => {
            // Whole, as the trusted servers' file takes it: only ever a public key.
            let Some(key) = shown_server_key(&mode, identity.as_deref(), server.as_deref()) else { return };
            let done = copy_text(clipboard, &key_hex(&key));
            if let Err(error) = &done {
                warn!("Couldn't copy the server key: {error}");
            }
            *copied = CopyFeedback { timer: COPIED_TIME, failed: done.is_err(), what: Some(MenuCommand::CopyKey) };
        }
        MenuCommand::Back => {
            if joining {
                // Cancels the pending connection; stays on this screen.
                commands.trigger(EndSession(None));
            } else {
                notice.0 = None;
                screen.set(current.map_or(MenuScreen::Main, |c| c.get().parent()));
            }
        }
    }
}

/// Puts `text` on the clipboard. Only what the clipboard really holds
/// afterwards counts as copied: it's read back.
fn copy_text(clipboard: Option<ResMut<Clipboard>>, text: &str) -> Result<(), String> {
    let mut clipboard = clipboard.ok_or_else(|| "no clipboard".to_string())?;
    clipboard.set_text(text).map_err(|e| e.to_string())?;
    match clipboard.fetch_text().poll_result() {
        Some(Ok(held)) if held == text => Ok(()),
        Some(Ok(_)) => Err("the clipboard held something else afterwards".to_string()),
        Some(Err(error)) => Err(format!("couldn't read it back: {error}")),
        // Still being read (only on the web): the write went through.
        None => Ok(()),
    }
}

/// What to call the crewmate who took `class`, if anyone other than `me` did.
fn taken_by(roster: &Roster, class: PirateClass, me: u64) -> Option<String> {
    let owner = roster.holder(class).filter(|owner| *owner != me)?;
    roster.label(roster.slot(owner)?)
}

/// Picks what a loadout card offers. A gun the loadout can't carry is bought
/// instead, and only equipped once it can be: solo, out of the solo bank
/// there and then; in multiplayer, from the session's server, which signs a
/// receipt for it (see `equip_bought_guns`).
#[allow(clippy::too_many_arguments)]
fn choice_actions(
    activate: On<Activate>,
    choices: Query<&Choice>,
    (state, local, roster): (Res<State<GameState>>, Res<LocalId>, Option<Single<&Roster>>),
    mut loadout: ResMut<LocalLoadout>,
    mut notice: ResMut<Notice>,
    (mode, mut progression, mut message): (Res<NetMode>, ResMut<Progression>, ResMut<SkillMessage>),
    (accepted, server, identity): (Option<Res<AcceptedGuns>>, Option<Res<ServerKey>>, Option<Res<Identity>>),
    (mut pending, mut buy): (ResMut<PendingGuns>, MessageWriter<BuyGun>),
) {
    // In the lobby, one of each class per crew.
    let taken = |class: PirateClass| {
        let roster = roster.as_deref().filter(|_| *state.get() == GameState::Lobby)?;
        taken_by(roster, class, local.0)
    };
    let carries_here = |gun: GunKind| {
        Guns::new(&mode, &progression, accepted.as_deref(), server.as_deref(), identity.as_deref()).carries(gun)
    };
    if let Ok(choice) = choices.get(activate.entity) {
        let loadout = &mut loadout.0;
        notice.0 = match *choice {
            Choice::Class(class) if let Some(name) = taken(class) => {
                notice.0 = Some(format!("{name} already plays the {}", class.name()));
                return;
            }
            Choice::Class(class) => {
                loadout.set_class(class);
                None
            }
            Choice::Passive(passive) => {
                loadout.passive = passive;
                None
            }
            Choice::Active(active) => {
                loadout.set_active(active);
                None
            }
            Choice::Gun(gun) if Track::of(&mode) == Track::Multiplayer && !carries_here(gun) => {
                let guns = Guns::new(&mode, &progression, accepted.as_deref(), server.as_deref(), identity.as_deref());
                let (ask, text, color) = guns.ask_to_buy(&pending.0, gun);
                if ask {
                    buy.write(BuyGun(gun));
                    pending.0.push(gun);
                }
                *message = SkillMessage { text, color, left: SKILL_MESSAGE_TIME };
                // Nothing changes here until the server answers.
                return;
            }
            Choice::Gun(gun) if !carries_here(gun) => {
                // As with a skill rank, a failed buy mustn't set off a save.
                let bought = progression.bypass_change_detection().get_mut(Track::of(&mode)).buy_gun(gun);
                if bought.is_ok() {
                    progression.set_changed();
                }
                let (text, color) = gun_bought(bought, loadout, gun);
                *message = SkillMessage { text, color, left: SKILL_MESSAGE_TIME };
                None
            }
            Choice::Gun(gun) if loadout.guns == [gun] => Some("Take at least one gun".into()),
            Choice::Gun(gun) if !loadout.toggle(gun) => Some(format!(
                "All {} slots are full. Click an equipped gun to drop it first.",
                loadout.slots()
            )),
            Choice::Gun(_) => None,
        };
        loadout.save();
    }
}

/// Highlights the chosen class and equipped guns, and numbers the guns by slot.
/// In the lobby, marks each class someone else took with who took it. A gun
/// still to buy stands back, and lights only while the bank covers it.
fn style_choices(
    loadout: Res<LocalLoadout>,
    (progression, mode): (Res<Progression>, Res<NetMode>),
    (accepted, server, identity): (Option<Res<AcceptedGuns>>, Option<Res<ServerKey>>, Option<Res<Identity>>),
    (state, local, roster): (Res<State<GameState>>, Res<LocalId>, Option<Single<&Roster>>),
    mut cards: Query<(&Hovered, Has<Pressed>, &Choice, &mut BackgroundColor, &mut BorderColor)>,
    mut badges: Query<(&SlotBadge, &mut Text), Without<ClassNote>>,
    mut notes: Query<(&ClassNote, &mut Text, &mut TextColor)>,
) {
    let roster = roster.as_deref().filter(|_| *state.get() == GameState::Lobby);
    let taken = |class: PirateClass| taken_by(roster?, class, local.0);
    for (note, mut text, mut color) in &mut notes {
        let (content, tint) = match (roster, taken(note.0)) {
            (None, _) => (String::new(), DIM),
            (_, Some(name)) => (format!("TAKEN BY {}", name.to_uppercase()), ERROR),
            (Some(roster), None) if roster.class_of(local.0) == Some(note.0) => ("YOURS".into(), GOLD),
            (Some(_), None) => (String::new(), DIM),
        };
        if text.0 != content {
            text.0 = content;
        }
        color.set_if_neq(TextColor(tint));
    }

    let loadout = &loadout.0;
    let guns = Guns::new(&mode, &progression, accepted.as_deref(), server.as_deref(), identity.as_deref());
    for (hovered, pressed, choice, mut background, mut border) in &mut cards {
        let chosen = match *choice {
            Choice::Class(class) => loadout.class == class && taken(class).is_none(),
            Choice::Passive(passive) => loadout.passive == passive,
            Choice::Active(active) => loadout.active == Some(active),
            Choice::Gun(gun) => loadout.guns.contains(&gun),
        };
        let taken = matches!(*choice, Choice::Class(class) if taken(class).is_some());
        let locked = match *choice {
            Choice::Gun(gun) => guns.lock(gun).map(|(_, affordable)| affordable),
            _ => None,
        };
        let (bg, edge) = match (pressed, chosen, hovered.get()) {
            _ if taken => (Color::srgb(0.04, 0.04, 0.07), Color::NONE),
            // Still to buy: dull as a skill rank's buy button.
            (true, _, _) if locked == Some(true) => (BUTTON_PRESSED, GOLD),
            (false, _, true) if locked == Some(true) => (BUTTON_DULL, GOLD),
            (_, _, true) if locked == Some(false) => (BUTTON_DULL, GOLD_FAINT),
            _ if locked.is_some() => (BUTTON_DULL, Color::NONE),
            (true, _, _) => (BUTTON_PRESSED, GOLD),
            (false, true, _) => (Color::srgb(0.2, 0.16, 0.07), GOLD),
            (false, false, true) => (BUTTON_HOVER, GOLD_FAINT),
            (false, false, false) => (BUTTON, Color::NONE),
        };
        background.set_if_neq(BackgroundColor(bg));
        border.set_if_neq(BorderColor::all(edge));
    }
    for (badge, mut text) in &mut badges {
        // No slot for a gun still to buy: its price shows instead.
        let slot = loadout.guns.iter().position(|&g| g == badge.0).filter(|_| guns.carries(badge.0));
        let content = slot.map_or(String::new(), |i| (i + 1).to_string());
        if text.0 != content {
            text.0 = content;
        }
    }
}

fn update_setting_values(settings: Res<Settings>, mut values: Query<(&SettingValue, &mut Text)>) {
    for (value, mut text) in &mut values {
        let content = value.0.value(&settings);
        if text.0 != content {
            text.0 = content;
        }
    }
}

/// Shows only the abilities the chosen class can pick from.
fn show_ability_choices(
    loadout: Res<LocalLoadout>,
    mut choices: Query<(&Choice, &mut Node)>,
) {
    let class = loadout.0.class;
    for (choice, mut node) in &mut choices {
        let shown = match *choice {
            Choice::Passive(passive) => passive.class() == class,
            Choice::Active(active) => active.class() == class,
            _ => continue,
        };
        let display = if shown { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
}

fn update_slot_count(loadout: Res<LocalLoadout>, mut text: Query<&mut Text, With<SlotCount>>) {
    let Ok(mut text) = text.single_mut() else { return };
    let loadout = &loadout.0;
    let content = format!(
        "Guns  {}/{}   -   click to equip in the next slot, again to drop",
        loadout.guns.len(),
        loadout.slots()
    );
    if text.0 != content {
        text.0 = content;
    }
}

fn edit_fields(
    mut commands: Commands,
    mut keys: MessageReader<KeyboardInput>,
    held: Res<ButtonInput<KeyCode>>,
    mut clipboard: Option<ResMut<Clipboard>>,
    mut fields: Query<&mut TextField>,
) {
    // Cmd on a Mac, Ctrl elsewhere; either works everywhere.
    let command = held.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::SuperLeft, KeyCode::SuperRight]);
    for key in keys.read() {
        if !key.state.is_pressed() {
            continue;
        }
        if key.logical_key == Key::Tab {
            // To the next field, or the one before with Shift.
            let mut kinds: Vec<FieldKind> = fields.iter().map(|f| f.kind).collect();
            kinds.sort();
            let Some(at) = fields.iter().find(|f| f.focused).and_then(|f| kinds.iter().position(|k| *k == f.kind))
            else {
                continue;
            };
            let back = held.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            let next = kinds[if back { at + kinds.len() - 1 } else { at + 1 } % kinds.len()];
            for mut field in &mut fields {
                field.focused = field.kind == next;
            }
            continue;
        }
        let Some(mut field) = fields.iter_mut().find(|f| f.focused) else { continue };
        match &key.logical_key {
            // Shortcuts, never letters: Cmd+V would otherwise type a "v".
            Key::Character(text) if command => {
                if text.eq_ignore_ascii_case("v")
                    && let Some(Ok(pasted)) = clipboard.as_mut().and_then(|c| c.fetch_text().poll_result())
                {
                    field.insert(&pasted);
                }
            }
            Key::Character(text) => field.insert(text),
            // A key of its own, not a character.
            Key::Space if !command => field.insert(" "),
            Key::Backspace => field.backspace(),
            Key::Delete => field.delete(),
            Key::ArrowLeft if command => field.home(),
            Key::ArrowRight if command => field.end(),
            Key::ArrowLeft => field.step(-1),
            Key::ArrowRight => field.step(1),
            Key::Home => field.home(),
            Key::End => field.end(),
            Key::Enter => commands.trigger(field.submit),
            _ => {}
        }
    }
}

fn draw_fields(
    time: Res<Time>,
    mut fields: Query<(&TextField, &Children, &mut BorderColor)>,
    mut texts: Query<(&FieldText, &mut Text)>,
    mut carets: Query<&mut Visibility, (With<Caret>, Without<Placeholder>)>,
    mut placeholders: Query<&mut Visibility, With<Placeholder>>,
) {
    let caret_on = (time.elapsed_secs() * 2.0).fract() < 0.5;
    for (field, children, mut border) in &mut fields {
        // The field taking the typing is the one outlined in full gold.
        border.set_if_neq(BorderColor::all(if field.focused { GOLD } else { GOLD_FAINT }));
        let (before, after) = field.split();
        for child in children.iter() {
            if let Ok((part, mut text)) = texts.get_mut(child) {
                let content = if *part == FieldText::BeforeCaret { before } else { after };
                if text.0 != content {
                    text.0 = content.into();
                }
            }
            if let Ok(mut visibility) = carets.get_mut(child) {
                let shown = caret_on && field.focused;
                visibility.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
            }
            if let Ok(mut visibility) = placeholders.get_mut(child) {
                let shown = field.value.is_empty();
                visibility.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
            }
        }
    }
}

/// Looks up this machine's addresses every `ADDRESS_REFRESH` seconds while
/// they're on screen: on the host screen and while hosting.
fn refresh_addresses(
    time: Res<Time>,
    mode: Res<NetMode>,
    screen: Option<Res<State<MenuScreen>>>,
    mut addresses: ResMut<HostAddresses>,
) {
    let shown = matches!(*mode, NetMode::Host { .. }) || screen.is_some_and(|s| *s.get() == MenuScreen::Host);
    if !shown {
        // Fresh as soon as they show again.
        addresses.next = 0.0;
        return;
    }
    addresses.next -= time.delta_secs();
    if addresses.next <= 0.0 {
        let (lan, tailscale) = (local_ip(), tailscale_ip());
        // Only touched on a change, so the screens showing them could tell.
        if addresses.lan != lan || addresses.tailscale != tailscale {
            addresses.lan = lan;
            addresses.tailscale = tailscale;
        }
        addresses.bypass_change_detection().next = ADDRESS_REFRESH;
    }
}

fn update_host_hint(
    fields: Query<&TextField>,
    addresses: Res<HostAddresses>,
    mut hint: Query<&mut Text, (With<HostHint>, Without<TailscaleNote>)>,
    mut note: Query<&mut Text, With<TailscaleNote>>,
) {
    let Ok(mut hint) = hint.single_mut() else { return };
    let port = fields.iter().find(|f| f.kind == FieldKind::Port).map_or("", |f| f.value.as_str());
    let content = match port.parse::<u16>() {
        Ok(port) if port > 0 => format!("Your crew joins with:  {}", addresses.line(port)),
        _ => "Pick a port between 1 and 65535".into(),
    };
    if hint.0 != content {
        hint.0 = content;
    }
    let Ok(mut note) = note.single_mut() else { return };
    let content = if addresses.tailscale.is_some() {
        "Friends on your tailnet use the Tailscale address, from anywhere."
    } else {
        "Over the internet? Turn on Tailscale and its address shows here too."
    };
    if note.0 != content {
        note.0 = content.into();
    }
}

/// COPY reads COPIED, in green, for a moment after a click that put the code
/// on the clipboard (checked by reading it back), or COPY FAILED, in red, if
/// it didn't get there.
fn update_copy_buttons(
    time: Res<Time>,
    mut copied: ResMut<CopyFeedback>,
    mut labels: Query<(&CopyLabel, &mut Text, &mut TextColor)>,
) {
    if copied.timer > 0.0 {
        copied.timer = (copied.timer - time.delta_secs()).max(0.0);
    }
    for (copy, mut text, mut tint) in &mut labels {
        let (content, color) = match (copied.timer > 0.0 && copied.what == Some(copy.0), copied.failed) {
            (false, _) => ("COPY", TEXT),
            (true, false) => ("COPIED", COPIED_COLOR),
            (true, true) => ("COPY FAILED", ERROR),
        };
        if text.0 != content {
            text.0 = content.into();
        }
        tint.set_if_neq(TextColor(color));
    }
}

fn update_status(
    mode: Res<NetMode>,
    state: Res<State<GameState>>,
    notice: Res<Notice>,
    connection: Res<Connection>,
    mut status: Query<(&mut Text, &mut TextColor), With<StatusText>>,
) {
    let Ok((mut text, mut color)) = status.single_mut() else { return };
    let connecting = matches!(*mode, NetMode::Join { .. }) && *state.get() == GameState::Menu;
    let (content, tint) = match (&*mode, &notice.0) {
        (NetMode::Join { addr, .. }, _) if connecting => (
            format!("Connecting to {addr}...  {:.0}s", connection.waited),
            GOLD,
        ),
        (_, Some(message)) => (message.clone(), ERROR),
        _ => (String::new(), ERROR),
    };
    if text.0 != content {
        text.0 = content;
    }
    color.set_if_neq(TextColor(tint));
}

/// ESC, or a gamepad's B, goes back a screen.
fn back_on_escape(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    screen: Res<State<MenuScreen>>,
) {
    let pressed = keys.just_pressed(KeyCode::Escape) || pads.iter().any(|p| p.just_pressed(GamepadButton::East));
    if pressed && *screen.get() != MenuScreen::Main {
        commands.trigger(MenuCommand::Back);
    }
}

// ---------------------------------------------------------------------------
// Backdrop: the pirate, orbiting loot, and the station's guards
// ---------------------------------------------------------------------------

/// The window size the menus are laid out for.
const MENU_SIZE: Vec2 = Vec2::new(1280.0, 720.0);

/// How much larger the menus draw so they fill a big screen. It steps so each
/// sprite pixel stays a whole number of screen pixels, keeping the art crisp.
fn menu_zoom(window: &Window) -> f32 {
    let fit = (window.width() / MENU_SIZE.x).min(window.height() / MENU_SIZE.y);
    ((fit * PIXEL_SCALE).floor() / PIXEL_SCALE).max(1.0)
}

/// Grows the menus and their backdrop with the window.
fn fit_menus(
    window: Single<&Window, With<PrimaryWindow>>,
    ui: ResMut<UiScale>,
    projection: Single<&mut Projection, With<Camera2d>>,
) {
    zoom(menu_zoom(&window), ui, projection);
}

/// Raids are always drawn at 1×: a bigger view would let a pirate on a big
/// screen see further than their crew.
fn unzoom(ui: ResMut<UiScale>, projection: Single<&mut Projection, With<Camera2d>>) {
    zoom(1.0, ui, projection);
}

fn zoom(zoom: f32, mut ui: ResMut<UiScale>, mut projection: Single<&mut Projection, With<Camera2d>>) {
    // Only write on a change, so UI layout isn't redone every frame.
    if ui.0 != zoom {
        ui.0 = zoom;
    }
    let scale = 1.0 / (PIXEL_SCALE * zoom);
    if matches!(&**projection, Projection::Orthographic(o) if o.scale != scale)
        && let Projection::Orthographic(ortho) = &mut **projection
    {
        ortho.scale = scale;
    }
}

/// Keeps the camera on the backdrop, away from any deck left over from a run.
/// It checks every frame since the camera may not exist yet on the first menu frame.
fn hold_camera(mut camera: Single<&mut Transform, With<Camera2d>>) {
    let at = MENU_ORIGIN.extend(camera.translation.z);
    if camera.translation != at {
        camera.translation = at;
    }
}

fn show_cursor(mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>) {
    cursor.visible = true;
}

fn hide_cursor(mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>) {
    cursor.visible = false;
}

/// The menus and the lobby share one backdrop, far from where decks are built,
/// so a deck left over from the last run never shows behind them.
const MENU_ORIGIN: Vec2 = Vec2::new(0.0, 100_000.0);

/// Spawns the backdrop on the first menu or lobby screen; it stays until a run starts.
fn spawn_backdrop(
    mut commands: Commands,
    assets: Res<AssetServer>,
    loadout: Res<LocalLoadout>,
    existing: Query<(), With<Backdrop>>,
) {
    if !existing.is_empty() {
        return;
    }
    let sky = room::starfield(MENU_ORIGIN).into_iter().map(|star| (DespawnOnEnter(GameState::Playing), star));
    commands.spawn_batch(sky.collect::<Vec<_>>());
    let mut sprite = |path: &str, pos: Vec3, scale: f32, flip: bool, orbit: Option<(Vec2, f32)>, phase: f32| {
        let pos = pos + MENU_ORIGIN.extend(0.0);
        let orbit = orbit.map(|(center, radius)| (center + MENU_ORIGIN, radius));
        commands.spawn((
            DespawnOnEnter(GameState::Playing),
            Backdrop { base: pos, phase, orbit },
            Sprite {
                image: assets.load(path.to_string()),
                flip_x: flip,
                ..default()
            },
            Transform::from_translation(pos).with_scale(Vec3::splat(scale)),
        ))
        .id()
    };

    let pirate = Vec2::new(-140.0, -30.0);
    sprite("sprites/shadow.png", pirate.extend(9.0), 3.0, false, None, 0.0);
    let body = sprite(loadout.0.class.sprite(), pirate.extend(10.0), 3.0, false, None, 0.0);
    let gun = sprite(
        loadout.0.guns[0].stats().sprite,
        (pirate + Vec2::new(12.0, -9.0)).extend(11.0),
        2.2,
        false,
        None,
        0.0,
    );

    let loot = [
        "sprites/loot/alien_relic.png",
        "sprites/loot/data_crystal.png",
        "sprites/loot/gold_ingot.png",
        "sprites/loot/credit_chip.png",
        "sprites/loot/plasma_cell.png",
        "sprites/loot/weapon_crate.png",
    ];
    for (i, path) in loot.iter().enumerate() {
        let phase = i as f32 / loot.len() as f32 * TAU;
        sprite(path, pirate.extend(12.0), 1.6, false, Some((pirate, 42.0)), phase);
    }

    sprite("sprites/enemies/warden.png", Vec3::new(150.0, -25.0, 10.0), 3.0, true, None, 0.7);
    sprite("sprites/enemies/stalker.png", Vec3::new(118.0, -55.0, 11.0), 2.5, true, None, 1.9);
    sprite("sprites/enemies/sentry_drone.png", Vec3::new(168.0, 40.0, 11.0), 2.5, true, None, 2.8);

    commands.entity(body).insert(BackdropPirate::Body);
    commands.entity(gun).insert(BackdropPirate::Gun);
}

/// The loadout, perks, enemies and lobby screens fill the window, so there the
/// backdrop fades back to keep the cards in front readable.
fn fade_backdrop(
    state: Res<State<GameState>>,
    screen: Option<Res<State<MenuScreen>>>,
    mut sprites: Query<&mut Sprite, With<Backdrop>>,
) {
    let full = *state.get() == GameState::Lobby
        || screen.is_some_and(|s| {
            matches!(s.get(), MenuScreen::Loadout | MenuScreen::Perks | MenuScreen::Enemies)
        });
    let tint = Color::WHITE.with_alpha(if full { 0.3 } else { 1.0 });
    for mut sprite in &mut sprites {
        if sprite.color != tint {
            sprite.color = tint;
        }
    }
}

fn dress_backdrop_pirate(
    assets: Res<AssetServer>,
    loadout: Res<LocalLoadout>,
    mut sprites: Query<(&BackdropPirate, &mut Sprite)>,
) {
    for (part, mut sprite) in &mut sprites {
        let path = match part {
            BackdropPirate::Body => loadout.0.class.sprite(),
            BackdropPirate::Gun => loadout.0.guns[0].stats().sprite,
        };
        sprite.image = assets.load(path);
    }
}

fn animate_backdrop(
    time: Res<Time>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut sprites: Query<(&Backdrop, &mut Transform)>,
) {
    let t = time.elapsed_secs();
    // The menu hangs from the top of the window, so in a taller one the
    // backdrop rises with it rather than staying in the middle.
    let lift = Vec3::Y * ((window.height() / menu_zoom(&window) - MENU_SIZE.y) / 2.0 / PIXEL_SCALE).round();
    for (backdrop, mut transform) in &mut sprites {
        transform.translation = match backdrop.orbit {
            Some((center, radius)) => {
                let angle = t * 0.35 + backdrop.phase;
                // Squashed ellipse reads as a ring around the pirate; items behind him sit lower in z.
                let offset = Vec2::new(angle.cos() * radius, angle.sin() * radius * 0.45);
                let z = if angle.sin() > 0.0 { 9.5 } else { 12.0 };
                (center + offset + Vec2::new(0.0, (t * 2.0 + backdrop.phase).sin() * 2.0)).extend(z) + lift
            }
            None => backdrop.base + lift + Vec3::new(0.0, ((t * 1.6 + backdrop.phase).sin() * 2.0).round(), 0.0),
        };
    }
}

// ---------------------------------------------------------------------------
// In-game: session info and leaving
// ---------------------------------------------------------------------------

fn spawn_session_hud(mut commands: Commands, slots: Query<(Entity, &HudSlot)>) {
    commands.entity(hud::slot(&slots, HudSlot::Session)).with_children(|slot| {
        // Right-aligned line by line: a host on Tailscale gets a second line.
        slot.spawn((SessionText, label("", 14.0, DIM), TextLayout::justify(Justify::Right), Node {
            align_self: AlignSelf::FlexEnd,
            ..default()
        }));
        slot.spawn((LootLeftText, label("", 14.0, DIM), Node {
            align_self: AlignSelf::FlexEnd,
            ..default()
        }));
    });
    commands.entity(hud::slot(&slots, HudSlot::Notice)).with_child((
        LeavePanel,
        hud::panel_accent(
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                display: Display::None,
                ..default()
            },
            GOLD,
        ),
        children![(LeaveText, label("", 15.0, GOLD))],
    ));
}

fn update_session_hud(
    mode: Res<NetMode>,
    prompt: Res<LeavePrompt>,
    device: Res<LastDevice>,
    players: Query<(), With<Player>>,
    loot: Query<(), With<LootKind>>,
    vault: Option<Single<&Vault>>,
    mut session: Single<&mut Text, (With<SessionText>, Without<LeaveText>, Without<LootLeftText>)>,
    mut loot_left: Single<&mut Text, (With<LootLeftText>, Without<LeaveText>)>,
    mut leave: Single<&mut Text, With<LeaveText>>,
    mut leave_panel: Single<&mut Node, With<LeavePanel>>,
    addresses: Res<HostAddresses>,
) {
    let crew = players.iter().count();
    let content = match &*mode {
        NetMode::Solo => String::new(),
        NetMode::Host { port, code } => {
            // The code and crew go after the first address: both addresses on
            // one line would reach the deck panel in the middle of the screen.
            let rest = format!("  CODE {}    CREW {crew}", show_code(code));
            let at = join_addresses(addresses.lan, addresses.tailscale, *port, &format!("{rest}\nTailscale "));
            if at.contains('\n') { format!("HOSTING  {at}") } else { format!("HOSTING  {at}{rest}") }
        }
        NetMode::Join { addr, code } => format!("CREW {crew}    host {addr}  CODE {}", show_code(code)),
    };
    if session.0 != content {
        session.0 = content;
    }
    let mut remaining = format!("LOOT LEFT {}", loot.iter().count());
    if let Some(vault) = vault {
        remaining += &format!("    {} VAULT {}/{}", vault.tier.name(), vault.bars, vault.total);
    }
    if loot_left.0 != remaining {
        loot_left.0 = remaining;
    }

    let warning = if prompt.timer > 0.0 { leave_warning(&mode, GameState::Playing, *device) } else { String::new() };
    let display = if warning.is_empty() { Display::None } else { Display::Flex };
    if leave.0 != warning {
        leave.0 = warning;
    }
    if leave_panel.display != display {
        leave_panel.display = display;
    }
}

/// What a second ESC (or Select) would do, from `state`.
fn leave_warning(mode: &NetMode, state: GameState, device: LastDevice) -> String {
    let key = device.glyph("ESC");
    match (mode, state) {
        (NetMode::Host { .. }, GameState::Lobby) => format!("Press {key} again to close the room for everyone"),
        (_, GameState::Lobby) => format!("Press {key} again to leave the crew"),
        (NetMode::Host { .. }, _) => format!("Press {key} again to end the run and take the crew back to the lobby"),
        (NetMode::Join { .. }, _) => format!("Press {key} again to drop out to the crew lobby"),
        (NetMode::Solo, _) => format!("Press {key} again to leave to the main menu"),
    }
}

/// ESC (or a gamepad's Select) drops out of a run to the crew lobby, needing a
/// second press mid-run so it can't end a raid by accident, and one from the
/// results screen. In the lobby, a second press leaves the crew: needing it
/// there too keeps a quick extra press after dropping out from leaving it.
fn leave_on_escape(
    mut commands: Commands,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    state: Res<State<GameState>>,
    mut prompt: ResMut<LeavePrompt>,
) {
    // A press armed on one screen doesn't carry over to the next.
    prompt.timer = if state.is_changed() { 0.0 } else { (prompt.timer - time.delta_secs()).max(0.0) };
    // A gamepad's Select (Back, View, Share) does what ESC does.
    if !keys.just_pressed(KeyCode::Escape) && !pads.iter().any(|p| p.just_pressed(GamepadButton::Select)) {
        return;
    }
    let confirmed = prompt.timer > 0.0;
    prompt.timer = 0.0;
    match state.get() {
        GameState::Over => commands.trigger(DropOut),
        GameState::Playing if confirmed => commands.trigger(DropOut),
        GameState::Lobby if confirmed => commands.trigger(EndSession(None)),
        _ => prompt.timer = LEAVE_WINDOW,
    }
}

// ---------------------------------------------------------------------------
// Lobby: the crew picks classes and guns, then the host sets off
// ---------------------------------------------------------------------------

/// Under the title: where friends can join, or which host this is.
#[derive(Component)]
struct LobbyInfo;

/// Beside that, big enough to read out: the room code joiners need.
#[derive(Component)]
struct LobbyCode;

/// A crewmate's tag in the lobby, by place in the roster.
#[derive(Component)]
struct CrewChip(usize);

/// What the crew is waiting on before the run can start.
#[derive(Component)]
struct LobbyHint;

/// In the lobby's bottom-right corner, once it's known: the session's
/// server's key, for hosts to trust each other's receipts by, and on the
/// host, how many other servers it trusts.
#[derive(Component)]
struct ServerKeyPanel;

/// The server's key's short form, which copies the whole key when clicked.
#[derive(Component)]
struct ServerKeyText;

/// On the host, under its key: the servers it trusts, and how to add more.
#[derive(Component)]
struct TrustNote;

/// A lobby button that only shows some of the time: START and the host's
/// MODE while the crew is all in the lobby, JOIN RUN while a joiner here could
/// drop into a run.
#[derive(Component, PartialEq, Eq)]
enum LobbyButton {
    Start,
    JoinRun,
    Mode,
}

/// The run mode the lobby shows: on the host's MODE button, or for a joiner,
/// the host's pick.
#[derive(Component)]
struct ModeText;

/// What the mode the lobby shows is, in a line.
#[derive(Component)]
struct ModeHint;

/// "MODE: SURVIVAL", and in what colour.
fn mode_label(mode: RunMode) -> (String, Color) {
    let color = match mode {
        RunMode::Heist => TEXT,
        RunMode::Survival => LUCKY_COLOR,
    };
    (format!("MODE: {}", mode.name()), color)
}

/// The host's MODE button, which switches the next run's mode; or on a
/// joiner, the same box, inert, showing the host's pick.
fn mode_box(hosting: bool) -> impl Bundle {
    let (text, color) = mode_label(RunMode::default());
    (
        Node {
            width: Val::Px(320.0),
            height: Val::Px(46.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(if hosting { BUTTON } else { Color::NONE }),
        BorderColor::all(GOLD_FAINT),
        children![(ModeText, Text::new(text), TextFont::from_font_size(20.0), TextColor(color))],
    )
}

/// What to call the first pirate in the roster still choosing a class, if any.
fn waiting_on(roster: &Roster) -> Option<String> {
    roster.label(roster.0.iter().position(|c| c.class.is_none())?)
}

fn lobby_screen(
    mut commands: Commands,
    assets: Res<AssetServer>,
    mode: Res<NetMode>,
    mut focus: ResMut<TreeFocus>,
    mut message: ResMut<SkillMessage>,
    mut pending: ResMut<PendingGuns>,
) {
    let hosting = matches!(*mode, NetMode::Host { .. });
    focus.0 = None;
    message.left = 0.0;
    // A buy left unanswered in another session, or before a run, is forgotten.
    pending.0.clear();
    commands
        .spawn((
            DespawnOnExit(GameState::Lobby),
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::top(Val::Px(18.0)),
                row_gap: Val::Px(10.0),
                ..default()
            },
        ))
        .with_children(|parent| {
            // The title and the room code share a line, to leave room for the loadout.
            parent
                .spawn(Node { column_gap: Val::Px(12.0), align_items: AlignItems::Baseline, ..default() })
                .with_children(|row| {
                    row.spawn((label("CREW LOBBY", 28.0, GOLD), Node { margin: UiRect::right(Val::Px(16.0)), ..default() }));
                    row.spawn((LobbyInfo, label("", 15.0, DIM)));
                    copyable_code(row, (LobbyCode, label("", 24.0, GOLD)));
                });
            parent
                .spawn(Node {
                    column_gap: Val::Px(10.0),
                    row_gap: Val::Px(6.0),
                    flex_wrap: FlexWrap::Wrap,
                    justify_content: JustifyContent::Center,
                    ..default()
                })
                .with_children(|chips| {
                    for i in 0..PirateClass::ALL.len() {
                        chips.spawn((
                            CrewChip(i),
                            hud::panel(Node {
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                                display: Display::None,
                                ..default()
                            }),
                            children![(label("", 14.0, TEXT), TextLayout::no_wrap())],
                        ));
                    }
                });
            // The same loadout as the main menu's, on the multiplayer progression.
            class_cards(parent, &assets, true);
            tabbed_loadout(parent, &assets);
            parent.spawn((SkillMessageText, label("", 15.0, GOLD), TextLayout::no_wrap(), Node { min_height: Val::Px(18.0), ..default() }));
            parent
                .spawn(Node { column_gap: Val::Px(16.0), align_items: AlignItems::Center, ..default() })
                .with_children(|buttons| {
                    // Shown by `update_lobby`, as the host's phase changes under the screen.
                    if hosting {
                        buttons.spawn((mode_box(true), Button, Hovered::default(), MenuCommand::ToggleMode, LobbyButton::Mode));
                        buttons.spawn((button("START", MenuCommand::StartRun), LobbyButton::Start));
                    } else {
                        buttons.spawn(mode_box(false));
                        buttons.spawn((button("JOIN RUN", MenuCommand::JoinRun), LobbyButton::JoinRun));
                    }
                    // ESC takes two presses to leave (see `leave_on_escape`).
                    let leave = if hosting { "CLOSE ROOM" } else { "LEAVE CREW" };
                    buttons.spawn(keyed_button(leave, MenuCommand::Leave, "ESC", "SELECT"));
                });
            parent.spawn((LobbyHint, label("", 15.0, DIM)));
            parent.spawn((ModeHint, label("", 13.0, DIM)));
            parent.spawn(status_line());
            parent.spawn(corner_note(VERSION));
            // Across from the build, clear of the buttons and notices in the
            // centred column. Shown by `update_server_key`.
            parent
                .spawn((
                    ServerKeyPanel,
                    Node {
                        position_type: PositionType::Absolute,
                        bottom: Val::Px(14.0),
                        right: Val::Px(18.0),
                        max_width: Val::Px(286.0),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::FlexEnd,
                        row_gap: Val::Px(2.0),
                        display: Display::None,
                        ..default()
                    },
                ))
                .with_children(|panel| {
                    panel
                        .spawn(Node { column_gap: Val::Px(6.0), align_items: AlignItems::Baseline, ..default() })
                        .with_children(|row| {
                            row.spawn((label("SERVER KEY", 12.0, DIM), TextLayout::no_wrap()));
                            copyable(row, (ServerKeyText, label("", 13.0, GOLD), TextLayout::no_wrap()), MenuCommand::CopyKey);
                        });
                    if hosting {
                        panel.spawn((TrustNote, label("", 12.0, DIM), TextLayout::justify(Justify::Right)));
                    }
                });
        });
}

/// The key of the session's server, as the lobby shows it: the host's own,
/// or on a joiner the one the host's challenge came with, once it has.
fn shown_server_key(mode: &NetMode, identity: Option<&Identity>, server: Option<&ServerKey>) -> Option<trust::Key> {
    let challenged = server.and_then(|s| s.0);
    match mode {
        NetMode::Host { .. } => identity.map(Identity::public).or(challenged),
        NetMode::Join { .. } => challenged,
        NetMode::Solo => None,
    }
}

/// How many other servers' receipts the host takes, and how to add more.
fn trust_note(trusted: usize) -> String {
    let how = format!("to {TRUSTED_FILE} in the DOZD folder");
    match trusted {
        0 => format!("No other servers trusted yet: add their keys {how}"),
        1 => format!("Trusts 1 other server: add more keys {how}"),
        n => format!("Trusts {n} other servers: add more keys {how}"),
    }
}

/// Shows the session's server's key in the lobby once it's known, and on the
/// host how many other servers it trusts.
fn update_server_key(
    mode: Res<NetMode>,
    (identity, server, trusted): (Option<Res<Identity>>, Option<Res<ServerKey>>, Option<Res<TrustedServers>>),
    mut panel: Single<&mut Node, With<ServerKeyPanel>>,
    mut key: Single<&mut Text, (With<ServerKeyText>, Without<TrustNote>)>,
    mut note: Query<&mut Text, (With<TrustNote>, Without<ServerKeyText>)>,
) {
    let shown = shown_server_key(&mode, identity.as_deref(), server.as_deref());
    let display = if shown.is_some() { Display::Flex } else { Display::None };
    if panel.display != display {
        panel.display = display;
    }
    let content = shown.as_ref().map(fingerprint).unwrap_or_default();
    if key.0 != content {
        key.0 = content;
    }
    let content = trust_note(trusted.map_or(0, |t| t.0.len()));
    for mut note in &mut note {
        if note.0 != content {
            note.0 = content.clone();
        }
    }
}

/// Fills in the lobby, which works whatever the host is doing: a joiner who
/// dropped out of a run, or arrived during one, waits here until they join in
/// or the crew comes back.
fn update_lobby(
    mode: Res<NetMode>,
    local: Res<LocalId>,
    device: Res<LastDevice>,
    prompt: Res<LeavePrompt>,
    addresses: Res<HostAddresses>,
    roster: Option<Single<&Roster>>,
    status: Option<Single<&MissionStatus>>,
    players: Query<&Player>,
    mut info: Single<&mut Text, (With<LobbyInfo>, Without<LobbyHint>, Without<LobbyCode>)>,
    mut code: Single<&mut Text, (With<LobbyCode>, Without<LobbyHint>)>,
    mut hint: Single<&mut Text, (With<LobbyHint>, Without<LobbyInfo>)>,
    mut buttons: Query<(&LobbyButton, &mut Node), Without<CrewChip>>,
    mut chips: Query<(&CrewChip, &mut Node, &mut BorderColor, &Children)>,
    mut chip_texts: Query<(&mut Text, &mut TextColor), (Without<LobbyInfo>, Without<LobbyHint>, Without<LobbyCode>)>,
) {
    let phase = status.map_or(GameState::Lobby, |s| s.phase());
    let host_name = roster.as_deref().and_then(|r| r.label(r.slot(HOST_ID)?));
    let (content, room) = match &*mode {
        NetMode::Host { port, code } => {
            (format!("Friends join at  {}  with room code", addresses.line(*port)), show_code(code))
        }
        // So a joiner can pass it on too.
        NetMode::Join { addr, code } => {
            let host = host_name.unwrap_or_else(|| addr.to_string());
            let under_way = match phase {
                GameState::Playing => "  -  run under way",
                GameState::Over => "  -  run over",
                _ => "",
            };
            (format!("Aboard {host}'s crew{under_way}  -  room code"), show_code(code))
        }
        NetMode::Solo => (String::new(), String::new()),
    };
    if info.0 != content {
        info.0 = content;
    }
    if code.0 != room {
        code.0 = room;
    }

    let joiner = matches!(*mode, NetMode::Join { .. });
    for (button, mut node) in &mut buttons {
        let shown = match button {
            LobbyButton::Start | LobbyButton::Mode => phase == GameState::Lobby,
            LobbyButton::JoinRun => joiner && phase == GameState::Playing,
        };
        let display = if shown { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }

    let Some(roster) = roster else { return };
    let running = phase != GameState::Lobby;
    for (chip, mut node, mut border, children) in &mut chips {
        let entry = roster.0.get(chip.0);
        let display = if entry.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        let (Some(entry), Some(name)) = (entry, roster.label(chip.0)) else { continue };
        let you = if entry.owner == local.0 { "  (you)" } else { "" };
        // A pirate of their own is what puts a crewmate in the run.
        let in_run = players.iter().any(|p| p.owner == entry.owner);
        let (mut content, mut color) = match entry.class {
            Some(class) => (format!("{name}  {}{you}", class.name()), class.color()),
            None => (format!("{name}  choosing...{you}"), DIM),
        };
        if running {
            content += if in_run { "  -  in the run" } else { "  -  in the lobby" };
            if !in_run {
                color = DIM;
            }
        }
        border.set_if_neq(BorderColor { top: color, ..BorderColor::all(hud::EDGE) });
        if let Some(Ok((mut text, mut tint))) = children.first().map(|c| chip_texts.get_mut(*c)) {
            if text.0 != content {
                text.0 = content;
            }
            tint.set_if_neq(TextColor(color));
        }
    }

    let mine = roster.class_of(local.0);
    let content = match (waiting_on(&roster), &*mode) {
        _ if prompt.timer > 0.0 => leave_warning(&mode, GameState::Lobby, *device),
        _ if mine.is_none() => "Your class is taken: pick a free one".to_string(),
        _ if phase == GameState::Playing => "A run is under way: pick a free class and JOIN RUN to drop in".to_string(),
        _ if phase == GameState::Over => "The crew is on the results screen: you'll be in the next run".to_string(),
        (Some(name), _) => format!("Waiting for {name} to pick a class"),
        (None, NetMode::Host { .. }) => "Everyone's ready. Start when you are".to_string(),
        (None, _) => "Waiting for the host to start".to_string(),
    };
    if hint.0 != content {
        hint.0 = content;
    }
}

/// Shows the next run's mode in the lobby: the host's own pick on its MODE
/// button, and the host's, as it last told us, on a joiner's.
fn update_lobby_mode(
    mode: Res<NetMode>,
    run_mode: Res<RunMode>,
    status: Option<Single<&MissionStatus>>,
    mut label: Single<(&mut Text, &mut TextColor), (With<ModeText>, Without<ModeHint>)>,
    mut hint: Single<&mut Text, (With<ModeHint>, Without<ModeText>)>,
) {
    let shown = match *mode {
        NetMode::Join { .. } => status.map_or(RunMode::default(), |s| s.mode()),
        _ => *run_mode,
    };
    let (text, color) = mode_label(shown);
    if label.0.0 != text {
        label.0.0 = text;
    }
    label.1.set_if_neq(TextColor(color));
    let line = mode_hint(shown);
    if hint.0 != line {
        hint.0 = line;
    }
}

/// Says what a solo run is while its button on the solo menu is hovered.
fn show_solo_hint(buttons: Query<(&MenuCommand, &Hovered)>, hint: Option<Single<(&mut Text, &mut Node), With<SoloHint>>>) {
    let Some(hint) = hint else { return };
    let (mut text, mut node) = hint.into_inner();
    let hovered = buttons.iter().find_map(|(command, hovered)| match command {
        MenuCommand::Solo(mode) if hovered.get() => Some(*mode),
        _ => None,
    });
    let line = hovered.map(mode_hint).unwrap_or_default();
    if text.0 != line {
        text.0 = line;
    }
    let display = if hovered.is_some() { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
}

/// Tells the host about every change a joiner makes in the lobby.
fn send_lobby_loadout(
    mode: Res<NetMode>,
    loadout: Res<LocalLoadout>,
    mut messages: MessageWriter<ChooseLoadout>,
) {
    if matches!(*mode, NetMode::Join { .. }) {
        messages.write(ChooseLoadout(loadout.0.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::crew::Crewmate;

    fn field(kind: FieldKind, max_len: usize) -> TextField {
        TextField::new(kind, "", max_len, MenuCommand::Back, true)
    }

    fn code_field() -> TextField {
        field(FieldKind::Code, CODE_LEN)
    }

    /// The field's text with `|` at the caret.
    fn shown(field: &TextField) -> String {
        let (before, after) = field.split();
        format!("{before}|{after}")
    }

    fn crewmate(owner: u64, class: Option<PirateClass>, name: &str) -> Crewmate {
        Crewmate { owner, class, name: name.into() }
    }

    #[test]
    fn a_name_box_takes_what_a_name_can_hold() {
        for c in ['a', 'Z', '7', ' ', '-', '_', '.'] {
            assert!(FieldKind::Name.allows(c), "{c:?}");
        }
        for c in ['/', '!', ':', '\n', '\u{e9}'] {
            assert!(!FieldKind::Name.allows(c), "{c:?}");
        }
    }

    #[test]
    fn typing_stops_at_the_field_limit() {
        let mut name = field(FieldKind::Name, NAME_LEN);
        name.insert("Dread");
        name.insert(" ");
        name.insert("Pirate Roberts");
        assert_eq!(name.value, "Dread Pirate");
        assert_eq!(name.value.len(), NAME_LEN);
    }

    #[test]
    fn only_a_name_takes_spaces_and_only_a_code_is_capitalised() {
        let mut address = field(FieldKind::Address, 40);
        address.insert("10.0.0.1 ");
        assert_eq!(address.value, "10.0.0.1");
        let mut code = code_field();
        code.insert("ab-c d");
        assert_eq!(code.value, "ABCD-", "the dash comes by itself; typed ones and spaces don't count");
        let mut name = field(FieldKind::Name, NAME_LEN);
        name.insert("ab");
        assert_eq!(name.value, "ab");
    }

    #[test]
    fn the_caret_moves_and_edits_where_it_is() {
        let mut name = field(FieldKind::Name, NAME_LEN);
        name.insert("Mira");
        assert_eq!(shown(&name), "Mira|");
        name.step(-2);
        assert_eq!(shown(&name), "Mi|ra");
        name.insert("XY");
        assert_eq!(shown(&name), "MiXY|ra");
        name.backspace();
        assert_eq!(shown(&name), "MiX|ra");
        name.delete();
        assert_eq!(shown(&name), "MiX|a");
        name.home();
        assert_eq!(shown(&name), "|MiXa");
        name.step(-1);
        name.backspace();
        assert_eq!(shown(&name), "|MiXa", "nothing before the start");
        name.end();
        name.step(1);
        name.delete();
        assert_eq!(shown(&name), "MiXa|", "nothing after the end");
    }

    #[test]
    fn inserting_mid_field_still_stops_at_the_limit() {
        let mut port = field(FieldKind::Port, 5);
        port.insert("5000");
        port.home();
        port.insert("123");
        assert_eq!(shown(&port), "1|5000");
    }

    #[test]
    fn a_caret_off_a_character_boundary_does_not_panic() {
        let mut name = field(FieldKind::Name, NAME_LEN);
        name.value = "\u{e9}a".into();
        name.caret = 1;
        assert_eq!(name.split(), ("\u{e9}a", ""));
        name.backspace();
        assert_eq!(name.value, "\u{e9}");
        name.caret = 99;
        name.step(-1);
        assert_eq!(shown(&name), "|\u{e9}");
    }

    #[test]
    fn pasting_keeps_only_what_the_field_takes() {
        let mut address = field(FieldKind::Address, 40);
        address.insert(" 192.168.1.23:5000\n");
        assert_eq!(address.value, "192.168.1.23:5000");
        let mut port = field(FieldKind::Port, 5);
        port.insert("port 7777!");
        assert_eq!(port.value, "7777");
        let mut name = field(FieldKind::Name, NAME_LEN);
        name.insert("Mira\tthe \u{e9}Bold\n");
        assert_eq!(name.value, "Mirathe Bold");
    }

    #[test]
    fn a_code_gets_its_dash_however_it_comes() {
        let mut code = code_field();
        for (typed, value) in [("k", "K"), ("7", "K7"), ("q", "K7Q"), ("f", "K7QF-"), ("-", "K7QF-"), ("2", "K7QF-2")] {
            code.insert(typed);
            assert_eq!(code.value, value, "after typing {typed:?}");
        }
        for pasted in ["k7qf29xa", "K7QF-29XA", "k7qf 29xa", " K7QF-29XA\n", "k7qf29xa99"] {
            let mut code = code_field();
            code.insert(pasted);
            assert_eq!(shown(&code), "K7QF-29XA|", "pasting {pasted:?}");
            assert!(parse_code(&code.value).is_ok());
        }
    }

    #[test]
    fn backspace_takes_the_dash_with_the_letter_before_it() {
        let mut code = code_field();
        code.insert("K7QF");
        assert_eq!(shown(&code), "K7QF-|");
        code.backspace();
        assert_eq!(shown(&code), "K7Q|");
        code.insert("F2");
        code.backspace();
        code.backspace();
        assert_eq!(shown(&code), "K7Q|", "never stuck on the dash");
    }

    #[test]
    fn the_caret_skips_a_codes_dash() {
        let mut code = code_field();
        code.insert("K7QF29XA");
        code.step(-4);
        assert_eq!(shown(&code), "K7QF-|29XA", "after the dash, by the letter after it");
        code.step(-1);
        assert_eq!(shown(&code), "K7Q|F-29XA");
        code.step(1);
        assert_eq!(shown(&code), "K7QF-|29XA");
        code.backspace();
        assert_eq!(shown(&code), "K7Q|2-9XA", "the letters close up round the dash");
        code.insert("f");
        assert_eq!(shown(&code), "K7QF-|29XA");
        code.home();
        code.delete();
        assert_eq!(shown(&code), "|7QF2-9XA");
        code.insert("zz");
        assert_eq!(shown(&code), "Z|7QF-29XA", "a full code takes no more");
    }

    #[test]
    fn a_remembered_code_comes_back_dashed() {
        let code = TextField::new(FieldKind::Code, "k7qf29xa", CODE_LEN, MenuCommand::Connect, true);
        assert_eq!(shown(&code), "K7QF-29XA|");
    }

    #[test]
    fn the_crew_joins_on_every_address_shown() {
        let lan: IpAddr = "192.168.1.23".parse().unwrap();
        let tailnet: IpAddr = "100.95.119.29".parse().unwrap();
        let or = "  or over Tailscale  ";
        assert_eq!(join_addresses(Some(lan), None, DEFAULT_PORT, or), "192.168.1.23");
        assert_eq!(
            join_addresses(Some(lan), Some(tailnet), DEFAULT_PORT, or),
            "192.168.1.23  or over Tailscale  100.95.119.29"
        );
        assert_eq!(join_addresses(Some(tailnet), Some(tailnet), DEFAULT_PORT, or), "100.95.119.29  (Tailscale)");
        assert_eq!(join_addresses(None, Some(tailnet), 7777, or), "100.95.119.29:7777  (Tailscale)");
        assert_eq!(
            join_addresses(Some(lan), Some(tailnet), 7777, or),
            "192.168.1.23:7777  or over Tailscale  100.95.119.29:7777"
        );
        assert_eq!(join_addresses(None, None, DEFAULT_PORT, or), "<your IP>");
    }

    #[test]
    fn a_second_escape_warns_what_it_will_do() {
        let host = NetMode::Host { port: DEFAULT_PORT, code: "K7QF29XA".into() };
        let join = NetMode::Join { addr: "192.168.1.23:5000".parse().unwrap(), code: "K7QF29XA".into() };
        let warn = |mode: &NetMode, state| leave_warning(mode, state, LastDevice::Keys);
        assert!(warn(&host, GameState::Playing).contains("take the crew back to the lobby"));
        assert!(warn(&join, GameState::Playing).contains("drop out to the crew lobby"));
        assert!(warn(&NetMode::Solo, GameState::Playing).contains("main menu"));
        assert!(warn(&host, GameState::Lobby).contains("close the room"));
        assert!(warn(&join, GameState::Lobby).contains("leave the crew"));
        assert!(leave_warning(&join, GameState::Lobby, LastDevice::Pad).starts_with("Press SELECT"));
    }

    #[test]
    fn tab_reaches_the_name_last() {
        assert!(FieldKind::Port < FieldKind::Name);
        assert!(FieldKind::Code < FieldKind::Name);
    }

    #[test]
    fn a_stat_shows_how_far_a_rank_moved_it() {
        assert_eq!(stat_delta("38%", "46%").as_deref(), Some("+8%"));
        assert_eq!(stat_delta("42%", "35%").as_deref(), Some("-7%"));
        assert_eq!(stat_delta("+0.35s", "+0.50s").as_deref(), Some("+0.15s"));
        assert_eq!(stat_delta("25 HP", "33 HP").as_deref(), Some("+8"));
        assert_eq!(stat_delta("24s", "23s").as_deref(), Some("-1s"));
        assert_eq!(stat_delta("4.0s", "4.4s").as_deref(), Some("+0.4s"));
        assert_eq!(stat_delta("58", "58"), None);
        assert_eq!(stat_delta("lots", "more"), None);
    }

    #[test]
    fn the_loadout_tabs_go_round() {
        assert_eq!(LoadoutTab::default(), LoadoutTab::Abilities);
        assert_eq!(LoadoutTab::Abilities.step(1), LoadoutTab::Guns);
        assert_eq!(LoadoutTab::Skills.step(1), LoadoutTab::Abilities);
        assert_eq!(LoadoutTab::Abilities.step(-1), LoadoutTab::Skills);
    }

    #[test]
    fn every_skill_path_lines_its_numbers_up_rank_to_rank() {
        // What the menu leans on to colour a rank's gains: each stat of the
        // next rank has its match in this one, or is new.
        for path in SkillPath::ALL {
            for rank in 0..path.max_rank() {
                let stats = |r| path.describe_parts(r).into_iter().filter(|p| p.stat).count();
                assert!(stats(rank) <= stats(rank + 1), "{path:?} {rank}");
            }
        }
    }

    #[test]
    fn the_lobby_calls_pirates_by_name() {
        use PirateClass::*;
        let roster = Roster(vec![
            crewmate(1, Some(Gunner), "Mira"),
            crewmate(2, Some(Doctor), ""),
            crewmate(3, None, "Sol"),
        ]);
        assert_eq!(taken_by(&roster, Gunner, 2).as_deref(), Some("Mira"));
        assert_eq!(taken_by(&roster, Doctor, 1).as_deref(), Some("P2"), "no name chosen");
        assert_eq!(taken_by(&roster, Gunner, 1), None, "not taken from its own holder");
        assert_eq!(taken_by(&roster, Hacker, 1), None);
        assert_eq!(waiting_on(&roster).as_deref(), Some("Sol"));
    }

    /// The gun cards' standing for `progress` on `track`, playing on
    /// `server` (as this machine `me`) and carrying what it `accepted`.
    fn guns<'a>(track: Track, progress: &'a Progress, accepted: &'a AcceptedGuns, server: Option<trust::Key>, me: Option<trust::Key>) -> Guns<'a> {
        Guns { track, progress, accepted, server, me }
    }

    /// Whether a gun card's price line fits the 165 px column beside its
    /// picture: the default font's characters are 0.6 of its 12 px wide.
    fn fits_the_card(text: &str) -> bool {
        text.chars().count() as f32 * 0.6 * 12.0 <= 166.0
    }

    #[test]
    fn a_gun_to_buy_shows_its_price_until_bought() {
        let none = AcceptedGuns::default();
        let mut progress = Progress::default();
        let solo = |progress: &Progress, gun| guns(Track::Solo, progress, &none, None, None).lock(gun);
        assert_eq!(solo(&progress, GunKind::BlasterPistol), None, "stock guns are never locked");
        assert_eq!(solo(&progress, GunKind::Annihilator), Some(("LOCKED - BUY 15,000 cr".into(), false)));
        progress.credits = 15_000;
        assert_eq!(solo(&progress, GunKind::Annihilator).map(|(_, affordable)| affordable), Some(true));
        progress.buy_gun(GunKind::Annihilator).unwrap();
        assert_eq!(solo(&progress, GunKind::Annihilator), None);
        // Bought solo, it's still to buy on a server.
        let here = Identity::ephemeral().public();
        let lock = guns(Track::Multiplayer, &progress, &none, Some(here), None).lock(GunKind::Annihilator);
        assert_eq!(lock, Some(("LOCKED - BUY 15,000 cr".into(), false)));
    }

    #[test]
    fn a_multiplayer_gun_says_where_it_was_bought() {
        let gun = GunKind::Annihilator;
        let (here, elsewhere, me) = (Identity::ephemeral(), Identity::ephemeral(), Identity::ephemeral().public());
        let none = AcceptedGuns::default();
        let mut progress = Progress::default();
        progress.credits = 20_000;
        let lock = |progress: &Progress, accepted: &AcceptedGuns, server| guns(Track::Multiplayer, progress, accepted, server, Some(me)).lock(gun);
        assert_eq!(lock(&progress, &none, Some(here.public())), Some(("LOCKED - BUY 15,000 cr".into(), true)));

        progress.add_receipt(trust::Receipt::issue(&elsewhere, me, gun));
        assert_eq!(lock(&progress, &none, Some(here.public())), Some(("NOT TRUSTED - 15,000 cr".into(), true)));
        assert_eq!(lock(&progress, &none, None), Some(("CHECKING RECEIPT".into(), false)), "before the host's challenge");
        // A server that trusts the other one lets it be carried.
        assert_eq!(lock(&progress, &AcceptedGuns(vec![gun]), Some(here.public())), None);
        // Short of a second purchase, it stays dim.
        let mut poorer = progress.clone();
        poorer.credits = 1_000;
        assert_eq!(lock(&poorer, &none, Some(here.public())).map(|(_, affordable)| affordable), Some(false));

        // This server's own receipt is never bought twice while it checks it.
        progress.add_receipt(trust::Receipt::issue(&here, me, gun));
        assert_eq!(lock(&progress, &none, Some(here.public())), Some(("CHECKING RECEIPT".into(), false)));

        // Another player's receipt counts for nothing.
        let mut theirs = Progress::default();
        theirs.credits = 20_000;
        theirs.add_receipt(trust::Receipt::issue(&here, Identity::ephemeral().public(), gun));
        assert_eq!(lock(&theirs, &none, Some(here.public())), Some(("LOCKED - BUY 15,000 cr".into(), true)));

        for text in ["LOCKED - BUY 15,000 cr", "NOT TRUSTED - 15,000 cr", "CHECKING RECEIPT"] {
            assert!(fits_the_card(text), "{text}");
        }
    }

    #[test]
    fn a_bought_gun_is_equipped_only_into_a_free_slot() {
        let gun = GunKind::Annihilator;
        let mut roomy = Loadout { guns: vec![GunKind::BlasterPistol], ..default() };
        let (text, color) = gun_bought(Ok(()), &mut roomy, gun);
        assert_eq!((text.as_str(), color), ("Annihilator bought and equipped", GOLD));
        assert_eq!(roomy.guns, [GunKind::BlasterPistol, gun]);
        // Bought again while equipped, it isn't dropped.
        gun_bought(Ok(()), &mut roomy, gun);
        assert_eq!(roomy.guns, [GunKind::BlasterPistol, gun]);

        let mut full = Loadout::default();
        assert!(full.is_full());
        let before = full.guns.clone();
        let (text, _) = gun_bought(Ok(()), &mut full, gun);
        assert!(text.contains("slots are full"), "{text}");
        assert_eq!(full.guns, before);

        let mut short = Loadout { guns: vec![GunKind::BlasterPistol], ..default() };
        let (text, color) = gun_bought(Err(BuyError::Short(2_500)), &mut short, gun);
        assert_eq!((text.as_str(), color), ("Need 2,500 cr more to buy the Annihilator", ERROR));
        assert_eq!(short.guns, [GunKind::BlasterPistol], "an unbought gun is never equipped");
    }

    /// A lobby with the loadout's card for `gun`, clicked by a joiner whose
    /// multiplayer bank holds `credits`, once the host's challenge with
    /// `server` came (if it has).
    fn click_in_the_lobby(gun: GunKind, credits: u64, server: Option<trust::Key>) -> (App, Entity) {
        let mut progression = Progression::default();
        progression.get_mut(Track::Multiplayer).credits = credits;
        let mut app = App::new();
        app.add_message::<BuyGun>()
            .insert_resource(State::new(GameState::Lobby))
            .insert_resource(LocalId(7))
            .insert_resource(LocalLoadout(Loadout { guns: vec![GunKind::BlasterPistol], ..default() }))
            .insert_resource(NetMode::Join { addr: "127.0.0.1:5000".parse().unwrap(), code: "ABCDEF".into() })
            .insert_resource(progression)
            .insert_resource(ServerKey(server))
            .init_resource::<AcceptedGuns>()
            .init_resource::<Notice>()
            .init_resource::<SkillMessage>()
            .init_resource::<PendingGuns>()
            .add_observer(choice_actions);
        let card = app.world_mut().spawn(Choice::Gun(gun)).id();
        (app, card)
    }

    fn click(app: &mut App, card: Entity) {
        app.world_mut().trigger(Activate { entity: card });
        app.world_mut().flush();
    }

    fn asked(app: &App) -> Vec<GunKind> {
        app.world().resource::<Messages<BuyGun>>().iter_current_update_messages().map(|m| m.0).collect()
    }

    #[test]
    fn a_multiplayer_click_asks_the_server_and_changes_nothing_else() {
        let gun = GunKind::Annihilator;
        let (mut app, card) = click_in_the_lobby(gun, 20_000, Some(Identity::ephemeral().public()));
        let (progression, loadout) = (app.world().resource::<Progression>().clone(), app.world().resource::<LocalLoadout>().0.clone());
        click(&mut app, card);
        assert_eq!(asked(&app), [gun]);
        assert_eq!(app.world().resource::<SkillMessage>().text, "Buying the Annihilator from this server...");
        assert_eq!(app.world().resource::<PendingGuns>().0, [gun]);
        assert_eq!(*app.world().resource::<Progression>(), progression, "the bank pays once the receipt comes back");
        assert_eq!(app.world().resource::<LocalLoadout>().0, loadout, "not equipped before the server lets it be carried");
        // Not asked twice while the server answers.
        click(&mut app, card);
        assert_eq!(asked(&app), [gun]);

        let (mut app, card) = click_in_the_lobby(gun, 12_500, Some(Identity::ephemeral().public()));
        click(&mut app, card);
        assert!(asked(&app).is_empty());
        assert_eq!(app.world().resource::<SkillMessage>().text, "Need 2,500 cr more to buy the Annihilator");

        let (mut app, card) = click_in_the_lobby(gun, 20_000, None);
        click(&mut app, card);
        assert!(asked(&app).is_empty(), "not before the host has checked what's bought");
        assert_eq!(app.world().resource::<SkillMessage>().text, "Waiting for the host to check your purchases...");
    }

    #[test]
    fn a_gun_bought_on_the_server_is_equipped_once_accepted_into_a_free_slot_only() {
        let gun = GunKind::Annihilator;
        let mut pending = vec![gun];
        let mut roomy = Loadout { guns: vec![GunKind::BlasterPistol], ..default() };
        assert_eq!(take_bought(&mut pending, &AcceptedGuns::default(), &mut roomy), None, "not before the server accepts it");
        assert_eq!((pending.as_slice(), roomy.guns.as_slice()), ([gun].as_slice(), [GunKind::BlasterPistol].as_slice()));
        let accepted = AcceptedGuns(vec![gun]);
        let (text, _) = take_bought(&mut pending, &accepted, &mut roomy).unwrap();
        assert_eq!(text, "Annihilator bought on this server and equipped");
        assert_eq!(roomy.guns, [GunKind::BlasterPistol, gun]);
        assert!(pending.is_empty());

        let mut full = Loadout::default();
        let before = full.guns.clone();
        let (text, _) = take_bought(&mut vec![gun], &accepted, &mut full).unwrap();
        assert!(text.starts_with("Annihilator bought on this server. All"), "{text}");
        assert_eq!(full.guns, before);

        // Accepted without being bought just now, e.g. on joining: left as is.
        let mut other = Loadout { guns: vec![GunKind::BlasterPistol], ..default() };
        assert_eq!(take_bought(&mut Vec::new(), &accepted, &mut other), None);
        assert_eq!(other.guns, [GunKind::BlasterPistol]);
    }

    #[test]
    fn the_lobby_shows_the_servers_key_once_known() {
        let (host, challenged) = (Identity::ephemeral(), ServerKey(Some([7; 32])));
        let hosting = NetMode::Host { port: DEFAULT_PORT, code: "ABCDEF".into() };
        let joining = NetMode::Join { addr: "127.0.0.1:5000".parse().unwrap(), code: "ABCDEF".into() };
        assert_eq!(shown_server_key(&hosting, Some(&host), None), Some(host.public()));
        assert_eq!(shown_server_key(&joining, Some(&host), Some(&challenged)), Some([7; 32]), "the host's, not this machine's");
        assert_eq!(shown_server_key(&joining, Some(&host), Some(&ServerKey(None))), None);
        assert_eq!(shown_server_key(&NetMode::Solo, Some(&host), Some(&challenged)), None);
        assert_eq!(trust_note(0), "No other servers trusted yet: add their keys to trusted-servers.txt in the DOZD folder");
        assert_eq!(trust_note(1), "Trusts 1 other server: add more keys to trusted-servers.txt in the DOZD folder");
        assert_eq!(trust_note(3), "Trusts 3 other servers: add more keys to trusted-servers.txt in the DOZD folder");
    }
}
