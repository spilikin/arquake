use std::io;

/// Largest packet that every link has to carry. Bigger ones get split up by
/// networks on the way, or do not arrive at all.
pub const MAX_PACKET: usize = 1200;

/// A way to reach one other computer.
///
/// To support a new network technology, implement this and [`Listener`].
/// Requirements are low on purpose: packets of up to [`MAX_PACKET`] bytes that
/// arrive whole or not at all. They may get lost, arrive twice or in another
/// order. Encryption, and knowing who is at the other end, is up to the link.
///
/// Both functions return at once. Implementations that need threads or an async
/// runtime can pass packets through queues.
pub trait Link {
    fn send(&mut self, packet: &[u8]) -> io::Result<()>;

    /// The next packet that has arrived. An error means that the link is gone
    /// for good.
    fn receive(&mut self) -> io::Result<Option<Vec<u8>>>;

    /// Whether packets stay on this computer and always arrive.
    fn is_local(&self) -> bool {
        false
    }
}

/// Waits for others who want to join.
pub trait Listener {
    fn accept(&mut self) -> io::Result<Option<Box<dyn Link>>>;
}

impl Link for Box<dyn Link> {
    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        (**self).send(packet)
    }

    fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        (**self).receive()
    }

    fn is_local(&self) -> bool {
        (**self).is_local()
    }
}
