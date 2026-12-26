//! Particles, moving lights, explosions and lightning.
//!
//! Derived from QuakeWorld's r_part.c and cl_tent.c, Copyright (C) 1996-1997
//! Id Software, Inc.

use formats::Palette;
use formats::mdl::flags;
use pmove::Vec3;
use protocol::{Beam, Impact, effects};
use render::{Entity, Light, Particle};

use crate::audio::{Audio, OwnSound};
use crate::entities::Shown;
use crate::library::{EXPLOSION, FIRST_BOLT};

const MAX_PARTICLES: usize = 8192;
const GRAVITY: f32 = 800.0 * 0.05;

/// Palette colors of cooling fire.
const HOT: [u8; 8] = [0x6f, 0x6d, 0x6b, 0x69, 0x67, 0x65, 0x63, 0x61];
const WARM: [u8; 8] = [0x6f, 0x6e, 0x6d, 0x6c, 0x6b, 0x6a, 0x68, 0x66];
const SMOKE: [u8; 6] = [0x6d, 0x6b, 6, 5, 4, 3];

const BEAM_TIME: f64 = 0.2;
/// Length of a piece of lightning.
const BOLT_LENGTH: f32 = 30.0;
const FIREBALL_FRAMES: usize = 6;
const FIREBALL_FRAME_TIME: f64 = 0.1;

const NEUTRAL: [f32; 3] = [1.0; 3];
const FIRE: [f32; 3] = [1.0, 0.8, 0.5];
const BLUE: [f32; 3] = [0.35, 0.35, 1.0];
const RED: [f32; 3] = [1.0, 0.35, 0.35];

#[derive(Clone, Copy)]
enum Motion {
    Still,
    Falling,
    /// Smoke that rises while it cools down.
    Rising,
    /// Fire that gets faster or slower while it cools down.
    Spreading,
    Slowing,
    /// Tar in two colors.
    Blob,
    FlatBlob,
}

struct Dot {
    position: Vec3,
    velocity: Vec3,
    color: u8,
    motion: Motion,
    /// Seconds left.
    life: f32,
    /// Position in one of the color ramps.
    ramp: f32,
}

struct Flash {
    /// A new flash of an entity replaces its last one.
    entity: usize,
    light: Light,
    life: f32,
    /// Loss of radius per second.
    decay: f32,
}

struct Lightning {
    kind: Beam,
    entity: usize,
    start: Vec3,
    end: Vec3,
    until: f64,
}

struct Fireball {
    origin: Vec3,
    since: f64,
}

pub struct Effects {
    dots: Vec<Dot>,
    flashes: Vec<Flash>,
    beams: Vec<Lightning>,
    fireballs: Vec<Fireball>,
    random: Random,
    tracers: u32,
    /// Lights and trails of the current frame.
    lights: Vec<Light>,
}

/// Small and fast, quality does not matter here.
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 >> 8
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }

    /// Whole numbers around zero, below half of `width`.
    fn around(&mut self, width: u32) -> Vec3 {
        Vec3([0; 3].map(|_: i32| self.below(width) as f32 - (width / 2) as f32))
    }
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            dots: Vec::new(),
            flashes: Vec::new(),
            beams: Vec::new(),
            fireballs: Vec::new(),
            random: Random(0x9e37_79b9),
            tracers: 0,
            lights: Vec::new(),
        }
    }
}

impl Effects {
    fn dot(&mut self, dot: Dot) {
        if self.dots.len() < MAX_PARTICLES {
            self.dots.push(dot);
        }
    }

    /// A handful of dots, such as blood or splinters.
    pub fn splash(&mut self, origin: Vec3, direction: Vec3, color: u8, count: u32) {
        for _ in 0..count {
            let dot = Dot {
                position: origin + self.random.around(16),
                velocity: direction * 15.0,
                color: color & !7 | self.random.below(8) as u8,
                motion: Motion::Falling,
                life: 0.1 * self.random.below(5) as f32,
                ramp: 0.0,
            };
            self.dot(dot);
        }
    }

