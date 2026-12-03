//! Who's who between machines, for what a joiner may bring to a server.
//!
//! Every machine has an `Identity`: an ed25519 key it signs with, both as a
//! player joining a session and as the server when it hosts one. A gun with a
//! price is bought for multiplayer in a crew lobby: the host signs a
//! `Receipt` naming the buyer's key and the gun, and the buyer keeps it in
//! their multiplayer progress. On joining, a client proves it holds its key by
//! signing the host's `KeyChallenge`, and shows its receipts; the host accepts
//! those it signed itself or that a server on its `TrustedServers` list did,
//! and lets the joiner carry only those guns, taking any other out of the
//! loadouts they send. The bank itself is still the player's own word.
//!
//! The host plays by the same rules: its own pirate carries the guns its own
//! receipts, or its trusted servers', cover, and buying one in its lobby
//! signs a receipt for itself.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::class::{Loadout, LocalLoadout};
use crate::guns::GunKind;
use crate::net::{Accepted, BuyGun, EndSession, KeyChallenge, NetMode, Notice, Prove, Receipted, StartSession, Stripped};
use crate::player::Refused;
use crate::settings::config_file;
use crate::skills::{Progression, Track};

/// An ed25519 public key, as it travels and is kept.
pub type Key = [u8; 32];

/// What a receipt's signature covers, ahead of its fields, so no other
/// signature can pass for one.
const RECEIPT_DOMAIN: &[u8] = b"dozd receipt v1";
/// What a joiner's proof signs, ahead of the server's key and the nonce.
const CHALLENGE_DOMAIN: &[u8] = b"dozd challenge v1";

/// This machine's key: who it is as a player, and as a server. Kept in the
/// DOZD folder as `identity.key`.
#[derive(Resource)]
pub struct Identity {
    key: SigningKey,
}

impl Identity {
    /// A new random identity, kept nowhere.
    pub fn ephemeral() -> Self {
        Self { key: SigningKey::from_bytes(&random_bytes()) }
    }

    /// The identity from its 32 secret bytes.
    pub fn from_secret(secret: Key) -> Self {
        Self { key: SigningKey::from_bytes(&secret) }
    }

    /// Its 32 secret bytes, for keeping.
    pub fn secret(&self) -> Key {
        self.key.to_bytes()
    }

    /// Its public key: what others know it by.
    pub fn public(&self) -> Key {
        self.key.verifying_key().to_bytes()
    }

    /// Signs `message`; 64 bytes.
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.key.sign(message).to_bytes().to_vec()
    }

    /// Signs the host's challenge: proof, for the server `server` that sent
    /// `nonce`, that this machine holds its key.
    pub fn answer(&self, server: &Key, nonce: &Key) -> Vec<u8> {
        self.sign(&challenge_message(server, nonce))
    }
}

/// Whether `signature` is `signer`'s over `message`.
pub fn verify(signer: &Key, message: &[u8], signature: &[u8]) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(signer) else { return false };
    let Ok(signature) = Signature::from_slice(signature) else { return false };
    key.verify_strict(message, &signature).is_ok()
}

/// Whether `signature` proves `player` holds their key, answering the
/// challenge `nonce` from the server `server`.
pub fn verify_answer(player: &Key, server: &Key, nonce: &Key, signature: &[u8]) -> bool {
    verify(player, &challenge_message(server, nonce), signature)
}

fn challenge_message(server: &Key, nonce: &Key) -> Vec<u8> {
    [CHALLENGE_DOMAIN, server, nonce].concat()
}

/// 32 bytes from the system's randomness: a key's secret, or a nonce.
pub fn random_bytes() -> Key {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    bytes
}

/// A server's word that the player with key `player` bought `gun` while
/// playing on it, signed by the server's key `server`.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Receipt {
    pub player: Key,
    pub gun: GunKind,
    pub server: Key,
    /// 64 bytes.
    pub signature: Vec<u8>,
}

impl Receipt {
    /// `server` signs for `player` buying `gun`.
    pub fn issue(server: &Identity, player: Key, gun: GunKind) -> Self {
        let signature = server.sign(&Self::message(&player, gun, &server.public()));
        Self { player, gun, server: server.public(), signature }
    }

    /// Whether its signature is its server's, over what it says.
    pub fn is_valid(&self) -> bool {
        verify(&self.server, &Self::message(&self.player, self.gun, &self.server), &self.signature)
    }

    fn message(player: &Key, gun: GunKind, server: &Key) -> Vec<u8> {
        [RECEIPT_DOMAIN, player, format!("{gun:?}").as_bytes(), server].concat()
    }

    /// As the progress file keeps it: `<player>:<Gun>:<server>:<signature>`,
    /// the keys and the signature in hex.
    pub fn to_text(&self) -> String {
        format!("{}:{:?}:{}:{}", key_hex(&self.player), self.gun, key_hex(&self.server), hex(&self.signature))
    }

    /// Back from `to_text`, if it reads as one. Whether it's genuine is
    /// `is_valid`'s to say.
    pub fn parse(text: &str) -> Option<Self> {
        let mut fields = text.trim().split(':');
        let player = parse_key(fields.next()?)?;
        let gun = fields.next()?;
        let gun = GunKind::ALL.into_iter().find(|g| format!("{g:?}").eq_ignore_ascii_case(gun))?;
        let server = parse_key(fields.next()?)?;
        let signature = unhex(fields.next()?).filter(|s| s.len() == Signature::BYTE_SIZE)?;
        fields.next().is_none().then_some(Self { player, gun, server, signature })
    }
}

