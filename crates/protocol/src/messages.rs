use pmove::{UserCmd, Vec3};

use crate::snapshot::EntityState;
use crate::{wire_enum, wire_struct};

pub const MAX_PLAYERS: usize = 16;
const MAX_NAME: usize = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerInfo {
    pub name: String,
    /// Colors of shirt and pants, from 0 to 13.
    pub shirt: u8,
    pub pants: u8,
}

wire_struct!(PlayerInfo { name, shirt, pants });

impl Default for PlayerInfo {
    fn default() -> Self {
        Self {
            name: "player".into(),
            shirt: 0,
            pants: 0,
        }
    }
}

impl PlayerInfo {
    /// Makes a stranger's choice safe to show and to pass to game code.
    pub fn cleaned(mut self) -> Self {
        self.name = self
            .name
            .chars()
            .filter(|c| (' '..='~').contains(c) && !"\\\"".contains(*c))
            .take(MAX_NAME)
            .collect();
        self.name = self.name.trim().into();
        if self.name.is_empty() {
            self.name = Self::default().name;
        }
        self.shirt = self.shirt.min(13);
        self.pants = self.pants.min(13);
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Single,
    Coop,
    Deathmatch,
}

wire_enum!(Mode { 0 => Single, 1 => Coop, 2 => Deathmatch });

/// Everything about a level that stays the same or changes rarely.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// Counts up with every level, so that late packets can be recognized.
    pub number: u32,
    /// Who runs the game.
    pub host: String,
    /// Directory of the expansion that the map belongs to. Empty for Quake
    /// itself.
    pub campaign: String,
    pub map: String,
    /// Of the map file, because prediction needs the same map on both sides.
    pub checksum: u32,
    pub mode: Mode,
    /// Entity number of the receiving player.
    pub player: usize,
    /// Entities from 1 up to this are players.
    pub max_players: usize,
    /// Files by the numbers that entities use. `*3` is a part of the map.
    pub models: Vec<String>,
    pub sounds: Vec<String>,
    /// Letters from `a`, dark, to `z`, played at ten per second.
    pub light_styles: Vec<String>,
    /// Entities that never change.
    pub statics: Vec<EntityState>,
    pub ambients: Vec<Ambient>,
    pub players: Vec<(usize, PlayerInfo)>,
}

wire_struct!(Level {
    number,
    host,
    campaign,
    map,
    checksum,
    mode,
    player,
    max_players,
    models,
    sounds,
    light_styles,
    statics,
    ambients,
    players,
});

/// A sound that always plays in one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ambient {
    pub origin: Vec3,
    pub sound: usize,
    pub volume: f32,
    pub attenuation: f32,
}

wire_struct!(Ambient {
    origin,
    sound,
    volume,
    attenuation
});

/// Reliable messages of the client.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientMessage {
    /// The first message, with [`crate::VERSION`].
    Hello(u32, PlayerInfo),
    /// The level with this number is loaded.
    Ready(u32),
    Info(PlayerInfo),
    Say(String),
    Leave,
}

wire_enum!(ClientMessage {
    0 => Hello(version, info),
    1 => Ready(level),
    2 => Info(info),
    3 => Say(text),
    4 => Leave,
});

/// The latest commands, sent all the time. Older ones are repeated in case
/// they got lost.
#[derive(Clone, Debug, PartialEq)]
pub struct Commands {
    pub level: u32,
    /// Latest snapshot received, 0 for none.
    pub snapshot: u32,
    /// Number of the first command.
    pub first: u32,
    pub commands: Vec<UserCmd>,
}

wire_struct!(Commands {
    level,
    snapshot,
    first,
    commands
});

/// Reliable messages of the server.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerMessage {
    /// Not welcome, with the reason. The connection ends.
    Refused(String),
    Level(Box<Level>),
    Event(Event),
}

wire_enum!(ServerMessage {
    0 => Refused(reason),
    1 => Level(level),
    2 => Event(event),
});

impl<T: crate::wire::Wire> crate::wire::Wire for Box<T> {
    fn put(&self, out: &mut Vec<u8>) {
        (**self).put(out);
    }

    fn get(data: &mut &[u8]) -> crate::wire::Result<Self> {
        T::get(data).map(Self::new)
    }
}

/// Something that everybody concerned has to learn about.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Print(String),
    /// Shown in the middle of the screen.
    Center(String),
    /// Story text at the end of an episode.
    Finale(String),
    /// The level is over. QuakeWorld says where the camera goes, otherwise it
    /// stays with the player.
    Intermission(Option<(Vec3, Vec3)>),
    /// The game turns the player to these angles.
    Turn(Vec3),
    /// The screen flashes because something was picked up.
    Flash,
    /// Number of a music track.
    Track(u8),
    LightStyle(usize, String),
    /// The next free number now belongs to this file.
    Model(String),
    Sound(String),
    Static(EntityState),
    /// Somebody joined, changed or, with nothing, left.
    Player(usize, Option<PlayerInfo>),
    Score(usize, i32),
    Chat(String),
    /// Milliseconds to a player and back, and whether a server in between
    /// passes on the packets.
    Ping(usize, u32, bool),
    /// Density and color, reached after some seconds. Takes the place of the
    /// map's own fog.
    Fog([f32; 4], f32),
}

wire_enum!(Event {
    0 => Print(text),
    1 => Center(text),
    2 => Finale(text),
    3 => Intermission(camera),
    4 => Turn(angles),
    5 => Flash,
    6 => Track(number),
    7 => LightStyle(style, text),
    8 => Model(name),
    9 => Sound(name),
    10 => Static(entity),
    11 => Player(player, info),
    12 => Score(player, frags),
    13 => Chat(text),
    14 => Ping(player, milliseconds, is_relayed),
    15 => Fog(fog, seconds),
});

