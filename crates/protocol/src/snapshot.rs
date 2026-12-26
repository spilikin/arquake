use std::collections::VecDeque;

use pmove::Vec3;

use crate::wire::{Malformed, Result, Wire};
use crate::{Effect, PlayerView, Totals};

/// Snapshots kept to compute differences from.
const HISTORY: usize = 64;

/// What a client needs to draw an entity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntityState {
    /// Stays the same while the entity exists. 0 for decoration, which never
    /// changes.
    pub number: usize,
    /// See [`crate::Level::models`].
    pub model: usize,
    pub origin: Vec3,
    pub angles: Vec3,
    pub frame: usize,
    pub skin: usize,
    /// Glowing and the like, see [`effects`].
    pub effects: u32,
    /// Player whose colors the entity wears, 0 for none.
    pub colors: usize,
    /// Walks in steps ten times per second, so clients should smooth it.
    pub steps: bool,
    /// Other players bump into it.
    pub is_solid: bool,
    /// From 0 to 255, which cannot be seen at all.
    pub transparency: u8,
}

/// Bits of [`EntityState::effects`].
pub mod effects {
    pub const BRIGHT_FIELD: u32 = 1;
    pub const MUZZLE_FLASH: u32 = 2;
    pub const BRIGHT_LIGHT: u32 = 4;
    pub const DIM_LIGHT: u32 = 8;
    pub const QUAD_LIGHT: u32 = 16;
    pub const PENTAGRAM_LIGHT: u32 = 32;
}

/// Degrees in the steps of the original protocol.
fn to_steps(degrees: f32) -> u16 {
    (degrees * (65536.0 / 360.0)).round() as i64 as u16
}

fn to_degrees(steps: u16) -> f32 {
    f32::from(steps) * (360.0 / 65536.0)
}

/// Lists each field with its bit once, for writing and for reading.
macro_rules! fields {
    ($each:ident) => {
        $each!(0, model);
        $each!(1, origin.0[0]);
        $each!(2, origin.0[1]);
        $each!(3, origin.0[2]);
        $each!(7, frame);
        $each!(8, skin);
        $each!(9, effects);
        $each!(10, colors);
        $each!(11, steps);
        $each!(12, is_solid);
        $each!(13, transparency);
    };
}
const FIRST_ANGLE: usize = 4;

impl EntityState {
    fn put_difference(&self, base: &Self, out: &mut Vec<u8>) {
        let mut changed = 0u32;
        let mut values = Vec::new();
        macro_rules! compare {
            ($bit:literal, $($field:tt)+) => {
                if self.$($field)+ != base.$($field)+ {
                    changed |= 1 << $bit;
                    self.$($field)+.put(&mut values);
                }
            };
        }
        for i in 0..3 {
            let steps = to_steps(self.angles[i]);
            if steps != to_steps(base.angles[i]) {
                changed |= 1 << (FIRST_ANGLE + i);
                steps.put(&mut values);
            }
        }
        fields!(compare);
        changed.put(out);
        out.extend(values);
    }

    fn get_difference(&mut self, data: &mut &[u8]) -> Result<()> {
        let changed = u32::get(data)?;
        macro_rules! read {
            ($bit:literal, $($field:tt)+) => {
                if changed & (1 << $bit) != 0 {
                    self.$($field)+ = Wire::get(data)?;
                }
            };
        }
        for i in 0..3 {
            if changed & (1 << (FIRST_ANGLE + i)) != 0 {
                self.angles[i] = to_degrees(u16::get(data)?);
            }
        }
        fields!(read);
        if self.origin.0.iter().all(|v| v.is_finite()) {
            Ok(())
        } else {
            Err(Malformed)
        }
    }
}

impl Wire for EntityState {
    fn put(&self, out: &mut Vec<u8>) {
        self.number.put(out);
        self.put_difference(&Self::default(), out);
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        let mut state = Self {
            number: usize::get(data)?,
            ..Self::default()
        };
        state.get_difference(data)?;
        Ok(state)
    }
}

