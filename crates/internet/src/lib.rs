//! Plays over the internet with [iroh](https://docs.rs/iroh).
//!
//! Whoever hosts has a lasting key. An [`Invitation`] names it, together with a
//! pass that can be renewed. iroh finds the way from there: it asks a directory
//! for the relay server of the host, connects through it and then looks for a
//! direct path. If the networks do not allow one, the relay passes everything
//! on. It cannot read what it carries.
//!
//! iroh needs an async runtime, the game has none. So each side runs in a
//! thread of its own and hands over packets through queues.

mod identity;
mod link;
mod worker;

pub use identity::{Identity, Invitation};
pub use link::{Door, InternetLink, InternetListener};

use std::sync::Arc;

use iroh::endpoint::{Builder, QuicTransportConfig, presets};
use iroh::{Endpoint, RelayMode, RelayUrl};

/// How to reach the servers that help to connect.
#[derive(Clone)]
pub struct Network(Arc<dyn Fn() -> Builder + Send + Sync>);

impl Network {
    /// The public servers of the makers of iroh, or a relay of one's own.
    pub fn new(relay: Option<&str>) -> Result<Self, String> {
        let relay = relay
            .map(|url| url.parse::<RelayUrl>())
            .transpose()
            .map_err(|_| "the address of the relay makes no sense")?;
        Ok(Self::custom(move || {
            let builder = Endpoint::builder(presets::N0);
            match &relay {
                Some(url) => builder.relay_mode(RelayMode::custom([url.clone()])),
                None => builder,
            }
        }))
    }

    /// Asks nobody for help, so nobody finds this computer. For tests.
    pub fn isolated() -> Self {
        Self::custom(|| Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled))
    }

    pub fn custom(builder: impl Fn() -> Builder + Send + Sync + 'static) -> Self {
        Self(Arc::new(builder))
    }

    fn builder(&self) -> Builder {
        let transport = QuicTransportConfig::builder()
            .keep_alive_interval(link::KEEP_ALIVE)
            .max_idle_timeout(link::SILENCE.try_into().ok())
            // On a bad line, new positions are worth more than old ones.
            .datagram_send_buffer_size(32 * protocol::MAX_PACKET)
            .build();
        (self.0)().transport_config(transport)
    }
}
