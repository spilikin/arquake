//! Plays through connections, good and bad ones.

mod support;

use pmove::{BUTTON_ATTACK, BUTTON_JUMP, UserCmd, Vec3};
use protocol::memory::{BadLink, pair};
use protocol::{Connection, Level, Link, Snapshot, TICK, TICK_MSEC, Update};
use server::{Event, Host, Mode, PlayerInfo, SavedGame, Settings};
use support::{DEATHMATCH, Data, NORMAL};

struct Client {
    connection: Connection,
    level: Option<Level>,
    snapshot: Option<Snapshot>,
    events: Vec<Event>,
    levels: usize,
}

impl Client {
    fn join(host: &mut Host, name: &str, bad: Option<u64>) -> Self {
        let (a, b) = pair();
        let mut link: Box<dyn Link> = Box::new(a);
        if let Some(seed) = bad {
            link = Box::new(BadLink::new(link, 0.15, 5, seed));
            host.connect(Box::new(BadLink::new(b, 0.15, 5, seed + 1)));
        } else {
            host.connect(Box::new(b));
        }
        let info = PlayerInfo {
            name: name.into(),
            ..Default::default()
        };
        Self {
            connection: Connection::new(link, info, 0.0),
            level: None,
            snapshot: None,
            events: Vec::new(),
            levels: 0,
        }
    }

    fn step(&mut self, cmd: UserCmd, now: f64) {
        for update in self.connection.receive(now).unwrap() {
            match update {
                Update::Level(level) => {
                    self.connection.ready(level.number);
                    self.snapshot = None;
                    self.level = Some(*level);
                    self.levels += 1;
                }
                Update::Event(event) => self.events.push(event),
                Update::Snapshot(snapshot) => self.snapshot = Some(*snapshot),
            }
        }
        if self.snapshot.is_some() {
            self.connection.command(cmd);
        }
        self.connection.transmit(now).unwrap();
    }

    /// The game prints lines in pieces.
    fn heard(&self, wanted: &str) -> bool {
        let texts = self.events.iter().filter_map(|event| match event {
            Event::Print(text) | Event::Chat(text) => Some(text.as_str()),
            _ => None,
        });
        texts.collect::<String>().contains(wanted)
    }
}