/// The guns with a price that `receipts` let the player with key `player`
/// carry on the server `server`: those with a genuine receipt in their name
/// from `server` or one of `trusted`. In `GunKind::ALL`'s order.
pub fn accepted_guns<'a>(
    receipts: impl IntoIterator<Item = &'a Receipt>,
    player: &Key,
    server: &Key,
    trusted: &[Key],
) -> Vec<GunKind> {
    let good: Vec<GunKind> = receipts
        .into_iter()
        .filter(|r| r.player == *player && (r.server == *server || trusted.contains(&r.server)) && r.is_valid())
        .map(|r| r.gun)
        .collect();
    GunKind::ALL.into_iter().filter(|g| g.price().is_some() && good.contains(g)).collect()
}

/// Takes the guns with a price out of `loadout` that aren't `accepted`,
/// putting the blaster pistol in the first one's slot unless it's carried
/// already. Returns what it took.
pub fn strip_unbought(loadout: &mut Loadout, accepted: &[GunKind]) -> Vec<GunKind> {
    let mut pistol = loadout.guns.contains(&GunKind::BlasterPistol);
    let mut taken = Vec::new();
    let guns: Vec<GunKind> = loadout
        .guns
        .iter()
        .filter_map(|&gun| {
            if gun.price().is_none() || accepted.contains(&gun) {
                return Some(gun);
            }
            taken.push(gun);
            (!std::mem::replace(&mut pistol, true)).then_some(GunKind::BlasterPistol)
        })
        .collect();
    loadout.guns = guns;
    if loadout.guns.is_empty() {
        loadout.guns.push(GunKind::BlasterPistol);
    }
    taken
}

/// Servers whose receipts this machine accepts when it hosts, besides its
/// own: `trusted-servers.txt` in the DOZD folder, one key in hex a line.
#[derive(Resource, Default, Clone, PartialEq, Eq, Debug)]
pub struct TrustedServers(pub Vec<Key>);

impl TrustedServers {
    /// What the DOZD folder's list holds, or nobody if there's none: one key
    /// in hex a line; blank lines, `#` comments and anything else unreadable
    /// are skipped.
    pub fn load() -> Self {
        let text = config_file(TRUSTED_FILE).and_then(|path| fs::read_to_string(path).ok()).unwrap_or_default();
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Self {
        let mut keys = Vec::new();
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if let Some(key) = parse_key(line)
                && !keys.contains(&key)
            {
                keys.push(key);
            }
        }
        Self(keys)
    }
}

/// The trusted servers' file in the DOZD folder.
pub const TRUSTED_FILE: &str = "trusted-servers.txt";

/// A key in lowercase hex, 64 digits: as the trusted servers' file and COPY
/// take it.
pub fn key_hex(key: &Key) -> String {
    hex(key)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Bytes from pairs of hex digits, either case.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    text.as_bytes().chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()).collect()
}

/// A key from its 64 hex digits (either case, dashes and spaces ignored).
pub fn parse_key(text: &str) -> Option<Key> {
    let digits: Vec<u8> = text.bytes().filter(|b| !matches!(b, b'-' | b' ')).collect();
    if digits.len() != 64 {
        return None;
    }
    let mut key = [0; 32];
    for (byte, pair) in key.iter_mut().zip(digits.chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(key)
}

/// A key's short form for showing, its first eight bytes as four groups of
/// hex, e.g. `3F9A-01BC-77D2-E410`.
pub fn fingerprint(key: &Key) -> String {
    key[..8].chunks(2).map(|pair| format!("{:02X}{:02X}", pair[0], pair[1])).collect::<Vec<_>>().join("-")
}

/// Client side: the session's server's key, once it has answered the proof
/// of who this machine is (`Accepted`); `None` out of a session, or until
/// then. The host's own is its `Identity`'s.
#[derive(Resource, Default, Clone, PartialEq, Eq, Debug)]
pub struct ServerKey(pub Option<Key>);

/// Client side: the guns with a price this session's server lets this
/// machine's pirate carry, from the receipts it accepted. Empty out of a
/// session.
#[derive(Resource, Default, Clone, PartialEq, Eq, Debug)]
pub struct AcceptedGuns(pub Vec<GunKind>);

/// This machine's identity's file in the DOZD folder: its 32 secret bytes in
/// hex. Never shown or sent anywhere.
const IDENTITY_FILE: &str = "identity.key";

/// Loads this machine's `Identity` from the DOZD folder, making and keeping a
/// new one the first time, and the servers it trusts. Part of the view:
/// headless runs keep no files and play no sessions, so they have neither.
pub struct TrustFilesPlugin;

impl Plugin for TrustFilesPlugin {
    fn build(&self, app: &mut App) {
        let identity = load_identity();
        info!("this machine's key is {}", fingerprint(&identity.public()));
        app.insert_resource(identity).insert_resource(TrustedServers::load());
    }
}

/// The identity kept in the DOZD folder, or a new one, kept there if it can
/// be. One that can't be kept still serves until the game closes.
fn load_identity() -> Identity {
    let path = config_file(IDENTITY_FILE);
    let kept = path.as_ref().and_then(|path| fs::read_to_string(path).ok()).and_then(|text| parse_key(text.trim()));
    if let Some(secret) = kept {
        return Identity::from_secret(secret);
    }
    let identity = Identity::ephemeral();
    match path {
        Some(path) => match keep_secret(&path, &identity.secret()) {
            Ok(()) => info!("made this machine's identity, kept in {}", path.display()),
            Err(error) => warn!("couldn't keep this machine's identity in {}: {error}", path.display()),
        },
        None => warn!("nowhere to keep this machine's identity: it lasts until the game closes"),
    }
    identity
}

/// Writes `secret` to `path` in hex, readable only by this user on unix.
fn keep_secret(path: &Path, secret: &Key) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    // A file that was already there keeps its old mode through `open`.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    writeln!(file, "{}", hex(secret))
}

