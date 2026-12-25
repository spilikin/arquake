//! The only place that knows how players reach each other.
//!
//! A new way to connect needs a [`Link`] for each connection and a
//! [`Listener`] for whoever hosts, and has to be added here.

use std::io;
use std::net::Ipv4Addr;

use internet::{Door, Identity, InternetLink, InternetListener, Invitation, Network};
use protocol::udp::{DEFAULT_PORT, UdpLink, UdpListener};
use protocol::{Link, Listener};

pub struct Transport {
    pub identity: Identity,
    network: Network,
    /// For the local network.
    port: u16,
}

/// Every way in which others can join.
pub struct Entrance {
    pub listeners: Vec<Box<dyn Listener>>,
    /// The way in over the internet.
    pub door: Option<Door>,
}

impl Transport {
    /// `relay` replaces the public relay servers.
    pub fn new(identity: Identity, relay: Option<&str>, port: Option<u16>) -> Result<Self, String> {
        Ok(Self {
            identity,
            network: Network::new(relay)?,
            port: port.unwrap_or(DEFAULT_PORT),
        })
    }

    #[cfg(test)]
    pub fn isolated() -> Self {
        Self {
            identity: Identity::generate(),
            network: Network::isolated(),
            port: 0,
        }
    }

    /// Takes an invitation or an address in the local network.
    pub fn connect(&self, address: &str) -> io::Result<Box<dyn Link>> {
        Ok(match Invitation::find(address) {
            Some(invitation) => Box::new(InternetLink::connect(
                invitation,
                &self.identity,
                &self.network,
            )?),
            None => Box::new(UdpLink::connect(address)?),
        })
    }

    pub fn listen(&self, is_on_internet: bool) -> io::Result<Entrance> {
        let port = self.port;
        let udp = UdpListener::bind((Ipv4Addr::UNSPECIFIED, port))
            .map_err(|e| io::Error::new(e.kind(), format!("port {port}: {e}")))?;
        let mut listeners: Vec<Box<dyn Listener>> = vec![Box::new(udp)];
        let mut door = None;
        if is_on_internet {
            let internet = InternetListener::open(&self.identity, &self.network)?;
            door = Some(internet.door());
            listeners.push(Box::new(internet));
        }
        Ok(Entrance { listeners, door })
    }
}
