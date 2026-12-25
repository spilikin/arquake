use std::sync::Arc;

use formats::Sound;
use pmove::Vec3;

use crate::music::Music;

/// Distance at which a normal sound fades out.
const RANGE: f32 = 1000.0;
/// More than this many at once are a blur anyway.
const MAX_VOICES: usize = 64;
/// How fast the sounds of water and sky swell, per second.
const AMBIENCE_FADE: f32 = 0.4;
/// Samples after which volumes are computed anew. In between they glide.
const BLOCK: usize = 128;
/// Room for several loud sounds at once.
const HEADROOM: f32 = 0.6;

/// Number of a sound in the list given to [`Mixer::load`].
pub type SoundNumber = usize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    pub sound: SoundNumber,
    /// Who makes the sound. Starting another on the same channel stops it,
    /// except on channel 0.
    pub entity: usize,
    pub channel: u8,
    pub origin: Vec3,
    pub volume: f32,
    /// 0 is heard everywhere, 1 is normal.
    pub attenuation: f32,
}

/// Where the player's ears are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub origin: Vec3,
    /// Direction to the right.
    pub right: Vec3,
    /// Sounds of this entity are always near.
    pub entity: usize,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            origin: Vec3::ZERO,
            right: Vec3::new(0.0, -1.0, 0.0),
            entity: 0,
        }
    }
}

type Stereo = [f32; 2];

struct Voice {
    start: Start,
    /// In samples of the sound.
    position: f64,
    /// Volumes at the end of the last block.
    volume: Stereo,
}

/// The same sound in several places of the map. They play in step, so that
/// they do not add up to an echo.
struct Loop {
    sound: SoundNumber,
    places: Vec<Start>,
    position: f64,
    volume: Stereo,
}

/// Sounds of the surroundings, such as water.
struct Ambience {
    sound: SoundNumber,
    position: f64,
    target: f32,
    volume: f32,
}

