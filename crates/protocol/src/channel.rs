use std::collections::{BTreeMap, VecDeque};

use crate::wire::{Malformed, Result, Wire, take};
use crate::{Link, MAX_PACKET};

/// Data in one piece of a message, so that two pieces and the headers fit into
/// a packet.
const PIECE: usize = 520;
/// Pieces that may be on the way at once.
const WINDOW: u32 = 48;
/// Longest message that others can make us put together.
const MAX_MESSAGE: usize = 1 << 20;
/// Something has to arrive this often, or the other side is gone.
const TIMEOUT: f64 = 15.0;
const KEEP_ALIVE: f64 = 0.25;
const FIRST_ROUND_TRIP: f64 = 0.2;

const RELIABLE: u8 = 1;
const UNRELIABLE: u8 = 2;

#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    /// Arrives for certain and in order.
    Reliable(Vec<u8>),
    /// The latest one. Others may have been lost.
    Unreliable(Vec<u8>),
}

/// Sends messages through a [`Link`] and puts them together again.
pub struct Channel {
    /// Number of the next packet.
    sequence: u32,
    sent_at: BTreeMap<u32, f64>,
    last_sent: f64,
    /// Newest packet from the other side.
    seen: u32,
    has_to_answer: bool,
    last_received: f64,
    round_trip: f64,

    /// Pieces that are not confirmed yet. The first has number `confirmed`.
    outgoing: VecDeque<Piece>,
    confirmed: u32,
    /// Number of the next piece needed.
    wanted: u32,
    early: BTreeMap<u32, (bool, Vec<u8>)>,
    reliable: Vec<u8>,

    next_unreliable: u32,
    unreliable: Assembly,
}

struct Piece {
    is_last: bool,
    data: Vec<u8>,
    sent_at: Option<f64>,
}

/// An unreliable message of which some pieces have arrived.
#[derive(Default)]
struct Assembly {
    number: u32,
    pieces: Vec<Option<Vec<u8>>>,
}

impl Channel {
    pub fn new(now: f64) -> Self {
        Self {
            sequence: 1,
            sent_at: BTreeMap::new(),
            last_sent: now - KEEP_ALIVE,
            seen: 0,
            has_to_answer: false,
            last_received: now,
            round_trip: FIRST_ROUND_TRIP,
            outgoing: VecDeque::new(),
            confirmed: 0,
            wanted: 0,
            early: BTreeMap::new(),
            reliable: Vec::new(),
            next_unreliable: 1,
            unreliable: Assembly::default(),
        }
    }

    /// Seconds until an answer arrives.
    pub fn round_trip(&self) -> f64 {
        self.round_trip
    }

    pub fn has_timed_out(&self, now: f64) -> bool {
        now - self.last_received > TIMEOUT
    }

    /// Queues a message that must arrive. The next `transmit` sends it.
    pub fn send_reliable(&mut self, message: &[u8]) {
        // An empty message is one empty piece.
        let count = message.len().div_ceil(PIECE).max(1);
        for i in 0..count {
            let end = message.len().min((i + 1) * PIECE);
            self.outgoing.push_back(Piece {
                is_last: i + 1 == count,
                data: message[i * PIECE..end].to_vec(),
                sent_at: None,
            });
        }
    }

