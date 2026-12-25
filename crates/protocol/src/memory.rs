//! Links between two parts of the same program.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::rc::{Rc, Weak};

use crate::Link;

type Queue = RefCell<VecDeque<Vec<u8>>>;

pub struct MemoryLink {
    incoming: Rc<Queue>,
    outgoing: Weak<Queue>,
}

/// Two ends of a link that loses nothing.
pub fn pair() -> (MemoryLink, MemoryLink) {
    let (a, b) = (Rc::new(Queue::default()), Rc::new(Queue::default()));
    let first = MemoryLink {
        outgoing: Rc::downgrade(&b),
        incoming: Rc::clone(&a),
    };
    let second = MemoryLink {
        outgoing: Rc::downgrade(&a),
        incoming: b,
    };
    (first, second)
}

impl Link for MemoryLink {
    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        let queue = self.outgoing.upgrade().ok_or(io::ErrorKind::BrokenPipe)?;
        queue.borrow_mut().push_back(packet.to_vec());
        Ok(())
    }

    fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        let packet = self.incoming.borrow_mut().pop_front();
        if packet.is_none() && self.outgoing.strong_count() == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(packet)
    }

    fn is_local(&self) -> bool {
        true
    }
}

/// Makes a good link bad, to test how the game copes.
pub struct BadLink<L> {
    link: L,
    /// Chance of losing a packet, from 0 to 1.
    loss: f64,
    /// Calls of `receive` returning nothing that a packet waits through.
    delay: u64,
    now: u64,
    random: u64,
    waiting: Vec<(u64, Vec<u8>)>,
}

impl<L: Link> BadLink<L> {
    pub fn new(link: L, loss: f64, delay: u64, seed: u64) -> Self {
        Self {
            link,
            loss,
            delay,
            now: 0,
            random: seed | 1,
            waiting: Vec::new(),
        }
    }

    fn random(&mut self) -> f64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random >> 11) as f64 / (1u64 << 53) as f64
    }
}

impl<L: Link> Link for BadLink<L> {
    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        if self.random() < self.loss {
            return Ok(());
        }
        self.link.send(packet)
    }

    fn receive(&mut self) -> io::Result<Option<Vec<u8>>> {
        while let Some(packet) = self.link.receive()? {
            // Half as much again of the delay at random changes the order.
            let extra = (self.random() * self.delay as f64 * 0.5) as u64;
            if self.random() < self.loss {
                self.waiting.push((self.now, packet.clone()));
            }
            self.waiting.push((self.now + self.delay + extra, packet));
        }
        match self.waiting.iter().position(|(due, _)| *due <= self.now) {
            Some(i) => Ok(Some(self.waiting.remove(i).1)),
            None => {
                self.now += 1;
                Ok(None)
            }
        }
    }
}
