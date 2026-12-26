//! Runs a game for everybody who is connected.

use std::rc::Rc;

use formats::Bsp;
use progs::{Error, Progs};
use protocol::wire::Wire;
use protocol::{
    Channel, ClientMessage, Commands, Effect, Event, History, Level, Link, Listener, Mode,
    PlayerInfo, Received, ServerMessage, Snapshot, TICK, VERSION,
};

use crate::{Ent, Exit, Inventory, Result, SavedGame, Server, Settings, Texts};

/// Ticks from one snapshot to the next for players on other computers.
const REMOTE_INTERVAL: u64 = 2;
/// Relay servers carry about 30 KB per second for a host. That is enough for this
/// many players. If there are more, they get half as many snapshots.
const MAX_RELAYED: usize = 3;
/// Ticks between two looks at the connections, about two seconds.
const PING_INTERVAL: u64 = 150;
/// Effects that may wait for the next snapshot.
const MAX_EFFECTS: usize = 128;
const MAX_CHAT: usize = 120;

/// Where levels come from.
pub trait LevelSource {
    /// A map with the checksum of its file.
    fn load(&mut self, map: &str) -> Result<(Rc<Bsp>, u32)>;
    /// The game code with the checksum of its file.
    fn program(&self) -> (Rc<Progs>, u32);
    fn texts(&self) -> Rc<Texts>;
    /// See [`Level::campaign`].
    fn campaign(&self) -> &str {
        ""
    }
}

pub struct Host {
    source: Box<dyn LevelSource>,
    settings: Settings,
    server: Server,
    map: String,
    map_checksum: u32,
    /// Runes that were known when the level began.
    server_flags: f32,
    /// Counts the levels.
    level: u32,
    listeners: Vec<Box<dyn Listener>>,
    peers: Vec<Peer>,
    ticks: u64,
    /// Belongs to the player of a saved game, until that player connects.
    saved_inventory: Option<Inventory>,
    is_over: bool,
}

/// Somebody who is connected.
struct Peer {
    link: Box<dyn Link>,
    channel: Channel,
    history: History,
    /// Unknown until the peer has introduced itself.
    info: Option<PlayerInfo>,
    ent: Ent,
    /// What the player had when the level began. Nothing for a fresh start.
    inventory: Option<Inventory>,
    is_playing: bool,
    /// Last command that has been handed to the server.
    command: u32,
    /// Last snapshot that has arrived there.
    confirmed: u32,
    snapshots: u32,
    effects: Vec<Effect>,
    frags: i32,
    is_relayed: bool,
    is_gone: bool,
}

impl Peer {
    fn send(&mut self, message: &ServerMessage) {
        self.channel.send_reliable(&message.to_bytes());
    }
}

impl Host {
    pub fn new(mut source: Box<dyn LevelSource>, settings: Settings, map: &str) -> Result<Self> {
        let (server, map_checksum) = start(&mut *source, &settings, map, 0.0)?;
        Ok(Self::with(source, settings, server, map, map_checksum, 0.0))
    }

    fn with(
        source: Box<dyn LevelSource>,
        settings: Settings,
        server: Server,
        map: &str,
        map_checksum: u32,
        server_flags: f32,
    ) -> Self {
        Self {
            source,
            settings,
            server,
            map: map.into(),
            map_checksum,
            server_flags,
            level: 1,
            listeners: Vec::new(),
            peers: Vec::new(),
            ticks: 0,
            saved_inventory: None,
            is_over: false,
        }
    }

