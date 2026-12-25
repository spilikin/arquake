use std::collections::HashSet;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use iroh::endpoint::{Connection, ConnectionError, Incoming, SendDatagramError};
use iroh::{Endpoint, EndpointId};
use protocol::{Link, Listener};
use tokio::sync::Semaphore;
use tokio::time::timeout;

use crate::identity::Pass;
use crate::worker::Worker;
use crate::{Identity, Invitation, Network};

/// Raise this when the first steps of a connection change. The game compares
/// its own version later and can then tell the player.
const PROTOCOL: &[u8] = b"arquake/1";
pub(crate) const KEEP_ALIVE: Duration = Duration::from_secs(4);
pub(crate) const SILENCE: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const PASS_TIMEOUT: Duration = Duration::from_secs(5);
/// Packets that may wait for the game.
const MAX_WAITING: usize = 512;
const MAX_LINKS: usize = 64;

/// Reasons to close a connection.
const OVER: u32 = 0;
const WRONG_PASS: u32 = 1;
const REMOVED: u32 = 2;

type Packets = Receiver<io::Result<Vec<u8>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Decides who may come in. All copies are the same door.
#[derive(Clone)]
pub struct Door(Arc<State>);

struct State {
    host: EndpointId,
    pass: Mutex<Pass>,
    is_online: AtomicBool,
    removed: Mutex<HashSet<EndpointId>>,
}

impl Door {
    fn new(identity: &Identity) -> Self {
        Self(Arc::new(State {
            host: identity.host.public(),
            pass: Mutex::new(identity.pass),
            is_online: AtomicBool::new(false),
            removed: Mutex::default(),
        }))
    }

    pub fn invitation(&self) -> Invitation {
        Invitation {
            host: self.0.host,
            pass: *lock(&self.0.pass),
        }
    }

    /// Only lets in who has the current invitation of this identity. Those who
    /// are inside stay.
    pub fn change(&self, identity: &Identity) {
        *lock(&self.0.pass) = identity.pass;
    }

    /// Whether others can find this computer.
    pub fn is_online(&self) -> bool {
        self.0.is_online.load(Ordering::Relaxed)
    }

    fn check(&self, pass: &[u8], guest: EndpointId) -> Result<(), u32> {
        if lock(&self.0.removed).contains(&guest) {
            Err(REMOVED)
        } else if *lock(&self.0.pass) != pass {
            Err(WRONG_PASS)
        } else {
            Ok(())
        }
    }
}

/// Waits for guests.
pub struct InternetListener {
    door: Door,
    links: Receiver<InternetLink>,
    _worker: Worker,
}

impl InternetListener {
    /// Returns at once. It takes a few seconds until others can find the host.
    pub fn open(identity: &Identity, network: &Network) -> io::Result<Self> {
        let door = Door::new(identity);
        let (sender, links) = sync_channel(MAX_LINKS);
        let builder = network.builder().secret_key(identity.host.clone());
        let inner = door.clone();
        let worker = Worker::start(async move |mut stopped| {
            let endpoint = match builder.alpns(vec![PROTOCOL.to_vec()]).bind().await {
                Ok(endpoint) => endpoint,
                Err(e) => return eprintln!("internet: {e}"),
            };
            tokio::select! {
                () = welcome(&endpoint, &inner, &sender) => {}
                _ = &mut stopped => {}
            }
            endpoint.close().await;
        })?;
        Ok(Self {
            door,
            links,
            _worker: worker,
        })
    }

    pub fn door(&self) -> Door {
        self.door.clone()
    }
}

impl Listener for InternetListener {
    fn accept(&mut self) -> io::Result<Option<Box<dyn Link>>> {
        match self.links.try_recv() {
            Ok(link) => Ok(Some(Box::new(link))),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(io::Error::other("no way to the internet")),
        }
    }
}

async fn welcome(endpoint: &Endpoint, door: &Door, links: &SyncSender<InternetLink>) {
    let online = async {
        endpoint.online().await;
        door.0.is_online.store(true, Ordering::Relaxed);
        std::future::pending::<()>().await;
    };
    let places = Arc::new(Semaphore::new(MAX_LINKS));
    let guests = async {
        while let Some(incoming) = endpoint.accept().await {
            let Ok(place) = Arc::clone(&places).try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let (door, links) = (door.clone(), links.clone());
            tokio::spawn(async move {
                let _place = place;
                if let Some(connection) = let_in(incoming, &door).await {
                    let (link, sender) = InternetLink::new(Some(door), None);
                    let _ = link.connection.set(connection.clone());
                    if links.try_send(link).is_ok() {
                        pass_on(&connection, &sender).await;
                    }
                }
            });
        }
    };
    tokio::select! {
        () = online => {}
        () = guests => {}
    }
}