    fn burst(&mut self, origin: Vec3, count: u32, mut look: impl FnMut(&mut Random, u32) -> Dot) {
        for i in 0..count {
            let mut dot = look(&mut self.random, i);
            dot.position = origin + self.random.around(32);
            dot.velocity = self.random.around(512);
            self.dot(dot);
        }
    }

    fn explosion(&mut self, origin: Vec3) {
        self.burst(origin, 1024, |random, i| Dot {
            position: origin,
            velocity: Vec3::ZERO,
            color: HOT[0],
            motion: if i & 1 == 1 {
                Motion::Spreading
            } else {
                Motion::Slowing
            },
            life: 5.0,
            ramp: random.below(4) as f32,
        });
        self.flash(0, origin, 350.0, FIRE, 0.5, 300.0);
    }

    fn tar_explosion(&mut self, origin: Vec3) {
        self.burst(origin, 1024, |random, i| {
            let (motion, first) = if i & 1 == 1 {
                (Motion::Blob, 66)
            } else {
                (Motion::FlatBlob, 150)
            };
            Dot {
                position: origin,
                velocity: Vec3::ZERO,
                color: first + random.below(6) as u8,
                motion,
                life: 1.0 + 0.4 * random.below(2) as f32,
                ramp: 0.0,
            }
        });
    }

    fn colored_explosion(&mut self, origin: Vec3, first: u8, count: u8) {
        self.burst(origin, 512, |_, i| Dot {
            position: origin,
            velocity: Vec3::ZERO,
            color: first.wrapping_add((i % u32::from(count.max(1))) as u8),
            motion: Motion::Blob,
            life: 0.3,
            ramp: 0.0,
        });
        self.flash(0, origin, 350.0, NEUTRAL, 0.5, 300.0);
    }

    fn lava_splash(&mut self, origin: Vec3) {
        for i in 0..32 * 32 {
            let near = |n: i32, random: &mut Random| (n - 16) as f32 * 8.0 + random.below(8) as f32;
            let x = near(i % 32, &mut self.random);
            let y = near(i / 32, &mut self.random);
            let (direction, _) = Vec3::new(x, y, 256.0).normalize();
            let height = self.random.below(64) as f32;
            let dot = Dot {
                position: origin + Vec3::new(x, y, height),
                velocity: direction * (50.0 + self.random.below(64) as f32),
                color: 224 + self.random.below(8) as u8,
                motion: Motion::Falling,
                life: 2.0 + self.random.below(32) as f32 * 0.02,
                ramp: 0.0,
            };
            self.dot(dot);
        }
    }

    fn teleport_splash(&mut self, origin: Vec3) {
        let steps = |from: i32, to: i32| (from..to).step_by(4).map(|n| n as f32);
        for x in steps(-16, 16) {
            for y in steps(-16, 16) {
                for z in steps(-24, 32) {
                    let place = Vec3::new(x, y, z);
                    let jitter = self.random.around(4) + Vec3::new(2.0, 2.0, 2.0);
                    let speed = 50.0 + self.random.below(64) as f32;
                    let dot = Dot {
                        position: origin + place + jitter,
                        velocity: place.normalize().0 * speed,
                        color: 7 + self.random.below(8) as u8,
                        motion: Motion::Falling,
                        life: 0.2 + self.random.below(8) as f32 * 0.02,
                        ramp: 0.0,
                    };
                    self.dot(dot);
                }
            }
        }
    }

