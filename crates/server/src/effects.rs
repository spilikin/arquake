//! Messages that the program writes value by value, in the format of the
//! original network protocols.

use pmove::Vec3;
use protocol::{Beam, Effect, Event, Impact};

use crate::{Dialect, Ent, Server};

/// Destinations.
const ONE_PLAYER: i32 = 1;

/// Kinds of messages.
const STATISTIC: i32 = 3;
const TEMPORARY_ENTITY: i32 = 23;
const CENTER: i32 = 26;
const INTERMISSION: i32 = 30;
const FINALE: i32 = 31;
const TRACK: i32 = 32;
/// A small kick in QuakeWorld, a scene between levels in Quake.
const SMALL_KICK_OR_CUTSCENE: i32 = 34;
const BIG_KICK: i32 = 35;
const MUZZLE_FLASH: i32 = 39;
const ACHIEVEMENT: i32 = 52;

#[derive(Clone, Debug)]
enum Value {
    Number(f32),
    Text(String),
}

/// A message that is being written.
#[derive(Default)]
pub(crate) struct Message {
    destination: i32,
    values: Vec<Value>,
}

enum Parsed {
    /// More values have to follow.
    Unfinished,
    /// Not something that concerns us.
    Nothing,
    Event(Event),
    Effect(Effect),
}

/// Reads the values of a message.
struct Values<'a>(std::slice::Iter<'a, Value>);

impl Values<'_> {
    fn number(&mut self) -> Option<f32> {
        match self.0.next()? {
            Value::Number(n) => Some(*n),
            Value::Text(_) => Some(0.0),
        }
    }

    fn byte(&mut self) -> Option<u8> {
        self.number().map(|n| n as i32 as u8)
    }

    fn vector(&mut self) -> Option<Vec3> {
        Some(Vec3([self.number()?, self.number()?, self.number()?]))
    }

    fn text(&mut self) -> Option<String> {
        match self.0.next()? {
            Value::Text(text) => Some(text.clone()),
            Value::Number(_) => Some(String::new()),
        }
    }
}

fn parse(values: &[Value], dialect: Dialect) -> Parsed {
    try_parse(Values(values.iter()), dialect).unwrap_or(Parsed::Unfinished)
}

/// Returns `None` if values are missing.
fn try_parse(mut values: Values, dialect: Dialect) -> Option<Parsed> {
    let kind = values.number()? as i32;
    let is_quake = dialect == Dialect::Quake;
    Some(match kind {
        // Of no use here, but their values must not be taken for messages.
        STATISTIC if is_quake => {
            values.byte()?;
            values.number()?;
            Parsed::Nothing
        }
        ACHIEVEMENT if is_quake => {
            values.text()?;
            Parsed::Nothing
        }
        CENTER if is_quake => Parsed::Event(Event::Center(values.text()?)),
        TEMPORARY_ENTITY => return temporary_entity(values, is_quake),
        INTERMISSION if is_quake => Parsed::Event(Event::Intermission(None)),
        INTERMISSION => {
            let camera = (values.vector()?, values.vector()?);
            Parsed::Event(Event::Intermission(Some(camera)))
        }
        FINALE => Parsed::Event(Event::Finale(values.text()?)),
        SMALL_KICK_OR_CUTSCENE if is_quake => Parsed::Event(Event::Finale(values.text()?)),
        TRACK => {
            let track = values.byte()?;
            if is_quake {
                // The track to repeat, which is always the same.
                values.byte()?;
            }
            Parsed::Event(Event::Track(track))
        }
        SMALL_KICK_OR_CUTSCENE => Parsed::Effect(Effect::Kick(-2.0)),
        BIG_KICK => Parsed::Effect(Effect::Kick(-4.0)),
        MUZZLE_FLASH if !is_quake => Parsed::Effect(Effect::Muzzle(values.number()? as Ent)),
        _ => Parsed::Nothing,
    })
}