/// Computes what is heard. Knows nothing about the sound hardware.
pub struct Mixer {
    /// Samples per second of the output.
    rate: f64,
    sounds: Vec<Option<Arc<Sound>>>,
    voices: Vec<Voice>,
    loops: Vec<Loop>,
    ambiences: Vec<Ambience>,
    listener: Listener,
    volume: f32,
    music: Option<Music>,
    music_volume: f32,
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate: f64::from(rate),
            sounds: Vec::new(),
            voices: Vec::new(),
            loops: Vec::new(),
            ambiences: Vec::new(),
            listener: Listener::default(),
            volume: 1.0,
            music: None,
            music_volume: 1.0,
        }
    }

    /// Stops everything but the music and replaces all sounds.
    pub fn load(&mut self, sounds: Vec<Option<Arc<Sound>>>) {
        self.stop_all();
        self.sounds = sounds;
    }

    /// Adds a sound with the next number.
    pub fn add(&mut self, sound: Option<Arc<Sound>>) {
        self.sounds.push(sound);
    }

    pub fn stop_all(&mut self) {
        self.voices.clear();
        self.loops.clear();
        self.ambiences.clear();
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
    }

    /// Replaces the music that is playing.
    pub fn set_music(&mut self, music: Option<Music>) {
        self.music = music;
    }

    pub fn set_music_volume(&mut self, volume: f32) {
        self.music_volume = volume.clamp(0.0, 1.0);
    }

    pub fn set_listener(&mut self, listener: Listener) {
        self.listener = listener;
    }

    pub fn start(&mut self, start: Start) {
        if start.channel != 0 {
            self.stop(start.entity, start.channel);
        }
        let volume = self.heard(&start);
        // Far away things that do not repeat can be forgotten at once.
        let is_known = matches!(self.sounds.get(start.sound), Some(Some(_)));
        if !is_known || volume == [0.0; 2] {
            return;
        }
        if self.voices.len() >= MAX_VOICES {
            self.voices.remove(0);
        }
        self.voices.push(Voice {
            start,
            position: 0.0,
            volume,
        });
    }

    pub fn stop(&mut self, entity: usize, channel: u8) {
        self.voices
            .retain(|v| (v.start.entity, v.start.channel) != (entity, channel));
    }

    /// Plays a sound in one place forever.
    pub fn start_loop(&mut self, start: Start) {
        let sound = self.sounds.get(start.sound);
        if !matches!(sound, Some(Some(sound)) if sound.loop_start.is_some()) {
            return;
        }
        match self.loops.iter_mut().find(|l| l.sound == start.sound) {
            Some(existing) => existing.places.push(start),
            None => self.loops.push(Loop {
                sound: start.sound,
                places: vec![start],
                position: 0.0,
                volume: [0.0; 2],
            }),
        }
    }

    /// Fades a sound of the surroundings to a volume.
    pub fn set_ambience(&mut self, sound: SoundNumber, volume: f32) {
        match self.ambiences.iter_mut().find(|a| a.sound == sound) {
            Some(existing) => existing.target = volume,
            None => self.ambiences.push(Ambience {
                sound,
                position: 0.0,
                target: volume,
                volume: 0.0,
            }),
        }
    }

    /// Volume on the left and on the right.
    fn heard(&self, start: &Start) -> Stereo {
        if start.entity == self.listener.entity && start.entity != 0 {
            return [start.volume; 2];
        }
        let (direction, distance) = (start.origin - self.listener.origin).normalize();
        let near = 1.0 - distance * start.attenuation / RANGE;
        let side = if start.attenuation == 0.0 {
            0.0
        } else {
            direction.dot(self.listener.right)
        };
        [-side, side].map(|side| (start.volume * near * (1.0 + side)).max(0.0))
    }

    /// Fills interleaved samples for left and right.
    pub fn mix(&mut self, out: &mut [f32]) {
        for block in out.chunks_mut(BLOCK * 2) {
            block.fill(0.0);
            self.mix_block(block);
            for sample in &mut *block {
                *sample *= self.volume * HEADROOM;
            }
            if let Some(music) = &mut self.music {
                music.add(block, self.music_volume * HEADROOM);
            }
            for sample in block {
                *sample = soften(*sample);
            }
        }
    }

    fn mix_block(&mut self, out: &mut [f32]) {
        let sounds = &self.sounds;
        let sound = |number: SoundNumber| sounds.get(number).and_then(Option::as_deref);
        let targets: Vec<Stereo> = self.voices.iter().map(|v| self.heard(&v.start)).collect();
        let mut targets = targets.into_iter();
        self.voices.retain_mut(|voice| {
            let target = targets.next().unwrap_or_default();
            sound(voice.start.sound).is_some_and(|sound| {
                let from = std::mem::replace(&mut voice.volume, target);
                add(out, sound, self.rate, &mut voice.position, from, target)
            })
        });

        let targets: Vec<Stereo> = self
            .loops
            .iter()
            .map(|l| {
                let places = l.places.iter().map(|place| self.heard(place));
                let sum = places.fold([0.0; 2], |a, b| [a[0] + b[0], a[1] + b[1]]);
                sum.map(|v: f32| v.min(1.0))
            })
            .collect();
        for (l, target) in self.loops.iter_mut().zip(targets) {
            let from = std::mem::replace(&mut l.volume, target);
            if let Some(sound) = sound(l.sound) {
                add(out, sound, self.rate, &mut l.position, from, target);
            }
        }

        let step = AMBIENCE_FADE * (out.len() / 2) as f32 / self.rate as f32;
        for ambience in &mut self.ambiences {
            let from = ambience.volume;
            ambience.volume += (ambience.target - from).clamp(-step, step);
            if let Some(sound) = sound(ambience.sound) {
                let (from, to) = ([from; 2], [ambience.volume; 2]);
                add(out, sound, self.rate, &mut ambience.position, from, to);
            }
        }
    }
}

/// Adds a part of a sound to the output while its volume glides. Returns false
/// once the sound is over.
fn add(
    out: &mut [f32],
    sound: &Sound,
    rate: f64,
    position: &mut f64,
    from: Stereo,
    to: Stereo,
) -> bool {
    let step = f64::from(sound.rate) / rate;
    let len = sound.samples.len();
    let count = out.len() / 2;
    let slope = [0, 1].map(|i| (to[i] - from[i]) / count as f32);
    for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        if *position >= len as f64 {
            let Some(start) = sound.loop_start else {
                return false;
            };
            *position = start as f64 + (*position - len as f64) % (len - start) as f64;
        }
        let at = *position as usize;
        let next = match sound.samples.get(at + 1) {
            Some(&next) => next,
            None => sound.loop_start.map_or(0.0, |start| sound.samples[start]),
        };
        let part = (*position - at as f64) as f32;
        let sample = sound.samples[at] + (next - sound.samples[at]) * part;
        for side in 0..2 {
            frame[side] += sample * (from[side] + slope[side] * i as f32);
        }
        *position += step;
    }
    true
}