fn command(i: u32) -> UserCmd {
    UserCmd {
        msec: TICK_MSEC,
        angles: Vec3::new(0.0, (i / 40 * 77 % 360) as f32, 0.0),
        forward_move: 400,
        buttons: (BUTTON_ATTACK * (i / 100 % 2) as u8) | (BUTTON_JUMP * (i / 30 % 2) as u8),
        ..Default::default()
    }
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn a_local_player_sees_each_command_at_once() {
    let mut host = Host::new(Box::new(Data::original()), NORMAL, "e1m1").unwrap();
    let mut client = Client::join(&mut host, "me", None);
    let mut most = 0;
    for i in 0..400 {
        let now = f64::from(i) * TICK;
        client.step(command(i), now);
        host.tick().unwrap();
        most = most.max(client.snapshot.as_ref().map_or(0, |s| s.entities.len()));
    }
    client.step(command(0), 400.0 * TICK);
    // The one from the last step is still under way.
    assert_eq!(client.connection.open_commands().count(), 1);
    let snapshot = client.snapshot.as_ref().unwrap();
    assert_eq!(snapshot.player.origin, host.server().player(1).origin);
    let all = host.server().entities().count();
    assert!(most > 2 && most < all, "{most} of {all}");
    assert!(client.heard("me entered the game"));
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn friends_on_bad_connections_play_together() {
    let settings = Settings {
        mode: Mode::Coop,
        max_players: 3,
        ..NORMAL
    };
    let mut host = Host::new(Box::new(Data::original()), settings, "e1m1").unwrap();
    let mut clients: Vec<Client> = [None, Some(5), Some(90)]
        .into_iter()
        .map(|bad| Client::join(&mut host, "player", bad))
        .collect();
    let mut late = None;
    for i in 0..3000u32 {
        let now = f64::from(i) * TICK;
        for (j, client) in clients.iter_mut().enumerate() {
            client.step(command(i + j as u32 * 1000), now);
        }
        match i {
            1000 => {
                let mut client = Client::join(&mut host, "late", None);
                client.step(UserCmd::default(), now);
                late = Some(client);
            }
            1001 => assert!(late.as_mut().unwrap().connection.receive(now).is_err()),
            1500 => clients[1]
                .connection
                .send(&protocol::ClientMessage::Say("hello\nthere".into())),
            2000 => host.restart().unwrap(),
            _ => {}
        }
        host.tick().unwrap();
    }
    for (i, client) in clients.iter().enumerate() {
        let level = client.level.as_ref().unwrap();
        assert_eq!(level.player, i + 1);
        assert_eq!(level.players.len(), 3);
        assert_eq!(client.levels, 2);
        assert!(client.heard("hellothere"));
        let snapshot = client.snapshot.as_ref().unwrap();
        let actual = host.server().player(i + 1).origin;
        assert!((snapshot.player.origin - actual).length() < 100.0);
        let open = client.connection.open_commands().count();
        assert!(open < 40, "{open} commands on the way");
    }
    let players = clients[0].level.as_ref().unwrap().players.iter();
    let names: Vec<_> = players.map(|(_, info)| info.name.as_str()).collect();
    assert_eq!(names, ["player", "player 2", "player 3"]);

    let mut leaver = clients.remove(1);
    leaver.connection.leave(3000.0 * TICK);
    for i in 0..60 {
        clients[0].step(command(0), f64::from(3000 + i) * TICK);
        host.tick().unwrap();
    }
    // The goodbye can get lost, then only silence tells.
    if host.num_players() == 2 {
        assert!(clients[0].heard("player 2 left the game"));
    }
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn a_saved_game_goes_on_exactly_as_before() {
    for map in ["e1m1", "e1m3", "e2m2"] {
        let mut host = Host::new(Box::new(Data::original()), NORMAL, map).unwrap();
        let mut client = Client::join(&mut host, "me", None);
        for i in 0..700 {
            client.step(command(i), f64::from(i) * TICK);
            host.tick().unwrap();
        }
        let file = host.save().unwrap().to_file();
        assert!(file.len() < 400_000, "{} bytes", file.len());
        let saved = SavedGame::from_file(&file).unwrap();
        assert_eq!(saved.map, map);
        let mut resumed = Host::resume(Box::new(Data::original()), &saved).unwrap();
        let mut other = Client::join(&mut resumed, "me", None);

        // Connecting takes a few steps, in which the player stands still. So
        // both servers get their commands directly.
        let mut servers = [host, resumed].map(|host| host.into_server());
        for i in 700..1400 {
            for server in &mut servers {
                server.queue(1, command(i));
                server.tick(TICK).unwrap();
            }
            let [a, b] = &servers;
            assert_eq!(a.player(1), b.player(1), "{map}, step {i}");
            assert!(a.entities().eq(b.entities()), "{map}, step {i}");
        }
        other.connection.leave(0.0);
    }
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn resuming_connects_to_the_saved_player() {
    let mut host = Host::new(Box::new(Data::original()), NORMAL, "e1m1").unwrap();
    assert!(host.save().is_none());
    let mut client = Client::join(&mut host, "me", None);
    for i in 0..300 {
        client.step(command(i), f64::from(i) * TICK);
        host.tick().unwrap();
    }
    let before = host.server().player(1);
    let saved = host.save().unwrap();
    let mut host = Host::resume(Box::new(Data::original()), &saved).unwrap();
    let mut client = Client::join(&mut host, "me", None);
    for i in 0..5 {
        client.step(UserCmd::default(), f64::from(i) * TICK);
        host.tick().unwrap();
    }
    let player = client.snapshot.unwrap().player;
    assert_eq!(player.ammo_stock, before.ammo_stock);
    assert!((player.origin - before.origin).length() < 20.0);

    // Version 1 ended before campaign, title and fog. None of the strings here
    // needs more than one byte for its length.
    let mut old = saved.to_file();
    old.truncate(old.len() - (1 + 1 + saved.title.len() + 1));
    old[0] = 1;
    let old = SavedGame::from_file(&old).unwrap();
    assert_eq!(
        (old.map, old.campaign, old.title),
        ("e1m1".into(), String::new(), String::new())
    );

    let mut damaged = saved.to_file();
    let middle = damaged.len() / 2;
    damaged.truncate(middle);
    assert!(SavedGame::from_file(&damaged).is_err());
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn deathmatch_counts_frags_for_everybody() {
    let settings = Settings {
        max_players: 2,
        ..DEATHMATCH
    };
    let mut host = Host::new(Box::new(Data::original()), settings, "dm4").unwrap();
    let mut clients = ["a", "b"].map(|name| Client::join(&mut host, name, None));
    for i in 0..60 {
        for client in &mut clients {
            client.step(UserCmd::default(), f64::from(i) * TICK);
        }
        host.tick().unwrap();
    }
    // Shooting a rocket at one's own feet costs a point, sooner or later.
    // Without rockets, the lava of this map has to do.
    for i in 60..6000 {
        for (j, client) in clients.iter_mut().enumerate() {
            client.step(command(i + j as u32 * 333), f64::from(i) * TICK);
        }
        host.tick().unwrap();
        if clients[1]
            .events
            .iter()
            .any(|e| matches!(e, Event::Score(..)))
        {
            assert!(clients[0].heard("a ") || clients[0].heard("b "));
            return;
        }
    }
    panic!("nobody died");
}

/// A link that claims to pass through a relay server.
struct Relayed(Box<dyn Link>);

impl Link for Relayed {
    fn send(&mut self, packet: &[u8]) -> std::io::Result<()> {
        self.0.send(packet)
    }

    fn receive(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        self.0.receive()
    }

    fn is_relayed(&self) -> bool {
        true
    }
}

#[test]
#[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
fn guests_on_relays_share_little_room_and_can_be_sent_away() {
    let snapshots_with = |guests: usize| {
        let settings = Settings {
            max_players: 8,
            ..DEATHMATCH
        };
        let mut host = Host::new(Box::new(Data::original()), settings, "dm4").unwrap();
        let mut clients: Vec<Client> = (0..guests)
            .map(|_| {
                let (a, b) = pair();
                host.connect(Box::new(Relayed(Box::new(b))));
                Client {
                    connection: Connection::new(Box::new(a), PlayerInfo::default(), 0.0),
                    level: None,
                    snapshot: None,
                    events: Vec::new(),
                    levels: 0,
                }
            })
            .collect();
        for i in 0..600 {
            for client in &mut clients {
                client.step(command(i), f64::from(i) * TICK);
            }
            host.tick().unwrap();
        }
        (host, clients)
    };
    let (_, few) = snapshots_with(2);
    let (mut host, mut many) = snapshots_with(6);
    let count = |clients: &[Client]| clients[0].snapshot.as_ref().unwrap().number;
    assert!(count(&few) > 280, "{}", count(&few));
    assert!((160..260).contains(&count(&many)), "{}", count(&many));
    let is_ping = |event: &Event| matches!(event, Event::Ping(1, 0..100, true));
    assert!(many[3].events.iter().any(is_ping));

    let (ent, name) = host.guests().nth(1).unwrap();
    assert_eq!(name, "player 2");
    host.remove_guest(ent);
    host.tick().unwrap();
    let e = many[1].connection.receive(600.0 * TICK).unwrap_err();
    assert!(e.to_string().contains("removed"));
    assert_eq!(host.num_players(), 5);
    many[0].step(command(0), 600.0 * TICK);
    assert!(many[0].heard("player 2 left the game"));
}
