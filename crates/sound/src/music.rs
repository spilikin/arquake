use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;

use formats::opus;
use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::{Error, Result};
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;

type Frame = [f32; 2];

const CHUNK: usize = 2048;
/// Chunks decoded in advance, about a second.
const WAITING: usize = 24;

/// A piece of music that repeats forever. It is decoded in a thread of its own,
/// because that can take longer than the sound system waits.
pub struct Music {
    chunks: Receiver<Vec<Frame>>,
    current: Vec<Frame>,
    position: usize,
}

impl Music {
    /// Takes the contents of an MP3 or Ogg Vorbis file, or music from an archive. `rate` is the number of
    /// samples per second to produce.
    pub fn start(data: Vec<u8>, rate: u32) -> Self {
        let (sender, chunks) = sync_channel(WAITING);
        thread::spawn(move || {
            let mut resampler = Resampler::new(rate, sender);
            let data: Arc<[u8]> = data.into();
            loop {
                let played = resampler.count;
                match decode(&data, |frame, rate| resampler.push(frame, rate)) {
                    // Nothing in it, repeating would not end.
                    Ok(true) if resampler.count == played => break,
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(e) => {
                        eprintln!("music: {e}");
                        break;
                    }
                }
            }
        });
        Self {
            chunks,
            current: Vec::new(),
            position: 0,
        }
    }

    /// Adds the next part to interleaved samples. If decoding falls behind,
    /// the rest stays as it is.
    pub fn add(&mut self, out: &mut [f32], volume: f32) {
        for [left, right] in out.as_chunks_mut::<2>().0 {
            if self.position == self.current.len() {
                let Ok(next) = self.chunks.try_recv() else {
                    return;
                };
                self.current = next;
                self.position = 0;
            }
            let frame = self.current[self.position];
            self.position += 1;
            *left += frame[0] * volume;
            *right += frame[1] * volume;
        }
    }
}

/// Decodes a whole file. Returns the samples and their rate.
pub fn decode_music(data: Vec<u8>) -> std::result::Result<(Vec<Frame>, u32), crate::Error> {
    let mut frames = Vec::new();
    let mut rate = 0;
    let push = |frame, its_rate| {
        frames.push(frame);
        rate = its_rate;
        true
    };
    decode(&data.into(), push).map_err(|e| crate::Error(e.to_string()))?;
    Ok((frames, rate))
}