/// Rounds off peaks instead of cutting them.
fn soften(sample: f32) -> f32 {
    const KNEE: f32 = 0.7;
    let over = sample.abs() - KNEE;
    if over <= 0.0 {
        return sample;
    }
    let room = 1.0 - KNEE;
    (KNEE + room * over / (over + room)) * sample.signum()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 1000;

    fn mixer(loop_start: Option<usize>) -> Mixer {
        let sound = Sound {
            rate: RATE,
            samples: vec![0.5; 100],
            loop_start,
        };
        let mut mixer = Mixer::new(RATE);
        mixer.load(vec![Some(Arc::new(sound))]);
        mixer
    }

    fn start(origin: Vec3) -> Start {
        Start {
            sound: 0,
            entity: 7,
            channel: 1,
            origin,
            volume: 1.0,
            attenuation: 1.0,
        }
    }

    fn levels(mixer: &mut Mixer, len: usize) -> Stereo {
        let mut out = vec![0.0; len * 2];
        mixer.mix(&mut out);
        [out[len], out[len + 1]]
    }

    #[test]
    fn sounds_come_from_their_side_and_fade_with_distance() {
        // The default listener looks along X, so Y is to the left.
        let mut m = mixer(None);
        m.start(start(Vec3::new(0.0, 100.0, 0.0)));
        let [left, right] = levels(&mut m, 40);
        assert!(left > 0.4 && right == 0.0, "{left} {right}");

        let mut near = mixer(None);
        near.start(start(Vec3::new(100.0, 0.0, 0.0)));
        let mut far = mixer(None);
        far.start(start(Vec3::new(700.0, 0.0, 0.0)));
        let (near, far) = (levels(&mut near, 40), levels(&mut far, 40));
        assert!((near[0] - near[1]).abs() < 1e-6);
        assert!((near[0] / far[0] - 3.0).abs() < 0.01);

        let mut m = mixer(None);
        m.start(start(Vec3::new(1100.0, 0.0, 0.0)));
        assert_eq!(levels(&mut m, 40), [0.0; 2]);
    }

    #[test]
    fn sounds_end_and_loops_do_not() {
        let mut m = mixer(None);
        m.start(start(Vec3::ZERO));
        levels(&mut m, 200);
        assert!(m.voices.is_empty());

        let mut m = mixer(Some(50));
        m.start_loop(start(Vec3::ZERO));
        levels(&mut m, 200);
        assert!(levels(&mut m, 1000)[0] > 0.1);
        // One that does not repeat cannot be used as a loop.
        let mut m = mixer(None);
        m.start_loop(start(Vec3::ZERO));
        assert!(m.loops.is_empty());
    }

    #[test]
    fn a_channel_plays_one_sound_at_a_time() {
        let mut m = mixer(None);
        m.start(start(Vec3::ZERO));
        m.start(start(Vec3::ZERO));
        assert_eq!(m.voices.len(), 1);
        for _ in 0..3 {
            m.start(Start {
                channel: 0,
                ..start(Vec3::ZERO)
            });
        }
        assert_eq!(m.voices.len(), 4);
        m.stop(7, 1);
        assert_eq!(m.voices.len(), 3);
    }

    #[test]
    fn many_loud_sounds_stay_within_range() {
        let mut m = mixer(None);
        m.set_listener(Listener {
            entity: 7,
            ..Default::default()
        });
        for _ in 0..200 {
            m.start(Start {
                channel: 0,
                ..start(Vec3::ZERO)
            });
        }
        assert_eq!(m.voices.len(), MAX_VOICES);
        let level = levels(&mut m, 40)[0];
        assert!(level > 0.9 && level <= 1.0, "{level}");
    }
}