/// Client side: the key of the server that challenged this machine, until
/// its verdict makes it the `ServerKey`.
#[derive(Resource, Default)]
struct Challenger(Option<Key>);

/// Host side: the nonce a client was challenged with, until it answers.
#[derive(Component)]
pub struct Challenged(Key);

/// Host side: a client who proved who they are, and the guns with a price
/// it lets them carry.
#[derive(Component, Clone, PartialEq, Eq, Debug)]
pub struct Proven {
    pub key: Key,
    pub guns: Vec<GunKind>,
}

/// The host's handling of joiners' proofs and purchases, which their loadouts
/// are checked against after.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub struct Vetting;

/// The handshake and receipts, both sides of it: the host challenges each
/// joiner, weighs their receipts and signs for what they buy; a joiner (and
/// the host, for itself) keeps what it's told. Only with an `Identity`, so
/// not headless.
pub struct TrustPlugin;

impl Plugin for TrustPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ServerKey>()
            .init_resource::<AcceptedGuns>()
            .init_resource::<Challenger>()
            .add_observer(challenge_joiner)
            .add_observer(|_: On<StartSession>, key: ResMut<ServerKey>, accepted: ResMut<AcceptedGuns>, challenger: ResMut<Challenger>| {
                forget(key, accepted, challenger)
            })
            .add_observer(|_: On<EndSession>, key: ResMut<ServerKey>, accepted: ResMut<AcceptedGuns>, challenger: ResMut<Challenger>| {
                forget(key, accepted, challenger)
            })
            .add_systems(
                PreUpdate,
                (receive_proofs, receive_purchases)
                    .chain()
                    .in_set(Vetting)
                    .after(ServerSystems::Receive)
                    .run_if(resource_exists::<Identity>),
            )
            .add_systems(
                PreUpdate,
                (answer_challenge, take_verdict, keep_receipts, trust_own_receipts, hear_stripped)
                    .chain()
                    .after(ClientSystems::Receive)
                    .run_if(resource_exists::<Identity>),
            );
    }
}

/// Out of a session, there's no server and nothing it accepted.
fn forget(mut key: ResMut<ServerKey>, mut accepted: ResMut<AcceptedGuns>, mut challenger: ResMut<Challenger>) {
    challenger.0 = None;
    key.set_if_neq(ServerKey::default());
    accepted.set_if_neq(AcceptedGuns::default());
}

/// Host side: asks each joiner, once let in, to prove who they are.
fn challenge_joiner(
    add: On<Add<AuthorizedClient>>,
    mut commands: Commands,
    identity: Option<Res<Identity>>,
    refused: Query<(), With<Refused>>,
    mut challenges: MessageWriter<ToClients<KeyChallenge>>,
) {
    let Some(identity) = identity else { return };
    if refused.contains(add.entity) {
        return;
    }
    let nonce = random_bytes();
    commands.entity(add.entity).insert(Challenged(nonce));
    challenges.write(ToClients {
        targets: SendTargets::Single(ClientId::Client(add.entity)),
        message: KeyChallenge { server: identity.public(), nonce },
    });
}

/// Host side: checks each joiner's answer to their challenge and tells them
/// which of their guns with a price it accepts. Each challenge is answered
/// once; a wrong answer gets nothing accepted.
fn receive_proofs(
    mut commands: Commands,
    mut proofs: MessageReader<FromClient<Prove>>,
    identity: Res<Identity>,
    trusted: Option<Res<TrustedServers>>,
    challenged: Query<&Challenged, Without<Refused>>,
    mut verdicts: MessageWriter<ToClients<Accepted>>,
) {
    let trusted = trusted.as_deref().map_or(&[][..], |t| &t.0[..]);
    for FromClient { client_id, message } in proofs.read() {
        let Some(entity) = client_id.entity() else { continue };
        let Ok(Challenged(nonce)) = challenged.get(entity) else {
            info!("ignored a proof from client {entity} that wasn't asked for one");
            continue;
        };
        let server = identity.public();
        let guns = if verify_answer(&message.player, &server, nonce, &message.signature) {
            let guns = accepted_guns(&message.receipts, &message.player, &server, trusted);
            info!("client {entity} is {}, carrying {guns:?}", fingerprint(&message.player));
            commands.entity(entity).insert(Proven { key: message.player, guns: guns.clone() });
            guns
        } else {
            warn!("client {entity} failed to prove its key: none of its guns with a price are accepted");
            Vec::new()
        };
        commands.entity(entity).remove::<Challenged>();
        verdicts.write(ToClients { targets: SendTargets::Single(*client_id), message: Accepted(guns) });
    }
}