fn temporary_entity(mut values: Values, is_quake: bool) -> Option<Parsed> {
    let kind = values.byte()?;
    let beam = match kind {
        5 => Some(Beam::Shambler),
        6 => Some(Beam::Thunderbolt),
        9 => Some(Beam::Boss),
        13 if is_quake => Some(Beam::Grapple),
        _ => None,
    };
    if let Some(beam) = beam {
        let ent = values.number()? as Ent;
        let effect = Effect::Beam(beam, ent, values.vector()?, values.vector()?);
        return Some(Parsed::Effect(effect));
    }
    let count = match kind {
        2 | 12 if !is_quake => values.byte()?,
        _ => 1,
    };
    let origin = values.vector()?;
    let impact = match kind {
        0 => Impact::Spike,
        1 => Impact::SuperSpike,
        2 => Impact::Gunshot(count),
        3 => Impact::Explosion,
        4 => Impact::TarExplosion,
        7 => Impact::WizardSpike,
        8 => Impact::KnightSpike,
        10 => Impact::LavaSplash,
        11 => Impact::Teleport,
        12 if is_quake => Impact::ColoredExplosion(values.byte()?, values.byte()?),
        12 => Impact::Blood(count),
        13 => Impact::LightningBlood,
        _ => return Some(Parsed::Nothing),
    };
    Some(Parsed::Effect(Effect::Impact(impact, origin)))
}

impl Server {
    /// One of the `Write...` functions of QuakeC.
    pub(crate) fn write_message(&mut self, function: i32) {
        const WRITE_STRING: i32 = 58;
        const WRITE_ENTITY: i32 = 59;
        let destination = self.arg_num(0) as i32;
        let value = match function {
            WRITE_STRING => {
                let text = self.arg_text(1);
                Value::Text(self.texts.message(&[text]))
            }
            WRITE_ENTITY => Value::Number(self.arg_ent(1).unwrap_or(0) as f32),
            _ => Value::Number(self.arg_num(1)),
        };
        if self.message.destination != destination {
            self.message = Message {
                destination,
                values: Vec::new(),
            };
        }
        self.message.values.push(value);
        let parsed = parse(&self.message.values, self.dialect);
        if let Parsed::Unfinished = parsed {
            return;
        }
        self.message.values.clear();
        let to = (destination == ONE_PLAYER)
            .then(|| self.vm.global(self.globals.msg_entity) as Ent)
            .filter(|&ent| self.is_player(ent));
        match parsed {
            Parsed::Event(event) => self.tell(to, event),
            Parsed::Effect(effect) => {
                self.show(to, effect);
                if let (Effect::Impact(Impact::Explosion, origin), Dialect::QuakeWorld) =
                    (effect, self.dialect)
                {
                    self.show(to, Effect::Impact(Impact::Fireball, origin));
                }
            }
            Parsed::Unfinished | Parsed::Nothing => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the values one by one and returns what comes out.
    fn write(dialect: Dialect, numbers: &[f32]) -> Vec<Effect> {
        let mut values = Vec::new();
        let mut effects = Vec::new();
        for &number in numbers {
            values.push(Value::Number(number));
            match parse(&values, dialect) {
                Parsed::Unfinished => continue,
                Parsed::Effect(effect) => effects.push(effect),
                Parsed::Event(_) | Parsed::Nothing => {}
            }
            values.clear();
        }
        assert!(values.is_empty());
        effects
    }

    #[test]
    fn the_two_games_write_gunshots_differently() {
        let origin = Vec3::new(1.0, 2.0, 3.0);
        let shot = |count| Effect::Impact(Impact::Gunshot(count), origin);
        let quake = write(Dialect::Quake, &[23.0, 2.0, 1.0, 2.0, 3.0]);
        assert_eq!(quake, [shot(1)]);
        let quakeworld = write(Dialect::QuakeWorld, &[23.0, 2.0, 6.0, 1.0, 2.0, 3.0]);
        assert_eq!(quakeworld, [shot(6)]);
    }

    #[test]
    fn unknown_messages_do_not_swallow_the_next() {
        // Counting a killed monster, then a beam.
        let mut numbers = vec![27.0, 23.0, 6.0, 40.0];
        numbers.extend([0.0; 6]);
        let beam = Effect::Beam(Beam::Thunderbolt, 40, Vec3::ZERO, Vec3::ZERO);
        assert_eq!(write(Dialect::Quake, &numbers), [beam]);
        // Setting a counter to 23, which is also the number of a message.
        numbers[0] = 23.0;
        numbers.splice(0..0, [3.0, 12.0]);
        assert_eq!(write(Dialect::Quake, &numbers), [beam]);
    }
}
