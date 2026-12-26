use std::cell::{Cell, RefCell};
use std::rc::Rc;

use pmove::Vec3;
use protocol::{Ambient, SoundStart};
use sound::{Listener, Mixer, Music, Output, Start};

use crate::library::Library;

/// Sounds that the client starts on its own. They come before those of the
/// level.
const OWN_SOUNDS: [&str; 12] = [
    "ambience/water1.wav",
    "ambience/wind2.wav",
    "weapons/r_exp3.wav",
    "weapons/tink1.wav",
    "weapons/ric1.wav",
    "weapons/ric2.wav",
    "weapons/ric3.wav",
    "wizard/hit.wav",
    "hknight/hit.wav",
    "misc/menu1.wav",
    "misc/menu2.wav",
    "misc/talk.wav",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnSound {
    Water,
    Sky,
    Explosion,
    Tink,
    Ricochet1,
    Ricochet2,
    Ricochet3,
    WizardHit,
    KnightHit,
    MenuMove,
    MenuSelect,
    Talk,
}

/// Loudest that water and sky get. The map says how much of it is heard where.
const AMBIENCE: f32 = 0.3;
const MIN_AMBIENCE: f32 = 8.0 / 255.0;

/// Hands sounds to the mixer. Without an output, the game goes on silently.
pub struct Audio {
    library: RefCell<Rc<Library>>,
    output: Option<Output>,
    /// The music that is playing, 0 for none.
    track: Cell<u8>,
}

impl Audio {
    pub fn open(library: Rc<Library>) -> Self {
        let output = Output::open().map_err(|e| eprintln!("{e}")).ok();
        let audio = Self {
            library: RefCell::new(library),
            output,
            track: Cell::new(0),
        };
        audio.load(&[], &[]);
        audio
    }

    pub fn silent(library: Rc<Library>) -> Self {
        Self {
            library: RefCell::new(library),
            output: None,
            track: Cell::new(0),
        }
    }

    /// Goes on with the sounds of another game.
    pub fn set_library(&self, library: &Rc<Library>) {
        if Rc::ptr_eq(&self.library.borrow(), library) {
            return;
        }
        self.stop_all();
        self.library.replace(Rc::clone(library));
        self.load(&[], &[]);
    }

    fn change(&self, change: impl FnOnce(&mut Mixer) + Send + 'static) {
        if let Some(output) = &self.output {
            output.change(change);
        }
    }

    /// Replaces the sounds of the level.
    pub fn load(&self, names: &[String], ambients: &[Ambient]) {
        if self.output.is_none() {
            return;
        }
        let library = self.library.borrow();
        let own = OWN_SOUNDS.iter().map(|name| library.sound(name));
        let level = names.iter().map(|name| {
            let is_used = !name.is_empty();
            is_used.then(|| library.sound(name)).flatten()
        });
        let sounds = own.chain(level).collect();
        let loops: Vec<Start> = ambients
            .iter()
            .map(|ambient| Start {
                sound: OWN_SOUNDS.len() + ambient.sound,
                entity: 0,
                channel: 0,
                origin: ambient.origin,
                volume: ambient.volume,
                attenuation: ambient.attenuation,
            })
            .collect();
        self.change(move |mixer| {
            mixer.load(sounds);
            loops.into_iter().for_each(|start| mixer.start_loop(start));
        });
    }

    pub fn add(&self, name: &str) {
        let sound = self.library.borrow().sound(name);
        self.change(move |mixer| mixer.add(sound));
    }

    pub fn start(&self, start: &SoundStart) {
        let start = Start {
            sound: OWN_SOUNDS.len() + start.sound,
            entity: start.entity,
            channel: start.channel,
            origin: start.origin,
            volume: start.volume,
            attenuation: start.attenuation,
        };
        self.change(move |mixer| mixer.start(start));
    }

    pub fn stop(&self, entity: usize, channel: u8) {
        self.change(move |mixer| mixer.stop(entity, channel));
    }

    /// One of the client's own sounds in the world.
    pub fn play_at(&self, sound: OwnSound, origin: Vec3) {
        self.play_own(sound, origin, 1.0);
    }

    pub fn play(&self, sound: OwnSound) {
        self.play_own(sound, Vec3::ZERO, 0.0);
    }

    fn play_own(&self, sound: OwnSound, origin: Vec3, attenuation: f32) {
        let start = Start {
            sound: sound as usize,
            entity: 0,
            channel: 0,
            origin,
            volume: 1.0,
            attenuation,
        };
        self.change(move |mixer| mixer.start(start));
    }

    /// Where the player hears from, with the loudness of water and sky there.
    pub fn listen(&self, listener: Listener, ambience: [u8; 4]) {
        let [water, sky, ..] = ambience.map(|level| {
            let volume = f32::from(level) / 255.0 * AMBIENCE;
            if volume < MIN_AMBIENCE { 0.0 } else { volume }
        });
        self.change(move |mixer| {
            mixer.set_listener(listener);
            mixer.set_ambience(OwnSound::Water as usize, water);
            mixer.set_ambience(OwnSound::Sky as usize, sky);
        });
    }

    pub fn set_volume(&self, sounds: f32, music: f32) {
        self.change(move |mixer| {
            mixer.set_volume(sounds);
            mixer.set_music_volume(music);
        });
    }

    /// Plays a track in a loop. If it is playing already, it goes on.
    pub fn play_music(&self, track: u8) {
        let Some(output) = &self.output else {
            return;
        };
        if self.track.replace(track) != track {
            let data = self.library.borrow().music(track);
            let music = data.map(|data| Music::start(data, output.rate));
            self.change(move |mixer| mixer.set_music(music));
        }
    }

    pub fn stop_all(&self) {
        self.track.set(0);
        self.change(|mixer| {
            mixer.stop_all();
            mixer.set_music(None);
        });
    }
}
