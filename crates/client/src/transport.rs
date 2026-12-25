//! The only place that knows how players reach each other.
//!
//! A new way to connect needs a [`Link`] for each connection and a
//! [`Listener`] for whoever hosts, and has to be added here.

use std::io;
use std::net::Ipv4Addr;

use protocol::udp::{DEFAULT_PORT, UdpLink, UdpListener};
use protocol::{Link, Listener};

pub fn connect(address: &str) -> io::Result<Box<dyn Link>> {
    Ok(Box::new(UdpLink::connect(address)?))
}

/// Every way in which others can join.
pub fn listen(port: Option<u16>) -> io::Result<Vec<Box<dyn Listener>>> {
    let port = port.unwrap_or(DEFAULT_PORT);
    let udp = UdpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .map_err(|e| io::Error::new(e.kind(), format!("port {port}: {e}")))?;
    Ok(vec![Box::new(udp)])
}
