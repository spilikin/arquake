use std::collections::VecDeque;
use std::io;

use pmove::UserCmd;

use crate::wire::Wire;
use crate::{
    Channel, ClientMessage, Commands, Event, History, Level, Link, PlayerInfo, Received,
    ServerMessage, Snapshot, VERSION,
};

/// Commands kept for prediction. More are only open when nothing arrives.
const MAX_OPEN_COMMANDS: usize = 128;
/// Commands repeated in every packet. They cover about 200 ms, in which packets
/// can get lost or overtake each other.
const REPEATED: usize = 16;

/// News from the server.
#[derive(Debug)]
pub enum Update {
    /// Load this level, then call [`Connection::ready`].
    Level(Box<Level>),
    Event(Event),
    Snapshot(Box<Snapshot>),
}

/// The client's end of a game.
pub struct Connection {
    link: Box<dyn Link>,
    channel: Channel,
    history: History,
    /// Number of the level, once it is loaded.
    level: Option<u32>,
    latest_snapshot: u32,
    /// Commands that no snapshot contains yet, with the number of the first.
    open: VecDeque<UserCmd>,
    first_open: u32,
}

impl Connection {
    pub fn new(link: Box<dyn Link>, info: PlayerInfo, now: f64) -> Self {
        let mut connection = Self {
            link,
            channel: Channel::new(now),
            history: History::default(),
            level: None,
            latest_snapshot: 0,
            open: VecDeque::new(),
            first_open: 1,
        };
        connection.send(&ClientMessage::Hello(VERSION, info));
        connection
    }

    pub fn is_local(&self) -> bool {
        self.link.is_local()
    }

    pub fn round_trip(&self) -> f64 {
        self.channel.round_trip()
    }

    pub fn send(&mut self, message: &ClientMessage) {
        self.channel.send_reliable(&message.to_bytes());
    }

    /// The level is loaded, the player can enter.
    pub fn ready(&mut self, level: u32) {
        self.level = Some(level);
        self.first_open += self.open.len() as u32;
        self.open.clear();
        self.send(&ClientMessage::Ready(level));
    }

    /// Commands that the latest snapshot does not contain yet.
    pub fn open_commands(&self) -> impl Iterator<Item = &UserCmd> {
        self.open.iter()
    }

    /// Adds a command. `transmit` sends it.
    pub fn command(&mut self, cmd: UserCmd) {
        if self.open.len() >= MAX_OPEN_COMMANDS {
            self.open.pop_front();
            self.first_open += 1;
        }
        self.open.push_back(cmd);
    }

    pub fn transmit(&mut self, now: f64) -> io::Result<()> {
        let message = self.level.map(|level| {
            let skipped = self.open.len().saturating_sub(REPEATED);
            Commands {
                level,
                snapshot: self.latest_snapshot,
                first: self.first_open + skipped as u32,
                commands: self.open.iter().skip(skipped).copied().collect(),
            }
            .to_bytes()
        });
        self.channel
            .transmit(&mut *self.link, message.as_deref(), now)
    }

    /// Everything that has arrived. An error means that the game is over.
    pub fn receive(&mut self, now: f64) -> io::Result<Vec<Update>> {
        let mut updates = Vec::new();
        let damaged = |e| io::Error::new(io::ErrorKind::InvalidData, e);
        while let Some(packet) = self.link.receive()? {
            for received in self.channel.receive(&packet, now).map_err(damaged)? {
                match received {
                    Received::Reliable(message) => {
                        match ServerMessage::from_bytes(&message).map_err(damaged)? {
                            ServerMessage::Refused(reason) => return Err(io::Error::other(reason)),
                            ServerMessage::Level(level) => {
                                self.level = None;
                                updates.push(Update::Level(level));
                            }
                            ServerMessage::Event(event) => updates.push(Update::Event(event)),
                        }
                    }
                    Received::Unreliable(message) => {
                        let snapshot = self.history.read(&message).map_err(damaged)?;
                        if let Some(snapshot) = snapshot {
                            updates.extend(self.accept(snapshot));
                        }
                    }
                }
            }
        }
        if self.channel.has_timed_out(now) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(updates)
    }

    fn accept(&mut self, snapshot: Snapshot) -> Option<Update> {
        self.latest_snapshot = snapshot.number;
        if self.level != Some(snapshot.level) {
            return None;
        }
        while self.first_open <= snapshot.command && self.open.pop_front().is_some() {
            self.first_open += 1;
        }
        Some(Update::Snapshot(Box::new(snapshot)))
    }

    /// Says goodbye. One packet has to do, as nobody waits for an answer.
    pub fn leave(&mut self, now: f64) {
        self.send(&ClientMessage::Leave);
        let _ = self.channel.transmit(&mut *self.link, None, now);
    }
}
