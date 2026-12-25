//! Connects through a relay and a directory on this computer.

use std::io;
use std::thread::sleep;
use std::time::{Duration, Instant};

use internet::{Identity, InternetLink, InternetListener, Network};
use iroh::endpoint::presets;
use iroh::test_utils::{DnsPkarrServer, run_relay_server};
use iroh::tls::CaTlsConfig;
use iroh::{Endpoint, RelayMode};
use protocol::{Link, Listener, MAX_PACKET};

const PATIENCE: Duration = Duration::from_secs(20);

/// The servers run as long as `run` does.
fn with_network(is_direct: bool, run: impl FnOnce(&Network)) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (relay, directory) = runtime.block_on(async {
        let relay = run_relay_server().await.unwrap();
        (relay, DnsPkarrServer::run().await.unwrap())
    });
    let map = relay.0.clone();
    let network = Network::custom(move || {
        let builder = Endpoint::builder(presets::Minimal)
            .preset(directory.preset())
            .relay_mode(RelayMode::Custom(map.clone()))
            .ca_tls_config(CaTlsConfig::insecure_skip_verify());
        if is_direct {
            builder
        } else {
            builder.clear_ip_transports()
        }
    });
    run(&network);
}

fn wait<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(result) = check() {
            return result;
        }
        assert!(start.elapsed() < PATIENCE, "{what}");
        sleep(Duration::from_millis(5));
    }
}

fn open(identity: &Identity, network: &Network) -> InternetListener {
    let listener = InternetListener::open(identity, network).unwrap();
    wait("the host is not online", || {
        listener.door().is_online().then_some(())
    });
    // The directory hears of the host a moment later.
    sleep(Duration::from_millis(500));
    listener
}

fn next_guest(listener: &mut InternetListener) -> Box<dyn Link> {
    wait("nobody came", || listener.accept().unwrap())
}

fn refusal(link: &mut InternetLink) -> io::Error {
    wait("nothing went wrong", || link.receive().err())
}

fn exchange(host: &mut dyn Link, guest: &mut dyn Link) {
    for (from, to) in [(0, 1), (1, 0)] {
        let ends: [&mut dyn Link; 2] = [&mut *host, &mut *guest];
        let packet = vec![from as u8 + 1; MAX_PACKET];
        ends[from].send(&packet).unwrap();
        let received = wait("a packet got lost", || ends[to].receive().unwrap());
        assert_eq!(received, packet);
    }
}

#[test]
fn guests_come_in_directly_and_get_removed() {
    with_network(true, |network| {
        let mut identity = Identity::generate();
        let mut listener = open(&identity, network);
        let door = listener.door();
        let old = door.invitation();
        let [a, b] = [Identity::generate(), Identity::generate()];

        let mut guest = InternetLink::connect(old, &a, network).unwrap();
        let mut host = next_guest(&mut listener);
        exchange(&mut *host, &mut guest);
        wait("no direct path", || {
            (!guest.is_relayed() && !host.is_relayed()).then_some(())
        });
        exchange(&mut *host, &mut guest);

        // A new invitation keeps out others, but not who is inside.
        identity.renew();
        door.change(&identity);
        let mut late = InternetLink::connect(old, &b, network).unwrap();
        assert!(refusal(&mut late).to_string().contains("no longer valid"));
        exchange(&mut *host, &mut guest);

        host.block();
        assert!(refusal(&mut guest).to_string().contains("removed"));
        let mut again = InternetLink::connect(door.invitation(), &a, network).unwrap();
        assert!(refusal(&mut again).to_string().contains("removed"));
        assert!(listener.accept().unwrap().is_none());

        let mut other = InternetLink::connect(door.invitation(), &b, network).unwrap();
        let mut host = next_guest(&mut listener);
        exchange(&mut *host, &mut other);
        drop((host, listener));
        assert!(refusal(&mut other).to_string().contains("over"));
    });
}

#[test]
fn a_relay_is_enough() {
    with_network(false, |network| {
        let identity = Identity::generate();
        let mut listener = open(&identity, network);
        let guest = Identity::generate();
        let mut guest = InternetLink::connect(identity.invitation(), &guest, network).unwrap();
        let mut host = next_guest(&mut listener);
        exchange(&mut *host, &mut guest);
        assert!(guest.is_relayed() && host.is_relayed());
        drop(guest);
        wait("the host did not notice", || host.receive().err());
    });
}

#[test]
fn a_host_that_is_not_there_is_reported() {
    with_network(true, |network| {
        let nobody = Identity::generate().invitation();
        let guest = Identity::generate();
        let mut link = InternetLink::connect(nobody, &guest, network).unwrap();
        link.send(&[1]).unwrap();
        assert!(refusal(&mut link).to_string().contains("cannot be reached"));
    });
}