/// The state of the game as one player sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Counts up from 1.
    pub number: u32,
    pub level: u32,
    pub time: f64,
    /// The last command that is part of this state.
    pub command: u32,
    pub player: PlayerView,
    pub totals: Totals,
    /// In the order of their numbers.
    pub entities: Vec<EntityState>,
    /// What happened since the last snapshot.
    pub effects: Vec<Effect>,
}

/// Snapshots that later ones can refer to. Only differences travel.
#[derive(Default)]
pub struct History(VecDeque<(u32, Vec<EntityState>)>);

impl History {
    fn entities(&self, number: u32) -> Option<&[EntityState]> {
        let mut known = self.0.iter();
        let (_, entities) = known.find(|(n, _)| *n == number)?;
        Some(entities)
    }

    fn remember(&mut self, number: u32, entities: Vec<EntityState>) {
        if self.0.len() >= HISTORY {
            self.0.pop_front();
        }
        self.0.push_back((number, entities));
    }

    /// Writes a snapshot as the difference to `base`, the last one that the
    /// other side has confirmed.
    pub fn write(&mut self, snapshot: Snapshot, base: u32) -> Vec<u8> {
        let known = self.entities(base);
        let base = if known.is_some() { base } else { 0 };
        let known = known.unwrap_or(&[]);

        let mut out = Vec::new();
        snapshot.number.put(&mut out);
        snapshot.level.put(&mut out);
        base.put(&mut out);
        snapshot.time.put(&mut out);
        snapshot.command.put(&mut out);
        snapshot.player.put(&mut out);
        snapshot.totals.put(&mut out);
        snapshot.effects.put(&mut out);

        // Both lists are in order, so one walk finds all differences. Zero
        // ends the list, because no entity in it has that number.
        let mut known = known.iter().peekable();
        let blank = EntityState::default();
        for state in &snapshot.entities {
            while let Some(gone) = known.next_if(|k| k.number < state.number) {
                gone.number.put(&mut out);
                false.put(&mut out);
            }
            let before = known.next_if(|k| k.number == state.number);
            if before != Some(state) {
                state.number.put(&mut out);
                true.put(&mut out);
                state.put_difference(before.unwrap_or(&blank), &mut out);
            }
        }
        for gone in known {
            gone.number.put(&mut out);
            false.put(&mut out);
        }
        0usize.put(&mut out);
        self.remember(snapshot.number, snapshot.entities);
        out
    }

    /// Reads what [`History::write`] wrote on the other side. Returns `None`
    /// if the snapshot is of no use, because it is old or its base is unknown.
    pub fn read(&mut self, mut bytes: &[u8]) -> Result<Option<Snapshot>> {
        let data = &mut bytes;
        let number = u32::get(data)?;
        let level = u32::get(data)?;
        let base = u32::get(data)?;
        if self.0.back().is_some_and(|(newest, _)| *newest >= number) {
            return Ok(None);
        }
        let mut entities = match (base, self.entities(base)) {
            (0, _) => Vec::new(),
            (_, Some(known)) => known.to_vec(),
            (_, None) => return Ok(None),
        };
        let time = f64::get(data)?;
        if !time.is_finite() {
            return Err(Malformed);
        }
        let command = u32::get(data)?;
        let player = PlayerView::get(data)?;
        let totals = Totals::get(data)?;
        let effects = Vec::<Effect>::get(data)?;

        loop {
            let number = usize::get(data)?;
            if number == 0 {
                break;
            }
            let exists = bool::get(data)?;
            let place = entities.binary_search_by_key(&number, |e| e.number);
            match (place, exists) {
                (Ok(i), true) => entities[i].get_difference(data)?,
                (Err(i), true) => {
                    let mut state = EntityState {
                        number,
                        ..EntityState::default()
                    };
                    state.get_difference(data)?;
                    entities.insert(i, state);
                }
                (Ok(i), false) => {
                    entities.remove(i);
                }
                (Err(_), false) => return Err(Malformed),
            }
        }
        self.remember(number, entities.clone());
        Ok(Some(Snapshot {
            number,
            level,
            time,
            command,
            player,
            totals,
            entities,
            effects,
        }))
    }
}