    /// Goes on with a saved game. Its player waits for the first to connect.
    pub fn resume(mut source: Box<dyn LevelSource>, saved: &SavedGame) -> Result<Self> {
        let (map, map_checksum) = source.load(&saved.map)?;
        let (progs, program_checksum) = source.program();
        if [map_checksum, program_checksum] != [saved.map_checksum, saved.program_checksum] {
            return Err(Error::new("the game files have changed since saving"));
        }
        let settings = Settings {
            skill: saved.skill,
            ..Settings::default()
        };
        let server = saved.restore(progs, map, &settings, source.texts())?;
        let flags = saved.server_flags;
        let mut host = Self::with(source, settings, server, &saved.map, map_checksum, flags);
        host.saved_inventory = saved.inventory;
        Ok(host)
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    pub fn into_server(self) -> Server {
        self.server
    }

    pub fn map(&self) -> &str {
        &self.map
    }

    /// Whether the players have reached the end of the story.
    pub fn is_over(&self) -> bool {
        self.is_over
    }

    pub fn mode(&self) -> Mode {
        self.settings.mode
    }

    pub fn num_players(&self) -> usize {
        self.peers.iter().filter(|p| p.info.is_some()).count()
    }

    /// Players on other computers, with their names.
    pub fn guests(&self) -> impl Iterator<Item = (Ent, &str)> {
        let guests = self.peers.iter().filter(|p| !p.link.is_local());
        guests.filter_map(|p| Some((p.ent, p.info.as_ref()?.name.as_str())))
    }

    /// Sends a guest away.
    pub fn remove_guest(&mut self, ent: Ent) {
        let now = self.now();
        let mut guests = self.peers.iter_mut().filter(|p| !p.link.is_local());
        if let Some(peer) = guests.find(|p| p.info.is_some() && p.ent == ent) {
            peer.send(&ServerMessage::Refused("the host has removed you".into()));
            let _ = peer.channel.transmit(&mut *peer.link, None, now);
            peer.link.block();
            peer.is_gone = true;
        }
    }

    /// Lets others join in this way from now on.
    pub fn listen(&mut self, listener: Box<dyn Listener>) {
        self.listeners.push(listener);
    }

    pub fn connect(&mut self, link: Box<dyn Link>) {
        self.peers.push(Peer {
            link,
            channel: Channel::new(self.now()),
            history: History::default(),
            info: None,
            ent: 0,
            inventory: None,
            is_playing: false,
            command: 0,
            confirmed: 0,
            snapshots: 0,
            effects: Vec::new(),
            frags: 0,
            is_relayed: false,
            is_gone: false,
        });
    }

    /// Returns nothing if there is nobody alive to save, or if others play.
    pub fn save(&self) -> Option<SavedGame> {
        if !self.server.can_be_saved() {
            return None;
        }
        let checksums = [self.map_checksum, self.source.program().1];
        let inventory = self.peers.first().and_then(|p| p.inventory);
        Some(SavedGame::new(
            &self.server,
            self.source.campaign(),
            &self.map,
            checksums,
            inventory,
            self.server_flags,
        ))
    }

    /// Starts the level again, with what the players had at its beginning.
    pub fn restart(&mut self) -> Result<()> {
        self.change_level(Exit::Restart)
    }

    /// For whoever plays alone.
    pub fn toggle_flying(&mut self) {
        if self.settings.mode == Mode::Single && self.server.has_player(1) {
            self.server.toggle_flying(1);
        }
    }

    fn now(&self) -> f64 {
        self.ticks as f64 * TICK
    }

    /// Advances the game by [`TICK`]. Call this at the same rate even if
    /// nobody plays, because it also answers those who want to join.
    pub fn tick(&mut self) -> Result<()> {
        self.ticks += 1;
        self.accept();
        for i in 0..self.peers.len() {
            self.receive(i)?;
        }
        self.remove_gone()?;
        self.server.tick(TICK)?;
        self.pass_on_news();
        if let Some(exit) = self.server.exit().cloned() {
            match exit {
                Exit::End => self.is_over = true,
                exit => self.change_level(exit)?,
            }
        }
        if self.ticks.is_multiple_of(PING_INTERVAL) {
            self.look_at_connections();
        }
        self.transmit();
        Ok(())
    }

    fn look_at_connections(&mut self) {
        let mut pings = Vec::new();
        for peer in self.peers.iter_mut().filter(|p| !p.link.is_local()) {
            peer.is_relayed = peer.link.is_relayed();
            if peer.is_playing {
                let milliseconds = (peer.channel.round_trip() * 1000.0) as u32;
                pings.push(Event::Ping(peer.ent, milliseconds, peer.is_relayed));
            }
        }
        pings.into_iter().for_each(|ping| self.announce(ping));
    }

    fn accept(&mut self) {
        let mut new = Vec::new();
        self.listeners.retain_mut(|listener| {
            loop {
                match listener.accept() {
                    Ok(Some(link)) => new.push(link),
                    Ok(None) => return true,
                    Err(e) => {
                        eprintln!("nobody can join this way any more: {e}");
                        return false;
                    }
                }
            }
        });
        new.into_iter().for_each(|link| self.connect(link));
    }

    fn receive(&mut self, i: usize) -> Result<()> {
        let now = self.now();
        loop {
            let peer = &mut self.peers[i];
            let packet = match peer.link.receive() {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                Err(_) => {
                    peer.is_gone = true;
                    return Ok(());
                }
            };
            // Damage can come from anybody, so it is not held against a peer.
            for received in peer.channel.receive(&packet, now).unwrap_or_default() {
                match received {
                    Received::Reliable(message) => {
                        if let Ok(message) = ClientMessage::from_bytes(&message) {
                            self.handle(i, message)?;
                        }
                    }
                    Received::Unreliable(message) => {
                        if let Ok(commands) = Commands::from_bytes(&message) {
                            self.take_commands(i, &commands);
                        }
                    }
                }
            }
        }
        let peer = &mut self.peers[i];
        if !peer.link.is_local() && peer.channel.has_timed_out(now) {
            peer.is_gone = true;
        }
        Ok(())
    }

    fn handle(&mut self, i: usize, message: ClientMessage) -> Result<()> {
        match message {
            ClientMessage::Hello(version, info) => {
                if self.peers[i].info.is_some() {
                    return Ok(());
                }
                let places = 1..=self.settings.max_players.max(1);
                let is_taken = |ent: &Ent| self.peers.iter().any(|p| p.ent == *ent);
                let free = places.into_iter().find(|ent| !is_taken(ent));
                let reason = match free {
                    _ if version != VERSION => "you need the same version of ARQuake",
                    None => "the game is full",
                    Some(ent) => {
                        let info = self.with_unique_name(info.cleaned(), i);
                        let peer = &mut self.peers[i];
                        peer.info = Some(info);
                        peer.ent = ent;
                        peer.inventory = self.saved_inventory.take();
                        self.send_level(i);
                        return Ok(());
                    }
                };
                self.peers[i].send(&ServerMessage::Refused(reason.into()));
            }
            ClientMessage::Ready(level) => {
                let peer = &mut self.peers[i];
                let (Some(info), false) = (&peer.info, peer.is_playing || level != self.level)
                else {
                    return Ok(());
                };
                peer.is_playing = true;
                let (ent, info) = (peer.ent, info.clone());
                // Already there after loading a saved game.
                if self.server.has_player(ent) {
                    self.server.set_player_info(ent, &info);
                    if let Some(fog) = self.server.fog(ent) {
                        let fog = Event::Fog(fog, 0.0);
                        self.peers[i].send(&ServerMessage::Event(fog));
                    }
                } else {
                    self.server
                        .add_player(ent, &info, peer.inventory.as_ref())?;
                }
                self.announce(Event::Player(ent, Some(info)));
            }
            ClientMessage::Info(info) => {
                let info = self.with_unique_name(info.cleaned(), i);
                let peer = &mut self.peers[i];
                peer.info = Some(info.clone());
                if peer.is_playing {
                    let ent = peer.ent;
                    self.server.set_player_info(ent, &info);
                    self.announce(Event::Player(ent, Some(info)));
                }
            }
            ClientMessage::Say(text) => {
                if let Some(info) = &self.peers[i].info {
                    let text: String = text
                        .chars()
                        .filter(|c| (' '..='~').contains(c))
                        .take(MAX_CHAT)
                        .collect();
                    self.announce(Event::Chat(format!("{}: {text}\n", info.name)));
                }
            }
            ClientMessage::Leave => self.peers[i].is_gone = true,
        }
        Ok(())
    }

    fn with_unique_name(&self, mut info: PlayerInfo, i: usize) -> PlayerInfo {
        let base = info.name.clone();
        let is_taken = |name: &str| {
            let mut others = self.peers.iter().enumerate().filter(|&(j, _)| j != i);
            others.any(|(_, p)| p.info.as_ref().is_some_and(|other| other.name == name))
        };
        let mut number = 2;
        while is_taken(&info.name) {
            info.name = format!("{base} {number}");
            number += 1;
        }
        info
    }

    fn take_commands(&mut self, i: usize, message: &Commands) {
        let peer = &mut self.peers[i];
        peer.confirmed = peer.confirmed.max(message.snapshot.min(peer.snapshots));
        if !peer.is_playing || message.level != self.level {
            return;
        }
        for (number, cmd) in (message.first..).zip(&message.commands) {
            if number > peer.command {
                peer.command = number;
                self.server.queue(peer.ent, *cmd);
            }
        }
    }

    fn remove_gone(&mut self) -> Result<()> {
        while let Some(i) = self.peers.iter().position(|p| p.is_gone) {
            let peer = self.peers.remove(i);
            if peer.info.is_none() {
                continue;
            }
            if self.server.has_player(peer.ent) {
                self.server.remove_player(peer.ent)?;
            }
            self.announce(Event::Player(peer.ent, None));
        }
        Ok(())
    }

    fn announce(&mut self, event: Event) {
        let message = ServerMessage::Event(event);
        for peer in self.peers.iter_mut().filter(|p| p.info.is_some()) {
            peer.send(&message);
        }
    }

    fn pass_on_news(&mut self) {
        let output = self.server.take_output();
        for (to, event) in output.events {
            match to {
                None => self.announce(event),
                Some(ent) => {
                    if let Some(peer) = self.peers.iter_mut().find(|p| p.ent == ent) {
                        peer.send(&ServerMessage::Event(event));
                    }
                }
            }
        }
        for peer in self.peers.iter_mut().filter(|p| p.is_playing) {
            let effects = output.effects.iter();
            let own = effects.filter(|(to, _)| to.is_none_or(|ent| ent == peer.ent));
            peer.effects.extend(own.map(|&(_, effect)| effect));
            peer.effects.truncate(MAX_EFFECTS);
        }
        for i in 0..self.peers.len() {
            let peer = &mut self.peers[i];
            if peer.is_playing && self.server.frags(peer.ent) != peer.frags {
                peer.frags = self.server.frags(peer.ent);
                let score = Event::Score(peer.ent, peer.frags);
                self.announce(score);
            }
        }
    }

    fn change_level(&mut self, exit: Exit) -> Result<()> {
        self.settings.skill = self.server.skill();
        if let Exit::Map(map) = exit {
            for peer in self.peers.iter_mut().filter(|p| p.is_playing) {
                peer.inventory = Some(self.server.carry_over(peer.ent)?);
            }
            self.server_flags = self.server.server_flags();
            self.map = map;
        }
        (self.server, self.map_checksum) = start(
            &mut *self.source,
            &self.settings,
            &self.map,
            self.server_flags,
        )?;
        self.level += 1;
        for i in 0..self.peers.len() {
            let peer = &mut self.peers[i];
            peer.is_playing = false;
            peer.effects.clear();
            peer.frags = 0;
            if peer.info.is_some() {
                self.send_level(i);
            }
        }
        Ok(())
    }

    fn send_level(&mut self, i: usize) {
        let server = &self.server;
        let players = self
            .peers
            .iter()
            .filter_map(|p| Some((p.ent, p.info.clone()?)));
        let mut own = self.peers.iter().filter(|p| p.link.is_local());
        let host = own.find_map(|p| Some(p.info.as_ref()?.name.clone()));
        let level = Level {
            number: self.level,
            host: host.unwrap_or_else(|| "a server".into()),
            campaign: self.source.campaign().into(),
            map: self.map.clone(),
            checksum: self.map_checksum,
            mode: self.settings.mode,
            player: self.peers[i].ent,
            max_players: self.settings.max_players.max(1),
            models: server.models.iter().map(|(name, _)| name.clone()).collect(),
            sounds: server.sounds.clone(),
            light_styles: server.light_styles.clone(),
            statics: server.statics.clone(),
            ambients: server.ambients.clone(),
            players: players.collect(),
        };
        self.peers[i].send(&ServerMessage::Level(Box::new(level)));
        for j in 0..self.peers.len() {
            let (ent, frags) = (self.peers[j].ent, self.peers[j].frags);
            if frags != 0 {
                self.peers[i].send(&ServerMessage::Event(Event::Score(ent, frags)));
            }
        }
    }

    fn transmit(&mut self) {
        let now = self.now();
        let relayed = self.peers.iter().filter(|p| p.is_relayed).count();
        for peer in &mut self.peers {
            let interval = match peer.is_relayed && relayed > MAX_RELAYED {
                true => 2 * REMOTE_INTERVAL,
                false => REMOTE_INTERVAL,
            };
            let is_due = peer.link.is_local() || self.ticks.is_multiple_of(interval);
            let snapshot = (peer.is_playing && is_due).then(|| {
                peer.snapshots += 1;
                let waiting = self.server.queued(peer.ent) as u32;
                let snapshot = Snapshot {
                    number: peer.snapshots,
                    level: self.level,
                    time: self.server.time,
                    command: peer.command - waiting,
                    player: self.server.player(peer.ent),
                    totals: self.server.totals(),
                    entities: self.server.entities_near(peer.ent),
                    effects: std::mem::take(&mut peer.effects),
                };
                peer.history.write(snapshot, peer.confirmed)
            });
            let sent = peer
                .channel
                .transmit(&mut *peer.link, snapshot.as_deref(), now);
            peer.is_gone |= sent.is_err();
        }
    }
}

fn start(
    source: &mut dyn LevelSource,
    settings: &Settings,
    map: &str,
    server_flags: f32,
) -> Result<(Server, u32)> {
    let (bsp, checksum) = source.load(map)?;
    let progs = source.program().0;
    let server = Server::new(progs, bsp, map, settings, source.texts(), server_flags)?;
    Ok((server, checksum))
}
