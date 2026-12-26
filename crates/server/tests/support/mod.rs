#![allow(dead_code)]

use std::path::PathBuf;
use std::rc::Rc;

use formats::{Bsp, GameFiles};
use pmove::{UserCmd, Vec3};
use protocol::checksum;
use server::{
    Event, Inventory, LevelSource, Mode, PlayerInfo, PlayerView, Progs, Result, Server, Settings,
    Texts,
};

pub const NORMAL: Settings = Settings {
    skill: 1,
    mode: Mode::Single,
    max_players: 1,
    frag_limit: 0,
    time_limit: 0,
    registered: true,
};
pub const DEATHMATCH: Settings = Settings {
    mode: Mode::Deathmatch,
    ..NORMAL
};

/// The entity number of whoever plays alone.
pub const ME: usize = 1;

pub struct Data {
    files: GameFiles,
    pub progs: Rc<Progs>,
    texts: Rc<Texts>,
}

fn data_dir() -> PathBuf {
    std::env::var_os("ARQUAKE_DATA").map_or_else(
        || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../gamedata")),
        PathBuf::from,
    )
}

fn level_names(files: &GameFiles) -> Vec<String> {
    let mut maps: Vec<String> = files
        .packed_names()
        .iter()
        .filter_map(|name| name.strip_prefix("maps/")?.strip_suffix(".bsp"))
        // Ammo boxes and the like.
        .filter(|name| !name.contains("b_"))
        .map(str::to_owned)
        .collect();
    maps.sort();
    maps.dedup();
    maps
}

impl Data {
    /// `game` is `id1` or `rerelease/id1`.
    pub fn open(game: &str) -> Option<Self> {
        Self::of(GameFiles::open(data_dir().join(game)).ok()?)
    }

    /// Names of the maps that belong to the expansion itself.
    pub fn own_maps(game: &str) -> Vec<String> {
        let files = GameFiles::open(data_dir().join("rerelease").join(game)).unwrap();
        level_names(&files)
    }

    /// The expansion with the files of the rerelease that it needs.
    pub fn expansion(game: &str) -> Option<Self> {
        let [files, base] = [game, "id1"].map(|game| {
            let dir = data_dir().join("rerelease").join(game);
            GameFiles::open(dir).ok()
        });
        Self::of(files?.based_on(base?))
    }

    fn of(files: GameFiles) -> Option<Self> {
        let progs = Rc::new(Progs::parse(&files.read("progs.dat").unwrap()).unwrap());
        let texts = files
            .read("localization/loc_english.txt")
            .unwrap_or_default();
        let texts = Rc::new(Texts::parse(&String::from_utf8_lossy(&texts)));
        Some(Self {
            files,
            progs,
            texts,
        })
    }

    pub fn original() -> Self {
        Self::open("id1").expect("needs the game data in gamedata/ or ARQUAKE_DATA")
    }

    pub fn maps(&self) -> Vec<String> {
        level_names(&self.files)
    }
    fn map(&self, map: &str) -> (Rc<Bsp>, u32) {
        let data = self.files.read(&format!("maps/{map}.bsp")).unwrap();
        (Rc::new(Bsp::parse(&data, None).unwrap()), checksum(&data))
    }

    /// Starts a level with one player.
    pub fn start(
        &self,
        map: &str,
        settings: &Settings,
        inventory: Option<&Inventory>,
    ) -> Result<Server> {
        let mut server = Server::new(
            Rc::clone(&self.progs),
            self.map(map).0,
            map,
            settings,
            Rc::clone(&self.texts),
            0.0,
        )?;
        server.add_player(ME, &PlayerInfo::default(), inventory)?;
        Ok(server)
    }
}

impl LevelSource for Data {
    fn load(&mut self, map: &str) -> Result<(Rc<Bsp>, u32)> {
        Ok(self.map(map))
    }

    fn program(&self) -> (Rc<Progs>, u32) {
        (Rc::clone(&self.progs), 0)
    }

    fn texts(&self) -> Rc<Texts> {
        Rc::clone(&self.texts)
    }
}

/// Runs one command and advances the world by the same time.
pub fn run(server: &mut Server, cmd: &UserCmd) -> Result<()> {
    server.queue(ME, *cmd);
    server.tick(f64::from(cmd.msec) * 0.001)
}

pub fn me(server: &Server) -> PlayerView {
    server.player(ME)
}

pub fn take_events(server: &mut Server) -> Vec<Event> {
    let events = server.take_output().events;
    events.into_iter().map(|(_, event)| event).collect()
}

/// Yaw and pitch from one point to another.
pub fn look_at(from: Vec3, to: Vec3) -> Vec3 {
    let d = to - from;
    let yaw = d[1].atan2(d[0]).to_degrees();
    let pitch = -d[2].atan2(d[0].hypot(d[1])).to_degrees();
    Vec3::new(pitch, yaw, 0.0)
}

/// Flies through walls to a place and lands there.
pub fn fly_to(server: &mut Server, target: Vec3) {
    server.toggle_flying(ME);
    for _ in 0..5000 {
        let origin = me(server).origin;
        let distance = (target - origin).length();
        if distance < 1.0 {
            break;
        }
        // Full speed covers about 6 units per command.
        let cmd = UserCmd {
            msec: 13,
            angles: look_at(origin, target),
            forward_move: if distance > 60.0 {
                500
            } else {
                (distance * 4.0) as i16 + 1
            },
            ..Default::default()
        };
        run(server, &cmd).unwrap();
    }
    let missed = (target - me(server).origin).length();
    assert!(missed < 4.0, "stopped {missed} units away");
    server.toggle_flying(ME);
}

pub fn wait(server: &mut Server, commands: usize) {
    let cmd = UserCmd {
        msec: 13,
        ..Default::default()
    };
    for _ in 0..commands {
        run(server, &cmd).unwrap();
    }
}

/// Position of a part of the map, such as a door.
pub fn mover(server: &Server, model: usize) -> Vec3 {
    let name = format!("*{model}");
    let index = server.models().position(|(n, _)| n == name).unwrap();
    let mut entities = server.entities();
    entities.find(|e| e.model == index).unwrap().origin
}