    pub fn impact(&mut self, impact: Impact, origin: Vec3, time: f64, audio: &Audio) {
        let still = Vec3::ZERO;
        match impact {
            Impact::Spike | Impact::SuperSpike => {
                let count = if impact == Impact::Spike { 10 } else { 20 };
                self.splash(origin, still, 0, count);
                let sound = match self.random.below(10) {
                    0 => OwnSound::Ricochet1,
                    1 => OwnSound::Ricochet2,
                    2 => OwnSound::Ricochet3,
                    _ => OwnSound::Tink,
                };
                audio.play_at(sound, origin);
            }
            Impact::Gunshot(count) => self.splash(origin, still, 0, 20 * u32::from(count)),
            Impact::Blood(count) => self.splash(origin, still, 73, 20 * u32::from(count)),
            Impact::LightningBlood => self.splash(origin, still, 225, 50),
            Impact::WizardSpike => {
                self.splash(origin, still, 20, 30);
                audio.play_at(OwnSound::WizardHit, origin);
            }
            Impact::KnightSpike => {
                self.splash(origin, still, 226, 20);
                audio.play_at(OwnSound::KnightHit, origin);
            }
            Impact::Explosion => {
                self.explosion(origin);
                audio.play_at(OwnSound::Explosion, origin);
            }
            Impact::TarExplosion => {
                self.tar_explosion(origin);
                audio.play_at(OwnSound::Explosion, origin);
            }
            Impact::ColoredExplosion(first, count) => {
                self.colored_explosion(origin, first, count);
                audio.play_at(OwnSound::Explosion, origin);
            }
            Impact::LavaSplash => self.lava_splash(origin),
            Impact::Teleport => self.teleport_splash(origin),
            Impact::Fireball => self.fireballs.push(Fireball {
                origin,
                since: time,
            }),
        }
    }

    pub fn beam(&mut self, kind: Beam, entity: usize, start: Vec3, end: Vec3, time: f64) {
        self.beams.retain(|beam| beam.entity != entity);
        self.beams.push(Lightning {
            kind,
            entity,
            start,
            end,
            until: time + BEAM_TIME,
        });
    }

    /// Light from firing a weapon.
    pub fn muzzle_flash(&mut self, entity: usize, origin: Vec3) {
        let radius = 200.0 + self.random.below(32) as f32;
        let above = Vec3::new(0.0, 0.0, 16.0);
        self.flash(entity, origin + above, radius, FIRE, 0.1, 0.0);
    }

    fn flash(
        &mut self,
        entity: usize,
        position: Vec3,
        radius: f32,
        color: [f32; 3],
        life: f32,
        decay: f32,
    ) {
        self.flashes.retain(|f| entity == 0 || f.entity != entity);
        let light = Light {
            position,
            radius,
            color,
        };
        self.flashes.push(Flash {
            entity,
            light,
            life,
            decay,
        });
    }

    /// Lights that are on for as long as an entity has them.
    pub fn glow(&mut self, effects: u32, origin: Vec3) {
        const COLORED: u32 = effects::QUAD_LIGHT | effects::PENTAGRAM_LIGHT;
        let color = match effects & COLORED {
            effects::QUAD_LIGHT => BLUE,
            effects::PENTAGRAM_LIGHT => RED,
            COLORED => [1.0, 0.35, 1.0],
            _ => NEUTRAL,
        };
        let flicker = self.random.below(32) as f32;
        let mut add = |radius: f32, up: f32| {
            self.lights.push(Light {
                position: origin + Vec3::new(0.0, 0.0, up),
                radius: radius + flicker,
                color,
            });
        };
        if effects & effects::BRIGHT_LIGHT != 0 {
            add(400.0, 16.0);
        }
        if effects & (effects::DIM_LIGHT | COLORED) != 0 {
            add(200.0, 0.0);
        }
    }

    /// Lights and trails of an entity whose model has the given flags.
    pub fn follow(&mut self, shown: &Shown, model_flags: u32) {
        let origin = shown.entity.origin;
        self.glow(shown.state.effects, origin);
        if model_flags & flags::ROCKET != 0 {
            self.lights.push(Light {
                position: origin,
                radius: 200.0,
                color: FIRE,
            });
        }
        self.trail(shown.from, origin, model_flags);
    }

