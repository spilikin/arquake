//! Plain UDP, for playing in the same network.
//!
//! Nothing is encrypted. Every packet carries a number that only the two sides
//! know, so that others cannot send packets in a player's name without seeing
//! the traffic.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use crate::{Link, Listener, MAX_PACKET};

pub const DEFAULT_PORT: u16 = 27500;

/// Sent by who wants to join, padded so that the answer is not longer. With
/// that, nobody can use the server to flood others.
const KNOCK: u8 = 1;
/// The answer, with the number to use from now on.
const TOKEN: u8 = 2;
const DATA: u8 = 3;
const HEADER: usize = 9;
const KNOCK_INTERVAL: Duration = Duration::from_millis(250);
const KNOCK_TIMEOUT: Duration = Duration::from_secs(5);
/// Packets that one player may have waiting.
const MAX_WAITING: usize = 256;
const MAX_LINKS: usize = 64;

fn packet(kind: u8, token: u64, data: &[u8]) -> Vec<u8> {
    let mut packet = vec![kind];
    packet.extend(token.to_le_bytes());
    packet.extend(data);
    packet
}

fn parse(packet: &[u8]) -> Option<(u8, u64, &[u8])> {
    let (header, data) = packet.split_first_chunk::<HEADER>()?;
    let token = u64::from_le_bytes(header[1..].try_into().ok()?);
    Some((header[0], token, data))
}

/// Reads one packet. Errors that only concern another packet, such as a
/// computer that cannot be reached, do not end anything.
fn receive_from(socket: &UdpSocket) -> io::Result<Option<(Vec<u8>, SocketAddr)>> {
    let mut buffer = [0; HEADER + MAX_PACKET];
    loop {
        match socket.recv_from(&mut buffer) {
            Ok((len, from)) => return Ok(Some((buffer[..len].to_vec(), from))),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
    }
}

fn send_to(socket: &UdpSocket, packet: &[u8], to: SocketAddr) -> io::Result<()> {
    use ErrorKind::*;
    match socket.send_to(packet, to) {
        // Losing a packet is always possible.
        Err(e)
            if matches!(
                e.kind(),
                WouldBlock
                    | ConnectionRefused
                    | ConnectionReset
                    | HostUnreachable
                    | NetworkUnreachable
            ) =>
        {
            Ok(())
        }
        result => result.map(drop),
    }
}

/// The side that joins.
pub struct UdpLink {
    socket: UdpSocket,
    server: SocketAddr,
    /// Unknown until the server has answered.
    token: Option<u64>,
    started: Instant,
    last_knock: Option<Instant>,
}

impl UdpLink {
    /// `address` is a name or number, with a port if it is not the usual one.
    pub fn connect(address: &str) -> io::Result<Self> {
        let resolved = address
            .to_socket_addrs()
            .or_else(|_| (address, DEFAULT_PORT).to_socket_addrs())?;
        let server = resolved
            .into_iter()
            .next()
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "unknown address"))?;
        let any: SocketAddr = if server.is_ipv4() {
            ([0; 4], 0).into()
        } else {
            ([0; 16], 0).into()
        };
        let socket = UdpSocket::bind(any)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            server,
            token: None,
            started: Instant::now(),
            last_knock: None,
        })
    }

    fn knock(&mut self) -> io::Result<()> {
        if self.started.elapsed() > KNOCK_TIMEOUT {
            return Err(io::Error::new(ErrorKind::TimedOut, "nobody answers"));
        }
        if self.last_knock.is_none_or(|t| t.elapsed() > KNOCK_INTERVAL) {
            self.last_knock = Some(Instant::now());
            send_to(&self.socket, &packet(KNOCK, 0, &[0; 8]), self.server)?;
        }
        Ok(())
    }
}

impl Link for UdpLink {
    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        match self.token {
            Some(token) => send_to(&self.socket, &packet(DATA, token, data), self.server),
            // The channel sends again what matters.
            None => self.knock(),
        }
    }

    fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        while let Some((packet, from)) = receive_from(&self.socket)? {
            if from != self.server {
                continue;
            }
            match (parse(&packet), self.token) {
                (Some((TOKEN, token, _)), None) => self.token = Some(token),
                (Some((DATA, token, data)), Some(own)) if token == own => {
                    return Ok(Some(data.to_vec()));
                }
                _ => {}
            }
        }
        if self.token.is_none() {
            self.knock()?;
        }
        Ok(None)
    }
}

type Inbox = RefCell<VecDeque<Vec<u8>>>;

/// The side that others join.
pub struct UdpListener {
    shared: Rc<Shared>,
}

struct Shared {
    socket: UdpSocket,
    secret: RandomState,
    links: RefCell<HashMap<SocketAddr, Weak<Inbox>>>,
    new: RefCell<VecDeque<PeerLink>>,
}

struct PeerLink {
    shared: Rc<Shared>,
    address: SocketAddr,
    token: u64,
    inbox: Rc<Inbox>,
}

impl UdpListener {
    pub fn bind(address: impl ToSocketAddrs) -> io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        let shared = Shared {
            socket,
            secret: RandomState::new(),
            links: RefCell::default(),
            new: RefCell::default(),
        };
        Ok(Self {
            shared: Rc::new(shared),
        })
    }

    pub fn address(&self) -> io::Result<SocketAddr> {
        self.shared.socket.local_addr()
    }
}

impl Shared {
    /// Passes all packets on to the links they belong to.
    fn sort(self: &Rc<Self>) -> io::Result<()> {
        while let Some((packet, from)) = receive_from(&self.socket)? {
            // Can be computed again, so strangers use up no memory.
            let token = self.secret.hash_one(from);
            match parse(&packet) {
                Some((KNOCK, _, padding)) if padding.len() >= 8 => {
                    send_to(&self.socket, &self::packet(TOKEN, token, &[]), from)?;
                }
                Some((DATA, given, data)) if given == token => self.deliver(from, token, data),
                _ => {}
            }
        }
        Ok(())
    }

    fn deliver(self: &Rc<Self>, from: SocketAddr, token: u64, data: &[u8]) {
        let mut links = self.links.borrow_mut();
        let inbox = match links.get(&from).and_then(Weak::upgrade) {
            Some(inbox) => inbox,
            None => {
                links.retain(|_, inbox| inbox.strong_count() > 0);
                if links.len() >= MAX_LINKS {
                    return;
                }
                let inbox = Rc::new(Inbox::default());
                links.insert(from, Rc::downgrade(&inbox));
                self.new.borrow_mut().push_back(PeerLink {
                    shared: Rc::clone(self),
                    address: from,
                    token,
                    inbox: Rc::clone(&inbox),
                });
                inbox
            }
        };
        let mut inbox = inbox.borrow_mut();
        if inbox.len() < MAX_WAITING {
            inbox.push_back(data.to_vec());
        }
    }
}

impl Listener for UdpListener {
    fn accept(&mut self) -> io::Result<Option<Box<dyn Link>>> {
        self.shared.sort()?;
        let link = self.shared.new.borrow_mut().pop_front();
        Ok(link.map(|link| Box::new(link) as Box<dyn Link>))
    }
}

impl Link for PeerLink {
    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        let packet = packet(DATA, self.token, data);
        send_to(&self.shared.socket, &packet, self.address)
    }

    fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        self.shared.sort()?;
        Ok(self.inbox.borrow_mut().pop_front())
    }
}