/// Decodes a file once, until `push` returns false. Returns whether it came to
/// the end.
fn decode(data: &Arc<[u8]>, mut push: impl FnMut(Frame, u32) -> bool) -> Result<bool> {
    if data.starts_with(opus::MAGIC) {
        let decoded = opus::decode(data, |info, samples| {
            let mut frames = samples.chunks_exact(info.channels.into());
            frames.all(|f| push([f[0], f[f.len() - 1]], opus::RATE))
        });
        return decoded.map_err(|_| Error::DecodeError("damaged music"));
    }
    let source = Box::new(Cursor::new(Arc::clone(data)));
    let source = MediaSourceStream::new(source, Default::default());
    let mut format = symphonia::default::get_probe().probe(
        &Hint::new(),
        source,
        Default::default(),
        Default::default(),
    )?;
    let track = format.default_track(TrackType::Audio);
    let track = track.ok_or(Error::Unsupported("no sound in the file"))?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio());
    let params = params.ok_or(Error::Unsupported("unknown format"))?;
    let codecs = symphonia::default::get_codecs();
    let mut decoder = codecs.make_audio_decoder(params, &AudioDecoderOptions::default())?;
    let id = track.id;

    let mut samples: Vec<f32> = Vec::new();
    while let Some(packet) = format.next_packet()? {
        if packet.track_id != id {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            // A damaged place is only a short silence.
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e),
        };
        let channels = sound.spec().channels().count().max(1);
        let rate = sound.spec().rate();
        samples.resize(sound.samples_interleaved(), f32::MID);
        sound.copy_to_slice_interleaved(&mut samples);
        for frame in samples.chunks_exact(channels) {
            let right = frame.get(1).unwrap_or(&frame[0]);
            if !push([frame[0], *right], rate) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Converts to the rate of the output and hands out the result in chunks.
struct Resampler {
    rate: f64,
    sender: SyncSender<Vec<Frame>>,
    chunk: Vec<Frame>,
    /// The last four frames. The output lies between the middle two.
    recent: [Frame; 4],
    /// Position between them, in frames of the input.
    position: f64,
    /// Frames of the input so far.
    count: u64,
}

impl Resampler {
    fn new(rate: u32, sender: SyncSender<Vec<Frame>>) -> Self {
        Self {
            rate: f64::from(rate),
            sender,
            chunk: Vec::with_capacity(CHUNK),
            recent: [[0.0; 2]; 4],
            position: 0.0,
            count: 0,
        }
    }

    /// Returns false if nobody listens any more.
    fn push(&mut self, frame: Frame, rate: u32) -> bool {
        self.count += 1;
        self.recent.rotate_left(1);
        self.recent[3] = frame;
        while self.position < 1.0 {
            let t = self.position as f32;
            let [a, b, c, d] = self.recent;
            self.chunk
                .push([0, 1].map(|i| curve([a[i], b[i], c[i], d[i]], t)));
            self.position += f64::from(rate) / self.rate;
            if self.chunk.len() == CHUNK {
                let full = std::mem::replace(&mut self.chunk, Vec::with_capacity(CHUNK));
                if self.sender.send(full).is_err() {
                    return false;
                }
            }
        }
        self.position -= 1.0;
        true
    }
}

/// A smooth curve through the middle two of four samples.
fn curve([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let slope = (c - a) / 2.0;
    let bend = a - 2.5 * b + 2.0 * c - d / 2.0;
    let twist = (d - a) / 2.0 + 1.5 * (b - c);
    ((twist * t + bend) * t + slope) * t + b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_length_and_shape() {
        const SECONDS: f32 = 2.0;
        let wave = |i: usize, rate: f32| (i as f32 / rate * 440.0 * std::f32::consts::TAU).sin();
        for (from, to) in [(44100u32, 48000u32), (48000, 44100), (44100, 44100)] {
            let (sender, receiver) = sync_channel(1000);
            let mut resampler = Resampler::new(to, sender);
            for i in 0..(SECONDS * from as f32) as usize {
                assert!(resampler.push([wave(i, from as f32), 0.0], from));
            }
            drop(resampler);
            let out: Vec<Frame> = receiver.iter().flatten().collect();
            let expected = SECONDS * to as f32;
            assert!((out.len() as f32 - expected).abs() <= CHUNK as f32 + 4.0);
            // Two frames of the input are held back.
            let delay = 2.0 / from as f32;
            for (i, frame) in out.iter().enumerate().skip(10) {
                let time = i as f32 / to as f32 - delay;
                let exact = (time * 440.0 * std::f32::consts::TAU).sin();
                assert!((frame[0] - exact).abs() < 0.02, "{from} to {to}, {i}");
            }
        }
    }

    #[test]
    fn files_that_are_no_music_are_silent() {
        let mut music = Music::start(vec![7; 1000], 48000);
        // The channel closes when the thread gives up.
        assert!(music.chunks.recv().is_err());
        let mut out = [0.25; 8];
        music.add(&mut out, 1.0);
        assert_eq!(out, [0.25; 8]);
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn plays_and_repeats_real_music() {
        let data = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            Into::into,
        );
        // The shortest piece in both editions.
        for name in ["id1/music/track02.mp3", "rerelease/id1/music/track03.ogg"] {
            let Ok(file) = std::fs::read(data.join(name)) else {
                eprintln!("{name} is missing");
                continue;
            };
            const RATE: usize = 48000;
            const LENGTH: usize = 146 * RATE;
            let music = Music::start(file, RATE as u32);
            let frames = music.chunks.iter().flatten();
            let sound: Vec<f32> = frames.map(|f| f[0]).take(LENGTH * 3 / 2).collect();
            assert_eq!(sound.len(), LENGTH * 3 / 2);
            for (i, part) in sound.chunks(RATE * 20).enumerate() {
                let loudest = part.iter().fold(0.0f32, |max, s| max.max(s.abs()));
                assert!(loudest > 0.01 && loudest < 1.5, "{name}, {i}: {loudest}");
            }
        }
    }
}
