//! Mixes sounds in space and plays them.
//!
//! The mixing follows Quake's snd_dma.c, Copyright (C) 1996-1997 Id Software,
//! Inc.

mod mixer;
mod music;

use std::fmt;
use std::sync::mpsc::{Receiver, Sender, channel};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub use mixer::{Listener, Mixer, SoundNumber, Start};
pub use music::{Music, decode_music};

#[derive(Debug)]
pub struct Error(String);

impl Error {
    fn from_device(e: impl fmt::Display) -> Self {
        Self(e.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "sound: {}", self.0)
    }
}

impl std::error::Error for Error {}

type Change = Box<dyn FnOnce(&mut Mixer) + Send>;

/// The sound output of the computer. Sound stops when this is dropped.
pub struct Output {
    changes: Sender<Change>,
    /// Samples per second.
    pub rate: u32,
    _stream: cpal::Stream,
}

impl Output {
    pub fn open() -> Result<Self, Error> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| Error("no output device".into()))?;
        let config = device
            .default_output_config()
            .map_err(Error::from_device)?
            .config();
        let (sender, receiver) = channel::<Change>();
        let rate = config.sample_rate;
        let mut player = Player {
            mixer: Mixer::new(rate),
            changes: receiver,
            channels: config.channels as usize,
            stereo: Vec::new(),
        };
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [f32], _: &cpal::OutputCallbackInfo| player.fill(out),
                |e| eprintln!("sound: {e}"),
                None,
            )
            .map_err(Error::from_device)?;
        stream.play().map_err(Error::from_device)?;
        Ok(Self {
            changes: sender,
            rate,
            _stream: stream,
        })
    }

    /// Changes what is played. The mixer runs in another thread, so this takes
    /// effect a moment later.
    pub fn change(&self, change: impl FnOnce(&mut Mixer) + Send + 'static) {
        // Without the thread, there is nothing to change any more.
        let _ = self.changes.send(Box::new(change));
    }
}

struct Player {
    mixer: Mixer,
    changes: Receiver<Change>,
    channels: usize,
    stereo: Vec<f32>,
}

impl Player {
    fn fill(&mut self, out: &mut [f32]) {
        for change in self.changes.try_iter() {
            change(&mut self.mixer);
        }
        self.stereo.resize(out.len() / self.channels * 2, 0.0);
        self.mixer.mix(&mut self.stereo);
        let frames = out.chunks_exact_mut(self.channels);
        for (frame, &[left, right]) in frames.zip(self.stereo.as_chunks::<2>().0) {
            match frame {
                [mono] => *mono = (left + right) / 2.0,
                [l, r, others @ ..] => {
                    (*l, *r) = (left, right);
                    others.fill(0.0);
                }
                [] => {}
            }
        }
    }
}