/// Checks the pass, which the guest sends first.
async fn let_in(incoming: Incoming, door: &Door) -> Option<Connection> {
    let connection = timeout(CONNECT_TIMEOUT, incoming).await.ok()?.ok()?;
    let read = async {
        let mut stream = connection.accept_uni().await.ok()?;
        stream.read_to_end(size_of::<Pass>()).await.ok()
    };
    let pass = timeout(PASS_TIMEOUT, read).await.ok().flatten();
    let checked = door.check(&pass.unwrap_or_default(), connection.remote_id());
    if let Err(reason) = checked {
        connection.close(reason.into(), b"");
        // The reason only arrives while the connection is kept.
        connection.closed().await;
        return None;
    }
    Some(connection)
}

/// Hands packets to the game until the connection ends.
async fn pass_on(connection: &Connection, packets: &SyncSender<io::Result<Vec<u8>>>) {
    loop {
        match connection.read_datagram().await {
            // If the game does not keep up, losing packets is the best to do.
            Ok(packet) => drop(packets.try_send(Ok(packet.to_vec()))),
            Err(e) => {
                let _ = packets.try_send(Err(explain(&e)));
                return;
            }
        }
    }
}

fn explain(e: &ConnectionError) -> io::Error {
    let reason = match e {
        ConnectionError::ApplicationClosed(close) => u32::try_from(close.error_code.into_inner()),
        ConnectionError::TimedOut => return io::ErrorKind::TimedOut.into(),
        _ => return io::Error::other(format!("the connection broke: {e}")),
    };
    io::Error::other(match reason {
        Ok(WRONG_PASS) => "this invitation is no longer valid",
        Ok(REMOVED) => "the host has removed you",
        _ => "the game is over",
    })
}

/// A connection to one other player.
pub struct InternetLink {
    /// Empty until the connection stands.
    connection: Arc<OnceLock<Connection>>,
    packets: Packets,
    /// Where the player came in, if this is the host's end.
    door: Option<Door>,
    /// Only a guest has one of its own. It has to go last.
    worker: Option<Worker>,
}

impl InternetLink {
    fn new(door: Option<Door>, worker: Option<Worker>) -> (Self, SyncSender<io::Result<Vec<u8>>>) {
        let (sender, packets) = sync_channel(MAX_WAITING);
        let link = Self {
            connection: Arc::default(),
            packets,
            door,
            worker,
        };
        (link, sender)
    }

    /// Returns at once. Packets are lost until the connection stands.
    pub fn connect(
        invitation: Invitation,
        identity: &Identity,
        network: &Network,
    ) -> io::Result<Self> {
        let builder = network.builder().secret_key(identity.guest.clone());
        let (mut link, sender) = Self::new(None, None);
        let place = Arc::clone(&link.connection);
        link.worker = Some(Worker::start(async move |mut stopped| {
            let endpoint = match builder.bind().await {
                Ok(endpoint) => endpoint,
                Err(e) => return drop(sender.try_send(Err(io::Error::other(e.to_string())))),
            };
            let play = async {
                match enter(&endpoint, invitation).await {
                    Some(connection) => {
                        let _ = place.set(connection.clone());
                        pass_on(&connection, &sender).await;
                    }
                    None => {
                        let text = "the host cannot be reached. Is the game still running there?";
                        let _ = sender.try_send(Err(io::Error::other(text)));
                    }
                }
            };
            tokio::select! {
                () = play => {}
                _ = &mut stopped => {}
            }
            endpoint.close().await;
        })?);
        Ok(link)
    }
}

async fn enter(endpoint: &Endpoint, invitation: Invitation) -> Option<Connection> {
    let connect = async {
        let connection = endpoint.connect(invitation.host, PROTOCOL).await.ok()?;
        let mut stream = connection.open_uni().await.ok()?;
        stream.write_all(&invitation.pass).await.ok()?;
        stream.finish().ok()?;
        Some(connection)
    };
    timeout(CONNECT_TIMEOUT, connect).await.ok().flatten()
}

impl Link for InternetLink {
    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        let Some(connection) = self.connection.get() else {
            return Ok(());
        };
        match connection.send_datagram(packet.to_vec().into()) {
            // `receive` tells why.
            Ok(()) | Err(SendDatagramError::ConnectionLost(_)) => Ok(()),
            Err(e) => Err(io::Error::other(e.to_string())),
        }
    }

    fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        match self.packets.try_recv() {
            Ok(packet) => packet.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn is_relayed(&self) -> bool {
        let connection = self.connection.get();
        connection.is_some_and(|c| c.paths().iter().any(|p| p.is_selected() && p.is_relay()))
    }

    fn block(&mut self) {
        if let (Some(connection), Some(door)) = (self.connection.get(), &self.door) {
            lock(&door.0.removed).insert(connection.remote_id());
            connection.close(REMOVED.into(), b"");
        }
    }
}

impl Drop for InternetLink {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.get() {
            connection.close(OVER.into(), b"");
        }
    }
}
