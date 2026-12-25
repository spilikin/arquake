use std::time::{Duration, Instant};

use pmove::Vec3;
use protocol::memory::{BadLink, pair};
use protocol::udp::{UdpLink, UdpListener};
use protocol::wire::Wire;
use protocol::{
    Channel, Effect, EntityState, History, Impact, Link, Listener, MAX_PACKET, PlayerView,
    Received, Snapshot, Totals,
};

const STEP: f64 = 0.013;

fn message(i: u32) -> Vec<u8> {
    // From empty to longer than several packets.
    let len = (i * 611) as usize % 7000;
    (0..len).map(|b| (b as u32 * 7 + i) as u8).collect()
}

#[test]
fn messages_survive_a_terrible_link() {
    const COUNT: u32 = 200;
    let (a, b) = pair();
    let (mut a, mut b) = (BadLink::new(a, 0.3, 6, 11), BadLink::new(b, 0.3, 6, 12));
    let (mut from, mut to) = (Channel::new(0.0), Channel::new(0.0));
    let (mut reliable, mut newest) = (0, None);
    for step in 0..20_000u32 {
        let now = f64::from(step) * STEP;
        if step % 5 == 0 && step / 5 < COUNT {
            from.send_reliable(&message(step / 5));
        }
        let unreliable = message(step);
        from.transmit(&mut a, Some(&unreliable), now).unwrap();
        to.transmit(&mut b, None, now).unwrap();
        while let Some(packet) = b.receive().unwrap() {
            assert!(packet.len() <= MAX_PACKET);
            for received in to.receive(&packet, now).unwrap() {
                match received {
                    Received::Reliable(data) => {
                        assert_eq!(data, message(reliable));
                        reliable += 1;
                    }
                    Received::Unreliable(data) => {
                        let sent = (0..=step).rev().take(40).find(|&i| message(i) == data);
                        assert!(sent > newest, "{sent:?} after {newest:?}");
                        newest = sent;
                    }
                }
            }
        }
        while let Some(packet) = a.receive().unwrap() {
            assert!(from.receive(&packet, now).unwrap().is_empty());
        }
        assert!(!to.has_timed_out(now));
        if reliable == COUNT {
            assert!(newest > Some(step - 40), "{newest:?} in step {step}");
            return;
        }
    }
    panic!("only {reliable} of {COUNT} messages arrived");
}

#[test]
fn silence_is_noticed_and_the_other_end_can_vanish() {
    let (mut a, b) = pair();
    let mut channel = Channel::new(0.0);
    channel.transmit(&mut a, None, 0.0).unwrap();
    assert!(!channel.has_timed_out(10.0));
    assert!(channel.has_timed_out(20.0));
    drop(b);
    assert!(a.receive().is_err());
}

#[test]
fn damaged_packets_never_panic() {
    let (mut a, mut b) = pair();
    let mut channel = Channel::new(0.0);
    channel.send_reliable(&message(3));
    let mut packets = Vec::new();
    channel.transmit(&mut a, Some(&message(2)), 0.0).unwrap();
    while let Some(packet) = b.receive().unwrap() {
        packets.push(packet);
    }
    for packet in packets {
        for at in 0..packet.len() {
            for value in [0, 1, 0x7f, 0xff] {
                let mut bad = packet.clone();
                bad[at] = value;
                let _ = Channel::new(0.0).receive(&bad, 0.0);
                let _ = Channel::new(0.0).receive(&bad[..at], 0.0);
            }
        }
    }
}

fn snapshot(number: u32) -> Snapshot {
    let entity = |i: usize| EntityState {
        number: i,
        model: i % 7,
        origin: Vec3::new(number as f32 * 0.1, i as f32, -3.7),
        // A whole number of protocol steps.
        angles: Vec3::new(0.0, 90.0, (number % 4) as f32 * 45.0),
        frame: number as usize,
        steps: i.is_multiple_of(2),
        ..Default::default()
    };
    Snapshot {
        number,
        level: 1,
        time: f64::from(number),
        command: number * 2,
        player: PlayerView::from_bytes(&[0; 79]).unwrap(),
        totals: Totals::default(),
        entities: (1..60)
            .filter(|i| !(i + number as usize).is_multiple_of(5))
            .map(entity)
            .collect(),
        effects: vec![Effect::Impact(Impact::Gunshot(3), Vec3::ZERO)],
    }
}

#[test]
fn snapshots_travel_as_differences() {
    let (mut sender, mut receiver) = (History::default(), History::default());
    let first = sender.write(snapshot(1), 0);
    assert_eq!(receiver.read(&first), Ok(Some(snapshot(1))));
    // The second is lost, so the third still refers to the first.
    let lost = sender.write(snapshot(2), 1);
    let third = sender.write(snapshot(3), 1);
    assert_eq!(receiver.read(&third), Ok(Some(snapshot(3))));
    assert_eq!(receiver.read(&lost), Ok(None));
    assert!(third.len() < first.len());

    let same = Snapshot {
        number: 4,
        ..snapshot(3)
    };
    assert!(sender.write(same, 3).len() < 120);
    for at in 0..third.len() {
        for value in [0, 1, 0x7f, 0xff] {
            let mut bad = third.clone();
            bad[at] = value;
            let mut receiver = History::default();
            receiver.read(&first).unwrap();
            let _ = receiver.read(&bad);
        }
    }
}

#[test]
fn udp_links_find_each_other() {
    let mut listener = UdpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.address().unwrap().to_string();
    let mut client = UdpLink::connect(&address).unwrap();
    let start = Instant::now();
    let mut server: Option<Box<dyn Link>> = None;
    let mut answered = false;
    while !answered {
        assert!(start.elapsed() < Duration::from_secs(5));
        client.send(b"hello").unwrap();
        server = server.or(listener.accept().unwrap());
        if let Some(server) = &mut server
            && let Some(packet) = server.receive().unwrap()
        {
            assert_eq!(packet, b"hello");
            server.send(&[7; MAX_PACKET]).unwrap();
        }
        if let Some(packet) = client.receive().unwrap() {
            assert_eq!(packet, [7; MAX_PACKET]);
            answered = true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
