use crate::reader::Reader;
use crate::{Error, Result, opus};

/// A sound with one channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    /// Samples per second.
    pub rate: u32,
    /// Between -1 and 1.
    pub samples: Vec<f32>,
    /// Goes on from this sample after the end, without a pause.
    pub loop_start: Option<usize>,
}

impl Sound {
    /// Reads a WAV file with 8 or 16 bits per sample, or a sound from an
    /// archive.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.starts_with(opus::MAGIC) {
            return Self::decompress(data);
        }
        let mut r = Reader::new(data);
        let riff = r.array::<4>()?;
        r.bytes(4)?;
        if &riff != b"RIFF" || &r.array::<4>()? != b"WAVE" {
            return Err(Error::invalid("not a WAV file"));
        }
        let mut format = None;
        let mut samples = None;
        let mut loop_start = None;
        // Some files end in the middle of a part that does not matter.
        while let Ok(name) = r.array::<4>() {
            let Ok(len) = r.u32() else { break };
            let len = (len as usize).min(r.remaining());
            let mut part = Reader::new(r.bytes(len)?);
            if len % 2 == 1 {
                let _ = r.bytes(1);
            }
            match &name {
                b"fmt " => {
                    let (kind, channels) = (part.u16()?, part.u16()?);
                    let rate = part.u32()?;
                    part.bytes(6)?;
                    let bits = part.u16()?;
                    if kind != 1 || !matches!(bits, 8 | 16) || !(1..=2).contains(&channels) {
                        return Err(Error::invalid("unsupported kind of WAV file"));
                    }
                    if !(1000..=200_000).contains(&rate) {
                        return Err(Error::invalid("WAV file with an unusual rate"));
                    }
                    format = Some((channels as usize, rate, bits));
                }
                b"data" => samples = Some(part.bytes(len)?),
                b"cue " if part.u32()? > 0 => {
                    part.bytes(20)?;
                    loop_start = Some(part.u32()? as usize);
                }
                _ => {}
            }
        }
        let (Some((channels, rate, bits)), Some(data)) = (format, samples) else {
            return Err(Error::invalid("WAV file without sound"));
        };
        let samples: Vec<f32> = if bits == 8 {
            let bytes = data.iter();
            bytes.map(|&b| (f32::from(b) - 128.0) / 128.0).collect()
        } else {
            let words = data.as_chunks::<2>().0.iter();
            words
                .map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0)
                .collect()
        };
        let samples: Vec<f32> = samples
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        if samples.is_empty() {
            return Err(Error::invalid("WAV file without sound"));
        }
        Ok(Self {
            rate,
            loop_start: loop_start.filter(|&start| start < samples.len()),
            samples,
        })
    }

    fn decompress(data: &[u8]) -> Result<Self> {
        let mut samples = Vec::new();
        let mut loop_start = None;
        opus::decode(data, |info, part| {
            loop_start = info.loop_start.map(|start| start as usize);
            let frames = part.chunks_exact(info.channels.into());
            samples.extend(frames.map(|f| f.iter().sum::<f32>() / f.len() as f32));
            true
        })?;
        if samples.is_empty() {
            return Err(Error::invalid("compressed sound without sound"));
        }
        Ok(Self {
            rate: opus::RATE,
            samples,
            loop_start,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(bits: u16, data: &[u8], cue: Option<u32>) -> Vec<u8> {
        let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        file.extend(11025u32.to_le_bytes());
        file.extend([0; 6]);
        file.extend(bits.to_le_bytes());
        file.extend(b"data");
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(data);
        if data.len() % 2 == 1 {
            file.push(0);
        }
        if let Some(start) = cue {
            file.extend(b"cue \x1c\0\0\0\x01\0\0\0");
            file.extend([0; 20]);
            file.extend(start.to_le_bytes());
        }
        file
    }

    #[test]
    fn reads_both_sample_sizes_and_loops() {
        let sound = Sound::parse(&wav(8, &[128, 192, 0], Some(1))).unwrap();
        assert_eq!(sound.samples, [0.0, 0.5, -1.0]);
        assert_eq!((sound.rate, sound.loop_start), (11025, Some(1)));
        let sound = Sound::parse(&wav(16, &[0, 0x40, 0, 0x80], Some(9))).unwrap();
        assert_eq!(sound.samples, [0.5, -1.0]);
        assert_eq!(sound.loop_start, None);
    }

    #[test]
    fn damaged_files_never_panic() {
        let good = wav(8, &[1, 2, 3], Some(1));
        for at in 0..good.len() {
            let _ = Sound::parse(&good[..at]);
            for value in [0, 1, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = Sound::parse(&bad);
            }
        }
    }
}