/// Something short that may get lost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Sound(SoundStart),
    /// Entity and channel.
    StopSound(usize, u8),
    /// Origin, direction, color and number.
    Particles(Vec3, Vec3, u8, u8),
    Impact(Impact, Vec3),
    /// A lightning bolt from an entity: which kind, from where to where.
    Beam(Beam, usize, Vec3, Vec3),
    /// An entity fired a weapon.
    Muzzle(usize),
    /// Recoil in degrees.
    Kick(f32),
    /// The player was hurt: lost health, lost armor, from where.
    Damage(u8, u8, Vec3),
}

wire_enum!(Effect {
    0 => Sound(start),
    1 => StopSound(entity, channel),
    2 => Particles(origin, direction, color, count),
    3 => Impact(kind, origin),
    4 => Beam(kind, entity, start, end),
    5 => Muzzle(entity),
    6 => Kick(degrees),
    7 => Damage(health, armor, from),
});

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundStart {
    pub entity: usize,
    /// A new sound replaces the one on the same channel, except on 0.
    pub channel: u8,
    pub sound: usize,
    pub volume: f32,
    /// 0 is heard everywhere, 1 is normal.
    pub attenuation: f32,
    pub origin: Vec3,
}

wire_struct!(SoundStart {
    entity,
    channel,
    sound,
    volume,
    attenuation,
    origin
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Impact {
    Spike,
    SuperSpike,
    Gunshot(u8),
    Explosion,
    TarExplosion,
    WizardSpike,
    KnightSpike,
    LavaSplash,
    Teleport,
    /// First color and number of colors.
    ColoredExplosion(u8, u8),
    Blood(u8),
    LightningBlood,
    /// The picture of an explosion, if it is not an entity of its own.
    Fireball,
}

wire_enum!(Impact {
    0 => Spike,
    1 => SuperSpike,
    2 => Gunshot(count),
    3 => Explosion,
    4 => TarExplosion,
    5 => WizardSpike,
    6 => KnightSpike,
    7 => LavaSplash,
    8 => Teleport,
    9 => ColoredExplosion(first, count),
    10 => Blood(count),
    11 => LightningBlood,
    12 => Fireball,
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beam {
    Shambler,
    Thunderbolt,
    Boss,
    Grapple,
}

wire_enum!(Beam { 0 => Shambler, 1 => Thunderbolt, 2 => Boss, 3 => Grapple });

/// The player's own state, as far as it matters for moving and the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerView {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub view_offset: Vec3,
    /// Recoil and pain.
    pub punch: Vec3,
    pub on_ground: bool,
    pub health: i32,
    pub armor: i32,
    /// For the weapon in hand.
    pub ammo: i32,
    /// Shells, nails, rockets and cells.
    pub ammo_stock: [i32; 4],
    /// Bits, see [`items`].
    pub items: u32,
    pub active_weapon: u32,
    /// Number of the model, 0 for none.
    pub weapon_model: usize,
    pub weapon_frame: usize,

    // The rest is what movement depends on.
    /// Not when the game holds the player in place.
    pub can_move: bool,
    pub is_flying: bool,
    pub old_buttons: u8,
    pub water_jump_time: f32,
    pub gravity: f32,
    pub own_gravity: f32,
    pub max_speed: f32,
}

wire_struct!(PlayerView {
    origin,
    velocity,
    view_offset,
    punch,
    on_ground,
    health,
    armor,
    ammo,
    ammo_stock,
    items,
    active_weapon,
    weapon_model,
    weapon_frame,
    can_move,
    is_flying,
    old_buttons,
    water_jump_time,
    gravity,
    own_gravity,
    max_speed,
});

/// Bits of [`PlayerView::items`].
pub mod items {
    pub const SHOTGUN: u32 = 1;
    /// Belongs to an expansion, like the laser cannon. Takes the place of the
    /// axe.
    pub const MJOLNIR: u32 = 1 << 7;
    pub const SHELLS: u32 = 1 << 8;
    pub const ARMOR_GREEN: u32 = 1 << 13;
    pub const ARMOR_YELLOW: u32 = 1 << 14;
    pub const ARMOR_RED: u32 = 1 << 15;
    pub const KEY_SILVER: u32 = 1 << 17;
    pub const KEY_GOLD: u32 = 1 << 18;
    pub const INVISIBILITY: u32 = 1 << 19;
    pub const INVULNERABILITY: u32 = 1 << 20;
    pub const SUIT: u32 = 1 << 21;
    pub const QUAD: u32 = 1 << 22;
    pub const LASER_CANNON: u32 = 1 << 23;
    /// The first of four, one per episode.
    pub const FIRST_RUNE: u32 = 1 << 28;
}

/// Results shown at the end of a level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub seconds: u32,
    pub secrets: [u32; 2],
    pub monsters: [u32; 2],
}

wire_struct!(Totals {
    seconds,
    secrets,
    monsters
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_strangers_are_cleaned() {
        let cleaned = |name: &str| {
            let info = PlayerInfo {
                name: name.into(),
                shirt: 200,
                pants: 4,
            };
            info.cleaned()
        };
        assert_eq!(cleaned(" a\\b\"\n\u{1f600}c ").name, "abc");
        assert_eq!(cleaned("\n").name, "player");
        assert_eq!(cleaned(&"x".repeat(100)).name.len(), MAX_NAME);
        assert_eq!((cleaned("a").shirt, cleaned("a").pants), (13, 4));
    }
}