    /// Sends what is due, with an optional message that may get lost.
    pub fn transmit(
        &mut self,
        link: &mut dyn Link,
        unreliable: Option<&[u8]>,
        now: f64,
    ) -> std::io::Result<()> {
        let mut parts: VecDeque<Vec<u8>> = VecDeque::new();
        if let Some(message) = unreliable {
            let number = self.next_unreliable;
            self.next_unreliable += 1;
            let count = message.len().div_ceil(PIECE).max(1);
            for i in 0..count {
                let mut part = vec![UNRELIABLE];
                number.put(&mut part);
                i.put(&mut part);
                count.put(&mut part);
                let end = message.len().min((i + 1) * PIECE);
                message[i * PIECE..end].to_vec().put(&mut part);
                parts.push_back(part);
            }
        }
        let patience = self.round_trip * 1.5 + 0.03;
        for (i, piece) in self.outgoing.iter_mut().take(WINDOW as usize).enumerate() {
            if piece.sent_at.is_some_and(|sent| now - sent < patience) {
                continue;
            }
            piece.sent_at = Some(now);
            let mut part = vec![RELIABLE];
            (self.confirmed + i as u32).put(&mut part);
            piece.is_last.put(&mut part);
            piece.data.put(&mut part);
            parts.push_back(part);
        }

        let idle = now - self.last_sent < KEEP_ALIVE;
        if parts.is_empty() && !self.has_to_answer && idle {
            return Ok(());
        }
        loop {
            let mut packet = Vec::with_capacity(MAX_PACKET);
            self.sequence.put(&mut packet);
            self.seen.put(&mut packet);
            self.wanted.put(&mut packet);
            while let Some(part) = parts.pop_front_if(|p| packet.len() + p.len() <= MAX_PACKET) {
                packet.extend(part);
            }
            link.send(&packet)?;
            self.sent_at.insert(self.sequence, now);
            self.sequence += 1;
            self.last_sent = now;
            if parts.is_empty() {
                break;
            }
        }
        while self.sent_at.len() > 256 {
            self.sent_at.pop_first();
        }
        self.has_to_answer = false;
        Ok(())
    }

    /// Takes in a packet and returns the messages that it completes.
    pub fn receive(&mut self, mut packet: &[u8], now: f64) -> Result<Vec<Received>> {
        let data = &mut packet;
        let sequence = u32::get(data)?;
        let answered = u32::get(data)?;
        let confirmed = u32::get(data)?;
        self.last_received = now;
        self.seen = self.seen.max(sequence);
        if let Some(sent) = self.sent_at.remove(&answered) {
            self.round_trip += (now - sent - self.round_trip) * 0.1;
            self.sent_at = self.sent_at.split_off(&answered);
        }
        while self.confirmed < confirmed && !self.outgoing.is_empty() {
            self.outgoing.pop_front();
            self.confirmed += 1;
        }

        let mut received = Vec::new();
        while !data.is_empty() {
            match u8::get(data)? {
                RELIABLE => {
                    let number = u32::get(data)?;
                    let is_last = bool::get(data)?;
                    let len = usize::get(data)?;
                    let piece = take(data, len)?;
                    self.has_to_answer = true;
                    if (self.wanted..self.wanted + WINDOW).contains(&number) {
                        self.early.insert(number, (is_last, piece.to_vec()));
                    }
                }
                UNRELIABLE => {
                    let [number, i, count] = <[u32; 3]>::get(data)?;
                    let len = usize::get(data)?;
                    let piece = take(data, len)?.to_vec();
                    received.extend(self.unreliable.add(number, i, count, piece)?);
                }
                _ => return Err(Malformed),
            }
        }
        while let Some((is_last, piece)) = self.early.remove(&self.wanted) {
            self.wanted += 1;
            self.reliable.extend(piece);
            if self.reliable.len() > MAX_MESSAGE {
                return Err(Malformed);
            }
            if is_last {
                received.push(Received::Reliable(std::mem::take(&mut self.reliable)));
            }
        }
        // Reliable messages first: snapshots can refer to what they announce.
        received.sort_by_key(|message| matches!(message, Received::Unreliable(_)));
        Ok(received)
    }
}

impl Assembly {
    fn add(&mut self, number: u32, i: u32, count: u32, piece: Vec<u8>) -> Result<Option<Received>> {
        let (i, count) = (i as usize, count as usize);
        if i >= count || count > MAX_MESSAGE / PIECE {
            return Err(Malformed);
        }
        if number > self.number {
            self.number = number;
            self.pieces = vec![None; count];
        } else if number < self.number || self.pieces.len() != count {
            return Ok(None);
        }
        self.pieces[i] = Some(piece);
        if self.pieces.iter().any(Option::is_none) {
            return Ok(None);
        }
        // Emptied, so that a repeated piece does not deliver it again.
        let pieces = std::mem::take(&mut self.pieces);
        let message = pieces.into_iter().flatten().flatten().collect();
        Ok(Some(Received::Unreliable(message)))
    }
}