/// Host side: signs a receipt for each gun with a price bought in its
/// lobby, by a joiner who proved who they are or by the host itself, and
/// tells the buyer what they can carry now. The credits are the buyer's to
/// spend: the host takes their word for the bank.
fn receive_purchases(
    mut purchases: MessageReader<FromClient<BuyGun>>,
    mode: Res<NetMode>,
    identity: Res<Identity>,
    own: Res<AcceptedGuns>,
    mut proven: Query<&mut Proven, Without<Refused>>,
    mut receipts: MessageWriter<ToClients<Receipted>>,
    mut verdicts: MessageWriter<ToClients<Accepted>>,
) {
    for FromClient { client_id, message: BuyGun(gun) } in purchases.read() {
        let gun = *gun;
        if gun.price().is_none() {
            info!("ignored buying the {}, which is free", gun.stats().name);
            continue;
        }
        let targets = SendTargets::Single(*client_id);
        match client_id {
            // The host itself: it keeps the receipt like any buyer, and its
            // own accepted guns follow from its receipts (`trust_own_receipts`).
            ClientId::Server => {
                if !matches!(*mode, NetMode::Host { .. }) {
                    info!("ignored buying the {} outside a hosted session", gun.stats().name);
                } else if !own.0.contains(&gun) {
                    receipts.write(ToClients { targets, message: Receipted(Receipt::issue(&identity, identity.public(), gun)) });
                }
            }
            ClientId::Client(entity) => {
                let Ok(mut proven) = proven.get_mut(*entity) else {
                    info!("ignored client {entity} buying the {}: it hasn't proved who it is", gun.stats().name);
                    continue;
                };
                if proven.guns.contains(&gun) {
                    continue;
                }
                let receipt = Receipt::issue(&identity, proven.key, gun);
                proven.guns = GunKind::ALL.into_iter().filter(|g| *g == gun || proven.guns.contains(g)).collect();
                info!("client {entity} bought the {}", gun.stats().name);
                receipts.write(ToClients { targets, message: Receipted(receipt) });
                verdicts.write(ToClients { targets, message: Accepted(proven.guns.clone()) });
            }
        }
    }
}

/// Client side: answers the host's challenge, showing the receipts this
/// machine's multiplayer progress keeps in its name.
fn answer_challenge(
    mut challenges: MessageReader<KeyChallenge>,
    identity: Res<Identity>,
    progression: Option<Res<Progression>>,
    mut challenger: ResMut<Challenger>,
    mut proofs: MessageWriter<Prove>,
) {
    for KeyChallenge { server, nonce } in challenges.read() {
        info!("the host's key is {}", fingerprint(server));
        challenger.0 = Some(*server);
        let player = identity.public();
        let receipts = progression.as_deref().map_or_else(Vec::new, |p| {
            p.get(Track::Multiplayer).receipts().iter().filter(|r| r.player == player).cloned().collect()
        });
        proofs.write(Prove { player, signature: identity.answer(server, nonce), receipts });
    }
}

/// Client side: the guns with a price the host lets this machine's pirate
/// carry. With the first verdict the challenger becomes the session's server,
/// and the player is told of any gun they bought elsewhere that it doesn't
/// accept, which their loadout has left behind.
fn take_verdict(
    mut verdicts: MessageReader<Accepted>,
    identity: Res<Identity>,
    progression: Option<Res<Progression>>,
    challenger: Res<Challenger>,
    mut server_key: ResMut<ServerKey>,
    mut accepted: ResMut<AcceptedGuns>,
    mut notice: ResMut<Notice>,
) {
    let Some(Accepted(guns)) = verdicts.read().last() else { return };
    if server_key.0.is_none() && challenger.0.is_some() {
        server_key.0 = challenger.0;
        let me = identity.public();
        let receipts = progression.as_deref().map_or(&[][..], |p| p.get(Track::Multiplayer).receipts());
        let refused: Vec<GunKind> = GunKind::ALL
            .into_iter()
            .filter(|gun| !guns.contains(gun) && receipts.iter().any(|r| r.gun == *gun && r.player == me && r.is_valid()))
            .collect();
        if let Some(message) = refused_message(&refused) {
            notice.0 = Some(message);
        }
    }
    accepted.set_if_neq(AcceptedGuns(guns.clone()));
}

/// What a joiner is told of the guns they bought on other servers that this
/// one doesn't trust; `None` for none.
fn refused_message(guns: &[GunKind]) -> Option<String> {
    let names: Vec<&str> = guns.iter().map(|g| g.stats().name).collect();
    let (last, rest) = names.split_last()?;
    let named = if rest.is_empty() { format!("the {last}") } else { format!("the {} and {last}", rest.join(", ")) };
    Some(format!(
        "This server doesn't trust the one you bought {named} on: buy it here, or ask the host to trust that server"
    ))
}

/// Client side: keeps the host's receipt for a gun bought on it in the
/// multiplayer progress, and pays for it from that bank the first time.
/// Receipts for someone else, from another server, or that don't hold up
/// are dropped.
fn keep_receipts(
    mut receipts: MessageReader<Receipted>,
    identity: Res<Identity>,
    server_key: Res<ServerKey>,
    progression: Option<ResMut<Progression>>,
) {
    let Some(mut progression) = progression else {
        receipts.clear();
        return;
    };
    for Receipted(receipt) in receipts.read() {
        if receipt.player != identity.public() || server_key.0 != Some(receipt.server) || !receipt.is_valid() {
            warn!("dropped a receipt for the {} that isn't this session's server's for this machine", receipt.gun.stats().name);
            continue;
        }
        let progress = progression.get_mut(Track::Multiplayer);
        if progress.add_receipt(receipt.clone()) {
            let price = receipt.gun.price().unwrap_or(0) as u64;
            progress.credits = progress.credits.saturating_sub(price);
            info!("bought the {} for {price} cr, {} left in the multiplayer bank", receipt.gun.stats().name, progress.credits);
        }
    }
}

