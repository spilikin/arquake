//! Saved games: the complete state of a level.

use std::collections::BTreeMap;
use std::rc::Rc;

use formats::Bsp;
use progs::{Error, Memory, Progs};
use protocol::wire::{self, Malformed, Wire};
use protocol::{Ambient, EntityState, PlayerInfo, Totals, wire_struct};

use crate::entity::EntityInfo;
use crate::monsters::Sight;
use crate::player::Player;
use crate::{Inventory, Mode, Model, Result, Server, Settings, Texts};

const VERSION: u32 = 2;
/// Lacked everything after `state`.
const OLD_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct SavedGame {
    version: u32,
    pub map: String,
    pub skill: u8,
    pub totals: Totals,
    /// Checksums, because the state only makes sense with the same files.
    pub(crate) map_checksum: u32,
    pub(crate) program_checksum: u32,
    /// What the player had when the level began, for starting over.
    pub(crate) inventory: Option<Inventory>,
    pub(crate) server_flags: f32,
    state: Vec<u8>,
    /// See [`protocol::Level::campaign`].
    pub campaign: String,
    /// Name of the level for people. Empty in old files.
    pub title: String,
    fog: Option<[f32; 4]>,
}

wire_struct!(SavedGame {
    version,
    map,
    skill,
    totals,
    map_checksum,
    program_checksum,
    inventory,
    server_flags,
    state,
    campaign,
    title,
    fog,
});

impl SavedGame {
    pub fn to_file(&self) -> Vec<u8> {
        self.to_bytes()
    }

    pub fn from_file(data: &[u8]) -> Result<Self> {
        let mut data = data.to_vec();
        match u32::get(&mut &data[..]) {
            Ok(VERSION) => {}
            Ok(OLD_VERSION) => {
                [String::new(), String::new()].put(&mut data);
                None::<[f32; 4]>.put(&mut data);
            }
            _ => return Err(Error::new("saved by another version of ARQuake")),
        }
        Self::from_bytes(&data).map_err(|_| Error::new("the saved game is damaged"))
    }

    pub(crate) fn new(
        server: &Server,
        campaign: &str,
        map: &str,
        [map_checksum, program_checksum]: [u32; 2],
        inventory: Option<Inventory>,
        server_flags: f32,
    ) -> Self {
        Self {
            version: VERSION,
            map: map.into(),
            skill: server.skill(),
            totals: server.totals(),
            map_checksum,
            program_checksum,
            inventory,
            server_flags,
            state: State::of(server).to_bytes(),
            campaign: campaign.into(),
            title: server.texts.title(&server.map),
            fog: server.fog(1),
        }
    }

    pub(crate) fn restore(
        &self,
        progs: Rc<Progs>,
        map: Rc<Bsp>,
        settings: &Settings,
        texts: Rc<Texts>,
    ) -> Result<Server> {
        let state = State::from_bytes(&self.state);
        let state = state.map_err(|_| Error::new("the saved game is damaged"))?;
        let mut server = Server::empty(progs, map, &self.map, settings, texts)?;
        state.apply(&mut server)?;
        if let Some(player) = &mut server.players[0] {
            player.fog = self.fog;
        }
        Ok(server)
    }
}

/// Most of the memory is zero, so runs of zeros are stored as their length.
struct Words(Vec<u32>);

impl Wire for Words {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.len().put(out);
        let mut rest = &self.0[..];
        while !rest.is_empty() {
            for zeros in [true, false] {
                let len = rest.iter().take_while(|&&w| (w == 0) == zeros).count();
                len.put(out);
                let (run, after) = rest.split_at(len);
                if !zeros {
                    run.iter().for_each(|word| out.extend(word.to_le_bytes()));
                }
                rest = after;
            }
        }
    }

    fn get(data: &mut &[u8]) -> wire::Result<Self> {
        const MAX: usize = 1 << 24;
        let len = usize::get(data)?;
        if len > MAX {
            return Err(Malformed);
        }
        let mut words = Vec::new();
        while words.len() < len {
            let zeros = usize::get(data)?;
            let others = usize::get(data)?;
            if zeros.saturating_add(others) > len - words.len() || zeros + others == 0 {
                return Err(Malformed);
            }
            words.resize(words.len() + zeros, 0);
            for _ in 0..others {
                words.push(u32::from_le_bytes(<[u8; 4]>::get(data)?));
            }
        }
        Ok(Self(words))
    }
}