    fn trail(&mut self, from: Vec3, to: Vec3, model_flags: u32) {
        let has = |flag: u32| model_flags & flag != 0;
        let spacing = if has(flags::ZOMBIE_GIB) { 6.0 } else { 3.0 };
        let trails = !flags::ROTATES & 0xff;
        let (direction, length) = (to - from).normalize();
        if model_flags & trails == 0 || length == 0.0 {
            return;
        }
        let count = (length / spacing).ceil() as usize;
        for i in 0..count {
            let position = from + direction * (i as f32 * spacing);
            let mut dot = Dot {
                position: position + self.random.around(6),
                velocity: Vec3::ZERO,
                color: 0,
                motion: Motion::Still,
                life: 2.0,
                ramp: 0.0,
            };
            if has(flags::ROCKET | flags::GRENADE) {
                let start = if has(flags::ROCKET) { 0 } else { 2 };
                dot.ramp = (start + self.random.below(4)) as f32;
                dot.color = SMOKE[(dot.ramp as usize).min(SMOKE.len() - 1)];
                dot.motion = Motion::Rising;
            } else if has(flags::GIB | flags::ZOMBIE_GIB) {
                dot.color = 67 + self.random.below(4) as u8;
                dot.motion = Motion::Falling;
            } else if has(flags::VORE_BALL) {
                dot.position = position + self.random.around(16);
                dot.color = 152 + self.random.below(4) as u8;
                dot.life = 0.3;
            } else {
                let first = if has(flags::WIZARD_SPIKE) { 52 } else { 230 };
                dot.color = first + ((self.tracers & 4) << 1) as u8;
                self.tracers += 1;
                // Two spirals, one to each side.
                let side = if self.tracers & 1 == 1 { 30.0 } else { -30.0 };
                dot.position = position;
                dot.velocity = Vec3::new(direction[1] * side, -direction[0] * side, 0.0);
                dot.life = 0.5;
            }
            self.dot(dot);
        }
    }

    /// Lets time pass.
    pub fn advance(&mut self, seconds: f32) {
        self.dots.retain_mut(|dot| dot.advance(seconds));
        self.flashes.retain_mut(|flash| {
            flash.life -= seconds;
            flash.light.radius -= flash.decay * seconds;
            flash.life > 0.0 && flash.light.radius > 0.0
        });
        self.lights.clear();
    }

    pub fn lights(&self) -> Vec<Light> {
        let flashes = self.flashes.iter().map(|flash| flash.light);
        flashes.chain(self.lights.iter().copied()).collect()
    }

    pub fn particles(&self, palette: &Palette) -> Vec<Particle> {
        let particle = |dot: &Dot| {
            let [r, g, b] = palette.rgb(dot.color);
            Particle {
                position: dot.position.0,
                color: [r, g, b, 255],
            }
        };
        self.dots.iter().map(particle).collect()
    }

    /// Explosions and lightning. The player's own lightning starts at `own`.
    pub fn entities(&mut self, time: f64, own: (usize, Vec3)) -> Vec<Entity> {
        self.beams.retain(|beam| beam.until > time);
        let age = |ball: &Fireball| ((time - ball.since) / FIREBALL_FRAME_TIME) as usize;
        self.fireballs.retain(|ball| age(ball) < FIREBALL_FRAMES);

        let entity = |model, origin, angles, frame| Entity {
            model,
            origin,
            angles,
            frame,
            previous_frame: frame,
            blend: 1.0,
            skin: 0,
            colors: None,
            in_hand: false,
            opacity: 1.0,
        };
        let fireballs = self.fireballs.iter();
        let mut entities: Vec<Entity> = fireballs
            .map(|ball| entity(EXPLOSION, ball.origin, Vec3::ZERO, age(ball)))
            .collect();
        for beam in &self.beams {
            let start = if beam.entity == own.0 {
                own.1
            } else {
                beam.start
            };
            let (direction, length) = (beam.end - start).normalize();
            let flat = direction[0].hypot(direction[1]);
            let pitch = direction[2].atan2(flat).to_degrees();
            let yaw = direction[1].atan2(direction[0]).to_degrees();
            for i in 0..(length / BOLT_LENGTH).ceil() as usize {
                let origin = start + direction * (i as f32 * BOLT_LENGTH);
                let roll = self.random.below(360) as f32;
                let model = match beam.kind {
                    Beam::Shambler => FIRST_BOLT,
                    Beam::Thunderbolt => FIRST_BOLT + 1,
                    // The hook came with an add-on, together with its model.
                    Beam::Boss | Beam::Grapple => FIRST_BOLT + 2,
                };
                entities.push(entity(model, origin, Vec3::new(pitch, yaw, roll), 0));
            }
        }
        entities
    }
}