/// While hosting: this machine is its own session's server, and its pirate
/// carries the guns with a price its own multiplayer receipts cover, as a
/// joiner showing them would.
fn trust_own_receipts(
    mode: Res<NetMode>,
    identity: Res<Identity>,
    progression: Option<Res<Progression>>,
    trusted: Option<Res<TrustedServers>>,
    mut server_key: ResMut<ServerKey>,
    mut accepted: ResMut<AcceptedGuns>,
) {
    if !matches!(*mode, NetMode::Host { .. }) {
        return;
    }
    let own = identity.public();
    let stale = server_key.0 != Some(own)
        || mode.is_changed()
        || progression.as_ref().is_some_and(|p| p.is_changed())
        || trusted.as_ref().is_some_and(|t| t.is_changed());
    if !stale {
        return;
    }
    server_key.set_if_neq(ServerKey(Some(own)));
    let receipts = progression.as_deref().map_or(&[][..], |p| p.get(Track::Multiplayer).receipts());
    let trusted = trusted.as_deref().map_or(&[][..], |t| &t.0[..]);
    accepted.set_if_neq(AcceptedGuns(accepted_guns(receipts, &own, &own, trusted)));
}

/// Client side: tells the player which guns the host took out of their
/// loadout, and why.
fn hear_stripped(mut stripped: MessageReader<Stripped>, local: Res<LocalLoadout>, mut notice: ResMut<Notice>) {
    for Stripped(guns) in stripped.read() {
        if let Some(message) = stripped_message(guns, local.0.guns.contains(&GunKind::BlasterPistol)) {
            notice.0 = Some(message);
        }
    }
}