struct State {
    globals: Words,
    fields: Words,
    strings: Vec<Vec<u8>>,
    next_temporary: usize,
    /// When each entity slot became free, unless it is in use.
    freed_at: Vec<Option<f64>>,
    /// Names of models that do not come from the map.
    models: Vec<String>,
    sounds: Vec<String>,
    statics: Vec<EntityState>,
    ambients: Vec<Ambient>,
    light_styles: Vec<String>,
    cvars: BTreeMap<String, String>,
    time: f64,
    random: u64,
    /// Whom the monsters look for, since when, and the leafs seen from there.
    sight: ((f64, usize), Vec<bool>),
    player: SavedPlayer,
}

wire_struct!(State {
    globals,
    fields,
    strings,
    next_temporary,
    freed_at,
    models,
    sounds,
    statics,
    ambients,
    light_styles,
    cvars,
    time,
    random,
    sight,
    player,
});

struct SavedPlayer {
    info: PlayerInfo,
    inventory: Inventory,
    old_buttons: u8,
    is_flying: bool,
}

wire_struct!(SavedPlayer {
    info,
    inventory,
    old_buttons,
    is_flying
});

impl State {
    fn of(server: &Server) -> Self {
        let memory = server.vm.memory();
        let files = server.models.iter().filter(|(_, m)| *m == Model::File);
        let player = server.players[0].as_ref();
        Self {
            globals: Words(memory.globals),
            fields: Words(memory.fields),
            strings: memory.strings,
            next_temporary: memory.next_temporary,
            freed_at: server
                .entities
                .iter()
                .map(|info| info.free.then_some(info.freed_at))
                .collect(),
            models: files.map(|(name, _)| name.clone()).collect(),
            sounds: server.sounds.clone(),
            statics: server.statics.clone(),
            ambients: server.ambients.clone(),
            light_styles: server.light_styles.clone(),
            cvars: server.cvars.clone().into_iter().collect(),
            time: server.time,
            random: u64::from(server.random),
            sight: (
                (server.sight.checked_at, server.sight.player),
                server.sight.visible.clone(),
            ),
            player: SavedPlayer {
                info: player.map_or_else(Default::default, |p| p.info.clone()),
                inventory: player.map_or([0.0; 16], |p| p.inventory),
                old_buttons: player.map_or(0, |p| p.old_buttons),
                is_flying: player.is_some_and(|p| p.is_flying),
            },
        }
    }

    fn apply(self, server: &mut Server) -> Result<()> {
        server.vm.restore(Memory {
            globals: self.globals.0,
            fields: self.fields.0,
            strings: self.strings,
            next_temporary: self.next_temporary,
        })?;
        if self.freed_at.len() != server.vm.num_entities()
            || self.freed_at.len() <= server.players.len()
            || self.light_styles.len() != server.light_styles.len()
            || !self.time.is_finite()
        {
            return Err(Error::new("the saved game is damaged"));
        }
        let info = |freed_at: Option<f64>| EntityInfo {
            free: freed_at.is_some(),
            freed_at: freed_at.unwrap_or(0.0),
            ..Default::default()
        };
        server.entities = self.freed_at.into_iter().map(info).collect();
        let files = self.models.into_iter().map(|name| (name, Model::File));
        server.models.extend(files);
        server.sounds = self.sounds;
        server.statics = self.statics;
        server.ambients = self.ambients;
        server.light_styles = self.light_styles;
        server.cvars = self.cvars.into_iter().collect();
        server.time = self.time;
        server.random = (self.random as u32).max(1);
        let ((checked_at, watched), visible) = self.sight;
        server.sight = Sight {
            checked_at,
            player: watched.min(server.players.len()),
            visible,
        };
        let mut player = Player::new(self.player.info, self.player.inventory);
        player.old_buttons = self.player.old_buttons;
        player.is_flying = self.player.is_flying;
        server.players[0] = Some(player);
        for ent in 1..server.entities.len() {
            server.link(ent, false)?;
        }
        server.vm.world_is_writable = false;
        server.is_running = true;
        Ok(())
    }
}

impl Server {
    /// Whether the state is worth keeping: somebody plays and is alive.
    pub(crate) fn can_be_saved(&self) -> bool {
        self.players.len() == 1
            && self.settings_mode() == Mode::Single
            && self.has_player(1)
            && self.num(1, self.fields.health) > 0.0
            && self.exit.is_none()
    }

    fn settings_mode(&self) -> Mode {
        if self.cvar("deathmatch") != 0.0 {
            Mode::Deathmatch
        } else if self.cvar("coop") != 0.0 {
            Mode::Coop
        } else {
            Mode::Single
        }
    }
}