impl Dot {
    /// Returns whether the dot still exists.
    fn advance(&mut self, seconds: f32) -> bool {
        self.life -= seconds;
        if self.life <= 0.0 {
            return false;
        }
        self.position = self.position + self.velocity * seconds;
        let fall = GRAVITY * seconds;
        let grow = 4.0 * seconds;
        let ramp: &[u8] = match self.motion {
            Motion::Still => &[],
            Motion::Falling => {
                self.velocity[2] -= fall;
                &[]
            }
            Motion::Rising => {
                self.ramp += 5.0 * seconds;
                self.velocity[2] += fall;
                &SMOKE
            }
            Motion::Spreading => {
                self.ramp += 10.0 * seconds;
                self.velocity = self.velocity * (1.0 + grow);
                self.velocity[2] -= fall;
                &HOT
            }
            Motion::Slowing => {
                self.ramp += 15.0 * seconds;
                self.velocity = self.velocity * (1.0 - seconds);
                self.velocity[2] -= fall;
                &WARM
            }
            Motion::Blob => {
                self.velocity = self.velocity * (1.0 + grow);
                self.velocity[2] -= fall;
                &[]
            }
            Motion::FlatBlob => {
                self.velocity[0] *= 1.0 - grow;
                self.velocity[1] *= 1.0 - grow;
                self.velocity[2] -= fall;
                &[]
            }
        };
        if ramp.is_empty() {
            return true;
        }
        match ramp.get(self.ramp as usize) {
            Some(&color) => {
                self.color = color;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explosions_burn_out() {
        let mut effects = Effects::default();
        for _ in 0..20 {
            effects.explosion(Vec3::ZERO);
        }
        assert_eq!(effects.dots.len(), MAX_PARTICLES);
        assert_eq!(effects.lights().len(), 20);
        for _ in 0..100 {
            effects.advance(0.01);
        }
        assert!(effects.dots.is_empty() && effects.lights().is_empty());
    }

    #[test]
    fn trails_fill_the_way() {
        let mut effects = Effects::default();
        let to = Vec3::new(300.0, 0.0, 0.0);
        effects.trail(Vec3::ZERO, to, flags::ROCKET);
        assert_eq!(effects.dots.len(), 100);
        effects.trail(to, to, flags::ROCKET);
        effects.trail(Vec3::ZERO, to, flags::ROTATES);
        assert_eq!(effects.dots.len(), 100);
    }

    #[test]
    fn lightning_reaches_its_target() {
        let mut effects = Effects::default();
        let end = Vec3::new(0.0, 100.0, 0.0);
        effects.beam(Beam::Thunderbolt, 3, Vec3::ZERO, end, 1.0);
        effects.beam(Beam::Thunderbolt, 3, Vec3::ZERO, end, 1.1);
        let bolts = effects.entities(1.25, (1, Vec3::ZERO));
        assert_eq!(bolts.len(), 4);
        assert_eq!(bolts[0].angles[1], 90.0);
        assert_eq!(bolts[0].model, FIRST_BOLT + 1);
        assert!(effects.entities(1.31, (1, Vec3::ZERO)).is_empty());
    }
}