/// What a joiner is told when the host takes `guns` out of their loadout;
/// `had_pistol` if the blaster pistol was in it already, so none was swapped in.
fn stripped_message(guns: &[GunKind], had_pistol: bool) -> Option<String> {
    let names: Vec<String> = guns.iter().map(|g| format!("the {}", g.stats().name)).collect();
    let (last, rest) = names.split_last()?;
    let mut named = if rest.is_empty() { last.clone() } else { format!("{} and {last}", rest.join(", ")) };
    named[..1].make_ascii_uppercase();
    let verb = if names.len() == 1 { "isn't" } else { "aren't" };
    let fate = if had_pistol { "left behind" } else { "swapped for the Blaster Pistol" };
    Some(format!("{named} {verb} bought on this server or one it trusts: {fate}"))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;
    use bevy_replicon::shared::backend::connected_client::NetworkId;

    use super::*;
    use crate::room::NextSeed;
    use crate::{GamePlugins, Rng};

    /// What the host sent of `M`, and to whom (`None` for more than one).
    #[derive(Resource)]
    struct Sent<M: Send + Sync + 'static>(Vec<(Option<ClientId>, M)>);

    impl<M: Send + Sync + 'static> Default for Sent<M> {
        fn default() -> Self {
            Self(Vec::new())
        }
    }

    fn collect<M: Message + Clone>(mut sent: MessageReader<ToClients<M>>, mut kept: ResMut<Sent<M>>) {
        for ToClients { targets, message } in sent.read() {
            let to = match targets {
                SendTargets::Single(client) => Some(*client),
                _ => None,
            };
            kept.0.push((to, message.clone()));
        }
    }

    fn sent<M: Message + Clone>(app: &App) -> Vec<(Option<ClientId>, M)> {
        app.world().resource::<Sent<M>>().0.clone()
    }

    /// The game with the network left out, as the machine with `identity`,
    /// trusting `trusted`, in `mode`. What it sends is collected rather than
    /// sent; clients are faked by spawning their entities.
    fn game(identity: Identity, trusted: Vec<Key>, mode: NetMode) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(1.0 / 60.0)))
            .add_plugins(GamePlugins)
            .insert_resource(NextSeed(3))
            .insert_resource(Rng::new(3))
            .insert_resource(identity)
            .insert_resource(TrustedServers(trusted))
            .insert_resource(Progression::default())
            .insert_resource(mode)
            .init_resource::<Sent<KeyChallenge>>()
            .init_resource::<Sent<Accepted>>()
            .init_resource::<Sent<Receipted>>()
            .add_systems(Update, (collect::<KeyChallenge>, collect::<Accepted>, collect::<Receipted>));
        // Replicon adds its message plumbing here, as `App::run` would.
        app.finish();
        app.update();
        app
    }

    fn hosting() -> NetMode {
        NetMode::Host { port: 0, code: String::new() }
    }

    fn joining() -> NetMode {
        NetMode::Join { addr: std::net::SocketAddr::from(([127, 0, 0, 1], 5000)), code: "ABCDEFGH".into() }
    }

    /// A joiner let in as `id`, and the nonce the host challenged them with.
    fn let_in(app: &mut App, id: u64) -> (Entity, Key) {
        let client = app.world_mut().spawn((ConnectedClient { max_size: 1200 }, NetworkId::new(id), AuthorizedClient)).id();
        app.update();
        let challenges = sent::<KeyChallenge>(app);
        let (to, challenge) = challenges.last().expect("challenged on being let in");
        assert_eq!(*to, Some(ClientId::Client(client)), "only them");
        assert_eq!(challenge.server, app.world().resource::<Identity>().public());
        (client, challenge.nonce)
    }

    fn prove(app: &mut App, client: Entity, proof: Prove) {
        app.world_mut().write_message(FromClient { client_id: ClientId::Client(client), message: proof });
        app.update();
    }

    /// The last guns the host told `client` it accepts.
    fn verdict(app: &App, client: Entity) -> Option<Vec<GunKind>> {
        sent::<Accepted>(app).into_iter().rev().find(|(to, _)| *to == Some(ClientId::Client(client))).map(|(_, a)| a.0)
    }

    #[test]
    fn a_joiner_carries_what_the_host_or_a_server_it_trusts_signed_for_them() {
        let host = Identity::ephemeral();
        let (trusted, stranger) = (Identity::ephemeral(), Identity::ephemeral());
        let host_key = host.public();
        let mut app = game(host, vec![trusted.public()], hosting());
        let player = Identity::ephemeral();
        let other = Identity::ephemeral().public();
        let issue = |server: &Identity, player: Key| Receipt::issue(server, player, GunKind::Annihilator);
        let own = |app: &App, player: Key| issue(app.world().resource::<Identity>(), player);
        let forged = Receipt { signature: vec![7; 64], ..own(&app, player.public()) };
        let cases = [
            ("the host's", own(&app, player.public()), true),
            ("a trusted server's", issue(&trusted, player.public()), true),
            ("an untrusted server's", issue(&stranger, player.public()), false),
            ("another player's", own(&app, other), false),
            ("forged", forged, false),
        ];
        for (i, (what, receipt, good)) in cases.into_iter().enumerate() {
            let (client, nonce) = let_in(&mut app, 1 << 63 | i as u64);
            let proof = Prove { player: player.public(), signature: player.answer(&host_key, &nonce), receipts: vec![receipt] };
            prove(&mut app, client, proof);
            let guns = if good { vec![GunKind::Annihilator] } else { vec![] };
            assert_eq!(verdict(&app, client), Some(guns.clone()), "{what}");
            let proven = app.world().get::<Proven>(client).expect("proved who they are");
            assert_eq!(*proven, Proven { key: player.public(), guns }, "{what}");
            assert!(app.world().get::<Challenged>(client).is_none(), "the challenge is spent");
        }
    }

    #[test]
    fn a_wrong_answer_gets_nothing_and_cant_be_retried() {
        let host = Identity::ephemeral();
        let host_key = host.public();
        let mut app = game(host, vec![], hosting());
        let player = Identity::ephemeral();
        let receipt = Receipt::issue(app.world().resource::<Identity>(), player.public(), GunKind::Annihilator);
        let (client, nonce) = let_in(&mut app, 1 << 63 | 1);
        // Signed for another nonce: a replayed answer, say.
        let wrong = Prove { player: player.public(), signature: player.answer(&host_key, &random_bytes()), receipts: vec![receipt.clone()] };
        prove(&mut app, client, wrong);
        assert_eq!(verdict(&app, client), Some(vec![]));
        assert!(app.world().get::<Proven>(client).is_none());

        let right = Prove { player: player.public(), signature: player.answer(&host_key, &nonce), receipts: vec![receipt] };
        prove(&mut app, client, right);
        assert_eq!(sent::<Accepted>(&app).len(), 1, "no second try");
        assert!(app.world().get::<Proven>(client).is_none());
    }

    #[test]
    fn buying_on_the_host_signs_a_receipt_for_a_proven_joiner_only() {
        let host = Identity::ephemeral();
        let host_key = host.public();
        let mut app = game(host, vec![], hosting());
        let player = Identity::ephemeral();
        let (client, nonce) = let_in(&mut app, 1 << 63 | 1);
        prove(&mut app, client, Prove { player: player.public(), signature: player.answer(&host_key, &nonce), receipts: vec![] });
        assert_eq!(verdict(&app, client), Some(vec![]));
        let (stranger, _) = let_in(&mut app, 1 << 63 | 2);

        let buy = |app: &mut App, client: Entity, gun: GunKind| {
            app.world_mut().write_message(FromClient { client_id: ClientId::Client(client), message: BuyGun(gun) });
            app.update();
        };
        buy(&mut app, client, GunKind::Annihilator);
        let receipts = sent::<Receipted>(&app);
        assert_eq!(receipts.len(), 1);
        let (to, Receipted(receipt)) = &receipts[0];
        assert_eq!(*to, Some(ClientId::Client(client)));
        assert!(receipt.is_valid());
        assert_eq!((receipt.player, receipt.gun, receipt.server), (player.public(), GunKind::Annihilator, host_key));
        assert_eq!(verdict(&app, client), Some(vec![GunKind::Annihilator]));
        assert_eq!(app.world().get::<Proven>(client).unwrap().guns, vec![GunKind::Annihilator]);

        buy(&mut app, client, GunKind::Annihilator);
        buy(&mut app, client, GunKind::PulseRifle);
        buy(&mut app, stranger, GunKind::Annihilator);
        assert_eq!(sent::<Receipted>(&app).len(), 1, "nothing more: bought already, free, or not proven");
        assert_eq!(verdict(&app, stranger), None);
    }

    #[test]
    fn the_host_buys_for_itself_through_the_same_message() {
        let host = Identity::ephemeral();
        let host_key = host.public();
        let mut app = game(host, vec![], hosting());
        let price = GunKind::Annihilator.price().unwrap() as u64;
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Multiplayer).credits = price + 500;
        app.update();
        assert_eq!(app.world().resource::<ServerKey>().0, Some(host_key), "its own server");
        assert!(app.world().resource::<AcceptedGuns>().0.is_empty());

        // As the menu writes it: on a listen server it comes back as the
        // server's own `FromClient`, and the receipt as a local message.
        for _ in 0..2 {
            app.world_mut().write_message(BuyGun(GunKind::Annihilator));
            for _ in 0..4 {
                app.update();
            }
        }
        let progress = app.world().resource::<Progression>().get(Track::Multiplayer).clone();
        assert_eq!(progress.credits, 500, "paid once");
        assert_eq!(progress.receipts().len(), 1);
        let receipt = &progress.receipts()[0];
        assert!(receipt.is_valid() && receipt.player == host_key && receipt.server == host_key);
        assert_eq!(app.world().resource::<AcceptedGuns>().0, vec![GunKind::Annihilator]);
        assert_eq!(app.world().resource::<Progression>().get(Track::Solo).credits, 0, "solo untouched");

        // Out of a session, there's nobody to sign.
        app.world_mut().trigger(EndSession(None));
        app.update();
        assert_eq!(*app.world().resource::<ServerKey>(), ServerKey(None));
        assert!(app.world().resource::<AcceptedGuns>().0.is_empty());
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Multiplayer).credits = price;
        app.world_mut().write_message(BuyGun(GunKind::Annihilator));
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(app.world().resource::<Progression>().get(Track::Multiplayer).credits, price);
    }

    #[test]
    fn a_host_carries_what_its_own_or_trusted_receipts_cover() {
        let host = Identity::ephemeral();
        let host_key = host.public();
        let trusted = Identity::ephemeral();
        let mut app = game(host, vec![trusted.public()], NetMode::Solo);
        let receipt = Receipt::issue(&trusted, host_key, GunKind::Annihilator);
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Multiplayer).add_receipt(receipt);
        app.update();
        assert!(app.world().resource::<AcceptedGuns>().0.is_empty(), "not while not hosting");
        app.insert_resource(hosting());
        app.update();
        assert_eq!(app.world().resource::<AcceptedGuns>().0, vec![GunKind::Annihilator]);
        app.insert_resource(TrustedServers::default());
        app.update();
        assert!(app.world().resource::<AcceptedGuns>().0.is_empty(), "no longer trusted");
    }

    #[test]
    fn a_joiner_answers_the_challenge_with_its_own_receipts() {
        let player = Identity::ephemeral();
        let player_key = player.public();
        let mut app = game(player, vec![], joining());
        let server = Identity::ephemeral();
        let mine = Receipt::issue(&server, player_key, GunKind::Annihilator);
        let theirs = Receipt::issue(&server, Identity::ephemeral().public(), GunKind::Annihilator);
        let mut progression = app.world_mut().resource_mut::<Progression>();
        progression.get_mut(Track::Multiplayer).add_receipt(mine.clone());
        progression.get_mut(Track::Multiplayer).add_receipt(theirs);

        #[derive(Resource, Default)]
        struct Proofs(Vec<Prove>);
        app.init_resource::<Proofs>().add_systems(Update, |mut proofs: MessageReader<Prove>, mut kept: ResMut<Proofs>| {
            kept.0.extend(proofs.read().cloned());
        });
        let nonce = random_bytes();
        app.world_mut().write_message(KeyChallenge { server: server.public(), nonce });
        app.update();
        assert_eq!(app.world().resource::<ServerKey>().0, None, "not until it answers");
        let proofs = &app.world().resource::<Proofs>().0;
        assert_eq!(proofs.len(), 1);
        assert!(verify_answer(&player_key, &server.public(), &nonce, &proofs[0].signature));
        assert_eq!((proofs[0].player, proofs[0].receipts.clone()), (player_key, vec![mine]));

        app.world_mut().write_message(Accepted(vec![GunKind::Annihilator]));
        app.update();
        assert_eq!(app.world().resource::<AcceptedGuns>().0, vec![GunKind::Annihilator]);
        assert_eq!(app.world().resource::<ServerKey>().0, Some(server.public()));
        assert_eq!(app.world().resource::<Notice>().0, None, "nothing refused");
    }

    #[test]
    fn a_joiner_is_told_when_a_gun_bought_elsewhere_isnt_trusted() {
        let player = Identity::ephemeral();
        let player_key = player.public();
        let mut app = game(player, vec![], joining());
        let elsewhere = Identity::ephemeral();
        let receipt = Receipt::issue(&elsewhere, player_key, GunKind::Annihilator);
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Multiplayer).add_receipt(receipt);
        let server = Identity::ephemeral();
        app.world_mut().write_message(KeyChallenge { server: server.public(), nonce: random_bytes() });
        app.update();
        app.world_mut().write_message(Accepted(vec![]));
        app.update();
        assert_eq!(
            app.world().resource::<Notice>().0.as_deref(),
            Some("This server doesn't trust the one you bought the Annihilator on: buy it here, or ask the host to trust that server")
        );
        // Told once: a later verdict, after buying something, says nothing more.
        app.world_mut().resource_mut::<Notice>().0 = None;
        app.world_mut().write_message(Accepted(vec![]));
        app.update();
        assert_eq!(app.world().resource::<Notice>().0, None);
    }

    #[test]
    fn a_joiner_keeps_and_pays_for_its_own_receipts_from_this_server_once() {
        let player = Identity::ephemeral();
        let player_key = player.public();
        let mut app = game(player, vec![], joining());
        let (server, stranger) = (Identity::ephemeral(), Identity::ephemeral());
        let price = GunKind::Annihilator.price().unwrap() as u64;
        app.insert_resource(ServerKey(Some(server.public())));
        app.world_mut().resource_mut::<Progression>().get_mut(Track::Multiplayer).credits = price + 10;
        let receive = |app: &mut App, receipt: Receipt| {
            app.world_mut().write_message(Receipted(receipt));
            app.update();
        };
        let progress = |app: &App| app.world().resource::<Progression>().get(Track::Multiplayer).clone();

        receive(&mut app, Receipt::issue(&server, Identity::ephemeral().public(), GunKind::Annihilator));
        receive(&mut app, Receipt::issue(&stranger, player_key, GunKind::Annihilator));
        let bad = Receipt { signature: vec![1; 64], ..Receipt::issue(&server, player_key, GunKind::Annihilator) };
        receive(&mut app, bad);
        assert!(progress(&app).receipts().is_empty(), "someone else's, another server's, or forged");
        assert_eq!(progress(&app).credits, price + 10);

        let receipt = Receipt::issue(&server, player_key, GunKind::Annihilator);
        receive(&mut app, receipt.clone());
        receive(&mut app, receipt.clone());
        assert_eq!(progress(&app).receipts(), [receipt]);
        assert_eq!(progress(&app).credits, 10, "paid once");
        assert_eq!(app.world().resource::<Progression>().get(Track::Solo), &crate::skills::Progress::default());
    }

    #[test]
    fn a_joiner_is_told_what_was_taken_and_why() {
        let mut app = game(Identity::ephemeral(), vec![], joining());
        app.world_mut().write_message(Stripped(vec![GunKind::Annihilator]));
        app.update();
        let notice = app.world().resource::<Notice>().0.clone();
        assert_eq!(notice.as_deref(), Some("The Annihilator isn't bought on this server or one it trusts: left behind"));
        assert_eq!(
            stripped_message(&[GunKind::Annihilator, GunKind::RailLance], false).as_deref(),
            Some("The Annihilator and the Rail Lance aren't bought on this server or one it trusts: swapped for the Blaster Pistol")
        );
        assert_eq!(stripped_message(&[], true), None);
    }

    #[test]
    fn unbought_guns_are_swapped_for_the_pistol() {
        let mut loadout = Loadout::new(crate::class::PirateClass::Gunner);
        loadout.guns = vec![GunKind::PulseRifle, GunKind::Annihilator, GunKind::RailLance];
        let mut kept = loadout.clone();
        assert!(strip_unbought(&mut kept, &[GunKind::Annihilator]).is_empty());
        assert_eq!(kept, loadout, "accepted: untouched");
        assert_eq!(strip_unbought(&mut loadout, &[]), vec![GunKind::Annihilator]);
        assert_eq!(loadout.guns, vec![GunKind::PulseRifle, GunKind::BlasterPistol, GunKind::RailLance]);
        loadout.guns = vec![GunKind::BlasterPistol, GunKind::Annihilator];
        strip_unbought(&mut loadout, &[]);
        assert_eq!(loadout.guns, vec![GunKind::BlasterPistol], "one pistol is plenty");
    }

    #[test]
    fn a_receipt_reads_back_as_written() {
        let receipt = Receipt::issue(&Identity::ephemeral(), Identity::ephemeral().public(), GunKind::Annihilator);
        assert_eq!(Receipt::parse(&receipt.to_text()), Some(receipt.clone()));
        let text = receipt.to_text();
        assert_eq!(Receipt::parse(&format!("{text}:extra")), None);
        assert_eq!(Receipt::parse(&text[..text.len() - 2]), None, "a signature cut short");
        assert_eq!(Receipt::parse(&text.replace("Annihilator", "Nonsense")), None);
    }

    #[test]
    fn a_kept_identity_is_private_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("dozd-identity-{}", key_hex(&random_bytes())));
        let path = dir.join(IDENTITY_FILE);
        let identity = Identity::ephemeral();
        keep_secret(&path, &identity.secret()).unwrap();
        let back = parse_key(fs::read_to_string(&path).unwrap().trim()).map(Identity::from_secret);
        assert_eq!(back.map(|i| i.public()), Some(identity.public()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_receipt_holds_only_as_signed() {
        let server = Identity::ephemeral();
        let player = Identity::ephemeral().public();
        let receipt = Receipt::issue(&server, player, GunKind::Annihilator);
        assert!(receipt.is_valid());
        let forged = Receipt { player: Identity::ephemeral().public(), ..receipt.clone() };
        assert!(!forged.is_valid(), "another player's");
        let other = Receipt { server: Identity::ephemeral().public(), ..receipt.clone() };
        assert!(!other.is_valid(), "claimed by another server");
        let gun = Receipt { gun: GunKind::RailLance, ..receipt };
        assert!(!gun.is_valid(), "another gun");
    }

    #[test]
    fn an_answer_proves_the_key_to_that_server_and_nonce_only() {
        let player = Identity::ephemeral();
        let (server, nonce) = (random_bytes(), random_bytes());
        let answer = player.answer(&server, &nonce);
        assert!(verify_answer(&player.public(), &server, &nonce, &answer));
        assert!(!verify_answer(&player.public(), &server, &random_bytes(), &answer));
        assert!(!verify_answer(&player.public(), &random_bytes(), &nonce, &answer));
        assert!(!verify_answer(&Identity::ephemeral().public(), &server, &nonce, &answer));
        assert!(!verify_answer(&player.public(), &server, &nonce, &answer[..63]));
    }

    #[test]
    fn keys_read_back_as_written() {
        let key = Identity::ephemeral().public();
        assert_eq!(parse_key(&key_hex(&key)), Some(key));
        assert_eq!(parse_key(&key_hex(&key).to_uppercase()), Some(key));
        assert_eq!(parse_key("abc"), None);
        assert_eq!(parse_key(&"zz".repeat(32)), None);
        let identity = Identity::ephemeral();
        assert_eq!(Identity::from_secret(identity.secret()).public(), identity.public());
        assert_eq!(fingerprint(&[0xab; 32]), "ABAB-ABAB-ABAB-ABAB");
    }

    #[test]
    fn the_trusted_list_skips_what_it_cant_read() {
        let (a, b) = (Identity::ephemeral().public(), Identity::ephemeral().public());
        let text = format!("# friends\n{}\n\nnonsense\n{}  # Mira's\n{}\n", key_hex(&a), key_hex(&b), key_hex(&a));
        assert_eq!(TrustedServers::parse(&text), TrustedServers(vec![a, b]));
    }
}
